//! generations 作成ハンドラ。

use super::*;

// ---------------------------------------------------------------------------
// ハンドラ: generations 作成
// ---------------------------------------------------------------------------

pub(crate) fn handle_create(mut request: Request, state: &State, query: &str) {
    let auth = match authorize_or_respond(&request, state, &Method::Post) {
        Ok(a) => a,
        Err(p) => return respond_problem_tuple(request, p),
    };
    prune_jobs(state);
    // 本文は base64 併用を想定して 48MiB まで読み、通常時は 1MiB に切り上げる検査をする。
    let raw = match read_bytes(&mut request, 48 * 1024 * 1024) {
        Ok(b) => b,
        Err(e) => {
            let status = if e.contains("too large") { 413 } else { 400 };
            return respond_problem(
                request,
                status,
                if status == 413 {
                    "payload_too_large"
                } else {
                    "bad_request"
                },
                &e,
                false,
                None,
                None,
            );
        }
    };
    let parsed: Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(e) => {
            return respond_problem(
                request,
                400,
                "bad_request",
                &format!("invalid JSON: {e}"),
                false,
                None,
                None,
            )
        }
    };
    let has_base64 = parsed.to_string().contains("$base64");
    if !has_base64 && raw.len() > 1024 * 1024 {
        return respond_problem(
            request,
            413,
            "payload_too_large",
            "JSON body too large",
            false,
            None,
            None,
        );
    }
    if parsed.get("prompt").is_some() {
        return respond_problem(
            request,
            422,
            "validation_failed",
            "direct `prompt` submission is not supported by the external API",
            false,
            Some(json!({"prompt": "not supported"})),
            None,
        );
    }
    let recipe_ref_in = parsed
        .get("recipeRef")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let source_in = parsed
        .get("source")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let specified = [recipe_ref_in.is_some(), source_in.is_some()]
        .into_iter()
        .filter(|b| *b)
        .count();
    if specified != 1 {
        return respond_problem(
            request,
            422,
            "ambiguous_recipe",
            "exactly one of `recipeRef` or `source` must be given",
            false,
            None,
            None,
        );
    }

    let Some(schema) = current_schema(state) else {
        return respond_problem(
            request,
            409,
            "schema_not_loaded",
            "no node schema loaded",
            false,
            None,
            None,
        );
    };

    // target 解決: descriptor (既定値 compile) + 実行用の `.chanpuru` 本文。
    let (recipe_ref_label, recipe_name, source_text, ctx, descriptor): (
        String,
        String,
        String,
        ProjectContext,
        Value,
    ) = if let Some(recipe_ref) = &recipe_ref_in {
        let Some(id) = recipe_ref.strip_prefix("tree:") else {
            return respond_problem(
                request,
                422,
                "validation_failed",
                "recipeRef must start with `tree:`",
                false,
                None,
                None,
            );
        };
        let (name, descriptor) = match resolve_ref(state, recipe_ref) {
            Ok(v) => v,
            Err(p) => return respond_problem_tuple(request, p),
        };
        let segs: Vec<&str> = id.split('/').collect();
        let Some(stem) = segs.last().and_then(|s| sanitize_recipe_segment(s)) else {
            return respond_problem(
                request,
                400,
                "bad_request",
                "invalid recipe id",
                false,
                None,
                None,
            );
        };
        let container_rel = segs[..segs.len().saturating_sub(1)].join("/");
        let Some(recipe_dir) = find_recipe_dir(state, &container_rel) else {
            return respond_problem(
                request,
                404,
                "not_found",
                "recipe not found",
                false,
                None,
                None,
            );
        };
        let lib_paths = recipe_lib_paths(state);
        let (text, ctx) = match load_recipe_entry_source(&recipe_dir, &stem, &lib_paths) {
            Ok(v) => v,
            Err(e) => return respond_problem(request, 400, "bad_request", &e, false, None, None),
        };
        (recipe_ref.clone(), name, text, ctx, descriptor)
    } else {
        if !state.ext.allow_inline_source {
            return respond_problem(
                request,
                403,
                "inline_source_not_allowed",
                "`source` requires --allow-inline-source",
                false,
                None,
                None,
            );
        }
        let text = source_in.clone().unwrap_or_default();
        let ctx = ProjectContext {
            dir: None,
            lib_paths: recipe_lib_paths(state),
            filename: None,
        };
        let (name, descriptor) =
            match crate::compile::compile_source_descriptor(&text, &schema, &ctx) {
                Ok(v) => v,
                Err(ds) => {
                    let diag_json: Vec<Value> = ds
                        .iter()
                        .map(|d| json!({"code": d.code, "message": d.message}))
                        .collect();
                    return respond_problem(
                        request,
                        422,
                        "compile_failed",
                        "compile failed",
                        false,
                        None,
                        Some(json!({"diagnostics": diag_json})),
                    );
                }
            };
        (format!("source:{name}"), name, text, ctx, descriptor)
    };

    let server = match resolve_server(state, parsed.get("server").and_then(Value::as_str)) {
        Ok(s) => s,
        Err(p) => return respond_problem_tuple(request, p),
    };

    let values_obj = parsed
        .get("values")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let inputs_obj = parsed
        .get("inputs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let selected = match validate_static(&descriptor, &values_obj, &inputs_obj) {
        Ok(s) => s,
        Err(errors) => {
            return respond_problem(
                request,
                422,
                "validation_failed",
                "parameter validation failed",
                false,
                Some(Value::Object(errors)),
                None,
            )
        }
    };

    // 冪等性チェック (投入前)。同一キー再送は既存ジョブを返す。
    let idem_key = request_header(&request, "Idempotency-Key");
    let body_hash = sha256_hex(&raw);
    if let Some(key) = &idem_key {
        if let Some((hash, job_id)) = state.ext_idem.lock().unwrap().get(key).cloned() {
            if hash != body_hash {
                return respond_problem(
                    request,
                    422,
                    "idempotency_conflict",
                    "Idempotency-Key was reused with a different body",
                    false,
                    None,
                    None,
                );
            }
            return respond_manifest(request, state, &job_id);
        }
    }

    // 同時実行チェック。
    let inflight = state.ext_inflight.load(Ordering::SeqCst);
    if inflight >= state.ext.max_concurrent + state.ext.max_queue {
        return respond_problem(
            request,
            429,
            "too_many_requests",
            "generation queue is full",
            true,
            None,
            None,
        );
    }
    let queued = inflight >= state.ext.max_concurrent;

    // 入力束縛 (base64 → temp 配置など)。
    let job_uuid = random_hex(8);
    let job_subfolder = format!("comfyc-ext/{job_uuid}");
    let (bindings, temp_subfolders) = match bind_inputs(
        state,
        &server,
        &selected,
        &inputs_obj,
        &auth.fingerprint,
        &job_subfolder,
    ) {
        Ok(v) => v,
        Err(p) => return respond_problem_tuple(request, p),
    };

    let mut merged = values_obj.clone();
    for (k, v) in bindings {
        merged.insert(k, v);
    }
    // 値つき再 compile (issue #40): 既定値を実値で置換して prompt を作る。
    let values: comfyc_graph::lower::ParamValues =
        merged.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let (prompt, run_descriptor) =
        match compile_source_with_values(&source_text, &schema, None, &ctx, &values) {
            Ok(v) => v,
            Err(diags) => {
                let detail = diags
                    .iter()
                    .filter_map(|d| d.get("message").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("; ");
                return respond_problem(
                    request,
                    422,
                    "compile_failed",
                    if detail.is_empty() {
                        "compile failed"
                    } else {
                        &detail
                    },
                    false,
                    None,
                    Some(json!({"diagnostics": diags})),
                );
            }
        };
    let timeout_secs = parsed
        .get("timeoutSecs")
        .and_then(Value::as_u64)
        .unwrap_or(600)
        .clamp(1, 3600);

    let meta = if state.ext.record_history {
        Some(json!({
            "recipeName": recipe_name,
            "recipeId": recipe_ref_label,
            "label": "ext",
            "values": merged,
        }))
    } else {
        None
    };
    state.ext_inflight.fetch_add(1, Ordering::SeqCst);
    let job_id = spawn_run_job(
        state,
        server.clone(),
        prompt,
        timeout_secs,
        meta,
        comfy_headers_snapshot(state),
    );
    if let Some(key) = &idem_key {
        state
            .ext_idem
            .lock()
            .unwrap()
            .insert(key.clone(), (body_hash, job_id.clone()));
    }
    state.ext_jobs.lock().unwrap().insert(
        job_id.clone(),
        ExtJobMeta {
            recipe_ref: recipe_ref_label.clone(),
            server: server.clone(),
            queued,
            temp_subfolders,
            outputs_proj: project_outputs(&run_descriptor),
            cleaned: false,
        },
    );
    // inflight の減算モニタ。
    {
        let jobs = state.jobs.clone();
        let inflight_counter = state.ext_inflight.clone();
        let job_id_monitor = job_id.clone();
        std::thread::spawn(move || loop {
            let terminal = match jobs.lock().unwrap().get(&job_id_monitor) {
                Some(job) => job_terminal(job.lock().unwrap().status),
                None => true,
            };
            if terminal {
                inflight_counter.fetch_sub(1, Ordering::SeqCst);
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        });
    }

    // 同期ショートカット `?wait=<秒>`。
    let params = query_params(query);
    let wait_secs: u64 = params
        .get("wait")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
        .min(600);
    if wait_secs > 0 {
        let finished = wait_for_job(state, &job_id, wait_secs);
        if finished {
            let job = get_job(state, &job_id);
            let (status, entry) = match &job {
                Some(j) => {
                    let locked = j.lock().unwrap();
                    (locked.status.to_owned(), locked.entry.clone())
                }
                None => (String::new(), None),
            };
            if status == "succeeded" {
                let outputs = entry
                    .as_ref()
                    .map(|e| images_from_entry(e))
                    .unwrap_or_default();
                let accept = request_header(&request, "Accept").unwrap_or_default();
                let wants_binary = accept.contains("image/")
                    || accept.contains("application/octet-stream")
                    || accept.contains("video/")
                    || accept.contains("audio/");
                if outputs.len() == 1 && wants_binary {
                    return respond_output_binary(request, state, &job_id, 0);
                }
                return respond_manifest(request, state, &job_id);
            }
            if status == "failed" {
                let detail = job
                    .as_ref()
                    .and_then(|j| j.lock().unwrap().error.clone())
                    .unwrap_or_else(|| "generation failed".to_owned());
                maybe_cleanup_temp(state, &job_id);
                return respond_problem(
                    request,
                    502,
                    "execution_failed",
                    &detail,
                    false,
                    None,
                    Some(json!({"jobId": job_id})),
                );
            }
        }
    }

    let location = format!("/api/ext/v1/generations/{job_id}");
    respond_json_headers(
        request,
        202,
        json!({
            "id": job_id,
            "status": "running",
            "recipeRef": recipe_ref_label,
            "queued": queued,
            "createdAt": now_unix(),
        }),
        &[("Location", location), ("Retry-After", "2".to_owned())],
    );
}

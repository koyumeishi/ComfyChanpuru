use super::*;
use crate::compile::{
    compile_source, current_schema, web_diags_to_json, CompileOk, ProjectContext,
};
use crate::http::{
    content_type_for, percent_encode, read_json, respond_json, respond_text, valid_server_url,
    MAX_UPLOAD_BYTES,
};
use crate::store::{save_store, GenerateStore, HistoryEntry};
use serde_json::{json, Value};
use std::time::Duration;
use tiny_http::{Header, Request, Response};

// ---------------------------------------------------------------------------
// API: run (compile → submit → wait、ジョブで非同期実行)
// ---------------------------------------------------------------------------

pub(crate) fn handle_run(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let source = parsed
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let server_raw = parsed.get("server").and_then(Value::as_str).unwrap_or("");
    if server_raw.trim().is_empty() {
        respond_json(
            request,
            400,
            json!({"error": "missing `server`", "diagnostics": []}),
        );
        return;
    }
    let Some(server) = valid_server_url(server_raw) else {
        respond_json(
            request,
            400,
            json!({"error": "invalid `server` URL (expected an origin like http://127.0.0.1:8188; path prefixes are not supported)", "diagnostics": []}),
        );
        return;
    };
    if let Err(e) = check_server_allowed(state, &server) {
        respond_json(request, 403, json!({"error": e, "diagnostics": []}));
        return;
    }
    let graph_name = parsed
        .get("graph")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let timeout_secs = parsed
        .get("timeoutSecs")
        .and_then(Value::as_u64)
        .unwrap_or(600)
        .clamp(1, 3600);

    let Some(schema) = current_schema(state) else {
        respond_json(
            request,
            400,
            json!({
                "error": "no node schema loaded (use Sync nodes or pass --schema)",
                "diagnostics": [],
            }),
        );
        return;
    };

    let ctx = ProjectContext::from_request(&parsed, state);
    // recipe も作っておき、実行直前に param を実値へ埋める (issue #20)。
    let compiled = match compile_source(&source, &schema, graph_name.as_deref(), false, true, &ctx)
    {
        Ok(ok) => ok,
        Err(diags) => {
            respond_json(
                request,
                400,
                json!({
                    "error": "compile failed",
                    "diagnostics": web_diags_to_json(&diags),
                }),
            );
            return;
        }
    };

    let meta = parsed.get("meta").cloned().filter(|v| v.is_object());
    let prompt = run_prompt(&compiled);
    let job_id = spawn_run_job(
        state,
        server,
        prompt,
        timeout_secs,
        meta,
        comfy_headers_snapshot(state),
    );
    respond_json(request, 202, json!({"jobId": job_id, "status": "running"}));
}

/// 実行直前に graph param を実値へ埋めた prompt を作る (issue #20)。
///
/// `seed: seed = random` は compile 時に整数が決まらないため、prompt.json の
/// 必須 widget (例: KSampler.seed) が欠落して ComfyUI に弾かれる。Generate と
/// 同じ `comfyc_client::apply_params` 経路で、既定値がある param はその値を、
/// randomize 指定の seed は実行ごとの乱数を埋める。recipe が無い / パッチに
/// 失敗した場合は compile 結果をそのまま使う (従来挙動を維持)。
pub(crate) fn run_prompt(compiled: &CompileOk) -> Value {
    let Some(recipe) = compiled.recipe.as_ref() else {
        return compiled.prompt.clone();
    };
    let mut values = serde_json::Map::new();
    if let Some(params) = recipe.get("params").and_then(Value::as_array) {
        for param in params {
            let Some(name) = param.get("name").and_then(Value::as_str) else {
                continue;
            };
            let default = param.get("default").filter(|v| !v.is_null());
            let is_seed = param
                .get("control")
                .and_then(Value::as_str)
                .map_or(false, |c| c == "randomize")
                || param
                    .get("type")
                    .and_then(|t| t.get("kind"))
                    .and_then(Value::as_str)
                    == Some("seed");
            if let Some(value) = default {
                values.insert(name.to_owned(), value.clone());
            } else if is_seed {
                values.insert(name.to_owned(), json!(random_seed()));
            }
        }
    }
    comfyc_client::apply_params(recipe, &values).unwrap_or_else(|_| compiled.prompt.clone())
}

/// 実行ごとに異なる seed を作る (Math.random() に依存しないサーバ側処理)。
pub(crate) fn random_seed() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut x = nanos
        ^ (std::process::id() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ COUNTER
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0xbf58_476d_1ce4_e5b9);
    // xorshift64* (2^48 未満に丸めて ComfyUI の seed 範囲に収める)
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    x.wrapping_mul(0x2545_f491_4f6c_dd1d) % (1u64 << 48)
}

/// prompt 投入ジョブを別スレッドで開始し、job_id を返す。
/// ブラウザから ComfyUI へ直接 POST/WS しないことで、新しい ComfyUI の
/// Origin/Host チェック (403) を回避する (generate ページもこれを使う)。
pub(crate) fn spawn_run_job(
    state: &State,
    server: String,
    prompt: Value,
    timeout_secs: u64,
    meta: Option<Value>,
    headers: Vec<(String, String)>,
) -> String {
    let seq = state.job_seq.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let job_id = format!("job-{seq}-{nanos}");
    // meta 付きジョブ (generate) は成功時に履歴へ残すため、記録用コンテキストを渡す
    let history_ctx = meta.as_ref().map(|_| HistoryCtx {
        id: format!("history-{seq}-{nanos}"),
        store: state.store.clone(),
        store_path: state.store_path.clone(),
    });
    let started = std::time::Instant::now();
    let job = Arc::new(Mutex::new(Job {
        status: "running",
        message: "submitting…".to_owned(),
        server: server.clone(),
        meta,
        created_at: now_unix(),
        ..Job::default()
    }));
    state
        .jobs
        .lock()
        .unwrap()
        .insert(job_id.clone(), job.clone());
    // ブラウザからは PUBLIC URL が渡るが、ComfyUI への接続は INTERNAL URL を使う。
    let upstream = crate::comfy_upstream(state, &server);
    std::thread::spawn(move || {
        run_job(
            job,
            server,
            upstream,
            prompt,
            Duration::from_secs(timeout_secs),
            history_ctx,
            headers,
            started,
        );
    });
    job_id
}

/// ジョブ成功時の履歴記録に必要な共有ストア参照。
pub(crate) struct HistoryCtx {
    id: String,
    store: Arc<Mutex<GenerateStore>>,
    store_path: PathBuf,
}

/// generate ページ用: 既存 prompt JSON をそのまま ComfyUI へ投入する。
/// Body: `{prompt, server, timeoutSecs?, meta?}`。
/// `meta` (`{recipeName?, recipeId?, label?, values?}`) があれば成功時に
/// その内容で生成履歴を1件記録する (generate ギャラリー用)。
pub(crate) fn handle_submit(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let Some(prompt) = parsed.get("prompt").cloned() else {
        respond_json(request, 400, json!({"error": "missing `prompt`"}));
        return;
    };
    if prompt.as_object().is_none_or(|o| o.is_empty()) {
        respond_json(
            request,
            400,
            json!({"error": "`prompt` must be a non-empty object"}),
        );
        return;
    }
    let server_raw = parsed.get("server").and_then(Value::as_str).unwrap_or("");
    if server_raw.trim().is_empty() {
        respond_json(request, 400, json!({"error": "missing `server`"}));
        return;
    }
    let Some(server) = valid_server_url(server_raw) else {
        respond_json(
            request,
            400,
            json!({"error": "invalid `server` URL (expected an origin like http://127.0.0.1:8188; path prefixes are not supported)"}),
        );
        return;
    };
    if let Err(e) = check_server_allowed(state, &server) {
        respond_json(request, 403, json!({"error": e}));
        return;
    }
    let timeout_secs = parsed
        .get("timeoutSecs")
        .and_then(Value::as_u64)
        .unwrap_or(600)
        .clamp(1, 3600);
    let meta = parsed.get("meta").cloned().filter(|v| v.is_object());
    let job_id = spawn_run_job(
        state,
        server,
        prompt,
        timeout_secs,
        meta,
        comfy_headers_snapshot(state),
    );
    respond_json(request, 202, json!({"jobId": job_id, "status": "running"}));
}

pub(crate) fn set_job<F: FnOnce(&mut Job)>(job: &Arc<Mutex<Job>>, f: F) {
    let mut j = job.lock().unwrap();
    f(&mut j);
}

pub(crate) fn run_job(
    job: Arc<Mutex<Job>>,
    // ブラウザに見せる URL (job / history に記録する PUBLIC URL)。
    server: String,
    // ComfyUI への実際の接続先 (INTERNAL URL、または許可済みの別サーバ)。
    upstream: String,
    prompt: Value,
    timeout: Duration,
    history_ctx: Option<HistoryCtx>,
    headers: Vec<(String, String)>,
    started: std::time::Instant,
) {
    let client = comfyc_client::Client::new_with_headers(upstream, headers);
    let progress_job = job.clone();
    let result = client.submit_and_wait_with_progress(&prompt, timeout, &mut |ev| {
        let mut j = progress_job.lock().unwrap();
        match ev {
            comfyc_client::ProgressEvent::Progress {
                value,
                max,
                node,
                prompt_id,
            } => {
                j.progress = Some(json!({"value": value, "max": max, "node": node}));
                j.message = format!("running {value}/{max}");
                if let Some(pid) = prompt_id {
                    j.prompt_id = Some(pid.clone());
                }
            }
            comfyc_client::ProgressEvent::Executing {
                node: Some(n),
                prompt_id,
            } => {
                j.message = format!("executing node {n}");
                if let Some(pid) = prompt_id {
                    j.prompt_id = Some(pid.clone());
                }
            }
            comfyc_client::ProgressEvent::ExecutionStart { prompt_id } => {
                j.message = "execution started".to_owned();
                if let Some(pid) = prompt_id {
                    j.prompt_id = Some(pid.clone());
                }
            }
            comfyc_client::ProgressEvent::ExecutionSuccess { prompt_id } => {
                j.message = "execution succeeded, fetching history…".to_owned();
                if let Some(pid) = prompt_id {
                    j.prompt_id = Some(pid.clone());
                }
            }
            _ => {}
        }
    });

    let entry = match result {
        Ok(entry) => Ok(entry),
        Err(comfyc_client::ClientError::WebSocket(_)) => {
            // WS 不可時は投入前に戻っているため、ポーリング方式で再投入する (CLI と同等)
            set_job(&job, |j| {
                j.message = "websocket unavailable; falling back to polling".to_owned()
            });
            match client.submit_prompt(&prompt) {
                Ok(prompt_id) => {
                    set_job(&job, |j| {
                        j.prompt_id = Some(prompt_id.clone());
                        j.message = format!("queued: {prompt_id}");
                    });
                    client.wait_for_completion(&prompt_id, timeout)
                }
                Err(e) => Err(e),
            }
        }
        Err(e) => Err(e),
    };

    let duration_ms = started.elapsed().as_millis() as u64;

    match entry {
        Ok(entry) => {
            // prompt_id がイベントで取れなかった場合は履歴エントリから拾う
            let pid_from_entry = entry
                .get("prompt")
                .and_then(|p| p.as_array())
                .and_then(|a| a.get(1))
                .and_then(Value::as_str)
                .map(str::to_owned);
            // generate 投入 (meta 付き) は履歴ギャラリーへ1件残す。
            // 画像バイト列は保持せず、ファイル名と入力だけを記録する。
            if let Some(ctx) = &history_ctx {
                let (meta, job_pid) = {
                    let j = job.lock().unwrap();
                    (j.meta.clone(), j.prompt_id.clone())
                };
                if let Some(meta) = meta {
                    let entry = HistoryEntry {
                        id: ctx.id.clone(),
                        created_at: now_unix(),
                        server: server.clone(),
                        prompt_id: job_pid.or_else(|| pid_from_entry.clone()),
                        recipe_id: meta
                            .get("recipeId")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        recipe_name: meta
                            .get("recipeName")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        label: meta
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        values: meta.get("values").cloned().unwrap_or(json!({})),
                        recipe: meta.get("recipe").cloned().unwrap_or(Value::Null),
                        prompt: prompt.clone(),
                        images: images_from_entry(&entry),
                        primary_node: meta
                            .get("primaryNode")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        batch: meta.get("batch").cloned().filter(|b| b.is_object()),
                        duration_ms: Some(duration_ms),
                    };
                    let mut store = ctx.store.lock().unwrap();
                    store.push_history(entry);
                    save_store(&ctx.store_path, &store);
                }
            }
            set_job(&job, |j| {
                j.status = "succeeded";
                j.finished_at = Some(now_unix());
                j.duration_ms = Some(duration_ms);
                j.message = "done".to_owned();
                if j.prompt_id.is_none() {
                    j.prompt_id = pid_from_entry;
                }
                j.entry = Some(entry);
            });
        }
        Err(e) => {
            set_job(&job, |j| {
                j.status = "failed";
                j.finished_at = Some(now_unix());
                j.duration_ms = Some(duration_ms);
                j.message = "failed".to_owned();
                j.error = Some(e.to_string());
            });
        }
    }
}

/// ファイル拡張子から出力の種別を決める (image / video / audio / text / file)。
fn output_file_kind(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    match ext {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "avif" => "image",
        "mp4" | "webm" | "mov" | "mkv" | "avi" | "m4v" => "video",
        "wav" | "mp3" | "flac" | "ogg" | "m4a" | "aac" => "audio",
        "txt" | "json" | "md" | "csv" | "srt" | "vtt" => "text",
        _ => "file",
    }
}

/// 履歴エントリの `outputs` からファイル出力の参照一覧を取り出す (filename 必須)。
/// 画像だけでなく gifs (動画) / audio / files / text の各配列も対象にする。
/// 返却要素は `{filename, subfolder, type, node, kind}` で url は付けない。
/// (関数名と JSON キー "images" は互換のため維持。kind で種別を区別する。)
pub(crate) fn images_from_entry(entry: &Value) -> Vec<Value> {
    let mut images = Vec::new();
    let mut seen: Vec<(String, String, String)> = Vec::new();
    if let Some(outputs) = entry.get("outputs").and_then(Value::as_object) {
        for (node, node_out) in outputs {
            for key in ["images", "gifs", "audio", "files", "text", "videos"] {
                let Some(list) = node_out.get(key).and_then(Value::as_array) else {
                    continue;
                };
                for image in list {
                    let filename = image.get("filename").and_then(Value::as_str).unwrap_or("");
                    if filename.is_empty() {
                        continue;
                    }
                    let subfolder = image.get("subfolder").and_then(Value::as_str).unwrap_or("");
                    let dedupe = (node.clone(), filename.to_owned(), subfolder.to_owned());
                    if seen.contains(&dedupe) {
                        continue;
                    }
                    seen.push(dedupe);
                    let kind = match key {
                        "gifs" | "videos" => "video",
                        "audio" => "audio",
                        _ => output_file_kind(filename),
                    };
                    images.push(json!({
                        "filename": filename,
                        "subfolder": subfolder,
                        "type": image.get("type").and_then(Value::as_str).unwrap_or("output"),
                        "node": node,
                        "kind": kind,
                    }));
                }
            }
        }
    }
    images
}

pub(crate) fn job_to_json(job_id: &str, job: &Job) -> Value {
    let mut images = Vec::new();
    if let Some(entry) = &job.entry {
        for image in images_from_entry(entry) {
            let filename = image.get("filename").and_then(Value::as_str).unwrap_or("");
            let subfolder = image.get("subfolder").and_then(Value::as_str).unwrap_or("");
            let ty = image
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("output");
            // 画像は comfyc-web 経由で配信する (ブラウザから ComfyUI を
            // 直接叩くと Origin チェックで 403 になるため)
            let url = format!(
                "/api/view?job={}&filename={}&subfolder={}&type={}",
                percent_encode(job_id),
                percent_encode(filename),
                percent_encode(subfolder),
                percent_encode(ty),
            );
            images.push(json!({
                "filename": filename,
                "subfolder": subfolder,
                "type": ty,
                "node": image.get("node").cloned().unwrap_or(Value::Null),
                "kind": image.get("kind").cloned().unwrap_or_else(|| json!("image")),
                "url": url,
            }));
        }
    }
    json!({
        "id": job_id,
        "status": job.status,
        "message": job.message,
        "promptId": job.prompt_id,
        "progress": job.progress,
        "error": job.error,
        "entry": job.entry,
        "images": images,
        "createdAt": job.created_at,
        "finishedAt": job.finished_at,
        "durationMs": job.duration_ms,
    })
}

/// 終了済みジョブの遅延掃除 (design/11 §14.1): 終了から1時間を超えたものと、
/// 上限 (200件) を超えた古い順の終了済みジョブを落とす。実行中は落とさない。
pub(crate) fn prune_jobs(state: &State) {
    let now = now_unix();
    let mut jobs = state.jobs.lock().unwrap();
    jobs.retain(|_, job| {
        let j = job.lock().unwrap();
        match j.finished_at {
            None => true,
            Some(finished) => finished + 3600 > now,
        }
    });
    if jobs.len() > 200 {
        let mut finished: Vec<(u64, String)> = jobs
            .iter()
            .filter_map(|(id, job)| {
                let j = job.lock().unwrap();
                j.finished_at.map(|f| (f, id.clone()))
            })
            .collect();
        finished.sort();
        let excess = jobs.len() - 200;
        for (_, id) in finished.into_iter().take(excess) {
            jobs.remove(&id);
        }
    }
}

pub(crate) fn handle_job(request: Request, state: &State, job_id: &str) {
    prune_jobs(state);
    let found = {
        let jobs = state.jobs.lock().unwrap();
        jobs.get(job_id).cloned()
    };
    match found {
        Some(job) => {
            let j = job.lock().unwrap();
            respond_json(request, 200, job_to_json(job_id, &j));
        }
        None => respond_json(request, 404, json!({"error": "job not found"})),
    }
}

/// `GET /api/view?job=<id>&filename=<name>&subfolder=<sub>&type=<type>` または
/// `GET /api/view?server=<url>&filename=<name>&subfolder=<sub>&type=<type>`
/// ComfyUI の `/view` をプロキシしてバイト列を返す。job 指定は従来互換で、
/// server 指定は履歴ギャラリー用 (comfyc-web 再起動後も履歴から画像を引ける)。
pub(crate) fn handle_view(request: Request, state: &State, query: &str) {
    let params = query_params(query);
    let job_id = params.get("job").map(String::as_str).unwrap_or("");
    let filename = params.get("filename").map(String::as_str).unwrap_or("");
    let server_param = params
        .get("server")
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    if filename.is_empty() || (job_id.is_empty() && server_param.is_empty()) {
        respond_text(
            request,
            400,
            "text/plain; charset=utf-8",
            "missing job/server or filename",
        );
        return;
    }
    let server = if !server_param.is_empty() {
        let Some(normalized) = valid_server_url(server_param) else {
            respond_text(
                request,
                400,
                "text/plain; charset=utf-8",
                "invalid server url",
            );
            return;
        };
        normalized
    } else {
        let found = {
            let jobs = state.jobs.lock().unwrap();
            jobs.get(job_id).map(|j| j.lock().unwrap().server.clone())
        };
        let Some(server) = found else {
            respond_text(request, 404, "text/plain; charset=utf-8", "job not found");
            return;
        };
        server
    };
    let subfolder = params.get("subfolder").map(String::as_str).unwrap_or("");
    let ty = params.get("type").map(String::as_str).unwrap_or("output");
    if let Err(e) = check_server_allowed(state, &server) {
        respond_text(request, 403, "text/plain; charset=utf-8", &e);
        return;
    }
    let client = comfy_client(state, server);
    // 上限無しダウンロードによるメモリ枯渇を防ぐ (動画出力も想定し 256 MiB)。
    match client.download_view_limited(filename, subfolder, ty, MAX_UPLOAD_BYTES * 8) {
        Ok(bytes) => {
            let header =
                Header::from_bytes(&b"Content-Type"[..], content_type_for(filename).as_bytes())
                    .unwrap();
            let close = Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap();
            let resp = Response::from_data(bytes)
                .with_header(header)
                .with_header(close)
                .with_chunked_threshold(usize::MAX);
            let _ = request.respond(resp);
        }
        Err(e) => {
            respond_text(request, 502, "text/plain; charset=utf-8", &e.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compiled(prompt: Value, recipe: Option<Value>) -> CompileOk {
        CompileOk {
            prompt,
            workflow: None,
            recipe,
            descriptor: None,
            graph_name: "g".to_owned(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn run_prompt_embeds_a_random_seed_and_param_defaults() {
        // issue #20: seed = random は compile 時に値が無く、prompt から
        // seed キーが欠落する。実行前に乱数を埋めて有効な prompt にする。
        let recipe = json!({
            "graph": {
                "g/Sampler#0": {
                    "class_type": "KSampler",
                    "inputs": { "seed": null, "steps": null }
                }
            },
            "params": [
                {
                    "name": "seed",
                    "json_paths": [["g/Sampler#0", "inputs", "seed"]],
                    "default": null,
                    "control": "randomize",
                    "type": { "kind": "seed" }
                },
                {
                    "name": "steps",
                    "json_paths": [["g/Sampler#0", "inputs", "steps"]],
                    "default": 20,
                    "type": { "kind": "int" }
                }
            ]
        });
        let out = run_prompt(&compiled(json!({}), Some(recipe)));
        let seed = out["g/Sampler#0"]["inputs"]["seed"]
            .as_u64()
            .expect("seed must be an integer, not missing/null");
        assert!(seed < (1u64 << 48), "seed out of range: {seed}");
        assert_eq!(out["g/Sampler#0"]["inputs"]["steps"], json!(20));
    }

    #[test]
    fn run_prompt_without_recipe_keeps_compiled_prompt() {
        let prompt = json!({"g/N#0": {"class_type": "N", "inputs": {}}});
        assert_eq!(run_prompt(&compiled(prompt.clone(), None)), prompt);
    }
}

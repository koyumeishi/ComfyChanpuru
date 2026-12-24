//! health / recipes / descriptor / uploads ハンドラ。

use super::*;

// ---------------------------------------------------------------------------
// ハンドラ: health / recipes / descriptor
// ---------------------------------------------------------------------------

pub(crate) fn handle_health(request: Request, state: &State) {
    let url = format!("{}/system_stats", state.ext.server.trim_end_matches('/'));
    let headers = comfy_headers_snapshot(state);
    let connected =
        apply_upstream_headers(ureq::get(&url).timeout(Duration::from_secs(2)), &headers)
            .call()
            .is_ok();
    respond_json(
        request,
        200,
        json!({
            "status": "ok",
            "version": env!("CARGO_PKG_VERSION"),
            "apiVersion": "v1",
            "comfyui": { "connected": connected },
        }),
    );
}

pub(crate) fn handle_recipes(request: Request, state: &State) {
    if let Err(p) = authorize_or_respond(&request, state, &Method::Get) {
        return respond_problem_tuple(request, p);
    }
    let mut recipes: Vec<Value> = Vec::new();
    for entry in discover_recipes(state) {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if id.is_empty() {
            continue;
        }
        recipes.push(json!({
            "ref": format!("tree:{id}"),
            "kind": "tree",
            "id": id,
            "name": entry.get("name").cloned().unwrap_or(Value::Null),
            "description": entry.get("description").cloned().unwrap_or(Value::Null),
            "paramCount": entry.get("paramCount").cloned().unwrap_or(json!(0)),
            "error": entry.get("error").cloned().unwrap_or(Value::Null),
        }));
    }
    {
        let store = state.store.lock().unwrap();
        for b in &store.recipes {
            recipes.push(json!({
                "ref": format!("library:{}", b.id),
                "kind": "library",
                "id": b.id,
                "name": b.name,
                "description": b.recipe.pointer("/meta/description").and_then(Value::as_str).unwrap_or(""),
                "paramCount": b.recipe.get("params").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0),
            }));
        }
    }
    respond_json(request, 200, json!({ "recipes": recipes }));
}

pub(super) fn handle_descriptor(
    request: Request,
    state: &State,
    resolved: Result<(String, Value), ProblemTuple>,
    recipe_ref: &str,
) {
    if let Err(p) = authorize_or_respond(&request, state, &Method::Get) {
        return respond_problem_tuple(request, p);
    }
    let (name, recipe) = match resolved {
        Ok(v) => v,
        Err(p) => return respond_problem_tuple(request, p),
    };
    let etag = descriptor_etag(recipe_ref, &recipe);
    if request_header(&request, "If-None-Match").map(|v| v.trim().to_owned()) == Some(etag.clone())
    {
        return respond_empty(request, 304, &[("ETag", etag)]);
    }
    let descriptor = make_descriptor(recipe_ref, &name, &recipe);
    respond_json_headers(request, 200, descriptor, &[("ETag", etag)]);
}

pub(crate) fn handle_descriptor_tree(request: Request, state: &State, rest: &str) {
    let decoded = percent_decode(rest);
    let id = decoded.strip_suffix("/descriptor").unwrap_or(&decoded);
    let recipe_ref = format!("tree:{id}");
    let resolved = resolve_tree_recipe(state, id);
    handle_descriptor(request, state, resolved, &recipe_ref);
}

pub(crate) fn handle_descriptor_library(request: Request, state: &State, rest: &str) {
    let decoded = percent_decode(rest);
    let id = decoded.strip_suffix("/descriptor").unwrap_or(&decoded);
    let recipe_ref = format!("library:{id}");
    let resolved = resolve_library_recipe(state, id);
    handle_descriptor(request, state, resolved, &recipe_ref);
}

// ---------------------------------------------------------------------------
// ハンドラ: uploads (ephemeral, temp 配置)
// ---------------------------------------------------------------------------

/// バイト列を ComfyUI temp へ ephemeral 配置する。配置先を返す。
pub(super) fn place_temp(
    state: &State,
    server: &str,
    bytes: &[u8],
    info: &MediaInfo,
    subfolder: &str,
) -> Result<(String, String), ProblemTuple> {
    let filename = format!("comfyc-api-{}.{}", random_hex(16), info.ext);
    let client = comfy_client(state, server.to_owned());
    match client.upload_image_typed(&filename, bytes, subfolder, false, "temp") {
        Ok(uploaded) => {
            let name = uploaded
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&filename)
                .to_owned();
            let resp_sub = uploaded
                .get("subfolder")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(subfolder)
                .to_owned();
            invalidate_object_info(server);
            Ok((resp_sub, name))
        }
        Err(e) => Err(problem_tuple(
            502,
            "comfyui_unreachable",
            format!("upload to ComfyUI failed: {e}"),
        )),
    }
}

pub(crate) fn handle_upload(mut request: Request, state: &State, query: &str) {
    let auth = match authorize_or_respond(&request, state, &Method::Post) {
        Ok(a) => a,
        Err(p) => return respond_problem_tuple(request, p),
    };
    let params = query_params(query);
    let server = match resolve_server(state, params.get("server").map(|s| s.as_str())) {
        Ok(s) => s,
        Err(p) => return respond_problem_tuple(request, p),
    };
    let content_type = request_header(&request, "Content-Type").unwrap_or_default();
    if content_type.trim().is_empty() {
        return respond_problem(
            request,
            415,
            "unsupported_media_type",
            "missing Content-Type",
            false,
            None,
            None,
        );
    }
    let bytes = match read_bytes(&mut request, state.ext.max_input_bytes) {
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
    if bytes.is_empty() {
        return respond_problem(
            request,
            400,
            "bad_request",
            "empty upload body",
            false,
            None,
            None,
        );
    }
    let info = match validate_media(&bytes, &content_type) {
        Ok(i) => i,
        Err(p) => return respond_problem_tuple(request, p),
    };
    if let Err(p) = check_pixel_limits(&info) {
        return respond_problem_tuple(request, p);
    }
    let subfolder = format!("comfyc-ext/{}", random_hex(8));
    let (resp_sub, name) = match place_temp(state, &server, &bytes, &info, &subfolder) {
        Ok(v) => v,
        Err(p) => return respond_problem_tuple(request, p),
    };
    let upload_id = name.clone();
    state.ext_uploads.lock().unwrap().insert(
        upload_id.clone(),
        UploadReg {
            server: server.clone(),
            subfolder: resp_sub,
            filename: name,
            fingerprint: auth.fingerprint.clone(),
        },
    );
    respond_json_headers(
        request,
        201,
        json!({
            "uploadId": upload_id,
            "mediaType": info.media_type,
            "bytes": bytes.len(),
            "width": info.width,
            "height": info.height,
            "ephemeral": true,
            "type": "temp",
        }),
        &[],
    );
}

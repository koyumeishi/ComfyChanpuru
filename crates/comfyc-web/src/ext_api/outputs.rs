//! ジョブ取得・出力バイナリ応答・キャンセルハンドラ。

use super::*;

// ---------------------------------------------------------------------------
// ハンドラ: ジョブ取得・出力・キャンセル
// ---------------------------------------------------------------------------

pub(crate) fn handle_get_generation(request: Request, state: &State, rest: &str, query: &str) {
    if let Err(p) = authorize_or_respond(&request, state, &Method::Get) {
        return respond_problem_tuple(request, p);
    }
    let decoded = percent_decode(rest);
    let segs: Vec<&str> = decoded.split('/').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return respond_problem(
            request,
            404,
            "not_found",
            "job not found",
            false,
            None,
            None,
        );
    }
    let job_id = segs[0].to_owned();
    if segs.len() >= 3 && segs[1] == "outputs" {
        let params = query_params(query);
        if params.get("format").map(|f| f == "zip").unwrap_or(false) {
            return respond_problem(
                request,
                501,
                "not_implemented",
                "ZIP output is not implemented yet",
                false,
                None,
                None,
            );
        }
        let Ok(index) = segs[2].parse::<usize>() else {
            return respond_problem(
                request,
                400,
                "bad_request",
                "invalid output index",
                false,
                None,
                None,
            );
        };
        return respond_output_binary(request, state, &job_id, index);
    }
    if segs.len() == 2 && segs[1] == "outputs" {
        let params = query_params(query);
        if params.get("format").map(|f| f == "zip").unwrap_or(false) {
            return respond_problem(
                request,
                501,
                "not_implemented",
                "ZIP output is not implemented yet",
                false,
                None,
                None,
            );
        }
        return respond_manifest(request, state, &job_id);
    }
    // ロングポーリング `?wait=<秒>` (上限30秒)。
    let params = query_params(query);
    let wait_secs: u64 = params
        .get("wait")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
        .min(30);
    if wait_secs > 0 {
        let _ = wait_for_job(state, &job_id, wait_secs);
    }
    respond_manifest(request, state, &job_id);
}

pub(super) fn respond_output_binary(request: Request, state: &State, job_id: &str, index: usize) {
    let Some(job) = get_job(state, job_id) else {
        return respond_problem(
            request,
            404,
            "not_found",
            "job not found",
            false,
            None,
            None,
        );
    };
    let (entry, server) = {
        let j = job.lock().unwrap();
        (j.entry.clone(), j.server.clone())
    };
    let Some(entry) = entry else {
        return respond_problem(
            request,
            409,
            "not_ready",
            "job has no result yet",
            false,
            None,
            None,
        );
    };
    let outputs = images_from_entry(&entry);
    let Some(image) = outputs.get(index) else {
        return respond_problem(
            request,
            404,
            "not_found",
            "output not found",
            false,
            None,
            None,
        );
    };
    let filename = image
        .get("filename")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let subfolder = image
        .get("subfolder")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let ty = image
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("output")
        .to_owned();
    let client = comfy_client(state, server);
    let bytes = match client.download_view_limited(
        &filename,
        &subfolder,
        &ty,
        state.ext.max_output_bytes,
    ) {
        Ok(b) => b,
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("too large") {
                return respond_problem(request, 413, "payload_too_large", &msg, false, None, None);
            }
            return respond_problem(request, 502, "comfyui_unreachable", &msg, true, None, None);
        }
    };
    let etag = format!("\"{}\"", sha256_hex(&bytes));
    if request_header(&request, "If-None-Match").map(|v| v.trim().to_owned()) == Some(etag.clone())
    {
        return respond_empty(request, 304, &[("ETag", etag)]);
    }
    let content_type = content_type_for(&filename);
    let disposition = format!(
        "attachment; filename*=UTF-8''{}",
        crate::http::percent_encode(&filename)
    );
    let mut resp = Response::from_data(bytes)
        .with_header(Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes()).unwrap())
        .with_header(
            Header::from_bytes(&b"Content-Disposition"[..], disposition.as_bytes()).unwrap(),
        )
        .with_header(Header::from_bytes(&b"ETag"[..], etag.as_bytes()).unwrap())
        .with_header(Header::from_bytes(&b"Cache-Control"[..], &b"no-store"[..]).unwrap())
        .with_header(Header::from_bytes(&b"X-Content-Type-Options"[..], &b"nosniff"[..]).unwrap())
        .with_header(Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap())
        .with_chunked_threshold(usize::MAX);
    let _ = &mut resp;
    let _ = request.respond(resp);
}

pub(crate) fn handle_cancel(request: Request, state: &State, rest: &str) {
    if let Err(p) = authorize_or_respond(&request, state, &Method::Delete) {
        return respond_problem_tuple(request, p);
    }
    // issue #64: 実行中ジョブをキャンセルする (ComfyUI `/interrupt`)。
    // `/interrupt` はサーバ全体を止めるため、同一サーバの他ジョブも止まりうる (設計書 §8.3)。
    let job_id = percent_decode(rest);
    let job_id = job_id.split('/').next().unwrap_or(&job_id).to_owned();
    let (status, body) = request_job_cancel(state, &job_id);
    match status {
        202 => respond_json(request, 202, body),
        404 => respond_problem(
            request,
            404,
            "not_found",
            "job not found",
            false,
            None,
            None,
        ),
        409 => respond_problem(
            request,
            409,
            "conflict",
            "job is not running",
            false,
            None,
            None,
        ),
        _ => respond_problem(
            request,
            502,
            "comfyui_unreachable",
            &format!("interrupt failed: {body}"),
            true,
            None,
            None,
        ),
    }
}

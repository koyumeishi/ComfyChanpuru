use serde_json::Value;
use tiny_http::{Header, Request, Response};

pub(crate) fn read_body(request: &mut Request) -> Result<String, ()> {
    let mut body = String::new();
    request
        .as_reader()
        .read_to_string(&mut body)
        .map_err(|_| ())?;
    Ok(body)
}

pub(crate) fn read_json(request: &mut Request) -> Result<Value, String> {
    let body = read_body(request).map_err(|_| "failed to read request body".to_owned())?;
    serde_json::from_str(&body).map_err(|e| format!("invalid JSON: {e}"))
}

/// バイナリ body (画像 upload 用) を上限付きで読む。
pub(crate) const MAX_UPLOAD_BYTES: usize = 32 * 1024 * 1024;

pub(crate) fn read_bytes(request: &mut Request, limit: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut buf = Vec::new();
    request
        .as_reader()
        .take((limit + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| "failed to read request body".to_owned())?;
    if buf.len() > limit {
        return Err("request body too large".to_owned());
    }
    Ok(buf)
}

/// server クエリ値の検証 (http/https のみ。handle_input_files と同規則)。
pub(crate) fn valid_server_url(raw: &str) -> Option<String> {
    let server = raw.trim().trim_end_matches('/').to_owned();
    if server.is_empty() {
        return None;
    }
    if server.starts_with("http://") || server.starts_with("https://") {
        Some(server)
    } else {
        None
    }
}

pub(crate) fn respond_text(request: Request, status: u16, content_type: &str, body: &str) {
    let header = Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes()).unwrap();
    // tiny_http は接続を順に処理するため keep-alive を切る。
    // (本文を読まないクライアントが残した接続でサーバ全体が詰まるのを防ぐ)
    let close = Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap();
    // tiny_http は既定で 32KB 超を chunked 転送に切り替えるため、チャンク境界が
    // 多バイト UTF-8 文字を分断してしまう。閾値を上げて Content-Length 固定にする。
    let resp = Response::from_data(body.as_bytes().to_vec())
        .with_status_code(status)
        .with_header(header)
        .with_header(close)
        .with_chunked_threshold(usize::MAX);
    let _ = request.respond(resp);
}

pub(crate) fn respond_json(request: Request, status: u16, value: Value) {
    let body = value.to_string();
    respond_text(request, status, "application/json", &body);
}


pub(crate) fn content_type_for(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".mp4") {
        "video/mp4"
    } else {
        "application/octet-stream"
    }
}

pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}


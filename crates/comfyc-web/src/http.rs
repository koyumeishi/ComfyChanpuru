use serde_json::Value;
use tiny_http::{Header, Request, Response};

/// JSON/テキスト系リクエストボディの上限 (32 MiB)。
/// object_info のアップロード (数 MB 級) は収まるが、無制限読みによる
/// メモリ枯渇 (M1) は防ぐ。バイナリのアップロードは MAX_UPLOAD_BYTES。
pub(crate) const MAX_JSON_BODY_BYTES: usize = 32 * 1024 * 1024;

pub(crate) fn read_body(request: &mut Request) -> Result<String, String> {
    let bytes = read_bytes(request, MAX_JSON_BODY_BYTES)?;
    String::from_utf8(bytes).map_err(|e| format!("request body is not UTF-8: {e}"))
}

pub(crate) fn read_json(request: &mut Request) -> Result<Value, String> {
    // Content-Type が明示されている場合は application/json を要求する。
    // これにより text/plain 等の単純リクエストによるクロスオリジン POST
    // (いわゆる CSRF の単純リクエスト) を弾ける (ヘッダ無しは非ブラウザ
    // クライアント向けに許容)。
    if let Some(ct) = request_header(request, "Content-Type") {
        let media = ct.split(';').next().unwrap_or("").trim();
        if !media.eq_ignore_ascii_case("application/json") {
            return Err("request body must be application/json".to_owned());
        }
    }
    let body = read_body(request)?;
    serde_json::from_str(&body).map_err(|e| format!("invalid JSON: {e}"))
}

/// 上流サーバからの JSON 応答を上限付きで読む (object_info 用)。
/// `into_json()` の無制限読みによるメモリ枯渇を防ぐ。
pub(crate) fn read_value_limited<R: std::io::Read>(
    reader: R,
    limit: usize,
    what: &str,
) -> Result<Value, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader
        .take(limit.saturating_add(1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed to read {what} response: {e}"))?;
    if bytes.len() > limit {
        return Err(format!("{what} response too large (limit {limit} bytes)"));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("invalid JSON in {what} response: {e}"))
}

/// `/object_info` 応答のサイズ上限。
pub(crate) const MAX_OBJECT_INFO_BYTES: usize = 64 * 1024 * 1024;

/// 上限付きで JSON を読む (外部 API 用)。
/// 超過時は `"request body too large"` を返し、呼び出し側で 413 に寄せる。
#[allow(dead_code)]
pub(crate) fn read_json_limited(request: &mut Request, limit: usize) -> Result<Value, String> {
    let bytes = read_bytes(request, limit)?;
    let body = String::from_utf8(bytes).map_err(|e| format!("request body is not UTF-8: {e}"))?;
    serde_json::from_str(&body).map_err(|e| format!("invalid JSON: {e}"))
}

/// リクエストヘッダを1つ取得する (名前は大文字小文字を無視)。
pub(crate) fn request_header(request: &Request, name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    request
        .headers()
        .iter()
        .find(|h| format!("{}", h.field).to_ascii_lowercase() == lower)
        .map(|h| h.value.as_str().to_owned())
}

/// バイナリ body (画像 upload 用) を上限付きで読む。
pub(crate) const MAX_UPLOAD_BYTES: usize = 32 * 1024 * 1024;

pub(crate) fn read_bytes(request: &mut Request, limit: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut buf = Vec::new();
    request
        .as_reader()
        .take(limit.saturating_add(1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| "failed to read request body".to_owned())?;
    if buf.len() > limit {
        return Err("request body too large".to_owned());
    }
    Ok(buf)
}

/// ComfyUI サーバ URL の正規化 (origin のみ)。
/// userinfo / query / fragment / path を拒否する。入口ごとの検証のばらつきが
/// SSRF (パス・クエリ注入) の温床だったため (B3)、ext API と同じ規則に統一する。
/// `ext_api::normalize_server` はこれへ委譲する。
pub(crate) fn normalize_server_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    // スキームは大文字小文字を区別せず受け、出力は小文字に正規化する。
    let lower = trimmed.to_ascii_lowercase();
    let (scheme, rest) = if let Some(r) = lower.strip_prefix("http://") {
        ("http", r)
    } else if let Some(r) = lower.strip_prefix("https://") {
        ("https", r)
    } else {
        return None;
    };
    // authority に空白・バックスラッシュ・制御文字を含めない。
    if rest.is_empty()
        || rest.contains('@')
        || rest.contains('?')
        || rest.contains('#')
        || rest
            .chars()
            .any(|c| c.is_whitespace() || c == '\\' || c.is_control())
    {
        return None;
    }
    // path は `/` のみ許可 (末尾の `/` は除去済みなので実質空であること)。
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || rest.len() != authority.len() {
        return None;
    }
    Some(format!("{scheme}://{rest}"))
}

/// server クエリ値の検証 (origin のみ許可。`normalize_server_url` と同じ)。
pub(crate) fn valid_server_url(raw: &str) -> Option<String> {
    normalize_server_url(raw)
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

/// 追加ヘッダ付きで JSON を返す (外部 API の Location / Retry-After 等)。
pub(crate) fn respond_json_headers(
    request: Request,
    status: u16,
    value: Value,
    extra: &[(&str, String)],
) {
    let body = value.to_string();
    let mut resp = Response::from_data(body.into_bytes())
        .with_status_code(status)
        .with_header(Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap())
        .with_header(Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap())
        .with_chunked_threshold(usize::MAX);
    for (name, val) in extra {
        if let Ok(h) = Header::from_bytes(name.as_bytes(), val.as_bytes()) {
            resp = resp.with_header(h);
        }
    }
    let _ = request.respond(resp);
}

/// 空ボディの応答 (304 等)。
pub(crate) fn respond_empty(request: Request, status: u16, extra: &[(&str, String)]) {
    let mut resp = Response::empty(status)
        .with_header(Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap())
        .with_chunked_threshold(usize::MAX);
    for (name, val) in extra {
        if let Ok(h) = Header::from_bytes(name.as_bytes(), val.as_bytes()) {
            resp = resp.with_header(h);
        }
    }
    let _ = request.respond(resp);
}

pub(crate) fn content_type_for(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "txt" => "text/plain; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "json" => "application/json",
        "csv" => "text/csv; charset=utf-8",
        "srt" => "application/x-subrip",
        "vtt" => "text/vtt; charset=utf-8",
        _ => "application/octet-stream",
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

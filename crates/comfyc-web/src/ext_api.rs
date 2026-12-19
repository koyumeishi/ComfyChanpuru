//! 外部ソフト向け REST API (`/api/ext/v1/*`, docs/en/agent/design/11-external-rest-api.md)。
//!
//! - 入力は ephemeral を既定とする: ComfyUI の temp 領域へ配置し、
//!   `<subfolder>/<name>[temp]` 注釈形で LoadImage 系に読ませる (永続 input へ書かない)。
//! - 実行は非同期 202 + ポーリングを正規形とし、`?wait=<秒>` の同期ショートカットを併設する。
//! - エラーは RFC 9457 Problem Details 形式 (`application/problem+json`)。
//! - ComfyUI サーバは設定に固定し、リクエスト指定は allowlist 一致時のみ受理する (SSRF 対策)。

use super::*;
use crate::compile::{compile_source, current_schema, ProjectContext};
use crate::generate_api::invalidate_object_info;
use crate::http::{
    content_type_for, percent_decode, read_bytes, request_header, respond_empty, respond_json,
    respond_json_headers,
};
use crate::jobs::{images_from_entry, prune_jobs, spawn_run_job};
use crate::recipes::{
    compile_recipe_entry, discover_recipes, find_recipe_dir, recipe_lib_paths,
    sanitize_recipe_segment,
};
use crate::store::validate_recipe;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response};

// ---------------------------------------------------------------------------
// 設定
// ---------------------------------------------------------------------------

pub(crate) struct ExtConfig {
    pub token: Option<String>,
    pub previous_token: Option<String>,
    /// バックエンドが ComfyUI へ API を投げるための URL (正規化済み)。
    pub server: String,
    /// ブラウザに露出する ComfyUI の URL (正規化済み)。
    /// Web UI の入力欄と "Open ComfyUI" リンクに使い、上流接続には使わない。
    pub public_server: String,
    /// リクエスト指定を許可する追加サーバ (正規化済み、完全一致)。
    pub allow_servers: Vec<String>,
    pub allow_inline_recipe: bool,
    pub record_history: bool,
    ///bind が loopback のときの Host 検証用ホスト名一覧。
    pub allowed_hosts: Vec<String>,
    pub bind_is_loopback: bool,
    pub max_concurrent: usize,
    pub max_queue: usize,
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
    /// 同一FS運用時の temp ディレクトリ (後片付け用、任意)。
    pub comfy_temp_dir: Option<PathBuf>,
}

pub(crate) struct ExtJobMeta {
    pub recipe_ref: String,
    #[allow(dead_code)]
    pub server: String,
    pub queued: bool,
    /// 後片付け対象の temp サブフォルダ一覧 (`comfyc-ext/<uuid>` 形式)。
    pub temp_subfolders: Vec<String>,
    /// descriptor の outputs 投影 (シンク判定用)。
    pub outputs_proj: Vec<Value>,
    pub cleaned: bool,
}

pub(crate) struct UploadReg {
    pub server: String,
    pub subfolder: String,
    pub filename: String,
    pub fingerprint: String,
}

pub(crate) fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// バインドホストが loopback か (`127.0.0.1` / `localhost` / `::1`)。
pub(crate) fn is_loopback_host(host: &str) -> bool {
    matches!(host.trim(), "127.0.0.1" | "localhost" | "::1" | "[::1]")
}

/// ComfyUI サーバ URL の正規化。userinfo / query / fragment / path を拒否する。
/// 実体は `crate::http::normalize_server_url` (editor API と共有する)。
fn normalize_server(raw: &str) -> Option<String> {
    crate::http::normalize_server_url(raw)
}

impl ExtConfig {
    pub(crate) fn from_args(args: &Args) -> Self {
        let server_raw = args
            .comfy_server
            .clone()
            .or_else(|| env_nonempty("COMFYUI_INTERNAL_URL"))
            .or_else(|| env_nonempty("COMFYC_COMFY_SERVER"))
            .unwrap_or_else(|| "http://127.0.0.1:8188".to_owned());
        let server = normalize_server(&server_raw).unwrap_or_else(|| {
            panic!("invalid --comfy-server / COMFYUI_INTERNAL_URL: {server_raw}")
        });
        // ブラウザ側は別のアドレス (例: localhost) を見せる。Docker 内からは
        // host.docker.internal に到達するが、ブラウザからは到達できないため。
        let public_raw = args
            .comfy_public_url
            .clone()
            .or_else(|| env_nonempty("COMFYUI_PUBLIC_URL"))
            .unwrap_or_else(|| "http://localhost:8188".to_owned());
        let public_server = normalize_server(&public_raw).unwrap_or_else(|| {
            panic!("invalid --comfy-public-url / COMFYUI_PUBLIC_URL: {public_raw}")
        });
        let mut allow_servers: Vec<String> = args
            .allow_server
            .iter()
            .filter_map(|s| normalize_server(s))
            .collect();
        if allow_servers.len() != args.allow_server.len() {
            panic!("invalid --allow-server entry");
        }
        // ブラウザが渡す PUBLIC URL もリクエスト側から指定できるようにする
        // (上流への接続は comfy_upstream が INTERNAL へ読み替える)。
        if public_server != server {
            allow_servers.push(public_server.clone());
        }
        if let Some(env_allow) = env_nonempty("COMFYC_ALLOW_SERVER") {
            // URLs are not filesystem paths: std::env::split_paths would
            // shred "http://host:8188" on Unix (':' separator). Split on
            // ';' / ',' instead (empty entries ignored).
            for part in env_allow.split([';', ',']) {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                if let Some(n) = normalize_server(part) {
                    allow_servers.push(n);
                } else {
                    eprintln!(
                        "warning: ignoring invalid COMFYC_ALLOW_SERVER entry: {part:?} \
                         (expected an origin like http://127.0.0.1:8188)"
                    );
                }
            }
        }
        let loopback = is_loopback_host(&args.host);
        let allowed_hosts: Vec<String> = if !args.allowed_host.is_empty() {
            args.allowed_host
                .iter()
                .map(|h| host_part(h).to_owned())
                .collect()
        } else if loopback {
            vec![
                "127.0.0.1".to_owned(),
                "localhost".to_owned(),
                "::1".to_owned(),
            ]
        } else {
            Vec::new()
        };
        ExtConfig {
            token: args
                .api_token
                .clone()
                .or_else(|| env_nonempty("COMFYC_API_TOKEN"))
                .filter(|s| !s.is_empty()),
            previous_token: args
                .previous_api_token
                .clone()
                .or_else(|| env_nonempty("COMFYC_API_TOKEN_PREVIOUS"))
                .filter(|s| !s.is_empty()),
            server,
            public_server,
            allow_servers,
            allow_inline_recipe: args.allow_inline_recipe,
            record_history: args.record_history,
            allowed_hosts,
            bind_is_loopback: loopback,
            max_concurrent: args.max_concurrent.max(1),
            max_queue: args.max_queue,
            max_input_bytes: args.max_input_bytes.max(1024),
            max_output_bytes: args.max_output_bytes.max(1024),
            comfy_temp_dir: args
                .comfy_temp_dir
                .clone()
                .or_else(|| env_nonempty("COMFYC_COMFY_TEMP_DIR").map(PathBuf::from)),
        }
    }

    fn token_fingerprint(&self) -> String {
        match &self.token {
            Some(t) => {
                let digest = Sha256::digest(t.as_bytes());
                digest.iter().take(4).map(|b| format!("{b:02x}")).collect()
            }
            None => "loopback".to_owned(),
        }
    }
}

/// `host:port` / `[::1]:port` からホスト部分だけを取り出す。
pub(crate) fn host_part(host: &str) -> &str {
    let h = host.trim();
    if let Some(rest) = h.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    h.split(':').next().unwrap_or(h)
}

fn resolve_server(
    state: &State,
    requested: Option<&str>,
) -> Result<String, (u16, &'static str, String)> {
    let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(state.ext.server.clone());
    };
    let Some(normalized) = normalize_server(raw) else {
        return Err((400, "bad_request", "invalid `server` URL".to_owned()));
    };
    if normalized == state.ext.server || state.ext.allow_servers.contains(&normalized) {
        Ok(normalized)
    } else {
        Err((
            403,
            "server_not_allowed",
            "server is not in the configured allowlist".to_owned(),
        ))
    }
}

// ---------------------------------------------------------------------------
// Problem Details と認証
// ---------------------------------------------------------------------------

fn respond_problem(
    request: Request,
    status: u16,
    code: &str,
    detail: &str,
    retryable: bool,
    errors: Option<Value>,
    extra: Option<Value>,
) {
    let mut body = json!({
        "type": format!("https://comfychanpuru.example/problems/{code}"),
        "title": code,
        "status": status,
        "detail": detail,
        "code": code,
        "retryable": retryable,
    });
    if let Some(errors) = errors {
        body["errors"] = errors;
    }
    if let Some(extra) = extra {
        if let (Some(obj), Some(extra_obj)) = (body.as_object_mut(), extra.as_object()) {
            for (k, v) in extra_obj {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    let text = body.to_string();
    let mut resp = Response::from_data(text.into_bytes())
        .with_status_code(status)
        .with_header(
            Header::from_bytes(&b"Content-Type"[..], &b"application/problem+json"[..]).unwrap(),
        )
        .with_header(Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap())
        .with_chunked_threshold(usize::MAX);
    if retryable && status == 429 {
        resp = resp.with_header(Header::from_bytes(&b"Retry-After"[..], &b"2"[..]).unwrap());
    }
    let _ = request.respond(resp);
}

type ProblemTuple = (u16, &'static str, String);

fn problem_tuple(status: u16, code: &'static str, detail: impl Into<String>) -> ProblemTuple {
    (status, code, detail.into())
}

fn respond_problem_tuple(request: Request, p: ProblemTuple) {
    let retryable = matches!(p.1, "comfyui_unreachable" | "too_many_requests");
    respond_problem(request, p.0, p.1, &p.2, retryable, None, None);
}

struct AuthOk {
    fingerprint: String,
}

/// Host / Origin 検証と Bearer トークン検証。成功時の指紋を返す。
fn authorize(request: &Request, state: &State, method: &Method) -> Result<AuthOk, ProblemTuple> {
    // Host 検証 (DNS rebinding 対策)。
    let host_header = request_header(request, "Host");
    if !state.ext.allowed_hosts.is_empty() {
        if let Some(host) = &host_header {
            let hp = host_part(host);
            if !state.ext.allowed_hosts.iter().any(|a| a == hp) {
                return Err(problem_tuple(403, "forbidden", "Host is not allowed"));
            }
        }
    }
    // Origin 検証 (CSRF 対策): Origin あり + 変更系なら同ホストのみ。
    if matches!(method, Method::Post | Method::Delete | Method::Put) {
        if let (Some(origin), host) = (
            request_header(request, "Origin"),
            host_header.clone().unwrap_or_default(),
        ) {
            if !origin.is_empty() && !host.is_empty() {
                let origin_host = origin
                    .split("://")
                    .nth(1)
                    .map(|rest| rest.split('/').next().unwrap_or(""))
                    .unwrap_or("");
                if host_part(origin_host) != host_part(&host) {
                    return Err(problem_tuple(403, "forbidden", "cross-origin request"));
                }
            }
        }
    }
    // トークン。
    if state.ext.token.is_some() || state.ext.previous_token.is_some() {
        let presented = request_header(request, "Authorization").unwrap_or_default();
        let eq = |a: &str, b: &str| -> bool {
            let (mut diff, (x, y)) = (0u8, (a.as_bytes(), b.as_bytes()));
            if x.len() != y.len() {
                return false;
            }
            for i in 0..x.len() {
                diff |= x[i] ^ y[i];
            }
            diff == 0
        };
        // 未設定トークンとの空一致を避けるため、設定済みのトークンだけを比較する。
        let token_ok = state
            .ext
            .token
            .as_ref()
            .is_some_and(|t| eq(&presented, &format!("Bearer {t}")))
            || state
                .ext
                .previous_token
                .as_ref()
                .is_some_and(|t| eq(&presented, &format!("Bearer {t}")));
        if token_ok {
            return Ok(AuthOk {
                fingerprint: state.ext.token_fingerprint(),
            });
        }
        return Err(problem_tuple(
            401,
            "unauthorized",
            "invalid or missing API token",
        ));
    }
    if state.ext.bind_is_loopback {
        return Ok(AuthOk {
            fingerprint: "loopback".to_owned(),
        });
    }
    Err(problem_tuple(
        401,
        "unauthorized",
        "API token required for non-loopback bind",
    ))
}

fn authorize_or_respond(
    request: &Request,
    state: &State,
    method: &Method,
) -> Result<AuthOk, ProblemTuple> {
    authorize(request, state, method)
}

// ---------------------------------------------------------------------------
// 乱数ID・メディア検証
// ---------------------------------------------------------------------------

static RAND_COUNTER: AtomicU64 = AtomicU64::new(0);

fn random_hex(bytes: usize) -> String {
    let seq = RAND_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "{}:{nanos}:{seq}:{}",
            std::process::id(),
            BASE64.encode([0u8; 8])
        )
        .as_bytes(),
    );
    hasher.update(nanos.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    let digest = hasher.finalize();
    digest
        .iter()
        .take(bytes)
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Debug, Clone)]
struct MediaInfo {
    ext: String,
    media_type: String,
    width: u64,
    height: u64,
}

fn be16(b: &[u8], off: usize) -> u64 {
    u16::from_be_bytes([b[off], b[off + 1]]) as u64
}
fn be32(b: &[u8], off: usize) -> u64 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]]) as u64
}
fn le16(b: &[u8], off: usize) -> u64 {
    u16::from_le_bytes([b[off], b[off + 1]]) as u64
}

/// マジックバイトでメディア種別と寸法 (読める範囲) を判定する。
fn sniff_media(bytes: &[u8]) -> Option<MediaInfo> {
    if bytes.len() >= 24 && bytes[..8] == [0x89, b'P', b'N', b'G', b'\r', 0x0A, 0x1A, 0x0A] {
        return Some(MediaInfo {
            ext: "png".into(),
            media_type: "image/png".into(),
            width: be32(bytes, 16),
            height: be32(bytes, 20),
        });
    }
    if bytes.len() >= 10 && &bytes[..6] == b"GIF87a"
        || bytes.len() >= 10 && &bytes[..6] == b"GIF89a"
    {
        return Some(MediaInfo {
            ext: "gif".into(),
            media_type: "image/gif".into(),
            width: le16(bytes, 6),
            height: le16(bytes, 8),
        });
    }
    if bytes.len() >= 26 && &bytes[..2] == b"BM" {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
        return Some(MediaInfo {
            ext: "bmp".into(),
            media_type: "image/bmp".into(),
            width: w.unsigned_abs() as u64,
            height: h.unsigned_abs() as u64,
        });
    }
    if bytes.len() >= 16 && bytes[..2] == [0xFF, 0xD8] {
        // JPEG SOF セグメントを走査して寸法を取る。
        let (mut i, mut dims) = (2usize, (0u64, 0u64));
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                break;
            }
            let marker = bytes[i + 1];
            if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                dims = (be16(bytes, i + 7), be16(bytes, i + 5));
                break;
            }
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            let seg_len = be16(bytes, i + 2) as usize;
            if seg_len < 2 {
                break;
            }
            i += 2 + seg_len;
        }
        return Some(MediaInfo {
            ext: "jpg".into(),
            media_type: "image/jpeg".into(),
            width: dims.0,
            height: dims.1,
        });
    }
    if bytes.len() >= 30 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let (w, h) = if &bytes[12..16] == b"VP8X" {
            (
                (bytes[24] as u64) | ((bytes[25] as u64) << 8) | ((bytes[26] as u64) << 16),
                (bytes[27] as u64) | ((bytes[28] as u64) << 8) | ((bytes[29] as u64) << 16),
            )
        } else {
            (0, 0)
        };
        return Some(MediaInfo {
            ext: "webp".into(),
            media_type: "image/webp".into(),
            width: w,
            height: h,
        });
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        let avif = brand == b"avif" || brand == b"avis";
        return Some(MediaInfo {
            ext: if avif { "avif".into() } else { "mp4".into() },
            media_type: if avif {
                "image/avif".into()
            } else {
                "video/mp4".into()
            },
            width: 0,
            height: 0,
        });
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return Some(MediaInfo {
            ext: "wav".into(),
            media_type: "audio/wav".into(),
            width: 0,
            height: 0,
        });
    }
    if bytes.len() >= 4 && &bytes[..4] == b"fLaC" {
        return Some(MediaInfo {
            ext: "flac".into(),
            media_type: "audio/flac".into(),
            width: 0,
            height: 0,
        });
    }
    if bytes.len() >= 4 && &bytes[..4] == b"OggS" {
        return Some(MediaInfo {
            ext: "ogg".into(),
            media_type: "audio/ogg".into(),
            width: 0,
            height: 0,
        });
    }
    if bytes.len() >= 3 && (&bytes[..3] == b"ID3" || (bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0))
    {
        return Some(MediaInfo {
            ext: "mp3".into(),
            media_type: "audio/mpeg".into(),
            width: 0,
            height: 0,
        });
    }
    if bytes.len() >= 4 && bytes[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Some(MediaInfo {
            ext: "webm".into(),
            media_type: "video/webm".into(),
            width: 0,
            height: 0,
        });
    }
    None
}

/// Content-Type のヒントとマジックバイトの整合を検証する。
fn validate_media(bytes: &[u8], content_type_hint: &str) -> Result<MediaInfo, ProblemTuple> {
    let hint = content_type_hint
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if let Some(info) = sniff_media(bytes) {
        let hint_family = hint.split('/').next().unwrap_or("");
        let info_family = info.media_type.split('/').next().unwrap_or("");
        if !hint.is_empty() && hint != "application/octet-stream" && hint_family != info_family {
            return Err(problem_tuple(
                415,
                "unsupported_media_type",
                "media type does not match content",
            ));
        }
        // 同一ファミリ内でも image の具体種別がヒントと大きく違う場合は拒否する
        // (例: image/png と申告して JPEG 本体)。
        if hint_family == "image" && hint != info.media_type {
            return Err(problem_tuple(
                415,
                "unsupported_media_type",
                "image format does not match Content-Type",
            ));
        }
        return Ok(info);
    }
    if hint.starts_with("text/") || hint == "application/json" {
        if std::str::from_utf8(bytes).is_err() {
            return Err(problem_tuple(
                400,
                "bad_request",
                "text body is not valid UTF-8",
            ));
        }
        let ext = match hint.as_str() {
            "text/plain" => "txt",
            "text/markdown" => "md",
            "text/csv" => "csv",
            "application/json" => "json",
            _ => "txt",
        };
        return Ok(MediaInfo {
            ext: ext.into(),
            media_type: if hint.is_empty() {
                "text/plain".into()
            } else {
                hint
            },
            width: 0,
            height: 0,
        });
    }
    Err(problem_tuple(
        415,
        "unsupported_media_type",
        "unrecognized media content",
    ))
}

const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u64 = 16384;

fn check_pixel_limits(info: &MediaInfo) -> Result<(), ProblemTuple> {
    if info.width > MAX_IMAGE_DIMENSION || info.height > MAX_IMAGE_DIMENSION {
        return Err(problem_tuple(
            413,
            "payload_too_large",
            "image dimension exceeds limit",
        ));
    }
    if info.width.checked_mul(info.height).unwrap_or(u64::MAX) > MAX_IMAGE_PIXELS {
        return Err(problem_tuple(
            413,
            "payload_too_large",
            "image pixel count exceeds limit",
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// descriptor 投影
// ---------------------------------------------------------------------------

fn sink_of(recipe: &Value, node_id: &str) -> (&'static str, bool) {
    let class = recipe
        .pointer(&format!(
            "/graph/{}/class_type",
            json_pointer_escape(node_id)
        ))
        .and_then(Value::as_str)
        .unwrap_or("");
    if class.starts_with("Preview") {
        ("preview", false)
    } else if class.contains("Save") {
        ("save", true)
    } else {
        ("other", false)
    }
}

fn json_pointer_escape(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}

fn project_outputs(recipe: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let collect = |entry: &Value| {
        let node = entry
            .get("node")
            .and_then(Value::as_str)
            .or_else(|| entry.get("json_id").and_then(Value::as_str))
            .unwrap_or("")
            .to_owned();
        let (sink, persistent) = sink_of(recipe, &node);
        json!({
            "node": node,
            "kind": entry.get("kind").cloned().unwrap_or(json!("image")),
            "sink": sink,
            "persistent": persistent,
        })
    };
    if let Some(arr) = recipe.get("outputs").and_then(Value::as_array) {
        out.extend(arr.iter().map(&collect));
    }
    out
}

fn project_params(recipe: &Value, params: &[Value]) -> Vec<Value> {
    params
        .iter()
        .map(|p| {
            let ty = param_type(p);
            let flat = |key: &str| ty.get(key).cloned().unwrap_or(Value::Null);
            let mut obj = json!({
                "name": p.get("name").cloned().unwrap_or(Value::Null),
                "kind": flat("kind"),
                "widget": flat("widget"),
                "default": p.get("default").cloned().unwrap_or(Value::Null),
                "required": p.get("default").is_none(),
            });
            for key in [
                "media",
                "on",
                "off",
                "format",
                "options",
                "min",
                "max",
                "max_exclusive",
                "step",
                "element_widget",
                "element_kind",
            ] {
                if let Some(v) = ty.get(key) {
                    obj[key] = v.clone();
                }
            }
            // 注釈なし DynamicEnum → LoadImage のような既存 recipe でも、
            // 外部クライアントがファイル param と分かるよう media を補う。
            if obj.get("media").is_none() {
                if let Some(media) = media_of_usage(recipe, p) {
                    obj["media"] = json!(media);
                    if obj.get("widget").and_then(Value::as_str) == Some("select") {
                        obj["widget"] = json!("file");
                    }
                }
            }
            obj
        })
        .collect()
}

fn input_schema_for(params: &[Value]) -> Value {
    let mut properties = Map::new();
    let mut required: Vec<Value> = Vec::new();
    for p in params {
        let name = p
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if name.is_empty() {
            continue;
        }
        let kind = p.get("kind").and_then(Value::as_str).unwrap_or("str");
        let is_file =
            p.get("widget").and_then(Value::as_str) == Some("file") || p.get("media").is_some();
        let schema = if is_file {
            json!({"type": "string", "description": "file reference (filename or uploadId via inputs)"})
        } else {
            match kind {
                "int" | "seed" => {
                    let mut s = json!({"type": "integer"});
                    if let Some(v) = p.get("min") {
                        s["minimum"] = v.clone();
                    }
                    if let Some(v) = p.get("max") {
                        s["maximum"] = v.clone();
                    }
                    s
                }
                "float" => {
                    let mut s = json!({"type": "number"});
                    if let Some(v) = p.get("min") {
                        s["minimum"] = v.clone();
                    }
                    if let Some(v) = p.get("max") {
                        s["maximum"] = v.clone();
                    }
                    s
                }
                "bool" => json!({"type": "boolean"}),
                "color" => json!({"type": "string", "format": "color-hex"}),
                "enum" => {
                    let mut s = json!({"type": "string"});
                    if let Some(opts) = p.get("options") {
                        s["enum"] = opts.clone();
                    }
                    s
                }
                "list" => json!({"type": "array"}),
                _ => json!({"type": "string"}),
            }
        };
        if p.get("required").and_then(Value::as_bool).unwrap_or(false) && !is_file {
            required.push(json!(name));
        }
        properties.insert(name, schema);
    }
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn make_descriptor(recipe_ref: &str, name: &str, recipe: &Value) -> Value {
    let params_arr: Vec<Value> = recipe
        .get("params")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let params = project_params(recipe, &params_arr);
    let mut variants: Vec<Value> = Vec::new();
    if let Some(arr) = recipe.get("variants").and_then(Value::as_array) {
        for v in arr {
            variants.push(json!({
                "when": v.get("when").cloned().unwrap_or(json!({})),
                "outputs": output_projection_of(recipe, v),
            }));
        }
    }
    json!({
        "ref": recipe_ref,
        "name": name,
        "description": recipe.pointer("/meta/description").and_then(Value::as_str).unwrap_or(""),
        "params": params,
        "outputs": project_outputs(recipe),
        "variants": variants,
        "inputSchema": input_schema_for(&params),
        "meta": {
            "source_sha256": recipe.pointer("/meta/source_sha256").cloned().unwrap_or(Value::Null),
            "schema_fingerprint": recipe.pointer("/meta/schema_fingerprint").cloned().unwrap_or(Value::Null),
        },
    })
}

fn output_projection_of(recipe: &Value, variant: &Value) -> Vec<Value> {
    // バリアント側の outputs を、トップレベル recipe の graph でシンク判定する。
    let mut tmp = recipe.clone();
    if let Some(graph) = variant.get("graph") {
        tmp["graph"] = graph.clone();
    }
    if let Some(outputs) = variant.get("outputs") {
        tmp["outputs"] = outputs.clone();
        return project_outputs(&tmp);
    }
    project_outputs(recipe)
}

fn descriptor_etag(recipe_ref: &str, recipe: &Value) -> String {
    let material = format!(
        "{recipe_ref}:{}:{}",
        recipe
            .pointer("/meta/source_sha256")
            .and_then(Value::as_str)
            .unwrap_or(""),
        recipe
            .pointer("/meta/schema_fingerprint")
            .and_then(Value::as_str)
            .unwrap_or("")
    );
    format!("\"{}\"", sha256_hex(material.as_bytes()))
}

// ---------------------------------------------------------------------------
// recipe 解決
// ---------------------------------------------------------------------------

fn resolve_tree_recipe(state: &State, recipe_id: &str) -> Result<(String, Value), ProblemTuple> {
    let segs: Vec<&str> = recipe_id.split('/').collect();
    let Some(stem) = segs.last().and_then(|s| sanitize_recipe_segment(s)) else {
        return Err(problem_tuple(400, "bad_request", "invalid recipe id"));
    };
    let container_rel = segs[..segs.len().saturating_sub(1)].join("/");
    let Some(recipe_dir) = find_recipe_dir(state, &container_rel) else {
        return Err(problem_tuple(404, "not_found", "recipe not found"));
    };
    let Some(schema) = current_schema(state) else {
        return Err(problem_tuple(
            409,
            "schema_not_loaded",
            "no node schema loaded",
        ));
    };
    let lib_paths = recipe_lib_paths(state);
    compile_recipe_entry(&recipe_dir, &stem, &schema, &lib_paths)
        .map_err(|e| problem_tuple(400, "bad_request", e))
}

fn resolve_library_recipe(state: &State, id: &str) -> Result<(String, Value), ProblemTuple> {
    let store = state.store.lock().unwrap();
    match store.recipes.iter().find(|b| b.id == id) {
        Some(b) => Ok((b.name.clone(), b.recipe.clone())),
        None => Err(problem_tuple(404, "not_found", "recipe not found")),
    }
}

fn resolve_ref(state: &State, recipe_ref: &str) -> Result<(String, Value), ProblemTuple> {
    if let Some(id) = recipe_ref.strip_prefix("tree:") {
        resolve_tree_recipe(state, id)
    } else if let Some(id) = recipe_ref.strip_prefix("library:") {
        resolve_library_recipe(state, id)
    } else {
        Err(problem_tuple(
            422,
            "validation_failed",
            "recipeRef must start with `tree:` or `library:`",
        ))
    }
}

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

fn handle_descriptor(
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
fn place_temp(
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

// ---------------------------------------------------------------------------
// 生成: 検証と束縛
// ---------------------------------------------------------------------------

fn param_type(p: &Value) -> Value {
    p.get("type").cloned().unwrap_or_else(|| json!({}))
}

fn is_file_param(p: &Value) -> bool {
    let ty = param_type(p);
    ty.get("widget").and_then(Value::as_str) == Some("file")
        || (ty.get("media").is_some()
            && matches!(ty.get("kind").and_then(Value::as_str), Some("str" | "enum")))
        || ty.get("element_widget").and_then(Value::as_str) == Some("file")
}

/// param の使用先ノードのクラス名一覧 (`json_path(s)` の先頭セグメントから引く)。
fn param_usage_classes(recipe: &Value, p: &Value) -> Vec<String> {
    let mut paths: Vec<Value> = Vec::new();
    if let Some(Value::Array(arr)) = p.get("json_paths") {
        paths.extend(arr.iter().cloned());
    } else if let Some(path) = p.get("json_path") {
        paths.push(path.clone());
    }
    let mut classes = Vec::new();
    for path in &paths {
        let Some(node_id) = path
            .as_array()
            .and_then(|a| a.first())
            .and_then(Value::as_str)
        else {
            continue;
        };
        if let Some(class) = recipe
            .pointer(&format!(
                "/graph/{}/class_type",
                json_pointer_escape(node_id)
            ))
            .and_then(Value::as_str)
        {
            classes.push(class.to_owned());
        }
    }
    classes
}

/// ファイル param か。descriptor 明示指定に加え、使用先が Load 系ノードの場合も
/// ファイルとして扱う (注釈なし DynamicEnum → LoadImage の既存 recipe 互換)。
fn is_file_param_for(recipe: &Value, p: &Value) -> bool {
    if is_file_param(p) {
        return true;
    }
    param_usage_classes(recipe, p)
        .iter()
        .any(|c| c.starts_with("Load"))
}

/// 使用先 Load 系クラスからメディア種別を推定する (descriptor に media が無い場合用)。
fn media_of_usage(recipe: &Value, p: &Value) -> Option<&'static str> {
    for class in param_usage_classes(recipe, p) {
        if class.starts_with("LoadImage") {
            return Some("image");
        }
        if class.starts_with("LoadAudio") {
            return Some("audio");
        }
        if class.starts_with("LoadVideo") {
            return Some("video");
        }
    }
    None
}

/// bool トグルによるバリアント選択 (`comfyc-client::select_recipe_variant` と同じ規則)。
fn select_params(recipe: &Value, values: &Map<String, Value>) -> Vec<Value> {
    let top: Vec<Value> = recipe
        .get("params")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(variants) = recipe.get("variants").and_then(Value::as_array) else {
        return top;
    };
    let resolve_bool = |name: &str| -> Option<bool> {
        match values.get(name) {
            Some(Value::Bool(b)) => Some(*b),
            Some(Value::String(s)) => Some(s == "true" || s == "on"),
            _ => top
                .iter()
                .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
                .and_then(|p| p.get("default"))
                .and_then(Value::as_bool),
        }
    };
    for variant in variants {
        let Some(when) = variant.get("when").and_then(Value::as_object) else {
            continue;
        };
        if when.iter().all(|(name, want)| {
            want.as_bool()
                .is_some_and(|w| resolve_bool(name) == Some(w))
        }) {
            if let Some(params) = variant.get("params").and_then(Value::as_array) {
                return params.clone();
            }
        }
    }
    top
}

fn all_param_names(recipe: &Value) -> Vec<Value> {
    // 検証用の和集合: トップレベル params を正とし、バリアント固有 param は追加する
    // (バリアント選択前の名前判定に使う。型検証は選択後の params で行う)。
    let mut out: Vec<Value> = recipe
        .get("params")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(variants) = recipe.get("variants").and_then(Value::as_array) {
        for v in variants {
            if let Some(params) = v.get("params").and_then(Value::as_array) {
                for p in params {
                    let name = p.get("name").and_then(Value::as_str).unwrap_or("");
                    if !out
                        .iter()
                        .any(|q| q.get("name").and_then(Value::as_str) == Some(name))
                    {
                        out.push(p.clone());
                    }
                }
            }
        }
    }
    out
}

fn validate_static(
    recipe: &Value,
    values: &Map<String, Value>,
    inputs: &Map<String, Value>,
) -> Result<Vec<Value>, Map<String, Value>> {
    let union_params = all_param_names(recipe);
    let union_names: std::collections::HashSet<String> = union_params
        .iter()
        .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let selected = select_params(recipe, values);
    let selected_by_name: HashMap<String, Value> = selected
        .iter()
        .filter_map(|p| {
            p.get("name")
                .and_then(Value::as_str)
                .map(|n| (n.to_owned(), p.clone()))
        })
        .collect();
    let lookup = |name: &str| -> Option<Value> {
        selected_by_name.get(name).cloned().or_else(|| {
            union_params
                .iter()
                .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
                .cloned()
        })
    };

    let mut errors = Map::new();
    let mut err = |name: &str, msg: &str| {
        errors.insert(name.to_owned(), json!(msg));
    };

    for key in values.keys() {
        if !union_names.contains(key) {
            err(key, "unknown param");
        }
    }
    for key in inputs.keys() {
        match lookup(key) {
            None => err(key, "unknown param"),
            Some(p) => {
                if !is_file_param_for(recipe, &p) {
                    err(key, "not a file param");
                }
            }
        }
    }

    for (name, value) in values {
        let Some(p) = lookup(name) else { continue };
        let ty = param_type(&p);
        let kind = ty.get("kind").and_then(Value::as_str).unwrap_or("str");
        if is_file_param_for(recipe, &p) {
            if !value.is_string() {
                err(name, "file param must be a filename string in `values`");
            }
            continue;
        }
        match kind {
            "bool" => {
                if !value.is_boolean() {
                    err(name, "expected bool");
                }
            }
            "color" => {
                let ok = value
                    .as_str()
                    .is_some_and(|s| comfyc_graph::format_color_value(s, "hex").is_some());
                if !ok {
                    err(name, "invalid color value (expected #rrggbb)");
                }
            }
            "str" => match value.as_str() {
                None => err(name, "expected string"),
                Some(s) if s.chars().count() > 10000 => err(name, "string too long"),
                _ => {}
            },
            "enum" => match value.as_str() {
                None => err(name, "expected string"),
                Some(_) => {
                    if let Some(opts) = ty.get("options").and_then(Value::as_array) {
                        if !opts.is_empty() && !opts.contains(value) {
                            err(name, "value not in options");
                        }
                    }
                }
            },
            "int" | "seed" => {
                let Some(n) = value.as_i64().or_else(|| value.as_u64().map(|u| u as i64)) else {
                    err(name, "expected integer");
                    continue;
                };
                if value.is_f64() {
                    err(name, "expected integer");
                    continue;
                }
                if let Some(min) = ty.get("min").and_then(Value::as_f64) {
                    if (n as f64) < min {
                        err(name, "below minimum");
                    }
                }
                if let Some(max) = ty.get("max").and_then(Value::as_f64) {
                    let exclusive = ty
                        .get("max_exclusive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if exclusive {
                        if (n as f64) >= max {
                            err(name, "at or above exclusive maximum");
                        }
                    } else if (n as f64) > max {
                        err(name, "above maximum");
                    }
                }
            }
            "float" => {
                let Some(n) = value.as_f64() else {
                    err(name, "expected number");
                    continue;
                };
                if !n.is_finite() {
                    err(name, "expected finite number");
                    continue;
                }
                if let Some(min) = ty.get("min").and_then(Value::as_f64) {
                    if n < min {
                        err(name, "below minimum");
                    }
                }
                if let Some(max) = ty.get("max").and_then(Value::as_f64) {
                    let exclusive = ty
                        .get("max_exclusive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if exclusive {
                        if n >= max {
                            err(name, "at or above exclusive maximum");
                        }
                    } else if n > max {
                        err(name, "above maximum");
                    }
                }
            }
            "list" => {
                let Some(arr) = value.as_array() else {
                    err(name, "expected array");
                    continue;
                };
                if arr.len() > 100 {
                    err(name, "list too long");
                    continue;
                }
                let element_kind = ty.get("element_kind").and_then(Value::as_str).unwrap_or("");
                for item in arr {
                    match element_kind {
                        "bool" if !item.is_boolean() => {
                            err(name, "list<bool> elements must be bool")
                        }
                        "color"
                            if item.as_str().is_none_or(|s| {
                                comfyc_graph::format_color_value(s, "hex").is_none()
                            }) =>
                        {
                            err(name, "invalid color in list")
                        }
                        _ => {}
                    }
                }
            }
            _ => {
                // 宣言型不明の場合は通す (apply_params と ComfyUI 側に委ねる)。
                if value.is_array() {
                    err(name, "array value only allowed for list params");
                }
            }
        }
    }

    // 必須チェック (既定値キーの無い param)。
    for p in &selected {
        let Some(name) = p.get("name").and_then(Value::as_str) else {
            continue;
        };
        if p.get("default").is_none() && !values.contains_key(name) && !inputs.contains_key(name) {
            err(name, "required param missing");
        }
    }

    if errors.is_empty() {
        Ok(selected)
    } else {
        Err(errors)
    }
}

/// 1つの入力参照を束縛値 (注釈形ファイル名) へ解決する。
fn bind_one_ref(
    state: &State,
    server: &str,
    job_subfolder: &str,
    temp_subfolders: &mut Vec<String>,
    reference: &Value,
    fingerprint: &str,
) -> Result<String, ProblemTuple> {
    match reference {
        Value::String(s) => Ok(s.clone()),
        Value::Object(obj) => {
            if let Some(filename) = obj.get("filename").and_then(Value::as_str) {
                return Ok(filename.to_owned());
            }
            if let Some(upload_id) = obj.get("uploadId").and_then(Value::as_str) {
                let reg = state
                    .ext_uploads
                    .lock()
                    .unwrap()
                    .get(upload_id)
                    .cloned_reg();
                let Some(reg) = reg else {
                    return Err(problem_tuple(422, "validation_failed", "unknown uploadId"));
                };
                if reg.fingerprint != fingerprint {
                    return Err(problem_tuple(404, "not_found", "upload not found"));
                }
                if reg.server != server {
                    return Err(problem_tuple(
                        422,
                        "validation_failed",
                        "upload belongs to a different server",
                    ));
                }
                if !temp_subfolders.contains(&reg.subfolder) {
                    temp_subfolders.push(reg.subfolder.clone());
                }
                return Ok(format!("{}/{}[temp]", reg.subfolder, reg.filename));
            }
            if let Some(b64) = obj.get("$base64").and_then(Value::as_str) {
                let media_hint = obj
                    .get("mediaType")
                    .and_then(Value::as_str)
                    .unwrap_or("application/octet-stream");
                // エンコード長で先に弾く (メモリ見積もり design/11 §14.1)。
                let stripped: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
                let max_chars = (state.ext.max_input_bytes / 3 + 1) * 4;
                if stripped.len() > max_chars {
                    return Err(problem_tuple(
                        413,
                        "payload_too_large",
                        "base64 input too large",
                    ));
                }
                let bytes = BASE64
                    .decode(stripped.as_bytes())
                    .map_err(|_| problem_tuple(422, "validation_failed", "invalid base64"))?;
                if bytes.len() > state.ext.max_input_bytes {
                    return Err(problem_tuple(
                        413,
                        "payload_too_large",
                        "decoded input too large",
                    ));
                }
                let info = validate_media(&bytes, media_hint).map_err(|_| {
                    problem_tuple(422, "validation_failed", "invalid media in base64")
                })?;
                check_pixel_limits(&info)?;
                if !temp_subfolders.iter().any(|s| s == job_subfolder) {
                    temp_subfolders.push(job_subfolder.to_owned());
                }
                let (sub, name) = place_temp(state, server, &bytes, &info, job_subfolder)?;
                return Ok(format!("{sub}/{name}[temp]"));
            }
            Err(problem_tuple(
                422,
                "validation_failed",
                "input reference must have `uploadId`, `filename`, or `$base64`",
            ))
        }
        _ => Err(problem_tuple(
            422,
            "validation_failed",
            "input reference must be a string or object",
        )),
    }
}

trait CloneReg {
    fn cloned_reg(&self) -> Option<UploadReg>;
}
impl CloneReg for Option<&UploadReg> {
    fn cloned_reg(&self) -> Option<UploadReg> {
        self.map(|r| UploadReg {
            server: r.server.clone(),
            subfolder: r.subfolder.clone(),
            filename: r.filename.clone(),
            fingerprint: r.fingerprint.clone(),
        })
    }
}

fn bind_inputs(
    state: &State,
    server: &str,
    recipe: &Value,
    selected: &[Value],
    inputs: &Map<String, Value>,
    fingerprint: &str,
    job_subfolder: &str,
) -> Result<(Map<String, Value>, Vec<String>), ProblemTuple> {
    let mut bindings = Map::new();
    let mut temp_subfolders: Vec<String> = Vec::new();
    for (name, reference) in inputs {
        let Some(p) = selected
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some(name.as_str()))
        else {
            let _ = recipe;
            return Err(problem_tuple(
                422,
                "validation_failed",
                "unknown file param",
            ));
        };
        let ty = param_type(p);
        let is_list_file = ty.get("kind").and_then(Value::as_str) == Some("list");
        if is_list_file {
            let Some(arr) = reference.as_array() else {
                return Err(problem_tuple(
                    422,
                    "validation_failed",
                    "list file param expects an array of references",
                ));
            };
            let mut bound = Vec::new();
            for item in arr {
                bound.push(json!(bind_one_ref(
                    state,
                    server,
                    job_subfolder,
                    &mut temp_subfolders,
                    item,
                    fingerprint,
                )?));
            }
            bindings.insert(name.clone(), json!(bound));
        } else {
            bindings.insert(
                name.clone(),
                json!(bind_one_ref(
                    state,
                    server,
                    job_subfolder,
                    &mut temp_subfolders,
                    reference,
                    fingerprint,
                )?),
            );
        }
    }
    Ok((bindings, temp_subfolders))
}

// ---------------------------------------------------------------------------
// ジョブ表示・待機
// ---------------------------------------------------------------------------

fn ext_job_manifest(job_id: &str, job: &Job, meta: Option<&ExtJobMeta>) -> Value {
    let mut outputs: Vec<Value> = Vec::new();
    if let Some(entry) = &job.entry {
        for (index, image) in images_from_entry(entry).into_iter().enumerate() {
            let filename = image
                .get("filename")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let node = image.get("node").cloned().unwrap_or(Value::Null);
            let (sink, persistent) = meta
                .and_then(|m| {
                    // node id が一致すればそれを、単一出力ならその唯一の投影をフォールバックする
                    // (history の outputs キーはノード id とは限らないため)。
                    m.outputs_proj
                        .iter()
                        .find(|o| o.get("node").cloned().unwrap_or(Value::Null) == node)
                        .or_else(|| {
                            if m.outputs_proj.len() == 1 {
                                m.outputs_proj.first()
                            } else {
                                None
                            }
                        })
                })
                .map(|o| {
                    (
                        o.get("sink")
                            .and_then(Value::as_str)
                            .unwrap_or("other")
                            .to_owned(),
                        o.get("persistent")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    )
                })
                .unwrap_or_else(|| ("other".to_owned(), false));
            outputs.push(json!({
                "index": index,
                "kind": image.get("kind").cloned().unwrap_or(json!("image")),
                "filename": filename.clone(),
                "subfolder": image.get("subfolder").cloned().unwrap_or(json!("")),
                "type": image.get("type").cloned().unwrap_or(json!("output")),
                "node": node,
                "mediaType": content_type_for(&filename),
                "sink": sink,
                "persistent": persistent,
                "url": format!("/api/ext/v1/generations/{job_id}/outputs/{index}"),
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
        "recipeRef": meta.map(|m| m.recipe_ref.clone()),
        "queued": meta.map(|m| m.queued).unwrap_or(false),
        "createdAt": job.created_at,
        "finishedAt": job.finished_at,
        "outputs": outputs,
    })
}

fn get_job(state: &State, job_id: &str) -> Option<std::sync::Arc<std::sync::Mutex<Job>>> {
    state.jobs.lock().unwrap().get(job_id).cloned()
}

fn job_terminal(status: &str) -> bool {
    matches!(status, "succeeded" | "failed")
}

fn wait_for_job(state: &State, job_id: &str, wait_secs: u64) -> bool {
    if wait_secs == 0 {
        return false;
    }
    let deadline = Instant::now() + Duration::from_secs(wait_secs);
    loop {
        match get_job(state, job_id) {
            Some(job) => {
                if job_terminal(job.lock().unwrap().status) {
                    return true;
                }
            }
            None => return false,
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// 同一FS運用時の temp 後片付け (ジョブ終端後に一度だけ)。
fn maybe_cleanup_temp(state: &State, job_id: &str) {
    let Some(temp_dir) = state.ext.comfy_temp_dir.clone() else {
        return;
    };
    let subfolders = {
        let mut map = state.ext_jobs.lock().unwrap();
        let Some(meta) = map.get_mut(job_id) else {
            return;
        };
        if meta.cleaned {
            return;
        }
        meta.cleaned = true;
        meta.temp_subfolders.clone()
    };
    for sub in subfolders {
        let path = temp_dir.join(&sub);
        // 削除対象は comfyc-ext 配下に限る (誤削除防止)。
        // 文字列プレフィックスだけでなく、正規化後も temp_dir 配下に
        // 収まることを確認する (応答由来の subfolder に `..` が混ざっても
        // 領域外を消さない)。
        if sub.starts_with("comfyc-ext/")
            && comfyc_dirs::is_within(&path, &temp_dir)
            && comfyc_dirs::is_within(&path, &temp_dir.join("comfyc-ext"))
        {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

fn respond_manifest(request: Request, state: &State, job_id: &str) {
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
    let (manifest, terminal) = {
        let j = job.lock().unwrap();
        let meta_map = state.ext_jobs.lock().unwrap();
        (
            ext_job_manifest(job_id, &j, meta_map.get(job_id)),
            job_terminal(j.status),
        )
    };
    if terminal {
        maybe_cleanup_temp(state, job_id);
    }
    respond_json(request, 200, manifest);
}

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
    let inline_recipe_in = parsed.get("recipe").cloned();
    let source_in = parsed
        .get("source")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let specified = [
        recipe_ref_in.is_some(),
        inline_recipe_in.is_some(),
        source_in.is_some(),
    ]
    .into_iter()
    .filter(|b| *b)
    .count();
    if specified != 1 {
        return respond_problem(
            request,
            422,
            "ambiguous_recipe",
            "exactly one of `recipeRef`, `recipe`, `source` must be given",
            false,
            None,
            None,
        );
    }

    // recipe 解決。
    let (recipe_ref_label, recipe_name, recipe): (String, String, Value) = if let Some(recipe_ref) =
        &recipe_ref_in
    {
        match resolve_ref(state, recipe_ref) {
            Ok((name, recipe)) => (recipe_ref.clone(), name, recipe),
            Err(p) => return respond_problem_tuple(request, p),
        }
    } else if let Some(inline) = &inline_recipe_in {
        if !state.ext.allow_inline_recipe {
            return respond_problem(
                request,
                403,
                "inline_recipe_not_allowed",
                "inline `recipe` requires --allow-inline-recipe",
                false,
                None,
                None,
            );
        }
        let recipe = match validate_recipe(inline) {
            Ok(r) => r,
            Err(e) => {
                return respond_problem(request, 422, "validation_failed", &e, false, None, None)
            }
        };
        // 全 class_type がロード済みスキーマに存在すること。
        if let Some(schema) = current_schema(state) {
            if let Some(graph) = recipe.get("graph").and_then(Value::as_object) {
                for node in graph.values() {
                    if let Some(class) = node.get("class_type").and_then(Value::as_str) {
                        if schema.get(class).is_none() {
                            return respond_problem(
                                request,
                                422,
                                "validation_failed",
                                &format!("unknown node class `{class}`"),
                                false,
                                None,
                                None,
                            );
                        }
                    }
                }
            }
        }
        let name = crate::store::recipe_display_name(&recipe, "");
        ("inline".to_owned(), name, recipe)
    } else {
        // source (.chanpuru) → コンパイル。
        if !state.ext.allow_inline_recipe {
            return respond_problem(
                request,
                403,
                "inline_recipe_not_allowed",
                "`source` requires --allow-inline-recipe",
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
        let ctx = ProjectContext {
            dir: None,
            lib_paths: recipe_lib_paths(state),
            filename: None,
        };
        match compile_source(
            source_in.as_deref().unwrap_or(""),
            &schema,
            None,
            false,
            true,
            &ctx,
        ) {
            Ok(ok) => {
                let recipe = ok
                    .recipe
                    .unwrap_or_else(|| json!({"graph": ok.prompt, "params": []}));
                (
                    format!("source:{}", ok.graph_name),
                    ok.graph_name.clone(),
                    recipe,
                )
            }
            Err(diags) => {
                let diag_json: Vec<Value> = diags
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
        }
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

    let selected = match validate_static(&recipe, &values_obj, &inputs_obj) {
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
        &recipe,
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
    let prompt = match comfyc_client::apply_params(&recipe, &merged) {
        Ok(p) => p,
        Err(e) => return respond_problem(request, 422, "validation_failed", &e, false, None, None),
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
            outputs_proj: project_outputs(&recipe),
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

fn respond_output_binary(request: Request, state: &State, job_id: &str, index: usize) {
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
    let _ = percent_decode(rest);
    respond_problem(
        request,
        501,
        "not_implemented",
        "cancellation is not implemented yet (ComfyUI /interrupt stops the whole queue)",
        false,
        None,
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_server_rejects_userinfo_and_paths() {
        assert_eq!(
            normalize_server("http://127.0.0.1:8188/"),
            Some("http://127.0.0.1:8188".to_owned())
        );
        assert!(normalize_server("http://user@127.0.0.1:8188").is_none());
        assert!(normalize_server("http://127.0.0.1:8188/api").is_none());
        assert!(normalize_server("http://127.0.0.1:8188?x=1").is_none());
        assert!(normalize_server("ftp://127.0.0.1:8188").is_none());
    }

    #[test]
    fn sniff_png_dimensions_and_limits() {
        // 1x1 PNG の最小ヘッダ。
        let mut png = vec![0x89, b'P', b'N', b'G', b'\r', 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&[0, 0, 0, 13]);
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&1u32.to_be_bytes());
        png.extend_from_slice(&1u32.to_be_bytes());
        let info = sniff_media(&png).expect("png sniffed");
        assert_eq!((info.width, info.height, info.ext.as_str()), (1, 1, "png"));
        assert!(validate_media(&png, "image/png").is_ok());
        assert!(validate_media(&png, "image/jpeg").is_err());
    }
}

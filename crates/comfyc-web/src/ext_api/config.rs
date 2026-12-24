//! 外部 REST API の設定・認証トークン・アップロード登録情報。

use super::*;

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
pub(super) fn normalize_server(raw: &str) -> Option<String> {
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

    pub(super) fn token_fingerprint(&self) -> String {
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

pub(super) fn resolve_server(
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

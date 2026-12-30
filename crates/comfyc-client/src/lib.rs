//! ComfyUI HTTP クライアント (M5 基盤)。
//!
//! 対応 API: `POST /prompt` (投入)、`GET /history/{id}` (状態確認)、
//! `GET /view` (出力ファイル取得)。WebSocket による進捗ストリームは
//! 生成アプリ実装時に追加する。
//!
//! 進捗は WebSocket (`/ws`) を優先し、接続失敗時は履歴ポーリングへ
//! フォールバックする。完了待ち中も履歴を併用して取りこぼしを防ぐ。

use std::io::Read;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// クライアント操作のエラー。
#[derive(Debug)]
pub enum ClientError {
    /// 接続失敗などの HTTP 層エラー。
    Http(String),
    /// WebSocket 接続の失敗 (submit 前に発生するのでフォールバック可能)。
    WebSocket(String),
    /// サーバが検証エラーでプロンプトを拒否した (応答 JSON)。
    PromptRejected(Value),
    /// 実行は受け付けられたが履歴上で失敗した (エントリ全体)。
    ExecutionFailed(Value),
    /// 完了待ちのタイムアウト。
    Timeout(String),
    /// JSON の読み取り失敗。
    Json(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Http(m) => write!(f, "http error: {m}"),
            ClientError::WebSocket(m) => write!(f, "websocket error: {m}"),
            ClientError::PromptRejected(v) => write!(f, "prompt rejected by server: {v}"),
            ClientError::ExecutionFailed(v) => write!(f, "execution failed: {v}"),
            ClientError::Timeout(m) => write!(f, "timeout: {m}"),
            ClientError::Json(m) => write!(f, "json error: {m}"),
        }
    }
}

impl std::error::Error for ClientError {}

fn io_err(e: ureq::Error) -> ClientError {
    ClientError::Http(e.to_string())
}

/// 実行ごとに異なる seed を作る (Math.random() に依存しない採番)。
/// compile-per-run (issue #40) で既定値なし seed param に値として渡す。
/// xorshift64* (2^48 未満に丸めて ComfyUI の seed 範囲に収める)。
pub fn random_seed() -> u64 {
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
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    x.wrapping_mul(0x2545_f491_4f6c_dd1d) % (1u64 << 48)
}

/// 同期 ComfyUI クライアント。
pub struct Client {
    base: String,
    client_id: String,
    /// 全リクエストへ付加するカスタムヘッダ (認証ヘッダ等)。
    headers: Vec<(String, String)>,
}

impl Client {
    /// ベースURL (例: `http://127.0.0.1:8188`) からクライアントを作る。
    /// client_id はプロセスIDと時刻から自動生成する。
    pub fn new(base_url: impl Into<String>) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Self::with_client_id(base_url, format!("comfyc-{}-{nanos}", std::process::id()))
    }

    pub fn with_client_id(base_url: impl Into<String>, client_id: impl Into<String>) -> Self {
        Client {
            base: base_url.into().trim_end_matches('/').to_owned(),
            client_id: client_id.into(),
            headers: Vec::new(),
        }
    }

    /// カスタムヘッダ付きで作る (ComfyUI が認証やプロキシ配下にある場合用)。
    /// ヘッダは prompt 投入・履歴・view・upload・WebSocket ハンドシェイクの
    /// 全リクエストへ付加される。
    pub fn new_with_headers(base_url: impl Into<String>, headers: Vec<(String, String)>) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Self::with_client_id_and_headers(
            base_url,
            format!("comfyc-{}-{nanos}", std::process::id()),
            headers,
        )
    }

    pub fn with_client_id_and_headers(
        base_url: impl Into<String>,
        client_id: impl Into<String>,
        headers: Vec<(String, String)>,
    ) -> Self {
        Client {
            base: base_url.into().trim_end_matches('/').to_owned(),
            client_id: client_id.into(),
            headers,
        }
    }

    /// 設定済みカスタムヘッダを ureq リクエストへ付加する。
    fn apply_headers(&self, req: ureq::Request) -> ureq::Request {
        let mut req = req;
        for (name, value) in &self.headers {
            req = req.set(name, value);
        }
        req
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// prompt.json を投入し、prompt_id を返す。
    pub fn submit_prompt(&self, prompt: &Value) -> Result<String, ClientError> {
        let body = json!({ "prompt": prompt, "client_id": self.client_id });
        let resp = self
            .apply_headers(ureq::post(&self.url("/prompt")).timeout(Duration::from_secs(30)))
            .send_json(&body);
        match resp {
            Ok(resp) => {
                let v: Value = resp
                    .into_json()
                    .map_err(|e| ClientError::Json(e.to_string()))?;
                v.get("prompt_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| ClientError::Json(format!("missing prompt_id in response: {v}")))
            }
            Err(ureq::Error::Status(_, resp)) => {
                let text = resp.into_string().unwrap_or_default();
                let v: Value = serde_json::from_str(&text).unwrap_or_else(|_| Value::String(text));
                Err(ClientError::PromptRejected(v))
            }
            Err(e) => Err(io_err(e)),
        }
    }

    /// 実行中 (およびキュー内) の生成を中断する (`POST /interrupt`)。
    ///
    /// ComfyUI の `/interrupt` は現在実行中の prompt しか止められず、
    /// キュー内の他ジョブまで個別には指定できない (全体停止)。
    /// 同一サーバへ直列投入している comfyc-web ジョブでは、これで対象ジョブが止まる。
    pub fn interrupt(&self) -> Result<(), ClientError> {
        let resp = self
            .apply_headers(ureq::post(&self.url("/interrupt")).timeout(Duration::from_secs(30)))
            .send_string("{}");
        match resp {
            Ok(_) => Ok(()),
            Err(ureq::Error::Status(_, resp)) => {
                let text = resp.into_string().unwrap_or_default();
                Err(ClientError::Http(format!("interrupt rejected: {text}")))
            }
            Err(e) => Err(io_err(e)),
        }
    }

    /// 履歴エントリを1件取得する (無ければ None)。
    pub fn history(&self, prompt_id: &str) -> Result<Option<Value>, ClientError> {
        let resp = self
            .apply_headers(
                ureq::get(&self.url(&format!("/history/{prompt_id}")))
                    .timeout(Duration::from_secs(30)),
            )
            .call()
            .map_err(io_err)?;
        let v: Value = resp
            .into_json()
            .map_err(|e| ClientError::Json(e.to_string()))?;
        Ok(v.get(prompt_id).cloned())
    }

    /// 完了 (成功/失敗含む) までポーリングする。成功時は履歴エントリを返す。
    pub fn wait_for_completion(
        &self,
        prompt_id: &str,
        timeout: Duration,
    ) -> Result<Value, ClientError> {
        let start = Instant::now();
        loop {
            if let Some(entry) = self.history(prompt_id)? {
                let completed = entry_completed(&entry);
                if completed {
                    return if entry_succeeded(&entry) {
                        Ok(entry)
                    } else {
                        Err(ClientError::ExecutionFailed(entry))
                    };
                }
            }
            if start.elapsed() > timeout {
                return Err(ClientError::Timeout(format!(
                    "prompt {prompt_id} did not complete within {timeout:?}"
                )));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// 進捗用 WebSocket に接続する (ws:// のみ。https ベースは非対応)。
    /// 失敗しても submit は行っていないため、呼び出し側はポーリングへ
    /// フォールバックできる。
    pub fn connect_ws(&self) -> Result<WsProgress, ClientError> {
        let (host, port, url) = self.ws_endpoint()?;
        let addr = format!("{host}:{port}");
        let mut addrs = std::net::ToSocketAddrs::to_socket_addrs(&addr.as_str())
            .map_err(|e| ClientError::WebSocket(e.to_string()))?;
        let sockaddr = addrs
            .next()
            .ok_or_else(|| ClientError::WebSocket("cannot resolve host".to_owned()))?;
        let stream = std::net::TcpStream::connect_timeout(&sockaddr, Duration::from_secs(10))
            .map_err(|e| ClientError::WebSocket(e.to_string()))?;
        stream
            .set_read_timeout(Some(Duration::from_millis(500)))
            .ok();
        stream.set_write_timeout(Some(Duration::from_secs(10))).ok();
        let mut builder = tungstenite::http::Request::builder()
            .method("GET")
            .uri(&url)
            .header("Host", &addr)
            .header("Upgrade", "websocket")
            .header("Connection", "Upgrade")
            .header("Sec-WebSocket-Version", "13")
            .header(
                "Sec-WebSocket-Key",
                tungstenite::handshake::client::generate_key(),
            );
        for (name, value) in &self.headers {
            if !name.eq_ignore_ascii_case("host") {
                builder = builder.header(name.as_str(), value.as_str());
            }
        }
        let request = builder
            .body(())
            .map_err(|e| ClientError::WebSocket(e.to_string()))?;
        let (socket, _resp) = tungstenite::client::client(request, stream)
            .map_err(|e| ClientError::WebSocket(e.to_string()))?;
        Ok(WsProgress { inner: socket })
    }

    fn ws_endpoint(&self) -> Result<(String, u16, String), ClientError> {
        let Some(rest) = self.base.strip_prefix("http://") else {
            return Err(ClientError::WebSocket(format!(
                "websocket requires an http:// base url, got: {}",
                self.base
            )));
        };
        let hostport = rest.split('/').next().unwrap_or(rest);
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => (h.to_owned(), p.parse().unwrap_or(80)),
            None => (hostport.to_owned(), 80),
        };
        let url = format!(
            "ws://{hostport}/ws?clientId={}",
            percent_encode(&self.client_id)
        );
        Ok((host, port, url))
    }

    /// WS で進捗を取りながら投入から完了まで待つ。
    /// 取りこぼし対策として履歴ポーリングも併用する。
    /// WS 接続に失敗した場合は submit 前にエラーを返し、
    /// 呼び出し側が `wait_for_completion` へフォールバックできる。
    pub fn submit_and_wait(&self, prompt: &Value, timeout: Duration) -> Result<Value, ClientError> {
        self.submit_and_wait_with_progress(prompt, timeout, &mut |_| {})
    }

    pub fn submit_and_wait_with_progress(
        &self,
        prompt: &Value,
        timeout: Duration,
        on_event: &mut dyn FnMut(&ProgressEvent),
    ) -> Result<Value, ClientError> {
        let mut ws = self.connect_ws()?;
        let prompt_id = self.submit_prompt(prompt)?;
        let start = Instant::now();
        loop {
            if start.elapsed() > timeout {
                return Err(ClientError::Timeout(format!(
                    "prompt {prompt_id} did not complete within {timeout:?}"
                )));
            }
            match ws.next_event() {
                Some(ev) => {
                    let ours = ev.prompt_id() == Some(prompt_id.as_str());
                    if ours {
                        on_event(&ev);
                    }
                    match &ev {
                        ProgressEvent::ExecutionSuccess { .. } if ours => {
                            return self.fetch_entry(&prompt_id);
                        }
                        ProgressEvent::ExecutionError(data) => {
                            let pid = data.get("prompt_id").and_then(Value::as_str).unwrap_or("");
                            if pid.is_empty() || pid == prompt_id {
                                return Err(ClientError::ExecutionFailed(data.clone()));
                            }
                        }
                        _ => {}
                    }
                }
                None => {
                    if let Some(entry) = self.history(&prompt_id)? {
                        if entry_completed(&entry) {
                            return if entry_succeeded(&entry) {
                                Ok(entry)
                            } else {
                                Err(ClientError::ExecutionFailed(entry))
                            };
                        }
                    }
                }
            }
        }
    }

    fn fetch_entry(&self, prompt_id: &str) -> Result<Value, ClientError> {
        for _ in 0..20 {
            if let Some(entry) = self.history(prompt_id)? {
                return Ok(entry);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Ok(json!({"prompt_id": prompt_id}))
    }

    /// `/view` から出力ファイルの中身を取得する。
    pub fn download_view(
        &self,
        filename: &str,
        subfolder: &str,
        ty: &str,
    ) -> Result<Vec<u8>, ClientError> {
        self.download_view_limited(filename, subfolder, ty, usize::MAX)
    }

    /// 上限付きで `/view` を取得する。超過時は Http エラーを返す
    /// (外部 API の出力上限用。動画出力等の無制限読みで OOM しないため)。
    pub fn download_view_limited(
        &self,
        filename: &str,
        subfolder: &str,
        ty: &str,
        limit: usize,
    ) -> Result<Vec<u8>, ClientError> {
        let url = format!(
            "{}/view?filename={}&subfolder={}&type={}",
            self.base,
            percent_encode(filename),
            percent_encode(subfolder),
            percent_encode(ty)
        );
        let resp = self
            .apply_headers(ureq::get(&url).timeout(Duration::from_secs(60)))
            .call()
            .map_err(io_err)?;
        let mut bytes = Vec::new();
        resp.into_reader()
            .take((limit as u64).saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| ClientError::Http(e.to_string()))?;
        if bytes.len() > limit {
            return Err(ClientError::Http(format!(
                "downloaded file too large (limit {limit} bytes)"
            )));
        }
        Ok(bytes)
    }

    /// ComfyUI の `POST /upload/image` へ multipart で画像をアップロードする。
    ///
    /// `type=input` で ComfyUI の入力フォルダへ永続配置する。
    /// 一時配置が要る場合は [`Self::upload_image_typed`] で `type=temp` を使う。
    pub fn upload_image(
        &self,
        filename: &str,
        bytes: &[u8],
        subfolder: &str,
        overwrite: bool,
    ) -> Result<Value, ClientError> {
        self.upload_image_typed(filename, bytes, subfolder, overwrite, "input")
    }

    /// 配置先種別 (`input` / `temp` / `output`) を指定してアップロードする。
    ///
    /// `temp` は ComfyUI 起動時に消去されるスクラッチ領域への ephemeral 配置であり、
    /// prompt 側では `<subfolder>/<name>[temp]` 注釈形で LoadImage が読める。
    /// 返り値はサーバの応答 JSON (`{name, subfolder, type}`) のまま。
    /// multipart 本体は手組みする (workspace に multipart クレートが無いため)。
    pub fn upload_image_typed(
        &self,
        filename: &str,
        bytes: &[u8],
        subfolder: &str,
        overwrite: bool,
        ty: &str,
    ) -> Result<Value, ClientError> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let boundary = format!("comfyc-boundary-{nanos}");
        let safe_name = sanitize_upload_filename(filename);
        let mut body: Vec<u8> = Vec::with_capacity(bytes.len() + 512);
        let field = |body: &mut Vec<u8>, name: &str, value: &str| {
            body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
            );
            body.extend_from_slice(value.as_bytes());
            body.extend_from_slice(b"\r\n");
        };
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"image\"; filename=\"{safe_name}\"\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
        field(&mut body, "type", ty);
        field(&mut body, "subfolder", subfolder);
        field(
            &mut body,
            "overwrite",
            if overwrite { "true" } else { "false" },
        );
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

        let resp = self
            .apply_headers(ureq::post(&self.url("/upload/image")).timeout(Duration::from_secs(60)))
            .set(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .send_bytes(&body);
        match resp {
            Ok(resp) => resp
                .into_json()
                .map_err(|e| ClientError::Json(e.to_string())),
            Err(ureq::Error::Status(_, resp)) => {
                let text = resp.into_string().unwrap_or_default();
                let v: Value = serde_json::from_str(&text).unwrap_or_else(|_| Value::String(text));
                Err(ClientError::Http(format!("upload rejected: {v}")))
            }
            Err(e) => Err(io_err(e)),
        }
    }
}

/// multipart の filename 用にファイル名を安全化する (basename 化 + 引用符等の除去)。
pub fn sanitize_upload_filename(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .trim()
        .trim_matches('"');
    let cleaned: String = base
        .chars()
        .filter(|c| *c != '"' && *c != '\\' && *c != '\r' && *c != '\n' && !c.is_control())
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "upload.png".to_owned()
    } else {
        cleaned
    }
}

/// WebSocket の進捗イベント (`/ws` の `{type, data}` メッセージ)。
#[derive(Debug, Clone, PartialEq)]
pub enum ProgressEvent {
    Executing {
        node: Option<String>,
        prompt_id: Option<String>,
    },
    Progress {
        value: u64,
        max: u64,
        node: Option<String>,
        prompt_id: Option<String>,
    },
    ExecutionStart {
        prompt_id: Option<String>,
    },
    ExecutionSuccess {
        prompt_id: Option<String>,
    },
    ExecutionError(Value),
    Status {
        queue_remaining: u64,
    },
    Other(String),
}

impl ProgressEvent {
    pub fn prompt_id(&self) -> Option<&str> {
        match self {
            ProgressEvent::Executing { prompt_id, .. }
            | ProgressEvent::Progress { prompt_id, .. }
            | ProgressEvent::ExecutionStart { prompt_id }
            | ProgressEvent::ExecutionSuccess { prompt_id } => prompt_id.as_deref(),
            _ => None,
        }
    }
}

/// ComfyUI の WS メッセージ文字列を解釈する。
pub fn parse_progress_message(text: &str) -> Option<ProgressEvent> {
    let v: Value = serde_json::from_str(text).ok()?;
    let ty = v.get("type")?.as_str()?;
    let data = v.get("data").cloned().unwrap_or(Value::Null);
    let pid = || {
        data.get("prompt_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    Some(match ty {
        "progress" => ProgressEvent::Progress {
            value: data.get("value").and_then(Value::as_u64).unwrap_or(0),
            max: data.get("max").and_then(Value::as_u64).unwrap_or(0),
            node: data.get("node").and_then(Value::as_str).map(str::to_owned),
            prompt_id: pid(),
        },
        "executing" => ProgressEvent::Executing {
            node: data.get("node").and_then(Value::as_str).map(str::to_owned),
            prompt_id: pid(),
        },
        "execution_start" => ProgressEvent::ExecutionStart { prompt_id: pid() },
        "execution_success" => ProgressEvent::ExecutionSuccess { prompt_id: pid() },
        "execution_error" => ProgressEvent::ExecutionError(data),
        "status" => ProgressEvent::Status {
            queue_remaining: data
                .pointer("/status/exec_info/queue_remaining")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        },
        other => ProgressEvent::Other(other.to_owned()),
    })
}

/// 接続済み WebSocket (進捗受信専用、読み取りタイムアウト付き)。
pub struct WsProgress {
    inner: tungstenite::WebSocket<std::net::TcpStream>,
}

impl WsProgress {
    /// 次のイベントを読む。読み取りタイムアウト時は None。
    pub fn next_event(&mut self) -> Option<ProgressEvent> {
        loop {
            match self.inner.read() {
                Ok(tungstenite::Message::Text(t)) => {
                    return parse_progress_message(&t);
                }
                Ok(tungstenite::Message::Ping(data)) => {
                    let _ = self.inner.write(tungstenite::Message::Pong(data));
                }
                Ok(_) => continue,
                Err(_) => return None,
            }
        }
    }
}

fn entry_completed(entry: &Value) -> bool {
    entry
        .get("status")
        .and_then(|s| s.get("completed"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn entry_succeeded(entry: &Value) -> bool {
    entry
        .get("status")
        .and_then(|s| s.get("status_str"))
        .and_then(Value::as_str)
        == Some("success")
}

fn percent_encode(s: &str) -> String {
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

#[cfg(test)]
mod tests;

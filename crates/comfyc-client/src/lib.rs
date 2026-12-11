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

/// 同期 ComfyUI クライアント。
pub struct Client {
    base: String,
    client_id: String,
}

impl Client {
    /// ベースURL (例: `http://127.0.0.1:8188`) からクライアントを作る。
    /// client_id はプロセスIDと時刻から自動生成する。
    pub fn new(base_url: impl Into<String>) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Self::with_client_id(
            base_url,
            format!("comfyc-{}-{nanos}", std::process::id()),
        )
    }

    pub fn with_client_id(base_url: impl Into<String>, client_id: impl Into<String>) -> Self {
        Client {
            base: base_url.into().trim_end_matches('/').to_owned(),
            client_id: client_id.into(),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// prompt.json を投入し、prompt_id を返す。
    pub fn submit_prompt(&self, prompt: &Value) -> Result<String, ClientError> {
        let body = json!({ "prompt": prompt, "client_id": self.client_id });
        let resp = ureq::post(&self.url("/prompt"))
            .timeout(Duration::from_secs(30))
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
                let v: Value = serde_json::from_str(&text)
                    .unwrap_or_else(|_| Value::String(text));
                Err(ClientError::PromptRejected(v))
            }
            Err(e) => Err(io_err(e)),
        }
    }

    /// 履歴エントリを1件取得する (無ければ None)。
    pub fn history(&self, prompt_id: &str) -> Result<Option<Value>, ClientError> {
        let resp = ureq::get(&self.url(&format!("/history/{prompt_id}")))
            .timeout(Duration::from_secs(30))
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
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .ok();
        let request = tungstenite::http::Request::builder()
            .method("GET")
            .uri(&url)
            .header("Host", &addr)
            .header("Upgrade", "websocket")
            .header("Connection", "Upgrade")
            .header("Sec-WebSocket-Version", "13")
            .header(
                "Sec-WebSocket-Key",
                tungstenite::handshake::client::generate_key(),
            )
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
    pub fn submit_and_wait(
        &self,
        prompt: &Value,
        timeout: Duration,
    ) -> Result<Value, ClientError> {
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
                            let pid = data
                                .get("prompt_id")
                                .and_then(Value::as_str)
                                .unwrap_or("");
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
        let url = format!(
            "{}/view?filename={}&subfolder={}&type={}",
            self.base,
            percent_encode(filename),
            percent_encode(subfolder),
            percent_encode(ty)
        );
        let resp = ureq::get(&url)
            .timeout(Duration::from_secs(60))
            .call()
            .map_err(io_err)?;
        let mut bytes = Vec::new();
        resp.into_reader()
            .read_to_end(&mut bytes)
            .map_err(|e| ClientError::Http(e.to_string()))?;
        Ok(bytes)
    }

    /// ComfyUI の `POST /upload/image` へ multipart で画像をアップロードする。
    ///
    /// `type=input` 固定で ComfyUI の入力フォルダへ置く (LoadImage が
    /// 読める場所)。返り値はサーバの応答 JSON
    /// (`{name, subfolder, type}`) のまま。multipart 本体は手組みする
    /// (workspace に multipart クレートが無いため)。
    pub fn upload_image(
        &self,
        filename: &str,
        bytes: &[u8],
        subfolder: &str,
        overwrite: bool,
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
            format!(
                "Content-Disposition: form-data; name=\"image\"; filename=\"{safe_name}\"\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
        field(&mut body, "type", "input");
        field(&mut body, "subfolder", subfolder);
        field(&mut body, "overwrite", if overwrite { "true" } else { "false" });
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

        let resp = ureq::post(&self.url("/upload/image"))
            .timeout(Duration::from_secs(60))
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
                let v: Value =
                    serde_json::from_str(&text).unwrap_or_else(|_| Value::String(text));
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

/// bundle のトグルバリアント選択。
///
/// `variants` (bool param の `if` 条件に対する代替グラフ) がある場合、
/// `when` の全エントリが現在の値 (渡された値、無ければ param 既定値) と
/// 一致するバリアントを選ぶ。一致しなければトップレベルの既定グラフを使う。
/// 戻り値は (選ばれたグラフ, そのグラフ用の params)。
fn select_bundle_variant(
    bundle: &Value,
    values: &serde_json::Map<String, Value>,
) -> Result<(Value, Vec<Value>), String> {
    let graph = bundle
        .get("graph")
        .cloned()
        .ok_or_else(|| "bundle has no `graph`".to_owned())?;
    let params = bundle
        .get("params")
        .and_then(Value::as_array)
        .ok_or_else(|| "bundle has no `params`".to_owned())?
        .clone();

    let Some(variants) = bundle.get("variants").and_then(Value::as_array) else {
        return Ok((graph, params));
    };
    if variants.is_empty() {
        return Ok((graph, params));
    }
    let resolve_bool = |name: &str| -> Option<bool> {
        match values.get(name) {
            Some(Value::Bool(b)) => Some(*b),
            Some(Value::String(s)) => Some(s == "true" || s == "on"),
            _ => params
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
        let matches = when.iter().all(|(name, want)| {
            want.as_bool()
                .is_some_and(|want| resolve_bool(name) == Some(want))
        });
        if matches {
            if let Some(variant_graph) = variant.get("graph").cloned() {
                let variant_params = variant
                    .get("params")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_else(|| params.clone());
                return Ok((variant_graph, variant_params));
            }
        }
    }
    Ok((graph, params))
}

/// bundle にパラメータ値 (名前→JSON値) を適用した prompt JSON を返す。
///
/// 各 param の `json_paths` (無ければ `json_path`) の各パスへ値をセットする。
/// パスは prompt ルートからのキー列 (例: `["<node>", "inputs", "<name>"]`)。
/// 値が渡されない param はグラフ既定値のまま残る。
/// bundle に `variants` がある場合、bool トグル値に一致する
/// バリアントグラフへパッチする ([`select_bundle_variant`])。
pub fn apply_params(
    bundle: &Value,
    values: &serde_json::Map<String, Value>,
) -> Result<Value, String> {
    let (mut prompt, selected_params) = select_bundle_variant(bundle, values)?;
    let params: &[Value] = &selected_params;
    for param in params {
        let Some(name) = param.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(raw_value) = values.get(name) else {
            continue;
        };
        // generate の widget 値 → prompt の値形式への変換
        // (08-generate-widgets.md §3):
        // - bool-enum widget の checkbox 値は descriptor の on/off 文字列にする
        // - list 値は {"__value__": [...]} で包む (素の配列はリンクと解釈される)
        let ty = param.get("type");
        let value_holder;
        let value: &Value = match raw_value {
            Value::Bool(b)
                if ty
                    .and_then(|t| t.get("on"))
                    .and_then(Value::as_str)
                    .is_some() =>
            {
                let on = ty.expect("checked above")["on"].as_str().expect("on is str");
                let off = ty.expect("checked above")["off"]
                    .as_str()
                    .unwrap_or("");
                value_holder = if *b { json!(on) } else { json!(off) };
                &value_holder
            }
            Value::String(s)
                if ty.and_then(|t| t.get("kind")).and_then(Value::as_str) == Some("color") =>
            {
                // color param の出力形式は descriptor の format が決める
                // (`.to_str(fmt = ...)` / `.to_int(fmt = ...)` の指定。widget 側の自動変換ではない)。
                let fmt = ty
                    .and_then(|t| t.get("format"))
                    .and_then(Value::as_str)
                    .unwrap_or("hex");
                if fmt.starts_with("int:") {
                    match comfyc_graph::format_color_int_value(s, fmt) {
                        Some(n) => {
                            value_holder = json!(n);
                            &value_holder
                        }
                        None => {
                            return Err(format!(
                                "invalid color value `{s}` for format `{fmt}`"
                            ))
                        }
                    }
                } else {
                    match comfyc_graph::format_color_value(s, fmt) {
                        Some(out) => {
                            value_holder = json!(out);
                            &value_holder
                        }
                        None => {
                            return Err(format!(
                                "invalid color value `{s}` for format `{fmt}`"
                            ))
                        }
                    }
                }
            }
            Value::Array(_) if ty.and_then(|t| t.get("kind")).and_then(Value::as_str) == Some("list") => {
                value_holder = json!({ "__value__": raw_value.clone() });
                &value_holder
            }
            other => other,
        };
        let paths: Vec<Value> = match param.get("json_paths") {
            Some(Value::Array(a)) => a.clone(),
            _ => match param.get("json_path") {
                Some(p) => vec![p.clone()],
                None => Vec::new(),
            },
        };
        for path in &paths {
            let Some(segments) = path.as_array() else {
                continue;
            };
            set_at_path(&mut prompt, segments, value.clone())?;
        }
    }
    Ok(prompt)
}

fn set_at_path(root: &mut Value, segments: &[Value], value: Value) -> Result<(), String> {
    if segments.is_empty() {
        return Err("empty json_path".to_owned());
    }
    let mut cur = root;
    for seg in &segments[..segments.len() - 1] {
        let key = seg
            .as_str()
            .ok_or_else(|| format!("json_path segment must be a string: {seg}"))?;
        cur = cur
            .get_mut(key)
            .ok_or_else(|| format!("json_path not found at `{key}`"))?;
    }
    let last = segments[segments.len() - 1]
        .as_str()
        .ok_or_else(|| "json_path last segment must be a string".to_owned())?;
    match cur.get_mut(last) {
        Some(slot) => {
            *slot = value;
            Ok(())
        }
        // 既定値の無い宣言パラメータは emit 時に graph から省略されるため、
        // 親オブジェクトが在ればキーを挿入する (例: CLIPTextEncode.text)。
        None => match cur.as_object_mut() {
            Some(map) => {
                map.insert(last.to_owned(), value);
                Ok(())
            }
            None => Err(format!("json_path target not found: `{last}`")),
        },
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
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    struct MockServer {
        base: String,
    }

    /// (メソッド, パス接頭辞, ステータス, 本体) の列に順に応答するサーバを立てる。
    fn serve(routes: Vec<(&'static str, &'static str, u16, String)>) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for (method, prefix, status, body) in routes {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                // リクエスト行とヘッダを読む
                let mut req = Vec::new();
                let mut tmp = [0u8; 4096];
                loop {
                    match stream.read(&mut tmp) {
                        Ok(0) => break,
                        Ok(n) => {
                            req.extend_from_slice(&tmp[..n]);
                            let header_end = req
                                .windows(4)
                                .position(|w| w == b"\r\n\r\n")
                                .map(|p| p + 4);
                            if let Some(he) = header_end {
                                let head = String::from_utf8_lossy(&req[..he]).into_owned();
                                let len: usize = head
                                    .lines()
                                    .find_map(|l| {
                                        l.to_ascii_lowercase()
                                            .strip_prefix("content-length:")
                                            .map(|v| v.trim().to_owned())
                                    })
                                    .and_then(|v| v.parse().ok())
                                    .unwrap_or(0);
                                if req.len() >= he + len {
                                    break;
                                }
                            }
                            if req.len() > 1_000_000 {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let req_text = String::from_utf8_lossy(&req).into_owned();
                let first_line = req_text.lines().next().unwrap_or("");
                assert!(
                    first_line.starts_with(method) && first_line.contains(prefix),
                    "expected {method} {prefix}, got: {first_line}"
                );
                let resp = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        MockServer {
            base: format!("http://127.0.0.1:{port}"),
        }
    }

    #[test]
    fn submit_wait_download_flow() {
        let server = serve(vec![
            (
                "POST",
                "/prompt",
                200,
                r#"{"prompt_id":"test-1","number":0,"node_errors":{}}"#.to_owned(),
            ),
            (
                "GET",
                "/history/test-1",
                200,
                r#"{"test-1":{"prompt":[],"outputs":{"save":{"images":[{"filename":"o_00001_.png","subfolder":"","type":"output"}]}},"status":{"status_str":"success","completed":true}}}"#.to_owned(),
            ),
            ("GET", "/view", 200, "PNGDATA".to_owned()),
        ]);
        let client = Client::with_client_id(server.base, "test-client");

        let prompt = json!({"1": {"class_type": "SaveImage", "inputs": {}}});
        let id = client.submit_prompt(&prompt).expect("submit");
        assert_eq!(id, "test-1");

        let entry = client
            .wait_for_completion(&id, Duration::from_secs(10))
            .expect("wait");
        let image = &entry["outputs"]["save"]["images"][0];
        assert_eq!(image["filename"], "o_00001_.png");

        let bytes = client
            .download_view(
                image["filename"].as_str().unwrap(),
                image["subfolder"].as_str().unwrap(),
                image["type"].as_str().unwrap(),
            )
            .expect("download");
        assert_eq!(bytes, b"PNGDATA");
    }

    #[test]
    fn submit_rejected_surfaces_server_errors() {
        let server = serve(vec![(
            "POST",
            "/prompt",
            400,
            r#"{"error":{"message":"bad prompt"},"node_errors":{"1":{"errors":[{"type":"value_not_in_list"}]}}}"#.to_owned(),
        )]);
        let client = Client::with_client_id(server.base, "test-client");
        let err = client.submit_prompt(&json!({})).expect_err("must reject");
        match err {
            ClientError::PromptRejected(v) => {
                assert_eq!(v["node_errors"]["1"]["errors"][0]["type"], "value_not_in_list");
            }
            other => panic!("expected PromptRejected, got {other:?}"),
        }
    }

    #[test]
    fn upload_image_sends_multipart_to_input() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock upload");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let req = read_http_request(&mut stream);
            assert!(req.starts_with("POST /upload/image"), "got: {req}");
            assert!(req.contains("filename=\"my pic.png\""), "multipart filename: {req}");
            assert!(req.contains("name=\"type\""), "type field: {req}");
            assert!(req.contains("input"), "type=input: {req}");
            assert!(req.contains("PNGDATA"), "image bytes: {req}");
            respond(&mut stream, 200, r#"{"name":"my pic.png","subfolder":"","type":"input"}"#);
        });
        let client =
            Client::with_client_id(format!("http://127.0.0.1:{port}"), "test-client");
        let v = client
            .upload_image("my pic.png", b"PNGDATA", "", true)
            .expect("upload");
        assert_eq!(v["name"], "my pic.png");
        assert_eq!(sanitize_upload_filename("a/b\\evil\".png"), "evil.png");
        assert_eq!(sanitize_upload_filename(".."), "upload.png");
    }

    #[test]
    fn apply_params_patches_all_usage_paths() {
        let bundle = json!({
            "graph": {
                "n1": {"class_type": "KSampler", "inputs": {"seed": 0, "steps": 20}},
                "n2": {"class_type": "KSampler", "inputs": {"seed": 0}}
            },
            "params": [
                {"name": "seed", "json_path": ["n1", "inputs", "seed"],
                 "json_paths": [["n1", "inputs", "seed"], ["n2", "inputs", "seed"]]},
                {"name": "steps", "json_path": ["n1", "inputs", "steps"], "json_paths": [["n1", "inputs", "steps"]]}
            ]
        });
        let values: serde_json::Map<String, Value> =
            serde_json::from_value(json!({"seed": 42})).unwrap();
        let prompt = apply_params(&bundle, &values).expect("apply");
        assert_eq!(prompt["n1"]["inputs"]["seed"], 42);
        assert_eq!(prompt["n2"]["inputs"]["seed"], 42);
        // 値が無い param は既定値のまま
        assert_eq!(prompt["n1"]["inputs"]["steps"], 20);
    }

    #[test]
    fn apply_params_selects_toggle_variant_graph() {
        // bool トグル: 値でバリアントグラフを選び、その params でパッチする。
        // 既定 (true) はトップレベルグラフ、false は variants[0]。
        let bundle = json!({
            "graph": {
                "n1": {"class_type": "KSampler", "inputs": {"seed": 0, "steps": 20}}
            },
            "params": [
                {"name": "seed", "json_path": ["n1", "inputs", "seed"],
                 "json_paths": [["n1", "inputs", "seed"]], "type": {"kind": "seed"}},
                {"name": "hires", "json_path": [], "json_paths": [],
                 "type": {"kind": "bool"}, "default": true, "toggle": true}
            ],
            "variants": [
                {
                    "when": {"hires": false},
                    "graph": {
                        "n1": {"class_type": "KSampler", "inputs": {"seed": 0, "steps": 33, "extra_param": "x"}}
                    },
                    "params": [
                        {"name": "seed", "json_path": ["n1", "inputs", "seed"],
                         "json_paths": [["n1", "inputs", "seed"]], "type": {"kind": "seed"}},
                        {"name": "only_off", "json_path": ["n1", "inputs", "extra_param"],
                         "json_paths": [["n1", "inputs", "extra_param"]],
                         "type": {"kind": "str"}, "default": "x"},
                        {"name": "hires", "json_path": [], "json_paths": [],
                         "type": {"kind": "bool"}, "default": true, "toggle": true}
                    ]
                }
            ]
        });

        // トグルOFF: バリアント形状 + バリアント限定 param のパッチが効く。
        let values: serde_json::Map<String, Value> =
            serde_json::from_value(json!({"hires": false, "seed": 7, "only_off": "y"})).unwrap();
        let prompt = apply_params(&bundle, &values).expect("apply");
        assert_eq!(prompt["n1"]["inputs"]["steps"], 33);
        assert_eq!(prompt["n1"]["inputs"]["seed"], 7);
        assert_eq!(prompt["n1"]["inputs"]["extra_param"], "y");

        // トグルON (明示): 既定グラフ。
        let values: serde_json::Map<String, Value> =
            serde_json::from_value(json!({"hires": true, "seed": 7})).unwrap();
        let prompt = apply_params(&bundle, &values).expect("apply");
        assert_eq!(prompt["n1"]["inputs"]["steps"], 20);

        // トグル値なし: param 既定値 (true) で既定グラフ。
        let values: serde_json::Map<String, Value> =
            serde_json::from_value(json!({"seed": 7})).unwrap();
        let prompt = apply_params(&bundle, &values).expect("apply");
        assert_eq!(prompt["n1"]["inputs"]["steps"], 20);
    }

    #[test]
    fn apply_params_inserts_missing_input_key() {
        // 既定値なしの宣言パラメータ (prompt: str) は emit 時に inputs から
        // 省略される。patch は欠落キーを挿入できなければならない。
        let bundle = json!({
            "graph": {
                "n1": {"class_type": "CLIPTextEncode", "inputs": {"clip": ["n0", 1]}},
                "n2": {"class_type": "KSampler", "inputs": {"steps": 20}}
            },
            "params": [
                {"name": "prompt", "json_path": ["n1", "inputs", "text"],
                 "json_paths": [["n1", "inputs", "text"]]},
                {"name": "seed", "json_path": ["n2", "inputs", "seed"],
                 "json_paths": [["n2", "inputs", "seed"]]}
            ]
        });
        let values: serde_json::Map<String, Value> =
            serde_json::from_value(json!({"prompt": "a cute cat", "seed": 42})).unwrap();
        let prompt = apply_params(&bundle, &values).expect("apply");
        assert_eq!(prompt["n1"]["inputs"]["text"], "a cute cat");
        assert_eq!(prompt["n2"]["inputs"]["seed"], 42);
    }

    #[test]
    fn apply_params_rejects_malformed_bundle() {
        let values = serde_json::Map::new();
        assert!(apply_params(&json!({}), &values).is_err());
        assert!(apply_params(&json!({"graph": {}}), &values).is_err());
    }

    #[test]
    fn apply_params_converts_checkbox_and_list_widget_values() {
        // 08-generate-widgets.md §3: checkbox の bool は bool-enum の on/off
        // 文字列へ、list の配列は {"__value__": [...]} へ変換して patch する。
        let bundle = json!({
            "graph": {
                "n1": {"class_type": "BoolEnumNode", "inputs": {"enable_preview": "disable"}},
                "n2": {"class_type": "ListNode", "inputs": {"items": {"__value__": []}}}
            },
            "params": [
                {"name": "preview", "json_path": ["n1", "inputs", "enable_preview"],
                 "json_paths": [["n1", "inputs", "enable_preview"]],
                 "type": {"kind": "bool", "widget": "checkbox", "on": "enable", "off": "disable"}},
                {"name": "palette", "json_path": ["n2", "inputs", "items"],
                 "json_paths": [["n2", "inputs", "items"]],
                 "type": {"kind": "list", "widget": "list", "element_widget": "color"}}
            ]
        });
        let values: serde_json::Map<String, Value> = serde_json::from_value(json!({
            "preview": true,
            "palette": ["#ff0000", "#00ff00"]
        }))
        .unwrap();
        let prompt = apply_params(&bundle, &values).expect("apply");
        assert_eq!(prompt["n1"]["inputs"]["enable_preview"], "enable");
        assert_eq!(
            prompt["n2"]["inputs"]["items"],
            json!({ "__value__": ["#ff0000", "#00ff00"] })
        );
        // 値が既に {"__value__": ...} 形式でも二重に包まない。
        let values2: serde_json::Map<String, Value> =
            serde_json::from_value(json!({"palette": {"__value__": [1, 2]}})).unwrap();
        let prompt2 = apply_params(&bundle, &values2).expect("apply");
        assert_eq!(prompt2["n2"]["inputs"]["items"], json!({ "__value__": [1, 2] }));
    }

    #[test]
    fn apply_params_converts_color_format_from_descriptor() {
        // `.to_str(fmt = ...)` の指定は descriptor の format に記録され、
        // apply_params が正規化 hex をその形式へ変換する (推定ではない)。
        let bundle = json!({
            "graph": {
                "n1": {"class_type": "TextNode", "inputs": {"color": "0xff0000"}},
                "n2": {"class_type": "TextNode", "inputs": {"color": "#ff0000"}},
                "n3": {"class_type": "TextNode", "inputs": {"color": 0}}
            },
            "params": [
                {"name": "tint0x", "json_path": ["n1", "inputs", "color"],
                 "json_paths": [["n1", "inputs", "color"]],
                 "type": {"kind": "color", "widget": "color", "format": "0x"}},
                {"name": "tintHsv", "json_path": ["n2", "inputs", "color"],
                 "json_paths": [["n2", "inputs", "color"]],
                 "type": {"kind": "color", "widget": "color", "format": "hsv"}},
                {"name": "tintInt", "json_path": ["n3", "inputs", "color"],
                 "json_paths": [["n3", "inputs", "color"]],
                 "type": {"kind": "color", "widget": "color", "format": "int:rgba32"}}
            ]
        });
        let values: serde_json::Map<String, Value> = serde_json::from_value(
            json!({"tint0x": "#00ff00", "tintHsv": "rgb(255, 0, 0)", "tintInt": "#00ff00"}),
        )
        .unwrap();
        let prompt = apply_params(&bundle, &values).expect("apply");
        assert_eq!(prompt["n1"]["inputs"]["color"], "0x00ff00");
        assert_eq!(prompt["n2"]["inputs"]["color"], "hsv(0, 100%, 100%)");
        // `.to_int(fmt = "rgba32")` は数値 JSON として出力される。
        assert_eq!(prompt["n3"]["inputs"]["color"], 16711935);
        // 解釈できない色値はエラーにする
        let bad: serde_json::Map<String, Value> =
            serde_json::from_value(json!({"tint0x": "banana"})).unwrap();
        assert!(apply_params(&bundle, &bad).is_err());
    }

    #[test]
    fn parses_progress_messages() {
        let ev = parse_progress_message(
            r#"{"type":"progress","data":{"value":3,"max":10,"prompt_id":"p1","node":"7"}}"#,
        )
        .expect("progress event");
        assert_eq!(
            ev,
            ProgressEvent::Progress {
                value: 3,
                max: 10,
                node: Some("7".to_owned()),
                prompt_id: Some("p1".to_owned()),
            }
        );

        let ev = parse_progress_message(
            r#"{"type":"executing","data":{"node":null,"prompt_id":"p1"}}"#,
        )
        .expect("executing event");
        assert_eq!(
            ev,
            ProgressEvent::Executing {
                node: None,
                prompt_id: Some("p1".to_owned()),
            }
        );

        let ev = parse_progress_message(
            r#"{"type":"status","data":{"status":{"exec_info":{"queue_remaining":2}}}}"#,
        )
        .expect("status event");
        assert_eq!(ev, ProgressEvent::Status { queue_remaining: 2 });

        assert!(parse_progress_message("not json").is_none());
        assert!(parse_progress_message(r#"{"data":{}}"#).is_none());
    }

    /// HTTP リクエストを1件読み切って文字列で返す (モック用)。
    fn read_http_request(stream: &mut std::net::TcpStream) -> String {
        let mut req = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            match stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    req.extend_from_slice(&tmp[..n]);
                    let header_end = req
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                        .map(|p| p + 4);
                    if let Some(he) = header_end {
                        let head = String::from_utf8_lossy(&req[..he]).into_owned();
                        let len: usize = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().to_owned())
                            })
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        if req.len() >= he + len {
                            break;
                        }
                    }
                    if req.len() > 1_000_000 {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&req).into_owned()
    }

    fn respond(stream: &mut std::net::TcpStream, status: u16, body: &str) {
        let resp = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes());
    }

    #[test]
    fn ws_progress_flow() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ws mock");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            // 1) WebSocket: ハンドシェイク後、start → progress → success を送る。
            let (stream, _) = match listener.accept() {
                Ok(conn) => conn,
                Err(_) => return,
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let mut ws = tungstenite::accept(stream).expect("ws handshake must succeed");
            std::thread::sleep(Duration::from_millis(300));
            for msg in [
                r#"{"type":"execution_start","data":{"prompt_id":"p1"}}"#,
                r#"{"type":"progress","data":{"value":1,"max":4,"prompt_id":"p1","node":"n1"}}"#,
                r#"{"type":"execution_success","data":{"prompt_id":"p1"}}"#,
            ] {
                ws.write(tungstenite::Message::Text(msg.into()))
                    .expect("ws send");
            }
            ws.flush().expect("ws flush");
            // 2) HTTP: POST /prompt と GET /history (到着順によらず行で振り分ける)。
            for _ in 0..8 {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let req = read_http_request(&mut stream);
                if req.starts_with("POST /prompt") {
                    respond(
                        &mut stream,
                        200,
                        r#"{"prompt_id":"p1","number":0,"node_errors":{}}"#,
                    );
                } else if req.starts_with("GET /history/p1") {
                    respond(
                        &mut stream,
                        200,
                        r#"{"p1":{"prompt":[],"outputs":{},"status":{"status_str":"success","completed":true}}}"#,
                    );
                } else {
                    respond(&mut stream, 404, "{}");
                }
            }
        });
        let client =
            Client::with_client_id(format!("http://127.0.0.1:{port}"), "test-client");
        let mut events: Vec<ProgressEvent> = Vec::new();
        let entry = client
            .submit_and_wait_with_progress(
                &json!({"1": {"class_type": "SaveImage", "inputs": {}}}),
                Duration::from_secs(15),
                &mut |ev| events.push(ev.clone()),
            )
            .expect("submit_and_wait over ws");
        assert_eq!(entry["status"]["status_str"], "success");
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ProgressEvent::ExecutionStart { .. })),
            "execution_start event expected, got: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ProgressEvent::Progress { value: 1, max: 4, .. })),
            "progress event expected, got: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ProgressEvent::ExecutionSuccess { .. })),
            "execution_success event expected, got: {events:?}"
        );
    }
}

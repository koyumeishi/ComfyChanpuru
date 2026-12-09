//! `comfyc-web` の統合テスト: 起動して HTTP を叩く。
//!
//! - `/` は ComfyChanpuru Editor、` /generate` は bundle 生成ページ
//! - `/api/check` / `/api/compile` / `/api/format` は実コンパイラで検証する
//! - `/api/run` はモック ComfyUI (HTTP) に対してジョブ実行まで確認する
//!   (WebSocket ハンドシェイクには応答せず切断 → ポーリングへフォールバック)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct App {
    child: Child,
    port: u16,
}

const EXAMPLE_SOURCE: &str = r#"use comfy.std as n

pub graph classical_upscale() -> Image {
    img = n.LoadImage(image = "cfl_test.png")
    up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0)
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled")
    up
}
"#;

impl App {
    fn spawn() -> App {
        let schema = format!(
            "{}/../../docs/research/fixtures/object_info.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut child = Command::new(env!("CARGO_BIN_EXE_comfyc-web"))
            .args(["--port", "0", "--schema", &schema])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn comfyc-web");
        let stdout = child.stdout.take().expect("stdout");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).expect("read listening line");
        // "comfyc-web listening on http://127.0.0.1:PORT"
        let port: u16 = line
            .rsplit(':')
            .next()
            .and_then(|p| p.trim().parse().ok())
            .unwrap_or_else(|| panic!("cannot parse port from: {line}"));
        App { child, port }
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn request(&self, request: &str) -> String {
        let mut stream =
            TcpStream::connect(("127.0.0.1", self.port)).expect("connect to comfyc-web");
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .ok();
        stream.write_all(request.as_bytes()).expect("write request");
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        resp
    }

    fn get(&self, path: &str) -> String {
        self.request(&format!(
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        ))
    }

    fn post_json(&self, path: &str, body: &str) -> String {
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        self.request(&req)
    }
}

fn json_body(resp: &str) -> &str {
    resp.split("\r\n\r\n").nth(1).unwrap_or(resp)
}

#[test]
fn app_serves_editor_generate_and_patch_endpoint() {
    let mut app = App::spawn();

    // `/` はエディタ
    let editor = app.get("/");
    assert!(editor.contains("200"), "editor response: {editor}");
    assert!(
        editor.contains("id=\"source\""),
        "editor must contain source textarea: {editor}"
    );
    assert!(editor.contains("/api/run"), "editor must post runs to /api/run");

    // `/generate` は従来の bundle 生成ページ
    let generate = app.get("/generate");
    assert!(generate.contains("200"), "generate response: {generate}");
    assert!(
        generate.contains("bundleFile"),
        "generate must contain form: {generate}"
    );

    // `/api/schema` はフィクスチャで起動済み
    let schema = app.get("/api/schema");
    assert!(schema.contains("\"loaded\":true"), "schema info: {schema}");

    // `/api/patch` (既存互換)
    let body = r#"{"bundle":{"graph":{"n1":{"class_type":"KSampler","inputs":{"seed":0}}},"params":[{"name":"seed","json_path":["n1","inputs","seed"],"json_paths":[["n1","inputs","seed"]]}]},"values":{"seed":777}}"#;
    let resp = app.post_json("/api/patch", body);
    assert!(resp.contains("200"), "patch response: {resp}");
    assert!(resp.contains("\"seed\":777"), "patched prompt must contain seed: {resp}");

    app.stop();
}

#[test]
fn app_check_compile_format_endpoints() {
    let mut app = App::spawn();

    // 正常系は診断ゼロ
    let body = format!(
        "{{\"source\":{}}}",
        serde_json::to_string(EXAMPLE_SOURCE).unwrap()
    );
    let resp = app.post_json("/api/check", &body);
    assert!(resp.contains("200"), "check response: {resp}");
    assert!(resp.contains("\"errors\":0"), "check must report 0 errors: {resp}");

    // 不正なノード名は診断 (コード + 行列つき) が返る
    let bad = r#"{"source":"use comfy.std as n\npub graph g() -> Image {\n    n.SaveImage(images = n.NoSuchNode(), filename_prefix = \"x\")\n}\n"}"#;
    let resp = app.post_json("/api/check", bad);
    assert!(resp.contains("200"), "bad check response: {resp}");
    let b = json_body(&resp);
    assert!(b.contains("\"code\":\"CCP0"), "diagnostic code expected: {b}");
    assert!(b.contains("\"line\":3"), "diagnostic line expected: {b}");
    assert!(b.contains("\"errors\":1") || b.contains("\"errors\":2") || b.contains("\"errors\":3"), "errors counted: {b}");

    // compile: prompt / workflow / bundle が出る
    let body = format!(
        "{{\"source\":{},\"workflow\":true,\"bundle\":true}}",
        serde_json::to_string(EXAMPLE_SOURCE).unwrap()
    );
    let resp = app.post_json("/api/compile", &body);
    assert!(resp.contains("200"), "compile response: {resp}");
    let b = json_body(&resp);
    assert!(b.contains("LoadImage"), "prompt must contain LoadImage: {b}");
    assert!(b.contains("ImageScaleBy"), "prompt must contain ImageScaleBy: {b}");
    assert!(b.contains("SaveImage"), "prompt must contain SaveImage: {b}");
    assert!(b.contains("widgets_values"), "workflow must contain widgets_values: {b}");
    assert!(b.contains("\"graphName\":\"classical_upscale\""), "graph name: {b}");

    // compile 失敗時は 400 + 診断
    let resp = app.post_json("/api/compile", bad);
    assert!(resp.contains("400"), "bad compile must be 400: {resp}");
    assert!(json_body(&resp).contains("\"diagnostics\""), "diagnostics on failure: {resp}");

    // format
    let messy = "{\"source\":\"pub graph g() -> Image {\\n    up\\n}\"}";
    let resp = app.post_json("/api/format", messy);
    assert!(resp.contains("200"), "format response: {resp}");
    assert!(json_body(&resp).contains("pub graph g"), "formatted source: {resp}");

    app.stop();
}

/// HTTP のみ (WS は切断する) のモック ComfyUI。
fn spawn_mock_comfyui() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock comfyui");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || loop {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
        // ヘッダ + Content-Length 分の本文まで読み切ってから応答する
        // (途中で応答するとクライアント側で接続切断エラーになる)
        let mut raw: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    raw.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&raw);
                    if let Some(he) = text.find("\r\n\r\n") {
                        let len: usize = text[..he]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if raw.len() >= he + 4 + len {
                            break;
                        }
                    }
                    if raw.len() > 1_000_000 {
                        break;
                    }
                }
            }
        }
        if raw.is_empty() {
            continue;
        }
        let req = String::from_utf8_lossy(&raw).into_owned();
        let first = req.lines().next().unwrap_or("");
        let (status, body) = if first.contains("/ws?") || first.contains("/ws ") {
            // WebSocket ハンドシェイクに応答せず切断 → クライアントはポーリングへ
            drop(stream);
            continue;
        } else if first.starts_with("POST /prompt") {
            (
                200,
                r#"{"prompt_id":"mock-prompt-1","number":0,"node_errors":{}}"#.to_owned(),
            )
        } else if first.starts_with("GET /view") {
            (200, "PNGDATA".to_owned())
        } else if first.starts_with("GET /history/") {
            (
                200,
                r#"{"mock-prompt-1":{"prompt":[0,"mock-prompt-1",{},"",[]],"outputs":{"save":{"images":[{"filename":"o_00001_.png","subfolder":"","type":"output"}]}},"status":{"status_str":"success","completed":true}}}"#.to_owned(),
            )
        } else {
            (404, "{}".to_owned())
        };
        let resp = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes());
    });
    format!("http://127.0.0.1:{port}")
}

/// JSON 文字列から `"key":"value"` の value を素朴に抜く (テスト用)。
fn extract_string(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = json.find(&needle)? + needle.len();
    let rest = &json[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_owned())
}

#[test]
fn app_run_posts_to_comfyui_and_collects_result() {
    let mut app = App::spawn();
    let comfy = spawn_mock_comfyui();

    let body = format!(
        "{{\"source\":{},\"server\":\"{}\",\"timeoutSecs\":30}}",
        serde_json::to_string(EXAMPLE_SOURCE).unwrap(),
        comfy
    );
    let resp = app.post_json("/api/run", &body);
    assert!(resp.contains("202"), "run must accept as job: {resp}");
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId in response");

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last = String::new();
    loop {
        assert!(Instant::now() < deadline, "job did not finish: {last}");
        last = app.get(&format!("/api/jobs/{job_id}"));
        if last.contains("\"status\":\"succeeded\"") {
            break;
        }
        assert!(
            !last.contains("\"status\":\"failed\""),
            "job failed: {last}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(
        last.contains("\"promptId\":\"mock-prompt-1\""),
        "prompt id from history: {last}"
    );
    assert!(
        last.contains("\"filename\":\"o_00001_.png\""),
        "output image collected: {last}"
    );

    // `/api/view` プロキシ経由で画像バイト列が返る (ComfyUI Origin 403 回避)
    let view = app.get(&format!(
        "/api/view?job={job_id}&filename=o_00001_.png&subfolder=&type=output"
    ));
    assert!(view.contains("200"), "view proxy response: {view}");
    assert!(view.contains("PNGDATA"), "view proxy body: {view}");
    assert!(
        last.contains("/api/view?job=") && last.contains("filename=o_00001_.png"),
        "view url must go through the comfyc-web proxy: {last}"
    );

    app.stop();
}

#[test]
fn app_samples_completion_and_node_detail_endpoints() {
    let mut app = App::spawn();

    // samples: 全サンプルが配信され、全てコンパイルできる
    let resp = app.get("/api/samples");
    assert!(resp.contains("200"), "samples response: {resp}");
    let body: serde_json::Value =
        serde_json::from_str(json_body(&resp)).expect("samples json");
    let samples = body["samples"].as_array().expect("samples array");
    assert!(samples.len() >= 4, "at least 4 samples expected: {samples:?}");
    let files: Vec<&str> = samples
        .iter()
        .map(|s| s["file"].as_str().unwrap_or(""))
        .collect();
    for expected in ["classical_upscale.chanpuru", "txt2img.chanpuru", "img2img.chanpuru", "helpers.chanpuru"] {
        assert!(files.contains(&expected), "{expected} in {files:?}");
    }
    for s in samples {
        let compile_body = serde_json::json!({
            "source": s["source"].as_str().unwrap(),
            "workflow": true,
            "bundle": true,
        })
        .to_string();
        let resp = app.post_json("/api/compile", &compile_body);
        assert!(
            resp.contains("200"),
            "sample {} must compile: {}",
            s["file"],
            resp
        );
    }

    // completion: `n.` の後にクラス名候補 (KSampler) が来る
    let src = "use comfy.std as n\npub graph g() { x = n.KS";
    let body = serde_json::json!({"source": src, "offset": src.len()}).to_string();
    let resp = app.post_json("/api/completion", &body);
    assert!(resp.contains("200"), "completion response: {resp}");
    let b = json_body(&resp);
    assert!(b.contains("\"label\":\"KSampler\""), "KSampler completion: {b}");
    assert!(b.contains("\"kind\":\"class\""), "class kind: {b}");

    // completion: 呼び出し内では引数名候補
    let src2 = "use comfy.std as n\npub graph g() { x = n.KSampler(";
    let body = serde_json::json!({"source": src2, "offset": src2.len()}).to_string();
    let resp = app.post_json("/api/completion", &body);
    assert!(resp.contains("200"), "arg completion response: {resp}");
    let b = json_body(&resp);
    assert!(b.contains("\"label\":\"sampler_name\""), "arg name completion: {b}");

    // node detail: 入力一覧が返る / 不明なクラスは 404
    let resp = app.get("/api/node?name=KSampler");
    assert!(resp.contains("200"), "node detail response: {resp}");
    assert!(json_body(&resp).contains("\"name\":\"KSampler\""), "detail: {resp}");
    assert!(json_body(&resp).contains("sampler_name"), "inputs listed: {resp}");
    let resp = app.get("/api/node?name=NoSuchNodeXyz");
    assert!(resp.contains("404"), "unknown node must be 404: {resp}");

    // library: 分類用メタデータ (category / provider) が全件返る
    let resp = app.get("/api/library");
    assert!(resp.contains("200"), "library response: {resp}");
    let b = json_body(&resp);
    assert!(b.contains("\"name\":\"KSampler\""), "library entry: {b}");
    assert!(b.contains("\"provider\":\"nodes\""), "KSampler provider: {b}");
    assert!(b.contains("\"category\":\"model/sampling\""), "KSampler category: {b}");

    app.stop();
}

#[test]
fn app_submit_endpoint_runs_prompt_without_browser_origin() {
    // generate ページの経路: 既成 prompt を /api/submit で投入し、
    // ジョブ完了までポーリングする (ブラウザ→ComfyUI 直叩きはしない)。
    let mut app = App::spawn();
    let comfy = spawn_mock_comfyui();

    let body = serde_json::json!({
        "prompt": {"1": {"class_type": "SaveImage", "inputs": {}}},
        "server": comfy,
        "timeoutSecs": 30,
    })
    .to_string();
    let resp = app.post_json("/api/submit", &body);
    assert!(resp.contains("202"), "submit must accept as job: {resp}");
    let job_id = extract_string(json_body(&resp), "jobId").expect("jobId in response");

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last = String::new();
    loop {
        assert!(Instant::now() < deadline, "job did not finish: {last}");
        last = app.get(&format!("/api/jobs/{job_id}"));
        if last.contains("\"status\":\"succeeded\"") {
            break;
        }
        assert!(!last.contains("\"status\":\"failed\""), "job failed: {last}");
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(last.contains("o_00001_.png"), "outputs collected: {last}");

    app.stop();
}

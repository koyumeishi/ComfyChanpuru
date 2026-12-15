use super::*;
use std::io::Write;
use std::net::TcpListener;

struct MockServer {
    base: String,
}

/// (メソッド, パス接頭辞, ステータス, 本体) の列に順に応答するサーバを立てる。
fn serve(routes: Vec<(&'static str, &'static str, u16, String)>) -> MockServer {
    serve_inner(routes, None)
}

/// 受信リクエスト全文を記録するモック (ヘッダ検証用)。
fn serve_capture(
    routes: Vec<(&'static str, &'static str, u16, String)>,
    capture: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
) -> MockServer {
    serve_inner(routes, Some(capture))
}

fn serve_inner(
    routes: Vec<(&'static str, &'static str, u16, String)>,
    capture: Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>,
) -> MockServer {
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
                        let header_end =
                            req.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);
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
            if let Some(capture) = &capture {
                capture.lock().unwrap().push(req_text.clone());
            }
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
            assert_eq!(
                v["node_errors"]["1"]["errors"][0]["type"],
                "value_not_in_list"
            );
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
        assert!(
            req.contains("filename=\"my pic.png\""),
            "multipart filename: {req}"
        );
        assert!(req.contains("name=\"type\""), "type field: {req}");
        assert!(req.contains("input"), "type=input: {req}");
        assert!(req.contains("PNGDATA"), "image bytes: {req}");
        respond(
            &mut stream,
            200,
            r#"{"name":"my pic.png","subfolder":"","type":"input"}"#,
        );
    });
    let client = Client::with_client_id(format!("http://127.0.0.1:{port}"), "test-client");
    let v = client
        .upload_image("my pic.png", b"PNGDATA", "", true)
        .expect("upload");
    assert_eq!(v["name"], "my pic.png");
    assert_eq!(sanitize_upload_filename("a/b\\evil\".png"), "evil.png");
    assert_eq!(sanitize_upload_filename(".."), "upload.png");
}

#[test]
fn apply_params_patches_all_usage_paths() {
    let recipe = json!({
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
    let prompt = apply_params(&recipe, &values).expect("apply");
    assert_eq!(prompt["n1"]["inputs"]["seed"], 42);
    assert_eq!(prompt["n2"]["inputs"]["seed"], 42);
    // 値が無い param は既定値のまま
    assert_eq!(prompt["n1"]["inputs"]["steps"], 20);
}

#[test]
fn apply_params_selects_toggle_variant_graph() {
    // bool トグル: 値でバリアントグラフを選び、その params でパッチする。
    // 既定 (true) はトップレベルグラフ、false は variants[0]。
    let recipe = json!({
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
    let prompt = apply_params(&recipe, &values).expect("apply");
    assert_eq!(prompt["n1"]["inputs"]["steps"], 33);
    assert_eq!(prompt["n1"]["inputs"]["seed"], 7);
    assert_eq!(prompt["n1"]["inputs"]["extra_param"], "y");

    // トグルON (明示): 既定グラフ。
    let values: serde_json::Map<String, Value> =
        serde_json::from_value(json!({"hires": true, "seed": 7})).unwrap();
    let prompt = apply_params(&recipe, &values).expect("apply");
    assert_eq!(prompt["n1"]["inputs"]["steps"], 20);

    // トグル値なし: param 既定値 (true) で既定グラフ。
    let values: serde_json::Map<String, Value> =
        serde_json::from_value(json!({"seed": 7})).unwrap();
    let prompt = apply_params(&recipe, &values).expect("apply");
    assert_eq!(prompt["n1"]["inputs"]["steps"], 20);
}

#[test]
fn apply_params_inserts_missing_input_key() {
    // 既定値なしの宣言パラメータ (prompt: str) は emit 時に inputs から
    // 省略される。patch は欠落キーを挿入できなければならない。
    let recipe = json!({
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
    let prompt = apply_params(&recipe, &values).expect("apply");
    assert_eq!(prompt["n1"]["inputs"]["text"], "a cute cat");
    assert_eq!(prompt["n2"]["inputs"]["seed"], 42);
}

#[test]
fn apply_params_rejects_malformed_recipe() {
    let values = serde_json::Map::new();
    assert!(apply_params(&json!({}), &values).is_err());
    assert!(apply_params(&json!({"graph": {}}), &values).is_err());
}

#[test]
fn apply_params_converts_checkbox_and_list_widget_values() {
    // 08-generate-widgets.md §3: checkbox の bool は bool-enum の on/off
    // 文字列へ、list の配列は {"__value__": [...]} へ変換して patch する。
    let recipe = json!({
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
    let prompt = apply_params(&recipe, &values).expect("apply");
    assert_eq!(prompt["n1"]["inputs"]["enable_preview"], "enable");
    assert_eq!(
        prompt["n2"]["inputs"]["items"],
        json!({ "__value__": ["#ff0000", "#00ff00"] })
    );
    // 値が既に {"__value__": ...} 形式でも二重に包まない。
    let values2: serde_json::Map<String, Value> =
        serde_json::from_value(json!({"palette": {"__value__": [1, 2]}})).unwrap();
    let prompt2 = apply_params(&recipe, &values2).expect("apply");
    assert_eq!(
        prompt2["n2"]["inputs"]["items"],
        json!({ "__value__": [1, 2] })
    );
}

#[test]
fn apply_params_converts_color_format_from_descriptor() {
    // `.to_str(fmt = ...)` の指定は descriptor の format に記録され、
    // apply_params が正規化 hex をその形式へ変換する (推定ではない)。
    let recipe = json!({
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
    let prompt = apply_params(&recipe, &values).expect("apply");
    assert_eq!(prompt["n1"]["inputs"]["color"], "0x00ff00");
    assert_eq!(prompt["n2"]["inputs"]["color"], "hsv(0, 100%, 100%)");
    // `.to_int(fmt = "rgba32")` は数値 JSON として出力される。
    assert_eq!(prompt["n3"]["inputs"]["color"], 16711935);
    // 解釈できない色値はエラーにする
    let bad: serde_json::Map<String, Value> =
        serde_json::from_value(json!({"tint0x": "banana"})).unwrap();
    assert!(apply_params(&recipe, &bad).is_err());
}

#[test]
fn apply_params_keeps_custom_widget_conversions_by_kind() {
    // 10-custom-widgets.md §3.1/§7: plugin の値は宣言型の recipe レベルの値であり、
    // descriptor の widget が "custom" でも変換は kind で行われる
    // (list の __value__ ラップ、color の形式変換、bool-enum の on/off)。
    let recipe = json!({
        "graph": {
            "n1": {"class_type": "ListNode", "inputs": {"items": {"__value__": []}}},
            "n2": {"class_type": "TextNode", "inputs": {"color": "#000000"}},
            "n3": {"class_type": "BoolEnumNode", "inputs": {"enable_preview": "disable"}}
        },
        "params": [
            {"name": "curve", "json_path": ["n1", "inputs", "items"],
             "json_paths": [["n1", "inputs", "items"]],
             "type": {"kind": "list", "widget": "custom", "plugin": "xy-curve", "options": {"width": 220}}},
            {"name": "tint", "json_path": ["n2", "inputs", "color"],
             "json_paths": [["n2", "inputs", "color"]],
             "type": {"kind": "color", "widget": "custom", "plugin": "x-color", "options": {}, "format": "0x"}},
            {"name": "preview", "json_path": ["n3", "inputs", "enable_preview"],
             "json_paths": [["n3", "inputs", "enable_preview"]],
             "type": {"kind": "bool", "widget": "custom", "plugin": "x-toggle", "options": {}, "on": "enable", "off": "disable"}}
        ]
    });
    let values: serde_json::Map<String, Value> = serde_json::from_value(json!({
        "curve": [0.0, 0.5, 1.0],
        "tint": "#00ff00",
        "preview": true
    }))
    .unwrap();
    let prompt = apply_params(&recipe, &values).expect("apply");
    assert_eq!(
        prompt["n1"]["inputs"]["items"],
        json!({ "__value__": [0.0, 0.5, 1.0] })
    );
    assert_eq!(prompt["n2"]["inputs"]["color"], "0x00ff00");
    assert_eq!(prompt["n3"]["inputs"]["enable_preview"], "enable");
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

    let ev =
        parse_progress_message(r#"{"type":"executing","data":{"node":null,"prompt_id":"p1"}}"#)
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
                let header_end = req.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);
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
    let client = Client::with_client_id(format!("http://127.0.0.1:{port}"), "test-client");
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
        events.iter().any(|e| matches!(
            e,
            ProgressEvent::Progress {
                value: 1,
                max: 4,
                ..
            }
        )),
        "progress event expected, got: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ProgressEvent::ExecutionSuccess { .. })),
        "execution_success event expected, got: {events:?}"
    );
}

#[test]
fn custom_headers_are_sent_on_submit() {
    let capture = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let server = serve_capture(
        vec![(
            "POST",
            "/prompt",
            200,
            r#"{"prompt_id":"test-1","number":0,"node_errors":{}}"#.to_owned(),
        )],
        capture.clone(),
    );
    let client = Client::new_with_headers(
        server.base,
        vec![
            ("Authorization".to_owned(), "Bearer secret-token".to_owned()),
            ("X-Api-Key".to_owned(), "key-1".to_owned()),
        ],
    );
    let id = client
        .submit_prompt(&json!({"1": {"class_type": "SaveImage", "inputs": {}}}))
        .expect("submit");
    assert_eq!(id, "test-1");
    let requests = capture.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let lowered = requests[0].to_ascii_lowercase();
    assert!(
        lowered.contains("authorization: bearer secret-token"),
        "authorization header sent: {}",
        requests[0]
    );
    assert!(
        lowered.contains("x-api-key: key-1"),
        "x-api-key sent: {}",
        requests[0]
    );
}

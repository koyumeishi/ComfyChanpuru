//! `comfyc nodes sync` の統合テスト。
//! std の TcpListener で一時HTTPサーバを立て、実バイナリから取得させる。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const SCHEMA_JSON: &str = r#"{
  "KSampler": {
    "input": { "required": {
      "seed": ["INT", {"default": 0, "min": 0, "max": 1000000000000000, "control_after_generate": true}],
      "steps": ["INT", {"default": 20, "min": 1, "max": 10000}]
    }},
    "output": ["LATENT"],
    "output_name": ["LATENT"]
  },
  "SaveImage": {
    "input": { "required": { "images": ["IMAGE", {}] } },
    "output": [],
    "output_name": [],
    "output_node": true
  }
}"#;

/// 1リクエストだけに応答するサーバを立て、ベースURLを返す。
fn serve_once(body: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let port = listener.local_addr().expect("local addr").port();
    let body = body.to_owned();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut req: Vec<u8> = Vec::new();
            let mut tmp = [0u8; 1024];
            loop {
                match stream.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        req.extend_from_slice(&tmp[..n]);
                        if req.windows(4).any(|w| w == b"\r\n\r\n") || req.len() > 65536 {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("comfyc-sync-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn run_comfyc(args: &[String]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_comfyc"))
        .args(args)
        .output()
        .expect("run comfyc binary");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn sync_args(server: &str, out: &Path) -> Vec<String> {
    vec![
        "nodes".to_owned(),
        "sync".to_owned(),
        "--server".to_owned(),
        server.to_owned(),
        "--out".to_owned(),
        out.display().to_string(),
    ]
}

#[test]
fn sync_fetches_and_second_run_is_unchanged() {
    let dir = test_dir("ok");
    let out = dir.join("comfyui.object_info.json");

    let server = serve_once(SCHEMA_JSON);
    let (code, stdout, stderr) = run_comfyc(&sync_args(&server, &out));
    assert_eq!(code, 0, "stdout={stdout} stderr={stderr}");
    assert!(stdout.contains("2 node classes"), "stdout={stdout}");
    let saved = std::fs::read_to_string(&out).expect("schema file must be written");
    assert!(saved.contains("KSampler"), "saved schema:\n{saved}");

    let server = serve_once(SCHEMA_JSON);
    let (code, stdout, stderr) = run_comfyc(&sync_args(&server, &out));
    assert_eq!(code, 0, "stdout={stdout} stderr={stderr}");
    assert!(stdout.contains("unchanged"), "stdout={stdout}");
}

#[test]
fn sync_server_down_exits_two() {
    let dir = test_dir("down");
    let out = dir.join("comfyui.object_info.json");
    // ポート1は通常未使用で接続拒否になる
    let (code, _stdout, stderr) =
        run_comfyc(&sync_args("http://127.0.0.1:1", &out));
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("failed to fetch"), "stderr={stderr}");
}

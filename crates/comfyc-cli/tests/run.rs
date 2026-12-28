//! `comfyc run` の統合テスト (モック ComfyUI サーバで実行フローを検証する)。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const SCHEMA_JSON: &str = r#"{
  "CheckpointLoaderSimple": {
    "input": { "required": { "ckpt_name": ["COMBO", {"options": ["v1-5-pruned-emaonly.safetensors"]}] } },
    "output": ["MODEL", "CLIP", "VAE"],
    "output_name": ["MODEL", "CLIP", "VAE"]
  },
  "CLIPTextEncode": {
    "input": { "required": {
      "text": ["STRING", {"multiline": true, "default": ""}],
      "clip": ["CLIP", {}]
    }},
    "output": ["CONDITIONING"],
    "output_name": ["CONDITIONING"]
  },
  "EmptyLatentImage": {
    "input": { "required": {
      "width": ["INT", {"default": 512, "min": 16, "max": 16384}],
      "height": ["INT", {"default": 512, "min": 16, "max": 16384}],
      "batch_size": ["INT", {"default": 1, "min": 1, "max": 4096}]
    }},
    "output": ["LATENT"],
    "output_name": ["LATENT"]
  },
  "KSampler": {
    "input": { "required": {
      "model": ["MODEL", {}],
      "seed": ["INT", {"default": 0, "min": 0, "max": 1000000000000000, "control_after_generate": true}],
      "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
      "cfg": ["FLOAT", {"default": 8.0, "min": 0.0, "max": 100.0, "step": 0.1}],
      "sampler_name": [["euler", "heun", "dpmpp_2m"]],
      "scheduler": ["COMBO", {"options": ["normal", "karras"]}],
      "denoise": ["FLOAT", {"default": 1.0, "min": 0.0, "max": 1.0, "step": 0.01}],
      "positive": ["CONDITIONING", {}],
      "negative": ["CONDITIONING", {}],
      "latent_image": ["LATENT", {}]
    }},
    "output": ["LATENT"],
    "output_name": ["LATENT"]
  },
  "VAEDecode": {
    "input": { "required": {
      "samples": ["LATENT", {}],
      "vae": ["VAE", {}]
    }},
    "output": ["IMAGE"],
    "output_name": ["IMAGE"]
  },
  "SaveImage": {
    "input": {
      "required": { "images": ["IMAGE", {}] },
      "optional": { "filename_prefix": ["STRING", {"default": "ComfyUI"}] }
    },
    "output": [],
    "output_name": [],
    "output_node": true
  }
}"#;

const SOURCE: &str = r#"use comfy.nodes as n;

pub graph txt2img() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = "a cat", clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = 42,
        steps = 20,
        cfg = 8.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "out");
    image
}
"#;

fn serve(routes: Vec<(&'static str, &'static str, String)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut idx = 0;
        while idx < routes.len() {
            let (method, prefix, body) = &routes[idx];
            let (mut stream, _) = match listener.accept() {
                Ok(conn) => conn,
                Err(_) => continue,
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let mut req: Vec<u8> = Vec::new();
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
            if req_text.is_empty() {
                continue;
            }
            let first_line = req_text.lines().next().unwrap_or("");
            // WS ハンドシェイク試行は410で退け、ルートとしては消費しない
            if first_line.contains("/ws?") {
                let _ = stream.write_all(
                    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                continue;
            }
            assert!(
                first_line.starts_with(*method) && first_line.contains(*prefix),
                "expected {method} {prefix}, got: {first_line}"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            idx += 1;
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("comfyc-run-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).expect("write file");
    path
}

#[test]
fn run_compiles_submits_and_downloads() {
    let dir = test_dir("ok");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(&dir, "txt2img.chanpuru", SOURCE);
    let out_dir = dir.join("out");

    let server = serve(vec![
        (
            "POST",
            "/prompt",
            r#"{"prompt_id":"run-1","number":0,"node_errors":{}}"#.to_owned(),
        ),
        (
            "GET",
            "/history/run-1",
            r#"{"run-1":{"prompt":[],"outputs":{"save":{"images":[{"filename":"out_00001_.png","subfolder":"","type":"output"}]}},"status":{"status_str":"success","completed":true}}}"#.to_owned(),
        ),
        ("GET", "/view", "PNGDATA".to_owned()),
    ]);

    let out = Command::new(env!("CARGO_BIN_EXE_comfyc"))
        .args([
            "run",
            &source.display().to_string(),
            "--server",
            &server,
            "--schema",
            &schema.display().to_string(),
            "--out-dir",
            &out_dir.display().to_string(),
            "--timeout",
            "30",
        ])
        .output()
        .expect("run comfyc");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout={stdout} stderr={stderr}"
    );
    assert!(stdout.contains("prompt_id: run-1"), "stdout={stdout}");

    let saved = out_dir.join("out_00001_.png");
    assert!(saved.exists(), "downloaded file must exist");
    assert_eq!(std::fs::read(&saved).unwrap(), b"PNGDATA");
}

/// 送信された POST /prompt の本文を記録するモックサーバ。
fn serve_capture_prompt() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let port = listener.local_addr().unwrap().port();
    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured2 = captured.clone();
    std::thread::spawn(move || {
        for _ in 0..8 {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let mut req: Vec<u8> = Vec::new();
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
            let first_line = req_text.lines().next().unwrap_or("");
            if first_line.contains("/ws?") {
                let _ = stream.write_all(
                    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                continue;
            }
            if first_line.starts_with("POST /prompt") {
                if let Some(body) = req_text.split("\r\n\r\n").nth(1) {
                    captured2.lock().unwrap().push(body.to_owned());
                }
                let body = r#"{"prompt_id":"run-set","number":0,"node_errors":{}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(), body
                );
                let _ = stream.write_all(resp.as_bytes());
            } else if first_line.starts_with("GET /history/") {
                let body = r#"{"run-set":{"prompt":[],"outputs":{"save":{"images":[{"filename":"out_00001_.png","subfolder":"","type":"output"}]}},"status":{"status_str":"success","completed":true}}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(), body
                );
                let _ = stream.write_all(resp.as_bytes());
            } else {
                let resp =
                    "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nPNGDATA";
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    (format!("http://127.0.0.1:{port}"), captured)
}

#[test]
fn run_set_and_values_recompile_with_given_inputs() {
    let dir = test_dir("set-values");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let src = SOURCE
        .replace(
            "pub graph txt2img() -> Image",
            "pub graph txt2img(prompt: str = \"a cat\", seed: seed = random) -> Image",
        )
        .replace("text = \"a cat\"", "text = prompt")
        .replace("seed = 42", "seed = seed");
    let source = write(&dir, "txt2img.chanpuru", &src);
    let values_file = write(&dir, "inputs.values.json", r#"{"prompt": "from file"}"#);
    let out_dir = dir.join("out");
    let (server, captured) = serve_capture_prompt();

    let out = Command::new(env!("CARGO_BIN_EXE_comfyc"))
        .args([
            "run",
            &source.display().to_string(),
            "--server",
            &server,
            "--schema",
            &schema.display().to_string(),
            "--out-dir",
            &out_dir.display().to_string(),
            "--values",
            &values_file.display().to_string(),
            "--set",
            "prompt=from --set",
            "--set",
            "seed=12345",
            "--timeout",
            "30",
        ])
        .output()
        .expect("run comfyc");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout={stdout} stderr={stderr}"
    );
    let bodies = captured.lock().unwrap();
    let posted = bodies.first().expect("POST /prompt captured");
    assert!(
        posted.contains("from --set"),
        "prompt substituted: {posted}"
    );
    assert!(
        posted.contains("\"seed\":12345"),
        "seed substituted: {posted}"
    );
}

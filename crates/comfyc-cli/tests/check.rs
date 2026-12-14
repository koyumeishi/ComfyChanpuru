//! `comfyc check` の統合テスト (バイナリを実際に起動する)。

use std::path::{Path, PathBuf};
use std::process::Command;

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

const VALID_SOURCE: &str = r#"use comfy.nodes as n;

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

fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("comfyc-cli-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).expect("write file");
    path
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

#[test]
fn check_valid_source_exits_zero() {
    let dir = test_dir("valid");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(&dir, "txt2img.chanpuru", VALID_SOURCE);
    let (code, stdout, stderr) = run_comfyc(&[
        "check".to_owned(),
        source.display().to_string(),
        "--schema".to_owned(),
        schema.display().to_string(),
    ]);
    assert_eq!(code, 0, "stdout={stdout} stderr={stderr}");
    assert!(stdout.contains("ok"), "stdout={stdout}");
}

#[test]
fn check_range_error_exits_one_and_shows_ccp0307() {
    let dir = test_dir("range");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let bad = VALID_SOURCE.replace("steps = 20", "steps = 0");
    let source = write(&dir, "bad.chanpuru", &bad);
    let (code, _stdout, stderr) = run_comfyc(&[
        "check".to_owned(),
        source.display().to_string(),
        "--schema".to_owned(),
        schema.display().to_string(),
    ]);
    assert_eq!(code, 1, "stderr={stderr}");
    assert!(stderr.contains("CCP0307"), "stderr={stderr}");
    // 位置表示 (行番号) が描画されること
    assert!(stderr.contains("bad.chanpuru"), "stderr={stderr}");
}

#[test]
fn check_format_json_emits_machine_readable_diagnostics() {
    let dir = test_dir("jsonfmt");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    // 正常系: 空の diagnostics を持つ JSON が stdout に出て exit 0。
    let source = write(&dir, "txt2img.chanpuru", VALID_SOURCE);
    let (code, stdout, stderr) = run_comfyc(&[
        "check".to_owned(),
        source.display().to_string(),
        "--schema".to_owned(),
        schema.display().to_string(),
        "--format".to_owned(),
        "json".to_owned(),
    ]);
    assert_eq!(code, 0, "stdout={stdout} stderr={stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("stdout must be JSON");
    assert_eq!(v["errors"], 0, "stdout={stdout}");
    assert_eq!(v["diagnostics"].as_array().map(|a| a.len()), Some(0));

    // エラー系: CCP0307 が構造化されて入り exit 1。テキスト描画は stderr に出ない。
    let bad = VALID_SOURCE.replace("steps = 20", "steps = 0");
    let source = write(&dir, "bad.chanpuru", &bad);
    let (code, stdout, stderr) = run_comfyc(&[
        "check".to_owned(),
        source.display().to_string(),
        "--schema".to_owned(),
        schema.display().to_string(),
        "--format".to_owned(),
        "json".to_owned(),
    ]);
    assert_eq!(code, 1, "stdout={stdout} stderr={stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("stdout must be JSON");
    assert_eq!(v["errors"], 1, "stdout={stdout}");
    let d = &v["diagnostics"][0];
    assert_eq!(d["code"], "CCP0307", "stdout={stdout}");
    assert_eq!(d["severity"], "error");
    assert!(d["span"]["start"].as_u64().is_some());
    assert!(
        !stderr.contains("CCP0307"),
        "stderr must stay clean: {stderr}"
    );

    // 未知の形式は usage エラー (exit 2)。
    let (code, _stdout, _stderr) = run_comfyc(&[
        "check".to_owned(),
        source.display().to_string(),
        "--format".to_owned(),
        "yaml".to_owned(),
    ]);
    assert_eq!(code, 2);
}

#[test]
fn check_empty_schema_exits_two_with_ccp0501() {
    // ノードを含まない JSON は「型なしスキーマ」として通さず CCP0501 で落とす。
    let dir = test_dir("emptyschema");
    let schema = write(&dir, "empty.json", "{}");
    let source = write(&dir, "txt2img.chanpuru", VALID_SOURCE);
    let (code, _stdout, stderr) = run_comfyc(&[
        "check".to_owned(),
        source.display().to_string(),
        "--schema".to_owned(),
        schema.display().to_string(),
    ]);
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("CCP0501"), "stderr={stderr}");
    assert!(stderr.contains("no node classes"), "stderr={stderr}");
}

#[test]
fn check_missing_schema_exits_two_with_ccp0501() {
    let dir = test_dir("noschema");
    let source = write(&dir, "txt2img.chanpuru", VALID_SOURCE);
    let missing = dir.join("does-not-exist.json");
    let (code, _stdout, stderr) = run_comfyc(&[
        "check".to_owned(),
        source.display().to_string(),
        "--schema".to_owned(),
        missing.display().to_string(),
    ]);
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("CCP0501"), "stderr={stderr}");
}

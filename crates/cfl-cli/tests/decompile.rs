//! `cfl decompile` の統合テスト (バイナリを実際に起動する)。

use std::path::{Path, PathBuf};
use std::process::Command;

const SCHEMA_JSON: &str = r#"{
  "CheckpointLoaderSimple": {
    "input": { "required": { "ckpt_name": ["COMBO", {"options": ["v1-5-pruned-emaonly.safetensors"]}] } },
    "output": ["MODEL", "CLIP", "VAE"],
    "output_name": ["MODEL", "CLIP", "VAE"]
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

const PROMPT_JSON: &str = r#"{
  "1": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "v1-5-pruned-emaonly.safetensors"}},
  "4": {"class_type": "EmptyLatentImage", "inputs": {"width": 512, "height": 512, "batch_size": 1}},
  "3": {"class_type": "VAEDecode", "inputs": {"samples": ["4", 0], "vae": ["1", 2]}},
  "2": {"class_type": "SaveImage", "inputs": {"images": ["3", 0], "filename_prefix": "out"}}
}"#;

const VALID_SOURCE: &str = r##"
use comfy.std as n

pub graph txt2img() -> Image {
    ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "out")
    image
}
"##;

fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cfl-decompile-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).expect("write file");
    path
}

fn run_cfl(args: &[String]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_cfl"))
        .args(args)
        .output()
        .expect("run cfl binary");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn decompile_prompt_json_to_cfl() {
    let dir = test_dir("prompt");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let prompt = write(&dir, "graph.prompt.json", PROMPT_JSON);
    let (code, stdout, stderr) = run_cfl(&[
        "decompile".to_owned(),
        prompt.display().to_string(),
        "--schema".to_owned(),
        schema.display().to_string(),
    ]);
    assert_eq!(code, 0, "stdout={stdout} stderr={stderr}");
    let cfl_path = dir.join("graph.prompt.cfl");
    assert!(cfl_path.exists(), "decompiled .cfl must exist");
    let src = std::fs::read_to_string(&cfl_path).unwrap();
    assert!(src.contains("pub graph workflow()"), "src:\n{src}");
    assert!(src.contains("n.CheckpointLoaderSimple"), "src:\n{src}");
    assert!(src.contains("ckpt.vae"), "src:\n{src}");
    assert!(src.contains("n.SaveImage"), "src:\n{src}");
}

#[test]
fn decompile_compiled_workflow_json_e2e() {
    let dir = test_dir("workflow");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(&dir, "txt2img.cfl", VALID_SOURCE);

    // compile --workflow で workflow.json を作る
    let (code, _o, e) = run_cfl(&[
        "compile".to_owned(),
        source.display().to_string(),
        "--schema".to_owned(),
        schema.display().to_string(),
        "--workflow".to_owned(),
    ]);
    assert_eq!(code, 0, "stderr={e}");
    let workflow = dir.join("txt2img.workflow.json");
    assert!(workflow.exists());

    // decompile して戻す
    let (code, _o, e) = run_cfl(&[
        "decompile".to_owned(),
        workflow.display().to_string(),
        "--schema".to_owned(),
        schema.display().to_string(),
        "--out".to_owned(),
        dir.join("back.cfl").display().to_string(),
    ]);
    assert_eq!(code, 0, "stderr={e}");
    let src = std::fs::read_to_string(dir.join("back.cfl")).unwrap();
    assert!(src.contains("ckpt_name = \"v1-5-pruned-emaonly.safetensors\""), "src:\n{src}");
    assert!(src.contains("n.SaveImage"), "src:\n{src}");
}

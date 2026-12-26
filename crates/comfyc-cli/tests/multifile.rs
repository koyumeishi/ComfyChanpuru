//! `comfyc` の複数ファイル (モジュール / 共有ライブラリ) 統合テスト
//! (バイナリを実際に起動する)。仕様は `docs/en/reference/language.md` §11。

use std::path::{Path, PathBuf};
use std::process::Command;

const SCHEMA_JSON: &str = r#"{
  "LoadImage": {
    "input": { "required": { "image": [["test.png"]] } },
    "output": ["IMAGE", "MASK"],
    "output_name": ["IMAGE", "MASK"]
  },
  "ImageScaleBy": {
    "input": { "required": {
      "image": ["IMAGE", {}],
      "upscale_method": [["nearest-exact", "bilinear"]],
      "scale_by": ["FLOAT", {"default": 1.0, "min": 0.01, "max": 8.0, "step": 0.01}]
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

fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("comfyc-multifile-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write(dir: &Path, rel: &str, content: &str) -> PathBuf {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent dirs");
    }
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

fn args_of(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_owned()).collect()
}

const IMAGE_OPS: &str = r#"use comfy.nodes as n;

fn scale_nearest(img: Image, factor: float) -> Image {
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = factor)
}

pub fn scale_by(img: Image, factor: float) -> Image {
    scale_nearest(img = img, factor = factor)
}

pub fn load_scaled(path: DynamicEnum, factor: float) -> Image {
    let img = n.LoadImage(image = path);
    scale_nearest(img = img.image, factor = factor)
}
"#;

const PIPELINE: &str = r#"use comfy.nodes as n;
use image_ops as ops;

pub fn upscale_file(path: DynamicEnum, factor: float) -> Image {
    let img = ops.load_scaled(path = path, factor = factor);
    ops.scale_by(img = img, factor = 1.5)
}

pub graph file_thumbnail(path: DynamicEnum, factor: float = 0.5) -> Image {
    let img = ops.load_scaled(path = path, factor = factor);
    n.SaveImage(images = img, filename_prefix = "thumbnail");
    img
}
"#;

const APP: &str = r#"use comfy.nodes as n;
use image_ops as ops;
use pipeline as pipe;

pub graph app(path: DynamicEnum = "test.png", factor: float = 2.0) -> Image {
    let up = pipe.upscale_file(path = path, factor = factor);
    let up = ops.scale_by(img = up, factor = 1.25);
    n.SaveImage(images = up, filename_prefix = "multi");
    up
}
"#;

/// 推移依存 (app → pipeline → image_ops) を含むプロジェクト一式を書く。
fn write_project(dir: &Path) -> PathBuf {
    write(dir, "image_ops.chanpuru", IMAGE_OPS);
    write(dir, "pipeline.chanpuru", PIPELINE);
    write(dir, "app.chanpuru", APP)
}

#[test]
fn compile_multifile_transitive_embeds_modules() {
    let dir = test_dir("compile");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let entry = write_project(&dir);
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "compile",
        entry.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
        "--out-dir",
        out_dir.to_str().unwrap(),
        "--workflow",
        "--recipe",
    ]));
    assert_eq!(code, 0, "stderr={stderr}");

    let prompt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("app.prompt.json")).unwrap())
            .unwrap();
    let obj = prompt.as_object().expect("prompt object");
    let classes: Vec<&str> = obj
        .values()
        .filter_map(|n| n["class_type"].as_str())
        .collect();
    assert!(classes.contains(&"LoadImage"), "{classes:?}");
    // load_scaled + upscale_file の scale_by + app の scale_by = 3 回の拡大。
    assert_eq!(
        classes.iter().filter(|c| **c == "ImageScaleBy").count(),
        3,
        "{classes:?}"
    );
    assert!(classes.contains(&"SaveImage"), "{classes:?}");
    // ノード id はエントリの graph 名基準 (リネームが漏れないこと)。
    for id in obj.keys() {
        assert!(
            id.starts_with("app/"),
            "node id {id} must start with entry graph name"
        );
    }

    // recipe: 依存モジュールが相対パス付きで同梱される。
    let recipe: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("app.recipe.json")).unwrap())
            .unwrap();
    let modules = recipe["source"]["modules"]
        .as_array()
        .expect("source.modules");
    let paths: Vec<&str> = modules.iter().filter_map(|m| m["path"].as_str()).collect();
    assert!(paths.contains(&"image_ops.chanpuru"), "{paths:?}");
    assert!(paths.contains(&"pipeline.chanpuru"), "{paths:?}");
    let image_ops_text = modules
        .iter()
        .find(|m| m["path"] == "image_ops.chanpuru")
        .and_then(|m| m["text"].as_str())
        .expect("image_ops text");
    assert_eq!(image_ops_text, IMAGE_OPS);
    // エントリの params は従来どおり recipe に載る。
    let params = recipe["params"].as_array().expect("params");
    let names: Vec<&str> = params.iter().filter_map(|p| p["name"].as_str()).collect();
    assert_eq!(names, ["path", "factor"]);

    // workflow の extra にもモジュールが入る。
    let workflow: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("app.workflow.json")).unwrap())
            .unwrap();
    let wmodules = workflow["extra"]["comfyc"]["source"]["modules"]
        .as_array()
        .expect("workflow source.modules");
    assert_eq!(wmodules.len(), 2);
}

#[test]
fn extract_restores_tree_and_recompiles() {
    let dir = test_dir("extract");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let entry = write_project(&dir);
    let out_dir = dir.join("out");
    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "compile",
        entry.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
        "--out-dir",
        out_dir.to_str().unwrap(),
        "--recipe",
    ]));
    assert_eq!(code, 0, "stderr={stderr}");

    let restored_entry = dir.join("restored/app.chanpuru");
    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "extract",
        out_dir.join("app.recipe.json").to_str().unwrap(),
        "--out",
        restored_entry.to_str().unwrap(),
    ]));
    assert_eq!(code, 0, "stderr={stderr}");
    assert_eq!(std::fs::read_to_string(&restored_entry).unwrap(), APP);
    assert_eq!(
        std::fs::read_to_string(dir.join("restored/image_ops.chanpuru")).unwrap(),
        IMAGE_OPS
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("restored/pipeline.chanpuru")).unwrap(),
        PIPELINE
    );

    // 復元ツリーはそのままコンパイルできる。
    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "compile",
        restored_entry.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
        "--out-dir",
        dir.join("out2").to_str().unwrap(),
    ]));
    assert_eq!(code, 0, "recompile stderr={stderr}");
}

#[test]
fn check_private_access_is_ccp0205() {
    let dir = test_dir("private");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    write(&dir, "lib.chanpuru", IMAGE_OPS);
    let entry = write(
        &dir,
        "app.chanpuru",
        "use comfy.nodes as n;\nuse lib as lib;\npub graph app(path: DynamicEnum = \"test.png\") -> Image {\n    let img = n.LoadImage(image = path);\n    let s = lib.scale_nearest(img = img.image, factor = 2.0);\n    n.SaveImage(images = s, filename_prefix = \"x\");\n    s\n}\n",
    );
    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "check",
        entry.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
    ]));
    assert_eq!(code, 1, "stderr={stderr}");
    assert!(stderr.contains("CCP0205"), "stderr={stderr}");
    assert!(stderr.contains("pub"), "stderr={stderr}");
}

#[test]
fn check_missing_module_is_ccp0204() {
    let dir = test_dir("missing");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let entry = write(
        &dir,
        "app.chanpuru",
        "use comfy.nodes as n;\nuse nope as nope;\npub graph app() -> Image {\n    n.LoadImage(image = \"test.png\")\n}\n",
    );
    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "check",
        entry.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
    ]));
    assert_eq!(code, 1, "stderr={stderr}");
    assert!(stderr.contains("CCP0204"), "stderr={stderr}");
    assert!(stderr.contains("nope"), "stderr={stderr}");
}

#[test]
fn lib_path_flag_resolves_shared_library() {
    let dir = test_dir("libpath");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let lib_root = dir.join("shared");
    write(
        &lib_root,
        "prompt_ops.chanpuru",
        "pub fn quality_prompt(base: str) -> str {\n    base + \", high quality\"\n}\n",
    );
    let entry = write(
        &dir,
        "app.chanpuru",
        "use comfy.nodes as n;\nuse prompt_ops as p;\npub graph app() -> Image {\n    let img = n.LoadImage(image = \"test.png\");\n    let up = n.ImageScaleBy(image = img.image, upscale_method = \"nearest-exact\", scale_by = 2.0);\n    n.SaveImage(images = up, filename_prefix = p.quality_prompt(base = \"x\"));\n    up\n}\n",
    );
    // --lib-path 無しでは解決できない。
    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "check",
        entry.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
    ]));
    assert_eq!(code, 1, "stderr={stderr}");
    assert!(stderr.contains("CCP0204"), "stderr={stderr}");

    // --lib-path を付けると解決する。
    let (code, stdout, stderr) = run_comfyc(&args_of(&[
        "check",
        entry.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
        "--lib-path",
        lib_root.to_str().unwrap(),
    ]));
    assert_eq!(code, 0, "stdout={stdout} stderr={stderr}");
    assert!(stdout.contains(": ok"), "stdout={stdout}");
}

#[test]
fn type_error_in_library_points_at_library_file() {
    let dir = test_dir("liberror");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    write(
        &dir,
        "lib.chanpuru",
        "use comfy.nodes as n;\npub fn broken(img: Image) -> Image {\n    n.ImageScaleBy(image = img, upscale_method = \"nearest-exact\", scale_by = \"wide\")\n}\n",
    );
    let entry = write(
        &dir,
        "app.chanpuru",
        "use comfy.nodes as n;\nuse lib as lib;\npub graph app() -> Image {\n    let img = n.LoadImage(image = \"test.png\");\n    let s = lib.broken(img = img.image);\n    n.SaveImage(images = s, filename_prefix = \"x\");\n    s\n}\n",
    );
    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "check",
        entry.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
    ]));
    assert_eq!(code, 1, "stderr={stderr}");
    assert!(stderr.contains("CCP0302"), "stderr={stderr}");
    // 診断はライブラリファイルのパスで表示されること。
    assert!(stderr.contains("lib.chanpuru"), "stderr={stderr}");
}

#[test]
fn compile_library_pub_graph_directly_with_graph_flag() {
    let dir = test_dir("libgraph");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let pipeline = write_project(&dir);
    let pipeline_path = pipeline.with_file_name("pipeline.chanpuru");
    let out_dir = dir.join("out");
    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "compile",
        pipeline_path.to_str().unwrap(),
        "--graph",
        "file_thumbnail",
        "--schema",
        schema.to_str().unwrap(),
        "--out-dir",
        out_dir.to_str().unwrap(),
    ]));
    assert_eq!(code, 0, "stderr={stderr}");
    let prompt: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(out_dir.join("pipeline.prompt.json")).unwrap(),
    )
    .unwrap();
    for id in prompt.as_object().expect("prompt").keys() {
        assert!(id.starts_with("file_thumbnail/"), "node id {id}");
    }
}

#[test]
fn global_const_defaults_and_imported_consts_compile() {
    // issue #48: 長いプロンプトをファイルスコープの const に置き、graph 引数の
    // 既定値として参照する。さらに別ファイルの `pub const` を int / float / str
    // として import し、既定値や別の const の初期化式に使う。
    let dir = test_dir("global-const");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    write(
        &dir,
        "my_libs/prompts.chanpuru",
        "pub const BASE_PROMPT: str = \"masterpiece, best quality\";\npub const BASE_FACTOR: float = 1.5;\npub const BASE_SEED: int = 1234;\n",
    );
    let entry = write(
        &dir,
        "app.chanpuru",
        r##"use comfy.nodes as n;
use my_libs.prompts as p;

const prompt: str = r#"
very long text
over multiple lines
"#;
const derived_prompt: str = p.BASE_PROMPT + ", sharp focus";
const derived_factor: float = p.BASE_FACTOR + 0.5;

pub graph local_const(prompt: str = prompt) -> Image {
    let img = n.LoadImage(image = "test.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);
    n.SaveImage(images = up, filename_prefix = prompt);
    up
}

pub graph imported_const(prompt: str = p.BASE_PROMPT, factor: float = p.BASE_FACTOR, seed: int = p.BASE_SEED) -> Image {
    let img = n.LoadImage(image = "test.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = factor);
    n.SaveImage(images = up, filename_prefix = prompt);
    up
}

pub graph derived_const(prompt: str = derived_prompt, factor: float = derived_factor) -> Image {
    let img = n.LoadImage(image = "test.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = factor);
    n.SaveImage(images = up, filename_prefix = prompt);
    up
}
"##,
    );
    let out_dir = dir.join("out");

    let compile_graph = |graph: &str| {
        let (code, _stdout, stderr) = run_comfyc(&args_of(&[
            "compile",
            entry.to_str().unwrap(),
            "--graph",
            graph,
            "--schema",
            schema.to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
            "--recipe",
        ]));
        assert_eq!(code, 0, "graph={graph} stderr={stderr}");
        let recipe: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(out_dir.join("app.recipe.json")).unwrap(),
        )
        .unwrap();
        recipe["params"].clone()
    };

    let local = compile_graph("local_const");
    let local_defaults: Vec<&str> = local
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["default"].as_str().unwrap())
        .collect();
    assert_eq!(local_defaults, ["\nvery long text\nover multiple lines\n"]);

    let imported = compile_graph("imported_const");
    let imported_defaults: Vec<serde_json::Value> = imported
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["default"].clone())
        .collect();
    assert_eq!(
        imported_defaults,
        [
            serde_json::json!("masterpiece, best quality"),
            serde_json::json!(1.5),
            serde_json::json!(1234)
        ]
    );

    let derived = compile_graph("derived_const");
    let derived_defaults: Vec<serde_json::Value> = derived
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["default"].clone())
        .collect();
    assert_eq!(
        derived_defaults,
        [
            serde_json::json!("masterpiece, best quality, sharp focus"),
            serde_json::json!(2.0)
        ]
    );
}

#[test]
fn committed_multifile_samples_compile() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let schema = manifest_dir.join("../../docs/fixtures/object_info.json");
    let app = manifest_dir.join("../../examples/multi_file/app.chanpuru");
    let dir = test_dir("samples");
    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "compile",
        app.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
        "--out-dir",
        dir.join("out").to_str().unwrap(),
        "--workflow",
        "--recipe",
    ]));
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(dir.join("out/app.prompt.json").exists());

    // --lib-path サンプルは shared_lib を指定してコンパイルできる。
    let libpath_app = manifest_dir.join("../../examples/multi_file/libpath_app.chanpuru");
    let shared = manifest_dir.join("../../examples/shared_lib");
    let (code, _stdout, stderr) = run_comfyc(&args_of(&[
        "compile",
        libpath_app.to_str().unwrap(),
        "--schema",
        schema.to_str().unwrap(),
        "--lib-path",
        shared.to_str().unwrap(),
        "--out-dir",
        dir.join("out2").to_str().unwrap(),
    ]));
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(dir.join("out2/libpath_app.prompt.json").exists());
}

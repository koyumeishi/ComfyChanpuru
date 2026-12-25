//! `comfyc compile` の統合テスト (バイナリを実際に起動する)。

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
  },
  "LoadImage": {
    "input": { "required": { "image": [["test.png"]] } },
    "output": ["IMAGE", "MASK"],
    "output_name": ["IMAGE", "MASK"]
  },
  "PrimitiveFloat": {
    "input": { "required": { "value": ["FLOAT", {"default": 0.0}] } },
    "output": ["FLOAT"],
    "output_name": ["FLOAT"]
  },
  "GLSLShader": {
    "input": { "required": {
      "fragment_shader": ["STRING", {"multiline": true, "default": ""}],
      "size_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
        {"key": "from_input", "inputs": {"required": {}}},
        {"key": "custom", "inputs": {"required": {"width": ["INT", {"default": 512}]}}}
      ]}],
      "images": ["COMFY_AUTOGROW_V3", {"template": {
        "input": {"required": {"image": ["IMAGE", {}]}},
        "prefix": "image", "min": 1, "max": 5
      }}],
      "floats": ["COMFY_AUTOGROW_V3", {"template": {
        "input": {"required": {"float": ["FLOAT", {"default": 0.0, "forceInput": true}]}},
        "prefix": "u_float", "min": 0, "max": 20
      }}]
    }},
    "output": ["IMAGE"],
    "output_name": ["IMAGE0"]
  },
  "Extender": {
    "input": { "required": {
      "model": ["COMFY_DYNAMICCOMBO_V3", {"options": [
        {"key": "a", "inputs": {"required": {
          "prompt": ["STRING", {"default": ""}],
          "video": ["VIDEO", {}]
        }}},
        {"key": "b", "inputs": {"required": {}}}
      ]}]
    }},
    "output": ["IMAGE"],
    "output_name": ["IMAGE"]
  },
  "LoraLoader": {
    "input": { "required": {
      "model": ["MODEL", {}],
      "loras": ["COMFY_DYNAMICGROUP_V3", {"template": {"required": {
        "lora_name": ["COMBO", {"options": ["a.safetensors"]}],
        "strength": ["FLOAT", {"default": 1.0}],
        "enabled": ["BOOLEAN", {"default": true}]
      }}, "min": 1, "max": 20}]
    }},
    "output": ["MODEL"],
    "output_name": ["MODEL"]
  },
  "ComfyMathExpression": {
    "input": { "required": {
      "expression": ["STRING", {"default": "a + b"}],
      "values": ["COMFY_AUTOGROW_V3", {"template": {
        "input": {"required": {}, "optional": {"value": ["FLOAT,INT,BOOLEAN", {}]}},
        "names": ["a", "b"], "min": 1
      }}]
    }},
    "output": ["FLOAT", "INT", "BOOLEAN"],
    "output_name": ["FLOAT", "INT", "BOOL"]
  },
  "StringConcatenate": {
    "input": { "required": {
      "string_a": ["STRING", {"multiline": true}],
      "string_b": ["STRING", {"multiline": true}],
      "delimiter": ["STRING", {"default": "", "multiline": false}]
    }},
    "output": ["STRING"],
    "output_name": ["STRING"]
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
    let dir = std::env::temp_dir().join(format!("comfyc-compile-{tag}-{}", std::process::id()));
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

fn compile_args(source: &Path, schema: &Path, out_dir: &Path, extra: &[&str]) -> Vec<String> {
    let mut args = vec![
        "compile".to_owned(),
        source.display().to_string(),
        "--schema".to_owned(),
        schema.display().to_string(),
        "--out-dir".to_owned(),
        out_dir.display().to_string(),
    ];
    args.extend(extra.iter().map(|s| (*s).to_owned()));
    args
}

#[test]
fn compile_valid_writes_prompt_and_workflow() {
    let dir = test_dir("valid");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(&dir, "txt2img.chanpuru", VALID_SOURCE);
    let out_dir = dir.join("out");

    let (code, stdout, stderr) =
        run_comfyc(&compile_args(&source, &schema, &out_dir, &["--workflow"]));
    assert_eq!(code, 0, "stdout={stdout} stderr={stderr}");

    let prompt_path = out_dir.join("txt2img.prompt.json");
    assert!(prompt_path.exists(), "prompt.json must be written");
    let prompt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&prompt_path).unwrap()).unwrap();
    let classes: Vec<&str> = prompt
        .as_object()
        .expect("prompt object")
        .values()
        .filter_map(|n| n["class_type"].as_str())
        .collect();
    assert!(classes.contains(&"KSampler"), "classes={classes:?}");
    assert!(classes.contains(&"SaveImage"), "classes={classes:?}");

    let workflow_path = out_dir.join("txt2img.workflow.json");
    assert!(workflow_path.exists(), "workflow.json must be written");
    let workflow: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&workflow_path).unwrap()).unwrap();
    assert!(
        workflow["nodes"].as_array().is_some_and(|n| !n.is_empty()),
        "workflow must have nodes"
    );
}

#[test]
fn compile_debug_map_writes_step_table() {
    let dir = test_dir("debugmap");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(&dir, "txt2img.chanpuru", VALID_SOURCE);
    let out_dir = dir.join("out");

    let (code, stdout, stderr) =
        run_comfyc(&compile_args(&source, &schema, &out_dir, &["--debug-map"]));
    assert_eq!(code, 0, "stderr={stderr}");
    // 標準出力にも step 一覧テキストが出る
    assert!(stdout.contains("debug-map:"), "stdout={stdout}");
    assert!(
        stdout.contains("ckpt = CheckpointLoaderSimple"),
        "stdout={stdout}"
    );
    assert!(stdout.contains("(output)"), "stdout={stdout}");

    let map_path = out_dir.join("txt2img.debug-map.json");
    assert!(map_path.exists(), "debug-map.json must be written");
    let map: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&map_path).unwrap()).unwrap();
    assert_eq!(map["format"], "comfyc-debug-map/1");
    assert_eq!(map["graph"], "txt2img");
    let steps = map["steps"].as_array().expect("steps");
    assert!(!steps.is_empty());
    // step は 0..n の連番で、binding がソースの let 名に対応する
    for (i, s) in steps.iter().enumerate() {
        assert_eq!(s["step"].as_u64(), Some(i as u64), "step order: {s}");
    }
    let bindings: Vec<Option<&str>> = steps.iter().map(|s| s["binding"].as_str()).collect();
    for expected in ["ckpt", "pos", "neg", "latent", "image"] {
        assert!(bindings.contains(&Some(expected)), "bindings={bindings:?}");
    }
    // SaveImage step は output_node で、VAEDecode (image) への link を持つ
    let save = steps
        .iter()
        .find(|s| s["class"] == "SaveImage")
        .expect("SaveImage step");
    assert_eq!(save["output_node"], true);
    let images = &save["inputs"]["images"];
    assert_eq!(images["kind"], "link");
    assert!(images["from_step"].as_u64().is_some());
}

#[test]
fn compile_autogrow_and_raw_string_expand_to_dotted_inputs() {
    let dir = test_dir("autogrow");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let src = r#"use comfy.nodes as n;

pub graph g() {
    let img = n.LoadImage(image = "test.png");
    let s = n.PrimitiveFloat(value = 0.5);
    let out = n.GLSLShader(
        fragment_shader = "void main() { let fragColor0 = texture(u_image0, v_texCoord); }",
        size_mode = "from_input",
        images = [img.image],
        floats = [s],
    );
    n.SaveImage(images = out);
    out
}
"#;
    let source = write(&dir, "g.chanpuru", src);
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) = run_comfyc(&compile_args(&source, &schema, &out_dir, &[]));
    assert_eq!(code, 0, "stderr={stderr}");
    let prompt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("g.prompt.json")).unwrap())
            .unwrap();
    let glsl = prompt
        .as_object()
        .unwrap()
        .values()
        .find(|n| n["class_type"] == "GLSLShader")
        .expect("GLSLShader node");
    assert_eq!(glsl["inputs"]["size_mode"], "from_input");
    assert!(
        glsl["inputs"]["images.image0"].is_array(),
        "inputs={}",
        glsl["inputs"]
    );
    assert!(
        glsl["inputs"]["floats.u_float0"].is_array(),
        "inputs={}",
        glsl["inputs"]
    );
    assert!(glsl["inputs"]["fragment_shader"]
        .as_str()
        .is_some_and(|s| s.contains("texture")));
}

#[test]
fn compile_autogrow_constant_list_generates_primitive_nodes() {
    // 定数リストを AUTOGROW 入力に渡したとき、各要素が PrimitiveFloat ノードに
    // 昇格され、展開行 (floats.float_N) へのリンクとして接続されることを確認する。
    // 実機の GLSLShader ワークフロー (docs/fixtures/workflows/*.json) と同じ形式。
    let dir = test_dir("autogrow_const_list");
    let schema = r#"{
  "SaveImage": {
    "input": { "required": { "images": ["IMAGE"], "filename_prefix": ["STRING", {"default": "ComfyUI"}] } },
    "output": [], "output_name": [], "output_node": true
  },
  "LoadImage": {
    "input": { "required": { "image": [["test.png"]] } },
    "output": ["IMAGE", "MASK"],
    "output_name": ["IMAGE", "MASK"]
  },
  "PrimitiveFloat": {
    "input": { "required": { "value": ["FLOAT", {"default": 0.0}] } },
    "output": ["FLOAT"],
    "output_name": ["FLOAT"]
  },
  "GLSLShader": {
    "input": { "required": {
      "fragment_shader": ["STRING", {"multiline": true, "default": ""}],
      "size_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
        {"key": "from_input", "inputs": {"required": {}}},
        {"key": "custom", "inputs": {"required": {"width": ["INT", {"default": 512}]}}}
      ]}],
      "images": ["COMFY_AUTOGROW_V3", {"template": {
        "input": {"required": {"image": ["IMAGE", {}]}},
        "prefix": "image", "min": 1, "max": 5
      }}],
      "floats": ["COMFY_AUTOGROW_V3", {"template": {
        "input": {"required": {"float": ["FLOAT", {"default": 0.0, "forceInput": true}]}},
        "names": ["float_0", "float_1", "float_2", "float_3"], "min": 0
      }}]
    }},
    "output": ["IMAGE"],
    "output_name": ["IMAGE0"]
  }
}"#;
    let schema_path = write(&dir, "schema.json", schema);
    let src = r#"use comfy.nodes as n;

pub graph g() {
    let img = n.LoadImage(image = "test.png");
    let out = n.GLSLShader(
        fragment_shader = "void main() {}",
        size_mode = "from_input",
        images = [img.image],
        floats = [0.25, 0.5, 0.75],
    );
    n.SaveImage(images = out);
    out
}
"#;
    let source = write(&dir, "g.chanpuru", src);
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) = run_comfyc(&compile_args(
        &source,
        &schema_path,
        &out_dir,
        &["--workflow"],
    ));
    assert_eq!(code, 0, "stderr={stderr}");

    let workflow: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("g.workflow.json")).unwrap())
            .unwrap();

    let nodes = workflow["nodes"].as_array().unwrap();
    let glsl = nodes
        .iter()
        .find(|n| n["type"] == "GLSLShader")
        .expect("GLSLShader node not found");

    // AUTOGROW 行はリンク接続になるため、widgets_values には
    // テンプレート外の widget (fragment_shader, size_mode) だけが並ぶ。
    assert_eq!(
        glsl["widgets_values"],
        serde_json::json!(["void main() {}", "from_input"]),
        "glsl={glsl}"
    );

    // 定数リストの各要素が PrimitiveFloat ノードになる。
    let mut values: Vec<f64> = nodes
        .iter()
        .filter(|n| n["type"] == "PrimitiveFloat")
        .map(|n| n["widgets_values"][0].as_f64().expect("float widget"))
        .collect();
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(values, vec![0.25, 0.5, 0.75], "nodes={}", workflow["nodes"]);

    // 展開行 floats.float_0..2 は、それぞれ対応する値の PrimitiveFloat へリンクする。
    let links = workflow["links"].as_array().unwrap();
    for (name, expected) in [
        ("floats.float_0", 0.25),
        ("floats.float_1", 0.5),
        ("floats.float_2", 0.75),
    ] {
        let link_id = glsl["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["name"] == name)
            .unwrap_or_else(|| panic!("input {name} missing: {}", glsl["inputs"]))["link"]
            .as_i64()
            .unwrap_or_else(|| panic!("input {name} must be linked"));
        let origin_id = links
            .iter()
            .find(|l| l[0].as_i64() == Some(link_id))
            .unwrap_or_else(|| panic!("link {link_id} missing"))[1]
            .as_i64()
            .unwrap();
        let origin = nodes
            .iter()
            .find(|n| n["id"].as_i64() == Some(origin_id))
            .unwrap_or_else(|| panic!("origin node {origin_id} missing"));
        assert_eq!(origin["type"], "PrimitiveFloat", "{name} origin: {origin}");
        assert_eq!(
            origin["widgets_values"][0].as_f64(),
            Some(expected),
            "{name} origin: {origin}"
        );
    }
}

#[test]
fn compile_dynamiccombo_custom_subs_and_default_fill() {
    let dir = test_dir("dyncombo");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let mk_src = |extra: &str| {
        format!(
            r#"use comfy.nodes as n;

pub graph g() {{
    let img = n.LoadImage(image = "test.png");
    let out = n.GLSLShader(
        fragment_shader = "void main() {{}}",
        size_mode = "custom"{extra},
        images = [img.image],
    );
    n.SaveImage(images = out);
    out
}}
"#
        )
    };

    // 明示したサブ入力がドットキーで出力される
    let source = write(&dir, "g.chanpuru", &mk_src(", size_mode.width = 640"));
    let out_dir = dir.join("out1");
    let (code, _stdout, stderr) =
        run_comfyc(&compile_args(&source, &schema, &out_dir, &["--workflow"]));
    assert_eq!(code, 0, "stderr={stderr}");
    let prompt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("g.prompt.json")).unwrap())
            .unwrap();
    let glsl = prompt
        .as_object()
        .unwrap()
        .values()
        .find(|n| n["class_type"] == "GLSLShader")
        .expect("GLSLShader node");
    assert_eq!(glsl["inputs"]["size_mode"], "custom");
    assert_eq!(glsl["inputs"]["size_mode.width"], 640);

    // workflow.json では親キーの直後にサブ入力値が並ぶ
    let workflow: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("g.workflow.json")).unwrap())
            .unwrap();
    let glsl_node = workflow["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["type"] == "GLSLShader")
        .expect("GLSLShader workflow node");
    let wv = glsl_node["widgets_values"].as_array().unwrap();
    assert!(
        wv.windows(2).any(|w| w[0] == "custom" && w[1] == 640),
        "widgets_values must contain [\"custom\", 640] consecutively: {wv:?}"
    );

    // 省略した必須サブ入力はスキーマ既定値で補完される
    let source2 = write(&dir, "g2.chanpuru", &mk_src(""));
    let out_dir2 = dir.join("out2");
    let (code, _stdout, stderr) = run_comfyc(&compile_args(&source2, &schema, &out_dir2, &[]));
    assert_eq!(code, 0, "stderr={stderr}");
    let prompt2: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir2.join("g2.prompt.json")).unwrap())
            .unwrap();
    let glsl2 = prompt2
        .as_object()
        .unwrap()
        .values()
        .find(|n| n["class_type"] == "GLSLShader")
        .expect("GLSLShader node");
    assert_eq!(glsl2["inputs"]["size_mode.width"], 512);
}

#[test]
fn compile_dynamiccombo_missing_socket_sub_needs_allow() {
    let dir = test_dir("dynallow");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let mk_src = |allow: bool| {
        let attr = if allow { "    @allow(CCP0508)\n" } else { "" };
        format!(
            r#"use comfy.nodes as n;

pub graph g() {{
{attr}    let out = n.Extender(model = "a", model.prompt = "hi");
    n.SaveImage(images = out);
    out
}}
"#
        )
    };

    // 既定値の無い必須ソケットサブ入力 (video) の欠落は CCP0508 エラー
    let source = write(&dir, "bad.chanpuru", &mk_src(false));
    let out_dir = dir.join("out_bad");
    let (code, _stdout, stderr) = run_comfyc(&compile_args(&source, &schema, &out_dir, &[]));
    assert_eq!(code, 1, "stderr={stderr}");
    assert!(stderr.contains("CCP0508"), "stderr={stderr}");
    assert!(!out_dir.join("bad.prompt.json").exists());

    // @allow(CCP0508) を明示すれば compile できる (実行時挙動は利用者責任)
    let source2 = write(&dir, "ok.chanpuru", &mk_src(true));
    let out_dir2 = dir.join("out_ok");
    let (code, _stdout, stderr) = run_comfyc(&compile_args(&source2, &schema, &out_dir2, &[]));
    assert_eq!(code, 0, "stderr={stderr}");
    let prompt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir2.join("ok.prompt.json")).unwrap())
            .unwrap();
    let ext = prompt
        .as_object()
        .unwrap()
        .values()
        .find(|n| n["class_type"] == "Extender")
        .expect("Extender node");
    assert_eq!(ext["inputs"]["model"], "a");
    assert_eq!(ext["inputs"]["model.prompt"], "hi");
    assert!(ext["inputs"].get("model.video").is_none());
}

#[test]
fn compile_dynamicgroup_rows_fill_defaults() {
    let dir = test_dir("dyngroup");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let src = r#"use comfy.nodes as n;

pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let m = n.LoraLoader(
        model = ckpt.model,
        loras.0.lora_name = "a.safetensors",
        loras.1.lora_name = "a.safetensors",
        loras.1.strength = 0.5,
    );
    let pos = n.CLIPTextEncode(text = "a cat", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let sampled = n.KSampler(
        model = m, positive = pos, negative = pos, latent_image = latent,
        seed = 42, steps = 20, cfg = 8.0, sampler_name = "euler", scheduler = "normal", denoise = 1.0,
    );
    let out = n.VAEDecode(samples = sampled, vae = ckpt.vae);
    n.SaveImage(images = out);
    out
}
"#;
    let source = write(&dir, "g.chanpuru", src);
    let out_dir = dir.join("out");
    let (code, _stdout, stderr) =
        run_comfyc(&compile_args(&source, &schema, &out_dir, &["--workflow"]));
    assert_eq!(code, 0, "stderr={stderr}");
    let prompt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("g.prompt.json")).unwrap())
            .unwrap();
    let node = prompt
        .as_object()
        .unwrap()
        .values()
        .find(|n| n["class_type"] == "LoraLoader")
        .expect("LoraLoader node");
    let inputs = &node["inputs"];
    assert_eq!(inputs["loras.0.lora_name"], "a.safetensors");
    // 既定値のある必須フィールドは行ごとに補完される
    assert_eq!(inputs["loras.0.strength"], 1.0);
    assert_eq!(inputs["loras.0.enabled"], true);
    assert_eq!(inputs["loras.1.strength"], 0.5);
    assert_eq!(inputs["loras.1.enabled"], true);
}

#[test]
fn compile_type_error_writes_nothing() {
    let dir = test_dir("typeerr");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let bad = VALID_SOURCE.replace("steps = 20", "steps = 0");
    let source = write(&dir, "bad.chanpuru", &bad);
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) = run_comfyc(&compile_args(&source, &schema, &out_dir, &[]));
    assert_eq!(code, 1, "stderr={stderr}");
    assert!(stderr.contains("CCP0307"), "stderr={stderr}");
    assert!(
        !out_dir.join("bad.prompt.json").exists(),
        "prompt.json must not be written on type errors"
    );
}

#[test]
fn compile_without_graph_decl_is_ccp0401() {
    let dir = test_dir("nograph");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(
        &dir,
        "only_fn.chanpuru",
        r"pub fn helper() {
    42
}
",
    );
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) = run_comfyc(&compile_args(&source, &schema, &out_dir, &[]));
    assert_eq!(code, 1, "stderr={stderr}");
    assert!(stderr.contains("CCP0401"), "stderr={stderr}");
}

#[test]
fn compile_subgraph_graph_emits_workflow_with_definitions() {
    // issue #33: `@subgraph` 宣言 (Run 完結形でない graph) を --workflow で
    // ビルドできる。workflow.json は definitions.subgraphs 形式になる。
    let dir = test_dir("subgraph");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(
        &dir,
        "sub.chanpuru",
        r#"use comfy.nodes as n;

@subgraph
pub graph sub(steps: int = 20) -> Latent {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = "a cat", clip = ckpt.clip);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = pos,
        latent_image = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1),
        seed = 42,
        steps = steps,
        cfg = 8.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    latent
}
"#,
    );
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) =
        run_comfyc(&compile_args(&source, &schema, &out_dir, &["--workflow"]));
    assert_eq!(code, 0, "stderr={stderr}");
    let workflow_path = out_dir.join("sub.workflow.json");
    assert!(workflow_path.exists(), "workflow.json must be written");
    let workflow: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&workflow_path).unwrap()).unwrap();
    let sg = &workflow["definitions"]["subgraphs"][0];
    assert_eq!(sg["name"], "sub", "workflow: {workflow}");
    assert_eq!(sg["outputs"][0]["type"], "LATENT");
    assert_eq!(
        sg["links"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["target_id"] == serde_json::json!(-20))
            .count(),
        1,
        "boundary link to outputNode must exist"
    );
    // 外側は subgraph instance ノード 1 つ。param `steps` は proxyWidgets 経由で露出。
    let instance = &workflow["nodes"][0];
    assert_eq!(instance["type"], sg["id"]);
    assert!(
        instance["properties"]["proxyWidgets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p[1] == "steps"),
        "proxyWidgets: {}",
        instance["properties"]["proxyWidgets"]
    );
}

#[test]
fn compile_recipe_writes_params() {
    let dir = test_dir("recipe");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let src = VALID_SOURCE.replace(
        "pub graph txt2img()",
        "pub graph txt2img(prompt: str, seed: seed = random)",
    );
    let source = write(&dir, "txt2img.chanpuru", &src);
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) =
        run_comfyc(&compile_args(&source, &schema, &out_dir, &["--recipe"]));
    assert_eq!(code, 0, "stderr={stderr}");
    let recipe_path = out_dir.join("txt2img.recipe.json");
    assert!(recipe_path.exists(), "recipe.json must be written");
    let recipe: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&recipe_path).unwrap()).unwrap();
    assert!(recipe["schema_fingerprint"].as_str().is_some());
    let params = recipe["params"].as_array().expect("params");
    assert_eq!(params.len(), 2, "params: {params:?}");
    assert_eq!(params[0]["name"], "prompt");
    assert_eq!(params[1]["name"], "seed");
    assert_eq!(params[1]["type"]["kind"], "seed");
    assert_eq!(params[1]["control"], "randomize");
}

#[test]
fn compile_classical_upscale_example_matches_committed_outputs() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = manifest_dir.join("../../examples/classical_upscale.chanpuru");
    let schema = manifest_dir.join("../../docs/fixtures/object_info.json");
    let committed_prompt = manifest_dir.join("../../examples/classical_upscale.prompt.json");
    let committed_workflow = manifest_dir.join("../../examples/classical_upscale.workflow.json");

    let dir = test_dir("classical-upscale-drift");
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) =
        run_comfyc(&compile_args(&source, &schema, &out_dir, &["--workflow"]));
    assert_eq!(code, 0, "stderr={stderr}");

    let prompt_path = out_dir.join("classical_upscale.prompt.json");
    let actual_prompt: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&prompt_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", prompt_path.display())),
    )
    .unwrap_or_else(|e| panic!("parse {}: {e}", prompt_path.display()));
    let expected_prompt: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&committed_prompt)
            .unwrap_or_else(|e| panic!("read {}: {e}", committed_prompt.display())),
    )
    .unwrap_or_else(|e| panic!("parse {}: {e}", committed_prompt.display()));
    assert_eq!(
        actual_prompt, expected_prompt,
        "prompt.json must match committed examples/classical_upscale.prompt.json"
    );

    let workflow_path = out_dir.join("classical_upscale.workflow.json");
    let actual_workflow: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&workflow_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", workflow_path.display())),
    )
    .unwrap_or_else(|e| panic!("parse {}: {e}", workflow_path.display()));
    let expected_workflow: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&committed_workflow)
            .unwrap_or_else(|e| panic!("read {}: {e}", committed_workflow.display())),
    )
    .unwrap_or_else(|e| panic!("parse {}: {e}", committed_workflow.display()));
    assert_eq!(
        actual_workflow, expected_workflow,
        "workflow.json must match committed examples/classical_upscale.workflow.json"
    );
}

#[test]
fn compile_embeds_source_in_workflow_and_recipe_not_prompt() {
    let dir = test_dir("embed-source");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(&dir, "txt2img.chanpuru", VALID_SOURCE);
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) = run_comfyc(&compile_args(
        &source,
        &schema,
        &out_dir,
        &["--workflow", "--recipe"],
    ));
    assert_eq!(code, 0, "stderr={stderr}");

    // prompt.json には同梱しない (実行純度)。
    let prompt_raw = std::fs::read_to_string(out_dir.join("txt2img.prompt.json")).unwrap();
    assert!(
        !prompt_raw.contains("pub graph"),
        "prompt must not embed source"
    );
    let prompt: serde_json::Value = serde_json::from_str(&prompt_raw).unwrap();
    assert!(
        prompt
            .as_object()
            .expect("prompt object")
            .values()
            .all(|n| n["class_type"] != "Note"),
        "prompt must not contain Note nodes"
    );

    // workflow.json: Note ノード (全文) + extra.comfyc.source (メタ付き正本)。
    let workflow: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(out_dir.join("txt2img.workflow.json")).unwrap(),
    )
    .unwrap();
    let nodes = workflow["nodes"].as_array().expect("nodes");
    let note = nodes
        .iter()
        .find(|n| n["type"] == "Note")
        .expect("workflow must contain a source Note node");
    assert_eq!(note["widgets_values"][0].as_str(), Some(VALID_SOURCE));
    let extra_src = &workflow["extra"]["comfyc"]["source"];
    assert_eq!(extra_src["format"], "comfyc-source/1");
    assert_eq!(extra_src["text"].as_str(), Some(VALID_SOURCE));
    assert_eq!(extra_src["filename"], "txt2img.chanpuru");
    assert_eq!(extra_src["graph"], "txt2img");
    assert!(
        extra_src["source_sha256"]
            .as_str()
            .is_some_and(|s| s.starts_with("sha256:")),
        "meta sha256: {extra_src}"
    );
    assert_eq!(
        workflow["last_node_id"].as_i64(),
        Some(nodes.len() as i64),
        "last_node_id must include the Note node"
    );

    // recipe.json: source フィールド + meta 要約。graph 本体は prompt と同一。
    let recipe: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(out_dir.join("txt2img.recipe.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(recipe["source"]["text"].as_str(), Some(VALID_SOURCE));
    assert_eq!(recipe["meta"]["source_filename"], "txt2img.chanpuru");
    assert_eq!(recipe["meta"]["source_format"], "comfyc-source/1");
    assert_eq!(
        recipe["graph"], prompt,
        "recipe graph must stay prompt-pure"
    );
}

#[test]
fn compile_no_embed_source_omits_everywhere() {
    let dir = test_dir("no-embed-source");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(&dir, "txt2img.chanpuru", VALID_SOURCE);
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) = run_comfyc(&compile_args(
        &source,
        &schema,
        &out_dir,
        &["--workflow", "--recipe", "--no-embed-source"],
    ));
    assert_eq!(code, 0, "stderr={stderr}");

    let workflow: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(out_dir.join("txt2img.workflow.json")).unwrap(),
    )
    .unwrap();
    assert!(
        workflow["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .all(|n| n["type"] != "Note"),
        "no Note node without embedding"
    );
    assert_eq!(workflow["extra"], serde_json::json!({}));
    let recipe: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(out_dir.join("txt2img.recipe.json")).unwrap(),
    )
    .unwrap();
    assert!(
        recipe.get("source").is_none(),
        "recipe must have no source: {recipe}"
    );
}

#[test]
fn extract_restores_chanpuru_from_workflow_and_recipe() {
    let dir = test_dir("extract");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(&dir, "txt2img.chanpuru", VALID_SOURCE);
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) = run_comfyc(&compile_args(
        &source,
        &schema,
        &out_dir,
        &["--workflow", "--recipe"],
    ));
    assert_eq!(code, 0, "stderr={stderr}");

    // workflow から --out 指定で復元 (byte 単位で元ソースと一致)。
    let restored = dir.join("restored.chanpuru");
    let (code, stdout, stderr) = run_comfyc(&[
        "extract".to_owned(),
        out_dir.join("txt2img.workflow.json").display().to_string(),
        "--out".to_owned(),
        restored.display().to_string(),
    ]);
    assert_eq!(code, 0, "stdout={stdout} stderr={stderr}");
    assert_eq!(std::fs::read_to_string(&restored).unwrap(), VALID_SOURCE);

    // recipe からは既定名 (メタの filename) で出力先ディレクトリに復元される。
    let (code, _stdout, stderr) = run_comfyc(&[
        "extract".to_owned(),
        out_dir.join("txt2img.recipe.json").display().to_string(),
    ]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert_eq!(
        std::fs::read_to_string(out_dir.join("txt2img.chanpuru")).unwrap(),
        VALID_SOURCE
    );

    // 既存ファイルは --force 無しでは上書きしない。
    let (code, _stdout, stderr) = run_comfyc(&[
        "extract".to_owned(),
        out_dir.join("txt2img.workflow.json").display().to_string(),
        "--out".to_owned(),
        restored.display().to_string(),
    ]);
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("already exists"), "stderr={stderr}");
    let (code, _stdout, stderr) = run_comfyc(&[
        "extract".to_owned(),
        out_dir.join("txt2img.workflow.json").display().to_string(),
        "--out".to_owned(),
        restored.display().to_string(),
        "--force".to_owned(),
    ]);
    assert_eq!(code, 0, "stderr={stderr}");

    // ソースを含まない prompt.json からは取り出せない。
    let (code, _stdout, stderr) = run_comfyc(&[
        "extract".to_owned(),
        out_dir.join("txt2img.prompt.json").display().to_string(),
        "--out".to_owned(),
        dir.join("from-prompt.chanpuru").display().to_string(),
    ]);
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("no embedded"), "stderr={stderr}");
    assert!(!dir.join("from-prompt.chanpuru").exists());
}

#[test]
fn compile_runtime_string_concat_and_numeric_conversion() {
    // 実行時文字列結合は StringConcatenate、float->int 変換は
    // ComfyMathExpression の INT スロットへ低下する。
    let dir = test_dir("runtime-concat");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(
        &dir,
        "g.chanpuru",
        r#"use comfy.nodes as n;

pub graph g(prompt: str, wf: float = 512.0) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = prompt + ", detailed", clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = wf.to_int(), height = 512, batch_size = 1);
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
"#,
    );
    let out_dir = dir.join("out");
    let (code, _stdout, stderr) = run_comfyc(&compile_args(&source, &schema, &out_dir, &[]));
    assert_eq!(code, 0, "stderr={stderr}");
    let prompt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("g.prompt.json")).unwrap())
            .unwrap();
    let objects = prompt.as_object().unwrap();
    let concat = objects
        .values()
        .find(|n| n["class_type"] == "StringConcatenate")
        .expect("StringConcatenate node must exist");
    assert_eq!(concat["inputs"]["string_b"], ", detailed");
    assert_eq!(concat["inputs"]["delimiter"], "");
    let math = objects
        .values()
        .find(|n| n["class_type"] == "ComfyMathExpression")
        .expect("ComfyMathExpression node must exist for to_int()");
    assert_eq!(math["inputs"]["expression"], "a");
    // EmptyLatentImage.width は INT スロット (1) を指す。
    let latent = objects
        .values()
        .find(|n| n["class_type"] == "EmptyLatentImage")
        .expect("EmptyLatentImage node must exist");
    let width = &latent["inputs"]["width"];
    assert_eq!(width[1], 1, "width must link INT slot: {width}");
}

#[test]
fn compile_unknown_graph_fails_loudly() {
    // `--graph` の未指定名は、先頭 graph への無言フォールバックをせず失敗する。
    let dir = test_dir("unknown-graph");
    let schema = write(&dir, "object_info.json", SCHEMA_JSON);
    let source = write(&dir, "txt2img.chanpuru", VALID_SOURCE);
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) = run_comfyc(&compile_args(
        &source,
        &schema,
        &out_dir,
        &["--graph", "txt2im"],
    ));
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("unknown graph `txt2im`"), "stderr={stderr}");
    assert!(stderr.contains("did you mean `txt2img`"), "stderr={stderr}");
    assert!(
        !out_dir.join("txt2img.prompt.json").exists(),
        "no artifact may be written for an unknown graph"
    );

    // 正しい名前は従来通り成功する。
    let (code, _stdout, stderr) = run_comfyc(&compile_args(
        &source,
        &schema,
        &out_dir,
        &["--graph", "txt2img"],
    ));
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(out_dir.join("txt2img.prompt.json").exists());
}

#[test]
fn compile_autogrow_graph_param_generates_primitive_nodes() {
    // graph の param を AUTOGROW 入力に渡したとき、各行が Primitive ノードに昇格され
    // リンク接続されることを確認する (graph input が autogrow に接続されていると
    // primitive node 化されない、という不具合の回帰テスト)。
    // fn のデフォルト引数経由 (gen が param を渡す) の形で issue の再現コードを踏む。
    let dir = test_dir("autogrow_function_default");
    let schema_path = write(
        &dir,
        "schema.json",
        include_str!("autogrow_function_default/schema.json"),
    );
    let source = write(
        &dir,
        "g.chanpuru",
        include_str!("autogrow_function_default/g.chanpuru"),
    );
    let out_dir = dir.join("out");

    let (code, _stdout, stderr) = run_comfyc(&compile_args(
        &source,
        &schema_path,
        &out_dir,
        &["--workflow"],
    ));
    assert_eq!(code, 0, "stderr={stderr}");

    // prompt: 展開行は Primitive ノードへのリンクで、value は param の宣言既定値。
    let prompt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("g.prompt.json")).unwrap())
            .unwrap();
    let glsl = prompt
        .as_object()
        .unwrap()
        .values()
        .find(|n| n["class_type"] == "GLSLShader")
        .expect("GLSLShader node");
    for (row, expected) in [
        ("floats.float_0", serde_json::json!(4.5)),
        ("floats.float_1", serde_json::json!(20.0)),
        ("ints.int_0", serde_json::json!(1)),
    ] {
        let link = glsl["inputs"][row]
            .as_array()
            .unwrap_or_else(|| panic!("{row} must be a link: {}", glsl["inputs"]));
        let src = prompt
            .as_object()
            .unwrap()
            .get(link[0].as_str().expect("link target id"))
            .unwrap_or_else(|| panic!("link target of {row} must exist"));
        assert_eq!(src["inputs"]["value"], expected, "{row}: {src}");
    }

    // workflow: 各行が対応する値の Primitive ノードへのリンクになる。
    let workflow: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("g.workflow.json")).unwrap())
            .unwrap();
    let nodes = workflow["nodes"].as_array().unwrap();
    let glsl = nodes
        .iter()
        .find(|n| n["type"] == "GLSLShader")
        .expect("GLSLShader node not found");
    let links = workflow["links"].as_array().unwrap();
    for (row, ty, expected) in [
        ("floats.float_0", "PrimitiveFloat", serde_json::json!(4.5)),
        ("floats.float_1", "PrimitiveFloat", serde_json::json!(20.0)),
        ("ints.int_0", "PrimitiveInt", serde_json::json!(1)),
    ] {
        let link_id = glsl["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["name"] == row)
            .unwrap_or_else(|| panic!("input {row} missing: {}", glsl["inputs"]))["link"]
            .as_i64()
            .unwrap_or_else(|| panic!("input {row} must be linked"));
        let origin_id = links
            .iter()
            .find(|l| l[0].as_i64() == Some(link_id))
            .unwrap_or_else(|| panic!("link {link_id} missing"))[1]
            .as_i64()
            .unwrap();
        let origin = nodes
            .iter()
            .find(|n| n["id"].as_i64() == Some(origin_id))
            .unwrap_or_else(|| panic!("origin node {origin_id} missing"));
        assert_eq!(origin["type"], ty, "{row} origin: {origin}");
        assert_eq!(
            origin["widgets_values"][0], expected,
            "{row} origin: {origin}"
        );
    }
}

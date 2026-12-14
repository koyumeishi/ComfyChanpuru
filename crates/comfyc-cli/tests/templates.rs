//! ComfyUI 公式 template (blueprint) から workflow を生成できることの検証。
//!
//! フィクスチャは `docs/research/fixtures/workflows/` の公式 blueprint 群
//! (ComfyUI 同梱の `blueprints/` から取得して固定したもの) と
//! `docs/research/fixtures/object_info.json` の実スキーマを使う。
//! 各 template について、DYNAMICCOMBO (COMFY_DYNAMICCOMBO_V3) を持つノードを
//! 取り出し、それを含む最小の `.chanpuru` を書いて compile し、生成された
//! workflow.json / prompt.json が template 側のウィジェット値と一致することを確認する。
//!
//! - GLSLShader templates: `size_mode` の選択とサブ入力 (`custom` の width/height)
//! - ResizeImageMaskNode templates: `resize_type` の選択とサブ入力・`scale_method`

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/research/fixtures")
}

fn schema_path() -> PathBuf {
    fixtures_dir().join("object_info.json")
}

fn template_path(name: &str) -> PathBuf {
    fixtures_dir().join("workflows").join(name)
}

fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("comfyc-templates-{tag}-{}", std::process::id()));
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

/// `.chanpuru` を compile して (exit code, stderr, out_dir) を返す。
fn compile(dir: &Path, stem: &str, source: &str) -> (i32, String, PathBuf) {
    let source_path = write(dir, &format!("{stem}.chanpuru"), source);
    let out_dir = dir.join("out");
    let args = vec![
        "compile".to_owned(),
        source_path.display().to_string(),
        "--schema".to_owned(),
        schema_path().display().to_string(),
        "--out-dir".to_owned(),
        out_dir.display().to_string(),
        "--workflow".to_owned(),
    ];
    let (code, _stdout, stderr) = run_comfyc(&args);
    (code, stderr, out_dir)
}

fn read_json(path: &Path) -> Value {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

/// template JSON から最初に見つかる指定型ノード (サブグラフ内も探す)。
fn find_first_node<'a>(value: &'a Value, node_type: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some(node_type)
                && map.contains_key("widgets_values")
            {
                return Some(value);
            }
            map.values().find_map(|v| find_first_node(v, node_type))
        }
        Value::Array(items) => items.iter().find_map(|v| find_first_node(v, node_type)),
        _ => None,
    }
}

/// 生成 workflow.json から指定型のノードを探す。
fn generated_node<'a>(workflow: &'a Value, node_type: &str) -> &'a Value {
    workflow["nodes"]
        .as_array()
        .expect("workflow nodes array")
        .iter()
        .find(|n| n["type"] == node_type)
        .unwrap_or_else(|| panic!("generated workflow must contain {node_type}"))
}

/// prompt.json から指定 class_type のノードを探す。
fn prompt_node<'a>(prompt: &'a Value, class: &str) -> &'a Value {
    prompt
        .as_object()
        .expect("prompt object")
        .values()
        .find(|n| n["class_type"] == class)
        .unwrap_or_else(|| panic!("prompt must contain {class}"))
}

/// 文字列を `.chanpuru` の raw 文字列リテラルにする (区切りが内容と衝突しない形)。
fn raw_string_literal(content: &str) -> String {
    for n in 1..16usize {
        let hashes = "#".repeat(n);
        let terminator = format!("\"{hashes}");
        if !content.contains(&terminator) {
            return format!("r{hashes}\"{content}{terminator}");
        }
    }
    panic!("no raw string delimiter avoids the content");
}

fn lit(value: &Value) -> String {
    serde_json::to_string(value).expect("value must serialize")
}

/// GLSLShader を持つ公式 blueprint 群で、template 通りの shader と
/// `size_mode` 選択から workflow が生成できること、および `custom` 選択で
/// サブ入力 (width/height) が正しい位置に並ぶことを検証する。
#[test]
fn official_glsl_templates_generate_workflow() {
    let templates = ["Color Adjustment.json", "Sharpen.json", "Image Blur.json"];
    for (i, template_name) in templates.iter().enumerate() {
        let template = read_json(&template_path(template_name));
        let glsl = find_first_node(&template, "GLSLShader")
            .unwrap_or_else(|| panic!("{template_name} must contain GLSLShader"));
        let widgets = glsl["widgets_values"]
            .as_array()
            .unwrap_or_else(|| panic!("{template_name} GLSLShader widgets_values"));
        let shader = widgets[0]
            .as_str()
            .unwrap_or_else(|| panic!("{template_name} first widget must be the shader source"));
        let template_size_mode = widgets[1].as_str().unwrap_or_default();
        assert_eq!(
            template_size_mode, "from_input",
            "{template_name}: fixture template is expected to select from_input"
        );
        let dir = test_dir(&format!("glsl{i}"));

        // 1) template 通りの選択で生成できる (from_input はサブ入力なし)。
        let src = format!(
            "use comfy.nodes as n;\n\
             pub graph g() {{\n    \
             let img = n.LoadImage(image = \"cfl_test.png\");\n    \
             let out = n.GLSLShader(fragment_shader = {}, size_mode = \"from_input\", images = [img.image]);\n    \
             n.SaveImage(images = out.image0);\n    \
             out.image0\n}}\n",
            raw_string_literal(shader)
        );
        let (code, stderr, out_dir) = compile(&dir, "g", &src);
        assert_eq!(
            code, 0,
            "{template_name} from_input compile failed: {stderr}"
        );
        let workflow = read_json(&out_dir.join("g.workflow.json"));
        let node = generated_node(&workflow, "GLSLShader");
        let wv = node["widgets_values"].as_array().expect("widgets_values");
        assert_eq!(wv[0], shader, "{template_name}: shader widget mismatch");
        assert_eq!(
            wv[1], "from_input",
            "{template_name}: size_mode widget mismatch"
        );
        let prompt = read_json(&out_dir.join("g.prompt.json"));
        assert_eq!(
            prompt_node(&prompt, "GLSLShader")["inputs"]["size_mode"],
            "from_input"
        );

        // 2) custom 選択ではサブ入力がドットキーになり、workflow 値も親キーの直後に並ぶ。
        let src_custom = format!(
            "use comfy.nodes as n;\n\
             pub graph g() {{\n    \
             let img = n.LoadImage(image = \"cfl_test.png\");\n    \
             let out = n.GLSLShader(fragment_shader = {}, size_mode = \"custom\", size_mode.width = 640, size_mode.height = 480, images = [img.image]);\n    \
             n.SaveImage(images = out.image0);\n    \
             out.image0\n}}\n",
            raw_string_literal(shader)
        );
        let (code, stderr, out_dir) = compile(&dir, "g", &src_custom);
        assert_eq!(code, 0, "{template_name} custom compile failed: {stderr}");
        let workflow = read_json(&out_dir.join("g.workflow.json"));
        let node = generated_node(&workflow, "GLSLShader");
        let wv = node["widgets_values"].as_array().expect("widgets_values");
        assert_eq!(wv[0], shader, "{template_name}: shader widget mismatch");
        assert_eq!(
            &wv[1..4],
            &[
                serde_json::json!("custom"),
                serde_json::json!(640),
                serde_json::json!(480)
            ],
            "{template_name}: custom widgets must be [shader, \"custom\", width, height]"
        );
        let prompt = read_json(&out_dir.join("g.prompt.json"));
        let inputs = &prompt_node(&prompt, "GLSLShader")["inputs"];
        assert_eq!(inputs["size_mode"], "custom");
        assert_eq!(inputs["size_mode.width"], 640);
        assert_eq!(inputs["size_mode.height"], 480);
    }
}

/// ResizeImageMaskNode を持つ公式 blueprint 群で、`resize_type` の選択と
/// サブ入力・`scale_method` が template の widgets_values と一致する
/// workflow を生成できることを検証する。
#[test]
fn official_resize_templates_generate_workflow() {
    let templates = ["Video Stitch.json", "Image to Video (LTX-2.3).json"];
    // 選択肢ごとのサブ入力名は実スキーマから引く (template の値の割当て順)。
    let schema = read_json(&schema_path());
    let resize_options =
        &schema["ResizeImageMaskNode"]["input"]["required"]["resize_type"][1]["options"];
    for (i, template_name) in templates.iter().enumerate() {
        let template = read_json(&template_path(template_name));
        let node = find_first_node(&template, "ResizeImageMaskNode")
            .unwrap_or_else(|| panic!("{template_name} must contain ResizeImageMaskNode"));
        let widgets = node["widgets_values"]
            .as_array()
            .unwrap_or_else(|| panic!("{template_name} ResizeImageMaskNode widgets_values"));
        let key = widgets[0]
            .as_str()
            .unwrap_or_else(|| panic!("{template_name} first widget must be resize_type key"))
            .to_owned();
        let choice = resize_options
            .as_array()
            .expect("resize_type options")
            .iter()
            .find(|c| c["key"] == key)
            .unwrap_or_else(|| panic!("{template_name} key {key} must exist in schema"));
        let sub_names: Vec<String> = choice["inputs"]["required"]
            .as_object()
            .expect("choice required inputs")
            .keys()
            .cloned()
            .collect();
        let scale_method = widgets[1 + sub_names.len()].clone();

        let mut sub_args = String::new();
        for (j, sub) in sub_names.iter().enumerate() {
            sub_args.push_str(&format!("resize_type.{sub} = {}, ", lit(&widgets[1 + j])));
        }
        let src = format!(
            "use comfy.nodes as n;\n\
             pub graph g() {{\n    \
             let img = n.LoadImage(image = \"cfl_test.png\");\n    \
             let out = n.ResizeImageMaskNode(input = img.image, resize_type = {}, {sub_args}scale_method = {});\n    \
             n.SaveImage(images = out);\n    \
             out\n}}\n",
            lit(&serde_json::json!(key)),
            lit(&scale_method)
        );
        let dir = test_dir(&format!("resize{i}"));
        let (code, stderr, out_dir) = compile(&dir, "g", &src);
        assert_eq!(code, 0, "{template_name} compile failed: {stderr}");

        // 生成 workflow の widgets_values が template と完全一致する。
        let workflow = read_json(&out_dir.join("g.workflow.json"));
        let generated = generated_node(&workflow, "ResizeImageMaskNode");
        assert_eq!(
            generated["widgets_values"], node["widgets_values"],
            "{template_name}: generated widgets_values must match the template"
        );

        // prompt 側はドットキーでサブ入力が渡る。
        let prompt = read_json(&out_dir.join("g.prompt.json"));
        let inputs = &prompt_node(&prompt, "ResizeImageMaskNode")["inputs"];
        assert_eq!(inputs["resize_type"], key);
        for (j, sub) in sub_names.iter().enumerate() {
            assert_eq!(
                inputs[&format!("resize_type.{sub}")],
                widgets[1 + j],
                "{template_name}: prompt sub-input {sub}"
            );
        }
        assert_eq!(inputs["scale_method"], scale_method);
    }
}

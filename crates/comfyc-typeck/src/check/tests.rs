use super::*;
use serde_json::json;

fn test_schema() -> SchemaSet {
    comfyc_schema::normalize_object_info(&json!({
        "CheckpointLoaderSimple": {
            "input": { "required": {
                "ckpt_name": ["COMBO", {"options": ["v1-5-pruned-emaonly.safetensors", "sd_xl_base_1.0.safetensors"]}]
            }},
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
                "seed": ["INT", {"default": 0, "min": 0, "max": 18446744073709551615u64, "control_after_generate": true}],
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
        "LatentUpscaleBy": {
            "input": { "required": {
                "samples": ["LATENT", {}],
                "upscale_method": ["COMBO", {"options": ["nearest-exact", "bilinear"]}],
                "scale_by": ["FLOAT", {"default": 1.0, "min": 0.01, "max": 8.0, "step": 0.01}]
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
        "PreviewImage": {
            "input": { "required": { "images": ["IMAGE", {}] } },
            "output": ["IMAGE"],
            "output_name": ["IMAGE"],
            "output_node": true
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
        "Shader": {
            "input": { "required": {
                "fragment_shader": ["STRING", {"default": "void main(){}", "multiline": true}],
                "size_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                    {"key": "from_input", "inputs": {"required": {}}},
                    {"key": "custom", "inputs": {"required": {
                        "width": ["INT", {"default": 512, "min": 1, "max": 16384}],
                        "height": ["INT", {"default": 512, "min": 1, "max": 16384}]
                    }}}
                ]}],
                "images": ["COMFY_AUTOGROW_V3", {"template": {
                    "input": {"required": {"image": ["IMAGE", {}]}},
                    "prefix": "image", "min": 1, "max": 5
                }}]
            }},
            "output": ["IMAGE"],
            "output_name": ["IMAGE"]
        },
        "LoadImage": {
            "input": { "required": {
                "image": [["test.png", "x.png"], {"image_upload": true}]
            }},
            "output": ["IMAGE", "MASK"],
            "output_name": ["IMAGE", "MASK"]
        },
        "ImageBlur": {
            "input": { "required": {
                "image": ["COMFY_MATCHTYPE_V3", {"template": {"template_id": "input_type", "allowed_types": "IMAGE,MASK"}}],
                "blur_radius": ["FLOAT", {"default": 5.0}]
            }},
            "output": ["COMFY_MATCHTYPE_V3"],
            "output_name": ["blurred"],
            "output_matchtypes": ["input_type"]
        },
        "Switchy": {
            "input": {
                "required": { "switch": ["BOOLEAN", {"default": true}] },
                "optional": {
                    "on_true": ["COMFY_MATCHTYPE_V3", {"template": {"template_id": "switch", "allowed_types": "*"}}],
                    "on_false": ["COMFY_MATCHTYPE_V3", {"template": {"template_id": "switch", "allowed_types": "*"}}]
                }
            },
            "output": ["COMFY_MATCHTYPE_V3"],
            "output_name": ["output"],
            "output_matchtypes": ["switch"]
        },
        "LoraLoader": {
            "input": { "required": {
                "model": ["MODEL", {}],
                "loras": ["COMFY_DYNAMICGROUP_V3", {"template": {"required": {
                    "lora_name": ["COMBO", {"options": ["a.safetensors"]}],
                    "strength": ["FLOAT", {"default": 1.0, "min": -100.0, "max": 100.0}],
                    "enabled": ["BOOLEAN", {"default": true}]
                }}, "min": 1, "max": 20}]
            }},
            "output": ["MODEL"],
            "output_name": ["MODEL"]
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
        }
    }))
}

const VALID: &str = r#"use comfy.nodes as n;

pub graph txt2img(prompt: str, seed: seed = random) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = 20,
        cfg = 8.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    for scale in [1.5, 2.0] {
        let up = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = scale);
        n.SaveImage(
            images = n.VAEDecode(samples = up, vae = ckpt.vae),
            filename_prefix = f"x{scale}",
        );
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "hires");
    image
}
"#;

fn check(src: &str) -> Vec<Diagnostic> {
    let (file, parse_diags) = comfyc_syntax::parse_source(src);
    assert!(
        parse_diags.is_empty(),
        "test source must parse cleanly: {parse_diags:?}"
    );
    check_file(&file, &test_schema())
}

fn assert_clean(src: &str) {
    let diags = check(src);
    assert!(diags.is_empty(), "expected no diagnostics, got {diags:?}");
}

fn assert_has(src: &str, code: &str) {
    let diags = check(src);
    assert!(
        diags.iter().any(|d| d.code == code),
        "expected {code}, got {diags:?}"
    );
}

#[test]
fn include_str_in_single_file_mode_is_ccp0204() {
    // issue #62: プロジェクトローダを経ない単一ファイル解析では
    // `include_str(...)` を解決できない (CCP0202 ではなく CCP0204)。
    let diags = check(
        "const PROMPT: str = include_str(\"prompts/base.txt\");\npub graph g() -> Image {\n    PROMPT\n}\n",
    );
    assert!(
        diags.iter().any(|d| d.code == "CCP0204"),
        "expected CCP0204, got {diags:?}"
    );
    assert!(
        !diags.iter().any(|d| d.code == "CCP0202"),
        "include_str must not cascade as an undefined function: {diags:?}"
    );
}

#[test]
fn enum_types_and_variants() {
    // issue #49: enum 宣言・バリアント参照・selector 用パラメータ。
    let src = r#"use comfy.nodes as n;

enum Style { Pop, Realistic, Anime }

pub graph g(
    style: Style = Style.Pop,
    @ui(select) style_sel: Style = Style.Anime,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 64, height = 64, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    if style == Style.Pop {
        n.SaveImage(images = image, filename_prefix = f"{style}");
    }
    image
}
"#;
    let diags = check(src);
    assert!(
        diags.iter().all(|d| !matches!(
            d.code.as_str(),
            "CCP0206" | "CCP0306" | "CCP0302" | "CCP0317"
        )),
        "unexpected diagnostics: {diags:?}"
    );
    // 存在しないバリアントは CCP0306 (候補つき)。
    assert_has(&src.replace("Style.Pop", "Style.Photo"), "CCP0306");
    // 重複バリアントは CCP0206。
    assert_has(
        "enum E { A, A }\npub graph g() -> Image {\n    1\n}\n",
        "CCP0206",
    );
    // enum 名と const / 宣言名の衝突は CCP0206。
    assert_has(
        "enum E { A }\nconst E: int = 1;\npub graph g() -> Image {\n    E\n}\n",
        "CCP0206",
    );
    assert_has(
        "enum E { A }\nfn E() -> int { 1 }\npub graph g() -> Image {\n    1\n}\n",
        "CCP0206",
    );
    // 宣言より後の位置でも enum 型は解決できる (前方参照)。
    assert_clean(
        "use comfy.nodes as n;\npub graph g(_s: Style = Style.A) -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    img.image\n}\nenum Style { A }\n",
    );
}

#[test]
fn enum_connects_to_combo_widget_and_string() {
    // enum 型の候補が widget の COMBO 候補の部分集合なら接続できる
    // (バリアント名はサーバへ渡す文字列そのもの)。
    let src = r#"use comfy.nodes as n;

enum Sampler { euler, heun }

pub graph g(sampler: Sampler = Sampler.euler) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = "cat", clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 64, height = 64, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = 42,
        steps = 20,
        cfg = 8.0,
        sampler_name = sampler,
        scheduler = "normal",
        denoise = 1.0,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src);
    // 候補が widget 側に無い enum は接続できない (CCP0302)。
    let bad = src.replace(
        "enum Sampler { euler, heun }",
        "enum Sampler { euler, bogus }",
    );
    assert_has(&bad, "CCP0302");
    // 数値 widget へは接続できない。
    assert_has(
        &src.replace("width = 64, height = 64", "width = sampler, height = 64"),
        "CCP0302",
    );
}

#[test]
fn enum_variable_shadowing_and_unit_use() {
    // 同名変数が enum 名をシャドーする (変数が優先される)。
    assert_has(
        "enum E { A }\npub graph g() -> int {\n    let E = 1;\n    E.A\n}\n",
        "CCP0313",
    );
    // enum 名単体は値ではない (CCP0201)。
    assert_has(
        "enum E { A }\npub graph g() -> int {\n    E\n}\n",
        "CCP0201",
    );
}

#[test]
fn fully_qualified_comfy_nodes_call_is_valid() {
    // issue #12: `use comfy.nodes as n;` のエイリアスと完全修飾パスの両方が有効。
    assert_clean(
        r#"use comfy.nodes as n;

pub graph g() -> Image {
    let img = comfy.nodes.LoadImage(image = "test.png");
    let blurred = comfy.nodes.ImageBlur(image = img.image, blur_radius = 2.0);
    comfy.nodes.SaveImage(images = blurred, filename_prefix = "comfyc_qualified");
    let via_alias = n.LoadImage(image = "test.png");
    via_alias.image
}
"#,
    );
    assert_clean(
        r#"pub graph g() -> Image {
    let img = comfy.nodes.LoadImage(image = "test.png");
    img.image
}
"#,
    );
    assert_has(
        "pub graph g() -> Image {\n    let img = comfy.other.LoadImage(image = \"test.png\");\n    img.image\n}\n",
        "CCP0301",
    );
}

#[test]
fn return_image_without_sink_is_not_ccp0401() {
    // 出力ノード呼び出しが無くても戻り値が IMAGE なら自動シンク前提で診断しない。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    image
}
"#;
    let diags = check(src);
    assert!(
        !diags.iter().any(|d| d.code == "CCP0401"),
        "unexpected CCP0401: {diags:?}"
    );
}

#[test]
fn return_list_image_without_sink_is_not_ccp0401() {
    let src = r#"use comfy.nodes as n;

pub graph g() -> list<Image> {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let img = n.VAEDecode(samples = latent, vae = ckpt.vae);
    let up = n.VAEDecode(samples = latent, vae = ckpt.vae);
    [img, up]
}
"#;
    let diags = check(src);
    assert!(
        !diags.iter().any(|d| d.code == "CCP0401"),
        "unexpected CCP0401: {diags:?}"
    );
}

#[test]
fn return_record_with_image_without_sink_is_not_ccp0401() {
    let src = r#"use comfy.nodes as n;

pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let img = n.VAEDecode(samples = latent, vae = ckpt.vae);
    {left: img, right: img}
}
"#;
    let diags = check(src);
    assert!(
        !diags.iter().any(|d| d.code == "CCP0401"),
        "unexpected CCP0401: {diags:?}"
    );
}

#[test]
fn tuple_positional_and_list_index_access() {
    // tuple の `.0` と list の `[i]` で要素を取り出せる (どちらも IMAGE)。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let img = n.VAEDecode(samples = latent, vae = ckpt.vae);
    let pair = (img, img);
    let xs = [img, pair.1];
    xs[0]
}
"#;
    let diags = check(src);
    assert!(
        diags
            .iter()
            .all(|d| d.code != "CCP0401" && d.code != "CCP0313"),
        "diags: {diags:?}"
    );
}

#[test]
fn return_latent_without_sink_is_ccp0401() {
    // 戻り値がファイル出力でない型なら従来どおり CCP0401。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Latent {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    latent
}
"#;
    assert_has(src, "CCP0401");
}

#[test]
fn subgraph_graph_returning_latent_is_not_ccp0401() {
    // `@subgraph` 宣言は Run 完結形を要求しない (issue #33)。
    let src = r#"use comfy.nodes as n;

@subgraph
pub graph g() -> Latent {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    latent
}
"#;
    let diags = check(src);
    assert!(
        !diags.iter().any(|d| d.code == "CCP0401"),
        "unexpected CCP0401: {diags:?}"
    );
}

#[test]
fn subgraph_graph_without_socket_return_is_ccp0401() {
    // `@subgraph` でも戻り値がノード出力でなければ露出するものが無く CCP0401。
    let src = r#"use comfy.nodes as n;

@subgraph
pub graph g() -> int {
    42
}
"#;
    assert_has(src, "CCP0401");
}

#[test]
fn subgraph_attr_on_fn_is_ccp0209() {
    let src = r#"use comfy.nodes as n;

@subgraph
pub fn helper() -> int {
    42
}
"#;
    assert_has(src, "CCP0209");
}

#[test]
fn subgraph_attr_with_args_is_ccp0209() {
    let src = r#"use comfy.nodes as n;

@subgraph(name = "x")
pub graph g() -> Latent {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    latent
}
"#;
    assert_has(src, "CCP0209");
}

#[test]
fn valid_txt2img_is_clean() {
    assert_clean(VALID);
}

#[test]
fn fn_record_literal_multi_return_is_clean() {
    // fn の複数戻り値: レコード型注釈 + レコードリテラル + フィールドアクセス。
    let src = r#"use comfy.nodes as n;

pub fn pair(f: DynamicEnum) -> {image: IMAGE, path: str} {
    let r = n.LoadImage(image = f);
    {image: r.image, path: f}
}

pub graph g(p: DynamicEnum = "test.png") -> Image {
    let loaded = pair(f = p);
    n.SaveImage(images = loaded.image, filename_prefix = "x");
    loaded.image
}
"#;
    assert_clean(src);
}

#[test]
fn record_literal_duplicate_field_is_ccp0206() {
    let src = r#"use comfy.nodes as n;

pub fn pair(f: DynamicEnum) -> {image: IMAGE, image2: IMAGE} {
    let r = n.LoadImage(image = f);
    {image: r.image, IMAGE: r.image}
}

pub graph g(p: DynamicEnum = "test.png") -> Image {
    pair(f = p).image
}
"#;
    assert_has(src, "CCP0206");
}

#[test]
fn record_literal_unknown_field_is_ccp0313() {
    let src = r#"use comfy.nodes as n;

pub fn pair(f: DynamicEnum) -> {image: IMAGE, path: str} {
    let r = n.LoadImage(image = f);
    {image: r.image, path: f}
}

pub graph g(p: DynamicEnum = "test.png") -> Image {
    pair(f = p).nope
}
"#;
    assert_has(src, "CCP0313");
}

#[test]
fn user_module_import_in_single_file_mode_is_ccp0204() {
    // `comfy.*` でない名前空間はユーザー モジュール (仕様 §11)。
    // 単一ファイル検査 (LSP / Web) では読み込めず、案内付きで落とす。
    // ファイルベースのコンパイル (comfyc-project) では解決済みに書き換わる。
    let src = "use comfy.nodes as n;\nuse mylib.ops as ops;\npub graph g() -> Image {\n    ops.scale_by(img = n.LoadImage(image = \"test.png\"))\n}\n";
    assert_has(src, "CCP0204");
}

#[test]
fn socket_mismatch_is_ccp0302() {
    let src = VALID.replace("clip = ckpt.clip", "clip = ckpt.model");
    assert_has(&src, "CCP0302");
}

#[test]
fn unknown_input_is_ccp0304() {
    let src = VALID.replace("steps = 20", "steps_typo = 20");
    assert_has(&src, "CCP0304");
}

#[test]
fn missing_required_is_ccp0303() {
    let src = VALID.replace("latent_image = latent,\n        ", "");
    assert_has(&src, "CCP0303");
}

#[test]
fn const_out_of_range_is_ccp0307() {
    let src = VALID.replace("steps = 20", "steps = 0");
    assert_has(&src, "CCP0307");
}

#[test]
fn invalid_enum_is_ccp0306() {
    let src = VALID.replace("sampler_name = \"euler\"", "sampler_name = \"bogus\"");
    assert_has(&src, "CCP0306");
}

fn dyn_src(body: &str) -> String {
    format!(
            "use comfy.nodes as n;\npub graph g() -> Image {{\n    let img = n.LoadImage(image = \"x.png\");\n{body}\n    img.image\n}}\n"
        )
}

#[test]
fn dynamiccombo_custom_with_subs_is_clean() {
    // width は明示、height は既定値補完に任せる (CCP0508 にならない)。
    let src = dyn_src(
            "    let out = n.Shader(size_mode = \"custom\", size_mode.width = 640, images = [img.image]);\n    n.SaveImage(images = out);",
        );
    assert_clean(&src);
}

#[test]
fn dynamiccombo_sub_of_other_variant_is_ccp0510() {
    let src = dyn_src(
            "    let out = n.Shader(size_mode = \"from_input\", size_mode.width = 640, images = [img.image]);\n    n.SaveImage(images = out);",
        );
    assert_has(&src, "CCP0510");
}

#[test]
fn dynamiccombo_unknown_sub_is_ccp0304() {
    let src = dyn_src(
            "    let out = n.Shader(size_mode = \"custom\", size_mode.widthh = 640, images = [img.image]);\n    n.SaveImage(images = out);",
        );
    assert_has(&src, "CCP0304");
}

#[test]
fn dynamiccombo_sub_type_mismatch_is_ccp0302() {
    let src = dyn_src(
            "    let out = n.Shader(size_mode = \"custom\", size_mode.width = \"wide\", images = [img.image]);\n    n.SaveImage(images = out);",
        );
    assert_has(&src, "CCP0302");
}

#[test]
fn dynamiccombo_missing_required_socket_sub_is_ccp0508() {
    let src = dyn_src(
            "    let out = n.Extender(model = \"a\", model.prompt = \"hi\");\n    n.SaveImage(images = out);",
        );
    assert_has(&src, "CCP0508");
}

#[test]
fn allow_annotation_suppresses_ccp0508_on_stmt() {
    // 明示的に @allow を付けた場合は警告相当として握り潰し compile 可能にする。
    let src = dyn_src(
            "    @allow(CCP0508)\n    let out = n.Extender(model = \"a\", model.prompt = \"hi\");\n    n.SaveImage(images = out);",
        );
    let diags = check(&src);
    assert!(
        !diags.iter().any(|d| d.code == "CCP0508"),
        "CCP0508 must be suppressed, got {diags:?}"
    );
}

#[test]
fn allow_annotation_on_decl_suppresses_in_body() {
    let src = "use comfy.nodes as n;\n@allow(CCP0508)\npub graph g() -> Image {\n    let out = n.Extender(model = \"a\");\n    n.SaveImage(images = out);\n    out\n}\n";
    let diags = check(src);
    assert!(
        !diags.iter().any(|d| d.code == "CCP0508"),
        "decl-level @allow must suppress, got {diags:?}"
    );
}

#[test]
fn allow_with_invalid_code_is_ccp0209() {
    let src = dyn_src(
            "    @allow(bogus)\n    let out = n.Extender(model = \"a\");\n    n.SaveImage(images = out);",
        );
    assert_has(&src, "CCP0209");
}

#[test]
fn allow_on_param_is_ccp0209() {
    let src = "use comfy.nodes as n;\npub graph g(@allow(CCP0508) mode: DynamicEnum) -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    img.image\n}\n";
    assert_has(src, "CCP0209");
}

#[test]
fn matchtype_output_follows_image_input() {
    let src =
        dyn_src("    let out = n.ImageBlur(image = img.image);\n    n.SaveImage(images = out);");
    assert_clean(&src);
}

#[test]
fn matchtype_output_follows_mask_input() {
    // MASK を入れると出力も MASK になり、IMAGE 宛ては型エラーになる。
    let src =
        dyn_src("    let out = n.ImageBlur(image = img.mask);\n    n.SaveImage(images = out);");
    assert_has(&src, "CCP0302");
}

#[test]
fn matchtype_input_rejects_unlisted_type() {
    let src = "use comfy.nodes as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let out = n.ImageBlur(image = ckpt.model);\n    out\n}\n";
    assert_has(src, "CCP0302");
}

#[test]
fn matchtype_switch_output_follows_selected_input() {
    let src = dyn_src(
            "    let out = n.Switchy(switch = true, on_true = img.image);\n    n.SaveImage(images = out);",
        );
    assert_clean(&src);
}

#[test]
fn dynamicgroup_rows_clean_and_defaults_fillable() {
    // strength/enabled は既定値があるため省略可 (emit で補完)。
    let src = "use comfy.nodes as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let _m = n.LoraLoader(model = ckpt.model, loras.0.lora_name = \"a.safetensors\", loras.1.lora_name = \"a.safetensors\", loras.1.strength = 0.5);\n    let out = n.VAEDecode(samples = n.EmptyLatentImage(width = 64, height = 64, batch_size = 1), vae = ckpt.vae);\n    n.SaveImage(images = out);\n    out\n}\n";
    assert_clean(src);
}

#[test]
fn dynamicgroup_missing_required_field_is_ccp0511() {
    let src = "use comfy.nodes as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras.0.strength = 0.5);\n    let out = n.VAEDecode(samples = n.EmptyLatentImage(width = 64, height = 64, batch_size = 1), vae = ckpt.vae);\n    out\n}\n";
    assert_has(src, "CCP0511");
}

#[test]
fn dynamicgroup_no_rows_is_ccp0303() {
    let src = "use comfy.nodes as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model);\n    m\n}\n";
    // min=1 のため必須扱い (戻り値型の不一致は別途出る可能性があるため CCP0303 の有無だけ見る)
    assert_has(src, "CCP0303");
}

#[test]
fn dynamicgroup_plain_value_is_ccp0511() {
    let src = "use comfy.nodes as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras = 1);\n    m\n}\n";
    assert_has(src, "CCP0511");
}

#[test]
fn dynamicgroup_bad_index_and_field_are_ccp0304() {
    let src = "use comfy.nodes as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras.01.lora_name = \"a.safetensors\", loras.0.bogus = 1);\n    m\n}\n";
    assert_has(src, "CCP0304");
}

#[test]
fn dynamicgroup_index_overflow_is_ccp0511() {
    let src = "use comfy.nodes as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras.20.lora_name = \"a.safetensors\");\n    m\n}\n";
    assert_has(src, "CCP0511");
}

#[test]
fn dynamicgroup_field_type_mismatch_is_ccp0302() {
    let src = "use comfy.nodes as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras.0.lora_name = \"a.safetensors\", loras.0.strength = \"x\");\n    m\n}\n";
    assert_has(src, "CCP0302");
}

#[test]
fn dynamiccombo_nonconst_key_with_subs_warns_ccp0509() {
    let src = "use comfy.nodes as n;\npub graph g(mode: DynamicEnum) -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    let out = n.Shader(size_mode = mode, size_mode.width = 640, images = [img.image]);\n    n.SaveImage(images = out);\n    out\n}\n";
    assert_has(src, "CCP0509");
}

#[test]
fn undefined_variable_is_ccp0201() {
    let src = VALID.replace("text = prompt", "text = undefined_var");
    assert_has(&src, "CCP0201");
}

#[test]
fn undefined_class_is_ccp0202() {
    let src = VALID.replace(
            "let latent = n.EmptyLatentImage",
            "let latent = n.NoSuchNode(width = 512, height = 512, batch_size = 1);\n    let latent = n.EmptyLatentImage",
        );
    assert_has(&src, "CCP0202");
}

#[test]
fn return_mismatch_is_ccp0310() {
    let src = VALID.replace("-> Image", "-> LATENT");
    assert_has(&src, "CCP0310");
}

#[test]
fn bool_param_if_with_default_is_toggle_not_ccp0314() {
    // 既定値つき bool param の `if` はトグルとして許可される。
    // ただし枝内の新規束縛はバリアントによって存在しないため漏れない
    // (この例では枝の後の `latent` 参照が CCP0201 になる)。
    let src = r#"use comfy.nodes as n;

pub graph g(flag: bool = true) -> Image {
    if flag {
        let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    let diags = check(src);
    assert!(
        !diags.iter().any(|d| d.code == "CCP0314"),
        "toggle if must not be CCP0314: {diags:?}"
    );
    assert_has(src, "CCP0201");
}

#[test]
fn toggle_if_branch_let_is_scoped_to_branch() {
    // 枝内の `let` は枝のローカルなシャドーイングであり、外側の束縛を
    // 更新しない。枝の後のコードは外側の `latent` を見る。
    let src = r#"use comfy.nodes as n;

pub graph g(flag: bool = true) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    if flag {
        let latent = n.EmptyLatentImage(width = 768, height = 768, batch_size = 1);
        let up = n.VAEDecode(samples = latent, vae = ckpt.vae);
        n.SaveImage(images = up, filename_prefix = "branch");
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src);
}

#[test]
fn toggle_if_expr_rebinding_is_clean() {
    // 条件に応じた値の差し替えは `if` 式で書く (旧来の枝内再束縛の移行形)。
    let src = r#"use comfy.nodes as n;

pub graph g(flag: bool = true) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = if flag {
        n.EmptyLatentImage(width = 768, height = 768, batch_size = 1)
    } else {
        latent
    };
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src);
}

#[test]
fn if_expr_toggle_branch_type_mismatch_is_ccp0301() {
    // 既定値なしトグル条件では両枝が実在し得るため型が合わなければ CCP0301。
    let src = r#"use comfy.nodes as n;

pub graph g(flag: bool) -> Image {
    let image = n.LoadImage(image = "x.png");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let image = if flag {
        image.image
    } else {
        latent
    };
    image
}
"#;
    assert_has(src, "CCP0301");
}

#[test]
fn if_expr_const_condition_folds_into_const_context() {
    // 定数条件の `if` 式は定数へ畳まれる (`for` の反復対象に使える)。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    for i in if 1 < 2 { [1.5] } else { [2.5, 3.5] } {
        let up = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = i);
        n.SaveImage(images = n.VAEDecode(samples = up, vae = ckpt.vae), filename_prefix = "s");
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src);
}

#[test]
fn if_expr_int_float_branches_unify_to_float() {
    let src = r#"use comfy.nodes as n;

pub graph g(flag: bool = true) -> Image {
    let f: float = if flag { 1 } else { 2.5 };
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let up = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = f);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = up, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "s");
    image
}
"#;
    assert_clean(src);
}

#[test]
fn const_decl_is_visible_and_shadowable() {
    // ファイルスコープの `const` は全宣言から参照でき、パラメータで隠せる。
    let src = r#"use comfy.nodes as n;

const FACTOR = 1.5;
const STEP_COUNT: int = 28;

pub fn scale(img: Image) -> Image {
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = FACTOR)
}

pub graph g(STEP_COUNT: int = 3) -> Image {
    let img = n.LoadImage(image = "x.png");
    let scaled = scale(img = img.image);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = STEP_COUNT);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = scaled, filename_prefix = "s");
    image
}
"#;
    let diags = check(src);
    assert!(
        !diags
            .iter()
            .any(|d| d.code == "CCP0201" || d.code == "CCP0206"),
        "const must be visible and shadowed by param without dup error: {diags:?}"
    );
}

#[test]
fn const_decl_requires_compile_time_constant() {
    let src = "use comfy.nodes as n;\nconst X = n.LoadImage(image = \"x.png\");\npub graph g() -> Image {\n    n.LoadImage(image = \"x.png\")\n}\n";
    assert_has(src, "CCP0314");
    // パラメータ参照も定数ではない。
    let src2 = "const X = PARAM;\npub graph g() -> int {\n    1\n}\n";
    assert_has(src2, "CCP0201");
}

#[test]
fn const_decl_duplicate_and_forward_reference() {
    // 同名 const の重複は CCP0206。
    let dup = "const X = 1;\nconst X = 2;\npub fn g() -> int {\n    X\n}\n";
    assert_has(dup, "CCP0206");
    // 後続の const は参照できない (宣言順評価)。
    let fwd = "const A = B;\nconst B = 1;\npub fn g() -> int {\n    A\n}\n";
    assert_has(fwd, "CCP0201");
    // const から先行 const への参照はできる。
    let ok = "const B = 1;\nconst A = B + 1;\npub fn g() -> int {\n    A\n}\n";
    assert_clean(ok);
}

#[test]
fn const_decl_type_annotation_is_checked() {
    // 型注釈と初期化式の型不一致は CCP0301。
    let src = "const X: str = 99;\npub graph g() -> int {\n    1\n}\n";
    assert_has(src, "CCP0301");
}

#[test]
fn mut_assignment_accumulates_across_for_iterations() {
    // `let mut` への代入は反復をまたいで累積できる (Rust の流儀)。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let mut latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    for scale in [1.5, 2.0] {
        latent = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = scale);
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src);
}

#[test]
fn assign_to_nonmut_or_undefined_is_ccp0107() {
    // 通常の `let` への代入は CCP0107。
    let src = "pub fn g() -> int {\n    let x = 1;\n    x = 2;\n    x\n}\n";
    assert_has(src, "CCP0107");
    // パラメータへの代入も CCP0107。
    let src2 = "pub fn g(p: int) -> int {\n    p = 2;\n    p\n}\n";
    assert_has(src2, "CCP0107");
    // 未定義変数への代入も CCP0107 (`let mut` 宣言を案内する)。
    let src3 = "pub fn g() -> int {\n    y = 2;\n    0\n}\n";
    let diags = check(src3);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "CCP0107" && d.message.contains("let mut")),
        "undefined assign must guide to let mut: {diags:?}"
    );
}

#[test]
fn mut_assignment_type_is_checked() {
    // float 変数を int の mut 束縛へ代入すると CCP0308。
    let src = "pub fn g(f: float) -> int {\n    let mut x: int = 1;\n    x = f;\n    x\n}\n";
    assert_has(src, "CCP0308");
}

#[test]
fn mut_list_accumulation_folds_to_const() {
    // 定数リストへの代入累積は定数として畳まれ、定数文脈 (for の反復対象) に使える。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let mut widths = [512];
    for w in [768, 1024] {
        widths = widths + [w];
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let mut latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    for w in widths {
        latent = n.EmptyLatentImage(width = w, height = 512, batch_size = 1);
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src);
}

#[test]
fn list_concat_element_mismatch_is_ccp0301() {
    let src = "pub fn g() -> list<int> {\n    [1] + [\"s\"]\n}\n";
    assert_has(src, "CCP0301");
}

#[test]
fn bool_param_if_without_default_is_ccp0314_with_guidance() {
    let src = r#"use comfy.nodes as n;

pub graph g(flag: bool) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    if flag {
        let latent = n.EmptyLatentImage(width = 768, height = 768, batch_size = 1);
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    let diags = check(src);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "CCP0314" && d.message.contains("needs a default value")),
        "missing-default toggle must guide to a default: {diags:?}"
    );
}

#[test]
fn toggle_compound_conditions_are_allowed() {
    // 仕様 §5.2: `&&` / `||` / `!` / `==` を組み合わせたトグル条件も許可される。
    for (cond, params) in [
        ("a && b", "a: bool = true, b: bool = false"),
        ("a || b", "a: bool = true, b: bool = false"),
        ("a != b", "a: bool = true, b: bool = false"),
        ("!(a && b)", "a: bool = true, b: bool = false"),
        ("!a", "a: bool = true"),
        ("a == true", "a: bool = true"),
    ] {
        let src = format!(
            r##"use comfy.nodes as n;

pub graph g({params}) -> Image {{
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = if {cond} {{
        n.EmptyLatentImage(width = 768, height = 768, batch_size = 1)
    }} else {{
        latent
    }};
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}}
"##
        );
        assert_clean(&src);
    }
}

#[test]
fn color_format_conflict_is_ccp0317_at_check() {
    // 同一 color param への異なる形式は `check` 時点で CCP0317 (低下層だけにしない)。
    let mk = |fmt2: &str| {
        format!(
            r##"use comfy.nodes as n;

pub graph g(c1: color = "#ff8800") -> Image {{
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let _a = n.CLIPTextEncode(text = c1.to_str(fmt = "hex"), clip = ckpt.clip);
    let _b = n.CLIPTextEncode(text = c1.to_str(fmt = "{fmt2}"), clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}}
"##
        )
    };
    assert_has(&mk("rgb"), "CCP0317");
    assert_clean(&mk("hex"));
    // `.to_int` との混在も競合。
    let mixed = mk("hex").replacen(
        "text = c1.to_str(fmt = \"hex\")",
        "text = c1.to_int(fmt = \"rgb24\")",
        1,
    );
    assert_has(&mixed, "CCP0317");
}

#[test]
fn autogrow_runtime_list_param_is_ccp0314_at_check() {
    // 実行時 list param を autogrow へ渡すと `check` で CCP0314
    // (`compile` で初めて落ちる不一致をなくす)。
    let src = r#"use comfy.nodes as n;

pub graph g(gains: list<float> = [1.0, 0.5]) -> Image {
    let e = n.ComfyMathExpression(expression = "a", values = gains);
    let latent = n.EmptyLatentImage(width = e.int, height = 512, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_has(src, "CCP0314");
    // リテラルと定数束縛は可。
    assert_clean(
        &src.replace("values = gains", "values = [1.0, 0.5]")
            .replace(
                "gains: list<float> = [1.0, 0.5]",
                "_gains: list<float> = [1.0, 0.5]",
            ),
    );
    assert_clean(
        &src.replace("values = gains", "values = gains2")
            .replace(
                "let e = n.ComfyMathExpression",
                "let gains2 = [1.0, 0.5];\n    let e = n.ComfyMathExpression",
            )
            .replace(
                "gains: list<float> = [1.0, 0.5]",
                "_gains: list<float> = [1.0, 0.5]",
            ),
    );
}

#[test]
fn unused_param_and_let_warn_ccp0403() {
    let src = r#"use comfy.nodes as n;

pub graph g(unused_param: int = 42) -> Image {
    let src = n.LoadImage(image = "cfl_test.png");
    let unused_let = 123;
    n.SaveImage(images = src.image, filename_prefix = "x");
    src.image
}
"#;
    let diags = check(src);
    assert!(
        diags.iter().filter(|d| d.code == "CCP0403").count() == 2,
        "expected two CCP0403 warnings, got {diags:?}"
    );
    // `_` 始まりは意図的な未使用として警告しない。
    let src2 = src
        .replace("unused_param", "_unused_param")
        .replace("unused_let", "_unused_let");
    assert!(
        !check(&src2).iter().any(|d| d.code == "CCP0403"),
        "`_`-prefixed names must not warn: {:?}",
        check(&src2)
    );
}

#[test]
fn did_you_mean_suggestions_in_diagnostics() {
    // クラス名の typo。
    let src = VALID.replace("CheckpointLoaderSimple", "CheckpointLoaderSimpel");
    let diags = check(&src);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "CCP0202"
                && d.message.contains("did you mean `CheckpointLoaderSimple`")),
        "class typo suggestion missing: {diags:?}"
    );
    // 入力名の typo。
    let src = VALID.replace("steps = 20", "stps = 20");
    let diags = check(&src);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "CCP0304" && d.message.contains("did you mean `steps`")),
        "input typo suggestion missing: {diags:?}"
    );
    // 列挙値の typo (候補も併記される)。
    let src = VALID.replace("\"euler\"", "\"eular\"");
    let diags = check(&src);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "CCP0306" && d.message.contains("did you mean `euler`")),
        "enum typo suggestion missing: {diags:?}"
    );
    // 変数名の typo。
    let src = VALID.replace("text = prompt", "text = promt");
    let diags = check(&src);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "CCP0201" && d.message.contains("did you mean `prompt`")),
        "variable typo suggestion missing: {diags:?}"
    );
}

#[test]
fn positional_args_do_not_cascade_missing_required() {
    // 位置引数には CCP0106 のみ。必須入力欠落 (CCP0303) を重ねない。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let scaled = n.LatentUpscaleBy(latent, "nearest-exact", 2.0);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = scaled, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    let diags = check(src);
    assert!(
        diags.iter().filter(|d| d.code == "CCP0106").count() == 3,
        "expected 3x CCP0106, got {diags:?}"
    );
    assert!(
        !diags.iter().any(|d| d.code == "CCP0303"),
        "positional misuse must not cascade CCP0303: {diags:?}"
    );
}

#[test]
fn range_messages_do_not_leak_debug_format() {
    // `Some(16)..=Some(16384)` のような Rust Debug 表示を出さない。
    let src = VALID.replace("width = 512", "width = 999999");
    let diags = check(&src);
    assert!(
        diags.iter().any(|d| d.code == "CCP0307"
            && d.message.contains("16..=16384")
            && !d.message.contains("Some(")),
        "range message must be human-readable: {diags:?}"
    );
}

#[test]
fn nonconst_if_condition_is_ccp0314() {
    // bool param 以外の非定数条件 (文字列 param) は従来通り CCP0314。
    let src = r#"use comfy.nodes as n;

pub graph g(prompt: str) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    if prompt {
        let latent = n.EmptyLatentImage(width = 768, height = 768, batch_size = 1);
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_has(src, "CCP0314");
}

#[test]
fn const_if_branch_definitions_do_not_leak() {
    // 定数条件の枝でも束縛は枝の中だけ (字句スコープ)。枝の後の参照は CCP0201。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    if 1 < 2 {
        let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_has(src, "CCP0201");
    // 値を外へ出す形は `if` 式で書く。
    let src_expr = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let latent = if 1 < 2 {
        n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    } else {
        n.EmptyLatentImage(width = 256, height = 256, batch_size = 1)
    };
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src_expr);
}

#[test]
fn nonconst_for_iterator_is_ccp0314() {
    let src = VALID.replace("for scale in [1.5, 2.0]", "for scale in prompt");
    assert_has(&src, "CCP0314");
}

#[test]
fn nonconst_fstring_interpolation_is_ccp0314_at_check() {
    // 以前は check を通り compile (lower) で初めて CCP0314 になった。
    let src = VALID.replace("text = prompt", "text = f\"hi {prompt}\"");
    assert_has(&src, "CCP0314");
}

#[test]
fn nonconst_binary_operands_are_ccp0314_at_check() {
    // 実行時文字列の比較は定数専用のまま (結合 `+` は実行時可になった)。
    let src = VALID.replace("text = prompt", "text = prompt == \"x\"");
    assert_has(&src, "CCP0314");
}

#[test]
fn runtime_string_concat_is_allowed() {
    // 実行時文字列結合は StringConcatenate ノードへ低下するため許可される。
    let src = VALID.replace("text = prompt", "text = prompt + \", detailed\"");
    assert_clean(&src);
}

#[test]
fn len_on_const_list_string_and_tuple() {
    // 定数リスト・文字列・タプルの `.len` は定数として折り込まれる。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let widths = [256, 512, 1024];
    let t = (1, "x");
    let latent = n.EmptyLatentImage(width = widths.len * 100, height = "abcd".len * 100, batch_size = t.len);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src);
    // issue #40: 既定値つき list param の `.len` は const context で評価できる。
    let src2 = r#"use comfy.nodes as n;

pub graph g(gains: list<float> = [1.0, 0.5]) -> Image {
    let latent = n.EmptyLatentImage(width = gains.len * 100, height = 512, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src2);
    // 既定値の無い list param の `.len` は CCP0314。
    let src3 = src2.replace("gains: list<float> = [1.0, 0.5]", "gains: list<float>");
    assert_has(&src3, "CCP0314");
}

#[test]
fn numeric_conversion_methods() {
    // float param の `.to_int()` は INT widget へ接続できる。
    let src = VALID
        .replace("prompt: str,", "prompt: str, wf: float = 512.0,")
        .replace("width = 512", "width = wf.to_int()");
    assert_clean(&src);
    // int 定数の `.to_float()` は cfg (FLOAT) へ接続でき定数折り込みされる。
    let src = VALID.replace("cfg = 8.0", "cfg = 8.to_float()");
    assert_clean(&src);
    // seed の `.to_int()` は INT widget (KSampler.seed) へ接続できる。
    let src = VALID.replace("seed = seed", "seed = seed.to_int()");
    assert_clean(&src);
    // 定数変換は折り込まれてレンジ検査が効く (20000.0 -> 20000 > steps max)。
    let src = VALID.replace("steps = 20", "steps = 20000.0.to_int()");
    assert_has(&src, "CCP0307");
    // 実行時 int の `.to_str()` は変換ノードが無いため CCP0314。
    let src = VALID.replace("text = prompt", "text = 512.to_str()");
    let src = src.replace("prompt: str,", "prompt: str, n: int = 42,");
    let src = src.replace("512.to_str()", "n.to_str()");
    assert_has(&src, "CCP0314");
    // color への `.to_float()` は存在しない。
    let src = VALID
        .replace("prompt: str,", "prompt: str, c1: color = \"#ff8800\",")
        .replace("cfg = 8.0", "cfg = c1.to_float()");
    assert_has(&src, "CCP0313");
}

#[test]
fn reversed_range_is_ccp0316() {
    let src = VALID.replace("width = 512", "width = (5..2).len");
    let diags = check(&src);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "CCP0316" && d.message.contains("reversed range")),
        "expected reversed-range CCP0316: {diags:?}"
    );
}

#[test]
fn unknown_comfy_namespace_is_ccp0203() {
    let src = VALID.replace("use comfy.nodes as n;", "use comfy.nonexistent_std as n;");
    let diags = check(&src);
    assert!(
        diags.iter().any(|d| d.code == "CCP0203"
            && d.message
                .contains("unknown builtin namespace `comfy.nonexistent_std`")),
        "expected unknown-namespace CCP0203: {diags:?}"
    );
}

#[test]
fn runtime_neg_is_allowed_but_not_is_ccp0314() {
    // 単項 `-` は数値の実行時オペランド可 (math ノードへ低下)。
    let src = r#"use comfy.nodes as n;

pub graph g(width: int = 512) -> Image {
    let latent = n.EmptyLatentImage(width = -width, height = 512, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src);
    // `!` はコンパイル時定数のみ (既定値つき param は const context で評価可)。
    let src_not = r#"use comfy.nodes as n;

pub graph g(flag: bool) -> Image {
    let b = !flag;
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    n.SaveImage(images = n.VAEDecode(samples = latent, vae = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors").vae), filename_prefix = "x");
    latent
}
"#;
    assert_has(src_not, "CCP0314");
    // `if !flag` は §5.2 のトグル条件として許可される (複合条件は別テスト)。
    let src_toggle = r#"use comfy.nodes as n;

pub graph g(flag: bool = true) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    if !flag {
        n.SaveImage(images = image, filename_prefix = "alt");
    }
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src_toggle);
}

#[test]
fn const_arithmetic_folds_and_range_is_checked_on_result() {
    // 折り込み後の値で widget レンジ検査をする (20000 > steps.max=10000)。
    let src = VALID.replace("steps = 20", "steps = 10000 * 2");
    assert_has(&src, "CCP0307");
    // 範囲内の定数式は素通りする。
    let src = VALID.replace("steps = 20", "steps = 10 * 2");
    assert_clean(&src);
    // let 束縛した定数も被演算子にできる。
    let src = VALID.replace(
            "let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)",
            "let base = 256;\n    let latent = n.EmptyLatentImage(width = base * 2 + 512 / 2, height = (512 + 256) * 2 - 512, batch_size = 1)",
        );
    assert_clean(&src);
}

#[test]
fn runtime_param_operand_arithmetic_is_allowed() {
    // graph 引数は実行時値として四則演算できる (math ノードへ低下)。
    let src = VALID
        .replace("for scale in [1.5, 2.0]", "for scale in [1.5, 2.0]")
        .replace("width = 512, height = 512", "width = 512 * w, height = 512")
        .replace(
            "pub graph txt2img(prompt: str, seed: seed = random)",
            "pub graph txt2img(prompt: str, w: int = 1, seed: seed = random)",
        );
    assert_clean(&src);
}

#[test]
fn runtime_arithmetic_in_const_contexts_is_ccp0314() {
    // 既定値の無い param はコンパイル時文脈 (for 反復回数・範囲・if 条件・
    // f-string 補間) で使えない (issue #40 で既定値つき全型は許可される)。
    let for_src = r#"use comfy.nodes as n;

pub graph g(width: int) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = width * 2, height = 512, batch_size = 1);
    for i in 0 .. (width * 2) {
        n.SaveImage(images = n.VAEDecode(samples = latent, vae = ckpt.vae), filename_prefix = "x");
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_has(for_src, "CCP0314");
    let if_src = r#"use comfy.nodes as n;

pub graph g(width: int) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    if width * 2 > 0 {
        let extra = n.VAEDecode(samples = latent, vae = ckpt.vae);
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_has(if_src, "CCP0314");
    // f-string 補間も定数必須。
    assert_has(
        &VALID
            .replace("text = prompt", "text = f\"w{width * 2}\"")
            .replace(
                "pub graph txt2img(prompt: str, seed: seed = random)",
                "pub graph txt2img(prompt: str, width: int, seed: seed = random)",
            ),
        "CCP0314",
    );
    // 実行時比較も定数専用 (if 条件に限らず比較式自体が CCP0314)。
    assert_has(
        &if_src.replace("if width * 2 > 0", "if width > 0"),
        "CCP0314",
    );
    // 定数 0 での実行時除算は CCP0316 (常に失敗する)。
    assert_has(
        &VALID
            .replace("width = 512, height = 512", "width = w / 0, height = 512")
            .replace(
                "pub graph txt2img(prompt: str, seed: seed = random)",
                "pub graph txt2img(prompt: str, w: int = 1, seed: seed = random)",
            ),
        "CCP0316",
    );
}

#[test]
fn const_arithmetic_div_zero_overflow_nonfinite_are_ccp0316() {
    assert_has(&VALID.replace("width = 512", "width = 512 / 0"), "CCP0316");
    assert_has(&VALID.replace("width = 512", "width = 512 % 0"), "CCP0316");
    assert_has(&VALID.replace("cfg = 8.0", "cfg = 1.0 / 0.0"), "CCP0316");
    assert_has(
        &VALID.replace("width = 512", "width = 9999999999 * 9999999999"),
        "CCP0316",
    );
    assert_has(&VALID.replace("cfg = 8.0", "cfg = 1e308 * 10.0"), "CCP0316");
    // 単項の -i64::MIN もオーバーフロー。
    assert_has(
        &VALID.replace("width = 512", "width = -(-9223372036854775807 - 1)"),
        "CCP0316",
    );
}

#[test]
fn fn_const_arithmetic_propagates_to_callers() {
    let src = r#"use comfy.nodes as n;

fn doubled(x: int) -> int {
    x * 2
}

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = "cat", clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = doubled(x = 512), height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = 43,
        steps = 20,
        cfg = 8.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src);
    // 伝播した定数で widget レンジ検査も効く (40000 > steps.max=10000)。
    assert_has(
        &src.replace("steps = 20", "steps = doubled(x = 20000)"),
        "CCP0307",
    );
    // 本体内で定数に当たった式をさらに定数文脈 (f-string) で使う例。
    assert_clean(&src.replace(
        "filename_prefix = \"x\"",
        "filename_prefix = f\"w{doubled(x = 256)}\"",
    ));
}

#[test]
fn fn_arithmetic_with_runtime_arg_is_allowed() {
    let src = r#"use comfy.nodes as n;

fn doubled(x: int) -> int {
    x * 2
}

pub graph g(width: int = 512) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = doubled(x = width), height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    // 実行時引数でも `x * 2` は math ノード化されるためエラーにならない。
    assert_clean(src);
}

#[test]
fn prim_socket_outputs_link_to_widgets_and_runtime_arith() {
    // ComfyMathExpression の INT 出力は int ウィジェットへ繋げられる (実行時値)。
    let src = r#"use comfy.nodes as n;

pub graph g(width: int = 512) -> Image {
    let wide = n.ComfyMathExpression(expression = "a * 2", values = [width]);
    let latent = n.EmptyLatentImage(width = wide.int, height = 512, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_clean(src);
    // 実行時値同士の四則演算もできる (math ノード化される)。
    assert_clean(&src.replace("width = wide.int", "width = wide.int * 2"));
}

#[test]
fn range_bound_arithmetic_without_parens_is_clean() {
    // `1..2 * 2` は `1..(2 * 2)` と解釈される (範囲が最弱に結合)。
    // (下限 1: `scale_by` のレンジ 0.01..=8.0 に収めるため)
    let src = VALID.replace("for scale in [1.5, 2.0]", "for scale in 1..2 * 2");
    assert_clean(&src);
}

const MATH_GRAPH: &str = r#"use comfy.nodes as n;
use math;

pub graph g(width: int = 512, seed: seed = random) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = "cat", clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = math.add(a = width, b = 768), height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = math.div(a = 40, b = 2),
        cfg = math.add(a = 7.5, b = 0.5),
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;

#[test]
fn math_library_runtime_and_const_operands_are_clean() {
    // 実行時引数 (width) と定数 (40/2, 7.5+0.5) の混在で診断なし。
    assert_clean(MATH_GRAPH);
    // 定数折り込み後の値でレンジ検査が効く (20000 * 2 > steps.max=10000)。
    assert_has(
        &MATH_GRAPH.replace("math.div(a = 40, b = 2)", "math.mul(a = 20000, b = 2)"),
        "CCP0307",
    );
}

#[test]
fn math_library_errors() {
    // 未知の関数
    assert_has(
        &MATH_GRAPH.replace(
            "math.add(a = width, b = 768)",
            "math.nope(a = width, b = 768)",
        ),
        "CCP0202",
    );
    // sqrt は常に float を返すため int widget (width) へは CCP0308。
    assert_has(
        &MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.sqrt(a = width)"),
        "CCP0308",
    );
    // gcd は int 専用: float オペランドは CCP0308。
    assert_has(
        &MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.gcd(a = 1.5, b = 768)"),
        "CCP0308",
    );
    // gcd は定数専用: 実行時オペランドは CCP0314。
    assert_has(
        &MATH_GRAPH.replace(
            "math.add(a = width, b = 768)",
            "math.gcd(a = width, b = 768)",
        ),
        "CCP0314",
    );
    // 定数 gcd は折り込まれて使える (steps = gcd(40, 20) = 2)。
    assert_clean(&MATH_GRAPH.replace("math.div(a = 40, b = 2)", "math.gcd(a = 40, b = 20)"));
    // clamp / floor は int 結果を保ち範囲検査も折り込み後に効く。
    assert_clean(&MATH_GRAPH.replace(
        "math.add(a = width, b = 768)",
        "math.clamp(a = width, b = 64, c = 2048)",
    ));
    assert_has(
        &MATH_GRAPH.replace("math.div(a = 40, b = 2)", "math.floor(a = 20000.5)"),
        "CCP0307",
    );
    // 引数不足
    assert_has(
        &MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.add(a = width)"),
        "CCP0303",
    );
    // 未知の引数名
    assert_has(
        &MATH_GRAPH.replace(
            "math.add(a = width, b = 768)",
            "math.add(a = width, c = 768)",
        ),
        "CCP0304",
    );
    // 非数値オペランド
    assert_has(
        &MATH_GRAPH.replace(
            "math.add(a = width, b = 768)",
            "math.add(a = \"w\", b = 768)",
        ),
        "CCP0301",
    );
    // seed は数値オペランドにできない
    assert_has(
        &MATH_GRAPH.replace(
            "math.add(a = width, b = 768)",
            "math.add(a = seed, b = 768)",
        ),
        "CCP0301",
    );
    // 定数 0 除算は CCP0316
    assert_has(
        &MATH_GRAPH.replace("math.div(a = 40, b = 2)", "math.div(a = 40, b = 0)"),
        "CCP0316",
    );
}

const STRING_GRAPH: &str = r#"use comfy.nodes as n;
use string;

pub graph g(prompt: str = "cat", tags: list<str> = ["a"], seed: seed = random) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = string.trim(string = prompt), clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = string.trim(string = tags[0]), clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let sampled = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = 20,
        cfg = 8.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    let image = n.VAEDecode(samples = sampled, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = string.format(f_string = "{a}_{b}", values = ["x", prompt]));
    image
}
"#;

#[test]
fn string_library_runtime_operands_are_clean() {
    // 実行時 prompt の trim と format (リテラル values) は診断なし。
    assert_clean(STRING_GRAPH);
    // join はリストリテラルの要素が実行時でもよい (結合チェーンへ低下)。
    assert_clean(&STRING_GRAPH.replace(
        "string.format(f_string = \"{a}_{b}\", values = [\"x\", prompt])",
        "string.join(values = [prompt, \"tail\"], delimiter = \"-\")",
    ));
    // 定数折り込み: length / substring の結果が範囲式 (定数必須文脈) に使える。
    assert_clean(&STRING_GRAPH.replace(
        "let pos = n.CLIPTextEncode(text = string.trim(string = prompt), clip = ckpt.clip);",
        "for i in 0..string.length(string = string.substring(string = \"hello\", start = 1, end = 3)) {\n        let _p = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);\n    }\n    let pos = n.CLIPTextEncode(text = string.trim(string = prompt), clip = ckpt.clip);",
    ));
    // 定数 trim + length も定数文脈 (範囲辺) に使える。
    assert_clean(&STRING_GRAPH.replace(
        "let pos = n.CLIPTextEncode(text = string.trim(string = prompt), clip = ckpt.clip);",
        "for i in 0..string.length(string = string.trim(string = \" x \")) {\n        let _p = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);\n    }\n    let pos = n.CLIPTextEncode(text = string.trim(string = prompt), clip = ckpt.clip);",
    ));
}

#[test]
fn string_library_errors() {
    // 未知の関数
    assert_has(
        &STRING_GRAPH.replace("string.trim(", "string.nope("),
        "CCP0202",
    );
    // 必須引数不足 (string は既定値なし)
    assert_has(
        &STRING_GRAPH.replace(
            "string.trim(string = prompt)",
            "string.trim(mode = \"Both\")",
        ),
        "CCP0303",
    );
    // 未知の引数名
    assert_has(
        &STRING_GRAPH.replace("string.trim(string = prompt)", "string.trim(s = prompt)"),
        "CCP0304",
    );
    // 型違い (str 引数へ int)
    assert_has(
        &STRING_GRAPH.replace("string.trim(string = prompt)", "string.trim(string = 42)"),
        "CCP0301",
    );
    // int 引数へ str
    assert_has(
        &STRING_GRAPH.replace(
            "string.trim(string = prompt)",
            "string.substring(string = prompt, start = \"x\", end = 1)",
        ),
        "CCP0301",
    );
    // mode の語彙外 (定数)
    assert_has(
        &STRING_GRAPH.replace(
            "string.trim(string = prompt)",
            "string.trim(string = prompt, mode = \"both\")",
        ),
        "CCP0306",
    );
    // format の values はリストリテラル必須
    assert_has(
        &STRING_GRAPH.replace(
            "string.format(f_string = \"{a}_{b}\", values = [\"x\", prompt])",
            "string.format(f_string = \"{a}\", values = prompt)",
        ),
        "CCP0314",
    );
    // format の values 要素型違い
    assert_has(
        &STRING_GRAPH.replace(
            "string.format(f_string = \"{a}_{b}\", values = [\"x\", prompt])",
            "string.format(f_string = \"{a}\", values = [42])",
        ),
        "CCP0301",
    );
    // join の実行時リスト param は CCP0314 (長さがコンパイル時に決まらない)
    assert_has(
        &STRING_GRAPH.replace(
            "string.format(f_string = \"{a}_{b}\", values = [\"x\", prompt])",
            "string.join(values = tags)",
        ),
        "CCP0314",
    );
    // 正規表現系は常にノード低下のため、結果を定数文脈 (範囲辺) に使うと CCP0314
    assert_has(
        &STRING_GRAPH.replace(
            "let pos = n.CLIPTextEncode(text = string.trim(string = prompt), clip = ckpt.clip);",
            "for i in 0..string.length(string = string.regex_extract(string = \"abc\", regex_pattern = \"b\")) {\n        let _p = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);\n    }\n    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);",
        ),
        "CCP0314",
    );
    // 位置引数も可 (組み込み関数の規則)
    assert_clean(&STRING_GRAPH.replace("string.trim(string = prompt)", "string.trim(prompt)"));
}

#[test]
fn builtin_namespace_renames_are_diagnosed() {
    // 旧名 comfy.std / comfy.math は未知の組み込み名前空間として CCP0203。
    assert_has(
        &STRING_GRAPH.replace("use comfy.nodes as n;", "use comfy.std as n;"),
        "CCP0203",
    );
    assert_has(
        &MATH_GRAPH.replace("use math;", "use comfy.math as math;"),
        "CCP0203",
    );
    // 予約名配下の名前空間も CCP0203。
    assert_has(
        &STRING_GRAPH.replace("use string;", "use string.foo as s;"),
        "CCP0203",
    );
    assert_has(
        &MATH_GRAPH.replace("use math;", "use math.foo as m;"),
        "CCP0203",
    );
}

#[test]
fn math_positional_arguments_are_allowed() {
    // math 関数は位置引数可 (キーワードとの混在も可)。
    assert_clean(&MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.add(width, 768)"));
    assert_clean(&MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.mul(width, b = 4)"));
    // 余分な位置引数は CCP0106。
    assert_has(
        &MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.add(width, 768, 1)"),
        "CCP0106",
    );
    // 位置引数と同名キーワードの重複は CCP0305。
    assert_has(
        &MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.add(width, a = 768)"),
        "CCP0305",
    );
    // neg の位置引数も可 (単項演算子 `-width` ではなくライブラリ関数を使う)。
    assert_clean(&MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.neg(width)"));
}

#[test]
fn node_and_user_positional_arguments_are_ccp0106() {
    // ノード呼び出しの位置引数は従来通り禁止。
    assert_has(&VALID.replace("steps = 20", "20"), "CCP0106");
    // ユーザー fn 呼び出しも禁止。
    let src = r#"use comfy.nodes as n;

fn doubled(x: int) -> int {
    x * 2
}

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = doubled(512), height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    assert_has(src, "CCP0106");
    // fixed(n) の位置引数は従来の組み込みとして許される。
    assert_clean(&VALID.replace("seed: seed = random", "seed: seed = fixed(42)"));
}

#[test]
fn math_inside_fn_propagates_const_to_callers() {
    let src = MATH_GRAPH.replace("width: int = 512", "_width: int = 512").replace(
            "let latent = n.EmptyLatentImage(width = math.add(a = width, b = 768), height = 512, batch_size = 1)",
            "let latent = n.EmptyLatentImage(width = doubled(x = 256), height = 512, batch_size = 1)",
        );
    let src = format!(
            "use comfy.nodes as n;\nuse math;\nfn doubled(x: int) -> int {{\n    math.mul(a = x, b = 2)\n}}\n{}",
            src.splitn(3, '\n').nth(2).unwrap_or("")
        );
    assert_clean(&src);
    // 伝播した定数で widget レンジ検査が効く。
    assert_has(
        &src.replace(
            "steps = math.div(a = 40, b = 2)",
            "steps = doubled(x = 20000)",
        ),
        "CCP0307",
    );
}

const DYNAMIC_ENUM_GRAPH: &str = r#"use comfy.nodes as n;

pub graph g(
    ckpt: DynamicEnum = "not-in-list.safetensors",
    sampler: DynamicEnum = "bogus_sampler",
    prompt: str = "cat",
    seed: seed = random,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = ckpt);
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = 20,
        cfg = 8.0,
        sampler_name = sampler,
        scheduler = "normal",
        denoise = 1.0,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;

#[test]
fn dynamic_enum_param_bypasses_candidate_checks() {
    // 候補に無い値でも DynamicEnum なら enum widget へ接続できる。
    assert_clean(DYNAMIC_ENUM_GRAPH);
    // 通常の str パラメータでは CCP0302 になる (対照)。
    assert_has(
        &DYNAMIC_ENUM_GRAPH.replace("ckpt: DynamicEnum", "ckpt: str"),
        "CCP0302",
    );
    // DynamicEnum を数値 widget へ渡すと依然として型不一致。
    assert_has(
        &DYNAMIC_ENUM_GRAPH.replace("width = 512, height = 512", "width = sampler, height = 512"),
        "CCP0302",
    );
    // DynamicEnum は STRING widget へも普通の文字列として渡せる。
    assert_clean(
        &DYNAMIC_ENUM_GRAPH
            .replace("text = prompt", "text = sampler")
            .replace("prompt: str = \"cat\"", "_prompt: str = \"cat\""),
    );
}

#[test]
fn unchecked_bypasses_widget_range() {
    let mk = |ty: &str| {
        VALID.replace(
                "let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)",
                &format!(
                    "let steps: {ty} = 0;\n    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)"
                ),
            )
            .replace("steps = 20", "steps = steps")
    };
    // Unchecked<int> で範囲外リテラルが通る。
    assert_clean(&mk("Unchecked<int>"));
    // 旧名 Raw<int> は CCP0318 (未知の型コンストラクタ)。
    assert_has(&mk("Raw<int>"), "CCP0318");
    // 注釈なしでは CCP0307 (widget min=1)。
    assert_has(&VALID.replace("steps = 20", "steps = 0"), "CCP0307");
}

const WIDGET_SIG: &str = "pub graph txt2img(prompt: str, seed: seed = random) -> Image {";

#[test]
fn ui_hints_and_color_type_are_plain_values() {
    // `@ui(slider)` は範囲付き int の宣言型のままで使える (型は提示情報を含まない)。
    let src = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, @ui(slider, range = 1..=50) steps_w: int = 20, @ui(number) cfg_w: float = 8.0) -> Image {",
            )
            .replace("steps = 20", "steps = steps_w")
            .replace("cfg = 8.0", "cfg = cfg_w");
    assert_clean(&src);
    // `@ui(file, media = "image")` の DynamicEnum は enum widget へ接続できる。
    let src = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, @ui(file, media = \"image\") img_w: DynamicEnum = \"photo.png\") -> Image {",
            )
            .replace(
                "ckpt_name = \"v1-5-pruned-emaonly.safetensors\"",
                "ckpt_name = img_w",
            );
    assert_clean(&src);
    // color / list<color> / bool の正しい宣言・既定値は通る。
    let src = VALID.replace(
            WIDGET_SIG,
            "pub graph txt2img(prompt: str, seed: seed = random, _tint: color = \"#ff0000\", @ui(color_chart) _pal: list<color> = [\"#ff0000\", \"rgb(0, 0, 255)\"], _flag: bool = true) -> Image {",
        );
    assert_clean(&src);
    // 色値は `.to_str(fmt = ...)` で文字列化してから渡す (直接渡しは型不一致)。
    let src = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#ff0000\") -> Image {",
            )
            .replace("text = prompt", "text = tint.to_str(fmt = \"0x\")")
            .replace("txt2img(prompt: str", "txt2img(_prompt: str");
    assert_clean(&src);
    let direct = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#ff0000\") -> Image {",
            )
            .replace("text = prompt", "text = tint");
    assert_has(&direct, "CCP0302");
    // 未知の形式名は CCP0317。
    let bad_fmt = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#ff0000\") -> Image {",
            )
            .replace("text = prompt", "text = tint.to_str(fmt = \"banana\")");
    assert_has(&bad_fmt, "CCP0317");
    // `@ui(select)` / `@ui(text)` / `@ui(color)` / `@ui(file_list)` の肯定形。
    let src = VALID.replace(
            WIDGET_SIG,
            "pub graph txt2img(prompt: str, seed: seed = random, @ui(select) _sel: DynamicEnum = \"euler\", @ui(text) _note: str = \"hi\", @ui(color) _tint2: color = \"#00ff00\", @ui(file_list, media = \"image\") _imgs: list<DynamicEnum> = [\"a.png\"]) -> Image {",
        );
    assert_clean(&src);
    // `.to_int(fmt = ...)` は int として INT widget へ接続できる。
    let src = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#2266ff\") -> Image {",
            )
            .replace("seed = seed", "seed = tint.to_int(fmt = \"rgba32\")")
            .replace("seed: seed = random", "_seed: seed = random");
    assert_clean(&src);
    // 定数色の `.to_int()` は定数へ折り込まれる (既定値 rgb24、0x28 = 40)。
    assert_clean(
        &VALID
            .replace("let pos =", "let c: color = \"#000028\";\n    let pos =")
            .replace("steps = 20", "steps = c.to_int()"),
    );
    // 未知の整数形式は CCP0317、位置引数は CCP0106、重複 fmt は CCP0305。
    let bad_int_fmt = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#2266ff\") -> Image {",
            )
            .replace("seed = seed", "seed = tint.to_int(fmt = \"banana\")");
    assert_has(&bad_int_fmt, "CCP0317");
    let pos_int = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#2266ff\") -> Image {",
            )
            .replace("seed = seed", "seed = tint.to_int(\"rgb24\")");
    assert_has(&pos_int, "CCP0106");
    let dup_int = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#2266ff\") -> Image {",
            )
            .replace("seed = seed", "seed = tint.to_int(fmt = \"rgb24\", fmt = \"rgba32\")");
    assert_has(&dup_int, "CCP0305");
}

#[test]
fn ui_hint_mismatches_are_ccp0317() {
    let with_param = |decl: &str| {
        VALID.replace(
            WIDGET_SIG,
            &format!("pub graph txt2img(prompt: str, seed: seed = random, {decl}) -> Image {{"),
        )
    };
    // ヒント種別と宣言型の不一致
    assert_has(&with_param("@ui(checkbox) bad: str = \"x\""), "CCP0317");
    assert_has(&with_param("@ui(toggle) bad: str = \"x\""), "CCP0317");
    // `@ui(toggle)` の肯定形 (bool のスイッチ表示)。
    assert_clean(&with_param("@ui(toggle) _tg: bool = true"));
    // `@ui(step = ...)` は int / float にだけ付けられる (issue #38)。
    assert_clean(&with_param(
        "@ui(slider, step = 8, range = 1..=100) _st: int = 20",
    ));
    assert_clean(&with_param("@ui(number, step = 0.1) _step: float = 0.5"));
    assert_has(
        &with_param("@ui(text, step = 1) bad: str = \"x\""),
        "CCP0317",
    );
    assert_has(&with_param("@ui(number, step = 0) bad: int = 1"), "CCP0317");
    assert_has(
        &with_param("@ui(number, step = -2) bad: int = 1"),
        "CCP0317",
    );
    assert_has(&with_param("@ui(slider) bad: str = \"x\""), "CCP0317");
    // slider には範囲が要る
    assert_has(&with_param("@ui(slider) lv: float = 0.5"), "CCP0317");
    // 未知の種別
    assert_has(&with_param("@ui(bogus) lv: bool = true"), "CCP0317");
    // 色でない既定値
    assert_has(&with_param("tint: color = \"banana\""), "CCP0317");
    assert_has(
        &with_param("pal: list<color> = [\"#ff0000\", \"banana\"]"),
        "CCP0317",
    );
    // 拡張子が媒体と合わない既定値
    assert_has(
        &with_param("@ui(file, media = \"image\") img_w: DynamicEnum = \"song.mp3\""),
        "CCP0317",
    );
    assert_has(
        &with_param("@ui(file, media = \"audio\") snd_w: DynamicEnum = \"pic.png\""),
        "CCP0317",
    );
    // `.get()` は存在しない (CCP0313)
    assert_has(
        &VALID.replace("steps = 20", "steps = prompt.get()"),
        "CCP0313",
    );
    // `@ui(text)` は DynamicEnum を受けない (select との区別)
    assert_has(
        &with_param("@ui(text) sel: DynamicEnum = \"euler\""),
        "CCP0317",
    );
    // `let` 注釈の list<color> でも色でない要素は CCP0317
    assert_has(
        &VALID.replace(
            "let pos =",
            "let pal2: list<color> = [\"banana\"];\n    let pos =",
        ),
        "CCP0317",
    );
}

#[test]
fn ui_range_argument_is_validated() {
    // issue #60: 値域は型ではなく @ui(range = ...) で宣言する。
    let with_param = |decl: &str| {
        VALID.replace(
            WIDGET_SIG,
            &format!("pub graph txt2img(prompt: str, seed: seed = random, {decl}) -> Image {{"),
        )
    };
    // 正常形: slider / number とも範囲を付けられる。
    assert_clean(&with_param("@ui(slider, range = 1..=100) _n: int = 20"));
    assert_clean(&with_param("@ui(number, range = 0.0..1.0) _f: float = 0.5"));
    assert_clean(&with_param("@ui(slider, range = -10..100) _n: int = 0"));
    // slider には range が必須 (両端)。
    assert_has(&with_param("@ui(slider) _n: int = 20"), "CCP0317");
    // 範囲外の既定値は CCP0307 (排他上限を含む)。
    assert_has(
        &with_param("@ui(slider, range = 1..=100) _n: int = 200"),
        "CCP0307",
    );
    assert_has(
        &with_param("@ui(slider, range = 1..100) _n: int = 100"),
        "CCP0307",
    );
    assert_has(
        &with_param("@ui(number, range = 0.0..=1.0) _f: float = 1.5"),
        "CCP0307",
    );
    // range は数値型のパラメータにだけ付けられる。
    assert_has(
        &with_param("@ui(text, range = 1..=100) bad: str = \"x\""),
        "CCP0317",
    );
    // 境界は数値リテラルでなければならない。
    assert_has(
        &with_param("@ui(slider, range = prompt..100) bad: int = 1"),
        "CCP0317",
    );
    assert_has(
        &with_param("@ui(slider, range = 100) bad: int = 1"),
        "CCP0317",
    );
    // 旧絞り込み型の綴りは構文エラーになる (check() のパース前提を通らないため直接確認する)。
    let (file, parse_diags) =
        comfyc_syntax::parse_source(&with_param("@ui(number) bad: int<1..=100> = 1"));
    assert!(
        parse_diags.iter().any(|d| d.code == "CCP0101"),
        "old refined spelling must be a syntax error: {parse_diags:?}"
    );
    let _ = file;
}

#[test]
fn ui_textarea_radio_tags_and_custom_hints() {
    // 10-custom-widgets.md §6: 新しい宣言的コントロールと `@ui(custom)` の肯定形。
    let with_param = |decl: &str| {
        VALID.replace(
            WIDGET_SIG,
            &format!("pub graph txt2img(prompt: str, seed: seed = random, {decl}) -> Image {{"),
        )
    };
    assert_clean(&with_param("@ui(textarea) _note: str = \"hi\""));
    assert_clean(&with_param(
        "@ui(commentable_textarea) _lines: str = \"a\\nb\"",
    ));
    assert_has(
        &with_param("@ui(commentable_textarea) bad: int = 1"),
        "CCP0317",
    );
    assert_clean(&with_param("@ui(radio) _sel: DynamicEnum = \"euler\""));
    assert_clean(&with_param("@ui(tags) _tags: list<str> = [\"a\", \"b\"]"));
    assert_clean(&with_param(
        "@ui(tags) _tags: list<DynamicEnum> = [\"a.png\"]",
    ));
    // 種別と型の不一致は CCP0317 (select との区別を含む)。
    assert_has(&with_param("@ui(textarea) bad: int = 1"), "CCP0317");
    assert_has(&with_param("@ui(radio) bad: str = \"euler\""), "CCP0317");
    assert_has(&with_param("@ui(tags) bad: list<int> = [1]"), "CCP0317");
    assert_has(&with_param("@ui(tags) bad: str = \"a\""), "CCP0317");

    // `@ui(custom)` は宣言型を選ばず (list<float> / int / bool / color)、
    // option は定数リテラル (文字列・数値・真理値・リスト・レコード・負数) が書ける。
    // `media` も custom では通常の option として扱われる。
    assert_clean(&with_param(
        "@ui(custom, plugin = \"xy-curve\", width = 220, height = 80.5, label = \"curve\", on = true, points = [0.0, 1.0], bounds = {min: 0.0, max: 1.0}, neg = -3, media = \"curve\") _curve: list<float> = [0.0, 0.0]",
    ));
    assert_clean(&with_param(
        "@ui(custom, plugin = \"xy-curve\") _n: int = 3",
    ));
    assert_clean(&with_param("@ui(custom, plugin = \"x\") _f: bool = true"));
    assert_clean(&with_param(
        "@ui(custom, plugin = \"x\") _c: color = \"#ff0000\"",
    ));
    // plugin は必須で、id 形式 ([a-z0-9][a-z0-9_-]{0,63}) でなければならない。
    assert_has(&with_param("@ui(custom) _x: int = 1"), "CCP0317");
    assert_has(
        &with_param("@ui(custom, plugin = 42) _x: int = 1"),
        "CCP0317",
    );
    assert_has(
        &with_param("@ui(custom, plugin = \"XY-Curve\") _x: int = 1"),
        "CCP0317",
    );
    assert_has(
        &with_param("@ui(custom, plugin = \"../evil\") _x: int = 1"),
        "CCP0317",
    );
    assert_has(
        &with_param("@ui(custom, plugin = \"\") _x: int = 1"),
        "CCP0317",
    );
    assert_has(
        &with_param("@ui(custom, plugin = \"-lead\") _x: int = 1"),
        "CCP0317",
    );
    // option は定数リテラルに限る (変数参照・式は不可) ことと、重複禁止。
    assert_has(
        &with_param("@ui(custom, plugin = \"x\", size = prompt) _x: int = 1"),
        "CCP0317",
    );
    assert_has(
        &with_param("@ui(custom, plugin = \"x\", size = 220 + 1) _x: int = 1"),
        "CCP0317",
    );
    assert_has(
        &with_param("@ui(custom, plugin = \"x\", plugin = \"y\") _x: int = 1"),
        "CCP0317",
    );
    assert_has(
        &with_param("@ui(custom, plugin = \"x\", width = 1, width = 2) _x: int = 1"),
        "CCP0317",
    );
    // `plugin` は custom 以外の種別では未知の引数であり、`media` の重複も CCP0317。
    assert_has(
        &with_param("@ui(slider, plugin = \"x\", range = 1..=50) lv: int = 20"),
        "CCP0317",
    );
    assert_has(
        &with_param(
            "@ui(file, media = \"image\", media = \"image\") img_w: DynamicEnum = \"a.png\"",
        ),
        "CCP0317",
    );
    // custom でも graph パラメータに宣言できない型は従来通り CCP0315。
    assert_has(
        &with_param("@ui(custom, plugin = \"x\") img: IMAGE"),
        "CCP0315",
    );
}

#[test]
fn v2_registry_and_call_diagnostics() {
    // 未知の属性は CCP0209
    assert_has(
        &VALID.replace("let pos =", "@bogus\n    let pos ="),
        "CCP0209",
    );
    // `@bypass` に `if` が無い形は CCP0209
    assert_has(
        &VALID.replace("let pos =", "@bypass\n    let pos ="),
        "CCP0209",
    );
    // `@limit` は宣言ではなく `for` 文に付く (宣言形は CCP0209)
    assert_has(
        &VALID.replace("let pos =", "@limit(unroll = 4)\n    let pos ="),
        "CCP0209",
    );
    // `@limit(unroll = 1)` の `for` は 2 要素で CCP0404
    assert_has(
        &VALID.replace(
            "for scale in [1.5, 2.0] {",
            "@limit(unroll = 1)\n    for scale in [1.5, 2.0] {",
        ),
        "CCP0404",
    );
    // 裸のノード呼び出しは CCP0203 (修飾必須)
    assert_has(
        &VALID.replace("n.CheckpointLoaderSimple", "CheckpointLoaderSimple"),
        "CCP0203",
    );
    // 平たい int パラメータを注釈付き let 経由で widget へ渡すのも可 (絞り込み型は廃止)
    assert_clean(
        &VALID
            .replace(
                "pub graph txt2img(prompt: str, seed: seed = random)",
                "pub graph txt2img(prompt: str, seed: seed = random, nsteps: int = 20)",
            )
            .replace(
                "let latent = n.KSampler(",
                "let bounded: int = nsteps;\n    let latent = n.KSampler(",
            )
            .replace("steps = 20", "steps = bounded"),
    );
    // ただし平たい int パラメータを直接 widget 入力へ渡すのは従来通り可
    let direct = VALID.replace(
        "pub graph txt2img(prompt: str, seed: seed = random)",
        "pub graph txt2img(prompt: str, seed: seed = random, nsteps: int = 20)",
    );
    let direct = direct.replace("steps = 20", "steps = nsteps");
    assert_clean(&direct);
    // f-string のリテラル波括弧 `\u{7b}` が補間と誤認されない
    assert_clean(&VALID.replace("f\"x{scale}\"", "f\"x\\u{7b}scale\\u{7d}\""));
    // Unit の束縛は CCP0311
    assert_has(
        &VALID.replace(
            "let pos =",
            "let u = n.SaveImage(images = latent, filename_prefix = \"z\");\n    let pos =",
        ),
        "CCP0311",
    );
}

#[test]
fn const_context_accepts_defaulted_params_of_all_types() {
    // issue #40: const context への param 参照を全型へ一般化する。
    let src = r#"use comfy.nodes as n;

pub graph g(width: int = 512, count: int = 2, tag: str = "a", sizes: list<int> = [64, 128], hi: bool = true) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let w = if width > 256 && hi { width } else { 256 };
    let mut latent = n.EmptyLatentImage(width = w, height = sizes.len * 256, batch_size = 1);
    for i in 0 .. count {
        let rate = 1.0 + i.to_float() * 0.1;
        latent = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = rate);
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = f"out_{tag}_{width}");
    image
}
"#;
    assert_clean(src);
    // 既定値が無い param は従来通り CCP0314。
    let no_default = src
        .replace("count: int = 2", "count: int")
        .replace("tag: str = \"a\"", "tag: str");
    assert_has(&no_default, "CCP0314");
}

use super::*;
use serde_json::json;

fn test_schema() -> SchemaSet {
    comfyc_schema::normalize_object_info(&json!({
        "CheckpointLoaderSimple": {
            "input": { "required": {
                "ckpt_name": ["COMBO", {"options": ["v1-5-pruned-emaonly.safetensors"]}]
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
                "seed": ["INT", {"default": 0, "min": 0, "max": 1000000000000000i64, "control_after_generate": true}],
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
        "ImageSharpen": {
            "input": { "required": {
                "image": ["IMAGE", {}],
                "sharpen_radius": ["FLOAT", {"default": 1.0, "min": 0.0, "max": 10.0}]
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
        "PreviewAudio": {
            "input": { "required": { "audio": ["AUDIO", {}] } },
            "output": ["AUDIO"],
            "output_name": ["AUDIO"],
            "output_node": true
        },
        "MatchSharpen": {
            "input": { "required": {
                "image": ["IMAGE", {}],
                "sharpen_radius": ["INT", {"default": 1, "min": 0, "max": 10}]
            }},
            "output": ["COMFY_MATCHTYPE_V3"],
            "output_name": ["IMAGE"]
        },
        "ComfyMathExpression": {
            "input": { "required": {
                "expression": ["STRING", {"default": "a + b"}],
                "values": ["COMFY_AUTOGROW_V3", {"template": {
                    "input": {"required": {}, "optional": {"value": ["FLOAT,INT,BOOLEAN", {}]}},
                    "names": ["a", "b", "c"], "min": 1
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
        },
        "StringFormat": {
            "input": { "required": {
                "values": ["COMFY_AUTOGROW_V3", {"template": {
                    "input": {"required": {}, "optional": {"value": ["*", {}]}},
                    "names": ["a", "b", "c"], "min": 0
                }}],
                "f_string": ["STRING", {"default": "{a}", "multiline": true}]
            }},
            "output": ["STRING"],
            "output_name": ["STRING"]
        },
        "StringSubstring": {
            "input": { "required": {
                "string": ["STRING", {"multiline": true}],
                "start": ["INT", {"default": 0}],
                "end": ["INT", {"default": 10}]
            }},
            "output": ["STRING"],
            "output_name": ["STRING"]
        },
        "StringLength": {
            "input": { "required": { "string": ["STRING", {"multiline": true}] } },
            "output": ["INT"],
            "output_name": ["length"]
        },
        "StringTrim": {
            "input": { "required": {
                "string": ["STRING", {"multiline": true}],
                "mode": [["Both", "Left", "Right"]]
            }},
            "output": ["STRING"],
            "output_name": ["STRING"]
        },
        "CaseConverter": {
            "input": { "required": {
                "string": ["STRING", {"multiline": true}],
                "mode": [["UPPERCASE", "lowercase", "Capitalize", "Title Case"]]
            }},
            "output": ["STRING"],
            "output_name": ["STRING"]
        },
        "StringReplace": {
            "input": { "required": {
                "string": ["STRING", {"multiline": true}],
                "find": ["STRING", {"multiline": true}],
                "replace": ["STRING", {"multiline": true}]
            }},
            "output": ["STRING"],
            "output_name": ["STRING"]
        },
        "StringContains": {
            "input": { "required": {
                "string": ["STRING", {"multiline": true}],
                "substring": ["STRING", {"multiline": true}],
                "case_sensitive": ["BOOLEAN", {"default": true}]
            }},
            "output": ["BOOLEAN"],
            "output_name": ["contains"]
        },
        "StringCompare": {
            "input": { "required": {
                "string_a": ["STRING", {"multiline": true}],
                "string_b": ["STRING", {"multiline": true}],
                "mode": [["Starts With", "Ends With", "Equal"]],
                "case_sensitive": ["BOOLEAN", {"default": true}]
            }},
            "output": ["BOOLEAN"],
            "output_name": ["BOOLEAN"]
        },
        "RegexMatch": {
            "input": { "required": {
                "string": ["STRING", {"multiline": true}],
                "regex_pattern": ["STRING", {"multiline": true}],
                "case_insensitive": ["BOOLEAN", {"default": true}],
                "multiline": ["BOOLEAN", {"default": false}],
                "dotall": ["BOOLEAN", {"default": false}]
            }},
            "output": ["BOOLEAN"],
            "output_name": ["matches"]
        },
        "RegexExtract": {
            "input": { "required": {
                "string": ["STRING", {"multiline": true}],
                "regex_pattern": ["STRING", {"multiline": true}],
                "mode": [["First Match", "All Matches", "First Group", "All Groups"]],
                "case_insensitive": ["BOOLEAN", {"default": true}],
                "multiline": ["BOOLEAN", {"default": false}],
                "dotall": ["BOOLEAN", {"default": false}],
                "group_index": ["INT", {"default": 1}]
            }},
            "output": ["STRING"],
            "output_name": ["STRING"]
        },
        "RegexReplace": {
            "input": { "required": {
                "string": ["STRING", {"multiline": true}],
                "regex_pattern": ["STRING", {"multiline": true}],
                "replace": ["STRING", {"multiline": true}]
            }},
            "output": ["STRING"],
            "output_name": ["STRING"]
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
        "DynExtender": {
            "input": { "required": {
                "model": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                    {"key": "a", "inputs": {"required": {
                        "video": ["VIDEO", {}],
                        "refs": ["COMFY_AUTOGROW_V3", {"template": {
                            "input": {"required": {"image": ["IMAGE", {}]}},
                            "prefix": "ref", "min": 0, "max": 5
                        }}],
                        "format": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                            {"key": "mp4", "inputs": {"required": {"crf": ["INT", {"default": 18}]}}}
                        ]}]
                    }}},
                    {"key": "b", "inputs": {"required": {}}}
                ]}]
            }},
            "output": ["IMAGE"],
            "output_name": ["IMAGE"]
        }
    }))
}

fn lower(src: &str) -> (Graph, Vec<Diagnostic>) {
    let (file, parse_diags) = comfyc_syntax::parse_source(src);
    assert!(parse_diags.is_empty(), "source must parse: {parse_diags:?}");
    let (graph, diags) = lower_file(&file, &test_schema(), None);
    (graph.expect("graph must lower"), diags)
}

#[test]
fn lowers_fully_qualified_comfy_nodes_calls() {
    // issue #12: `comfy.nodes.<Class>` も `n.<Class>` と同じノードを生成する。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let img = comfy.nodes.VAEDecode(samples = n.EmptyLatentImage(width = 64, height = 64, batch_size = 1), vae = ckpt.vae);
    let sharp = comfy.nodes.ImageSharpen(image = img, sharpen_radius = 1.0);
    comfy.nodes.SaveImage(images = sharp);
    sharp
}
"#;
    let (graph, diags) = lower(src);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
    assert_eq!(nodes_of(&graph, "VAEDecode").len(), 1);
    assert_eq!(nodes_of(&graph, "ImageSharpen").len(), 1);
    assert_eq!(nodes_of(&graph, "SaveImage").len(), 1);
}

fn node<'a>(graph: &'a Graph, class: &str) -> &'a Node {
    graph
        .nodes
        .iter()
        .find(|n| n.class == class)
        .unwrap_or_else(|| panic!("node {class} must exist"))
}

fn nodes_of<'a>(graph: &'a Graph, class: &str) -> Vec<&'a Node> {
    graph.nodes.iter().filter(|n| n.class == class).collect()
}

const TXT2IMG: &str = r#"use comfy.nodes as n;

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

#[test]
fn exponential_helper_inlining_hits_expansion_budget() {
    // 各ヘルパが前段を2回呼ぶと葉ノードは指数的に増える。
    // 予算 (eval 回数 / ノード数) で CCP0404 に落とし、無制限に展開しないこと。
    let schema = comfyc_schema::normalize_object_info(&json!({
        "LoadImage": {
            "input": { "required": { "image": ["COMBO", {"options": ["a.png"]}] } },
            "output": ["IMAGE"], "output_name": ["IMAGE"]
        },
        "ImageSharpen": {
            "input": { "required": {
                "image": ["IMAGE", {}],
                "sharpen_radius": ["FLOAT", {"default": 1.0, "min": 0.0, "max": 10.0}]
            }},
            "output": ["IMAGE"], "output_name": ["IMAGE"]
        }
    }));
    let mut src = String::from(
        "use comfy.nodes as n;\n\
         fn d0(img: Image) -> Image { n.ImageSharpen(image = img, sharpen_radius = 1.0) }\n",
    );
    for i in 1..=22 {
        let prev = i - 1;
        src.push_str(&format!(
            "fn d{i}(img: Image) -> Image {{ let a = d{prev}(img = img); d{prev}(img = a) }}\n"
        ));
    }
    src.push_str(
        "pub graph g() -> Image { let img = n.LoadImage(image = \"a.png\"); d22(img = img) }\n",
    );
    let (file, parse_diags) = comfyc_syntax::parse_source(&src);
    assert!(parse_diags.is_empty(), "source must parse: {parse_diags:?}");
    let (_graph, diags) = lower_file(&file, &schema, None);
    assert!(
        diags.iter().any(|d| d.code == "CCP0404"),
        "exponential inlining must hit the expansion budget: {diags:?}"
    );
}

#[test]
fn lowers_txt2img_shape() {
    let (graph, diags) = lower(TXT2IMG);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Warning),
        "{diags:?}"
    );
    assert!(diags.iter().all(|d| d.code == "CCP0402"), "{diags:?}");

    // パスベース id
    for n in &graph.nodes {
        assert!(
            n.id.starts_with("txt2img/"),
            "id must be path-based: {}",
            n.id
        );
        assert!(n.id.contains('#'), "id must contain unroll index: {}", n.id);
    }

    let sampler = node(&graph, "KSampler");
    // seed param は index 1
    assert_eq!(
        sampler.inputs["seed"],
        InputValue::Param {
            index: 1,
            format: None
        }
    );
    assert_eq!(
        sampler.inputs["steps"],
        InputValue::Const(ConstValue::Int(20))
    );
    match &sampler.inputs["model"] {
        InputValue::Link { node, slot } => {
            assert!(node.contains("CheckpointLoaderSimple"), "{node}");
            assert_eq!(*slot, 0);
        }
        other => panic!("model must be a link, got {other:?}"),
    }

    // 出力ノード: ループ内2つ + 最後1つ
    assert_eq!(graph.outputs.len(), 3);
    // ループ展開で LatentUpscaleBy が2つ、パスに for[i] を含む
    let upscales = nodes_of(&graph, "LatentUpscaleBy");
    assert_eq!(upscales.len(), 2);
    assert!(
        upscales.iter().any(|n| n.id.contains("for[0]")),
        "{upscales:?}"
    );
    assert!(
        upscales.iter().any(|n| n.id.contains("for[1]")),
        "{upscales:?}"
    );

    // params: prompt(0), seed(1, 既定 random のため None)
    assert_eq!(graph.params.len(), 2);
    assert_eq!(graph.params[0].name, "prompt");
    assert_eq!(graph.params[1].default, None);
}

#[test]
fn ui_range_param_and_list_element_are_kept() {
    // issue #60: 範囲は型ではなく @ui(range = ...) で宣言する。
    let src = r#"use comfy.nodes as n;

pub graph g(
    @ui(slider, range = 64..2048) width: int = 512,
    @ui(slider, range = 0.0..1.0) denoise: float = 0.6,
    scales: list<float>,
) -> Image {
    let latent = n.EmptyLatentImage(width = width, height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = scales);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    let (graph, _diags) = lower(src);
    let by_name = |name: &str| graph.params.iter().find(|p| p.name == name).expect(name);
    let width = by_name("width");
    assert_eq!(width.ty, "int");
    assert_eq!(width.min, Some(ConstValue::Int(64)));
    // 排他上限 ..2048 は包括的 2047 へ丸める (@ui(range = 64..2048))
    assert_eq!(width.max, Some(ConstValue::Int(2047)));
    assert!(!width.max_exclusive);
    let denoise = by_name("denoise");
    assert_eq!(denoise.min, Some(ConstValue::Float(0.0)));
    assert_eq!(denoise.max, Some(ConstValue::Float(1.0)));
    assert!(denoise.max_exclusive, "float の排他上限は排他のまま残す");
    assert_eq!(by_name("scales").element_ty.as_deref(), Some("float"));
    assert_eq!(by_name("scales").min, None);
}

#[test]
fn unchecked_param_ty_string_unwraps_inner_type() {
    // Unchecked<T> は内側の型名で recipe へ記録される。
    let src = r#"use comfy.nodes as n;

pub graph g(steps: Unchecked<int> = 0, scale: Unchecked<float> = 1.5) -> Image {
    let latent = n.EmptyLatentImage(width = steps, height = 512, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    let (graph, _diags) = lower(src);
    let by_name = |name: &str| graph.params.iter().find(|p| p.name == name).expect(name);
    assert_eq!(by_name("steps").ty, "int");
    assert_eq!(by_name("scale").ty, "float");
}

#[test]
fn cse_merges_identical_calls() {
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let a = n.CLIPTextEncode(text = "x", clip = ckpt.clip);
    let b = n.CLIPTextEncode(text = "x", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = a,
        negative = b,
        latent_image = latent,
        seed = 1,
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
    let (graph, _diags) = lower(src);
    assert_eq!(
        nodes_of(&graph, "CLIPTextEncode").len(),
        1,
        "CSE must merge"
    );
    let sampler = node(&graph, "KSampler");
    let pos_target = match &sampler.inputs["positive"] {
        InputValue::Link { node, .. } => node.clone(),
        other => panic!("positive link expected, got {other:?}"),
    };
    let neg_target = match &sampler.inputs["negative"] {
        InputValue::Link { node, .. } => node.clone(),
        other => panic!("negative link expected, got {other:?}"),
    };
    assert_eq!(pos_target, neg_target);
}

#[test]
fn no_cse_attr_keeps_duplicates() {
    let src = r##"
use comfy.nodes as n;
pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let a = n.CLIPTextEncode(text = "x", clip = ckpt.clip);
    @no_cse
    let b = n.CLIPTextEncode(text = "x", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = n.KSampler(model = ckpt.model, positive = a, negative = b, latent_image = latent,
                        seed = 1, steps = 20, cfg = 8.0,
                        sampler_name = "euler", scheduler = "normal", denoise = 1.0);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"##;
    let (graph, _diags) = lower(src);
    assert_eq!(
        nodes_of(&graph, "CLIPTextEncode").len(),
        2,
        "no_cse must keep both"
    );
}

#[test]
fn return_image_without_sink_gets_auto_preview() {
    // SaveImage のような出力ノード呼び出しが無くても、戻り値が IMAGE なら
    // PreviewImage が自動シンクとして合成される (冗長な SaveImage 不要)。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let image = n.ImageSharpen(
        image = n.VAEDecode(samples = latent, vae = ckpt.vae),
        sharpen_radius = 1.0,
    );
    image
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "diags: {diags:?}"
    );
    let pv = node(&graph, "PreviewImage");
    assert!(
        graph.outputs.contains(&pv.id),
        "outputs: {:?}",
        graph.outputs
    );
    assert!(
        matches!(pv.inputs.get("images"), Some(InputValue::Link { .. })),
        "preview inputs: {:?}",
        pv.inputs
    );
    assert!(nodes_of(&graph, "SaveImage").is_empty());
}

#[test]
fn return_matchtype_image_without_sink_gets_auto_preview() {
    // COMFY_MATCHTYPE_V3 の出力でも、入力リンクから IMAGE と解決できれば自動シンクする。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let img = n.MatchSharpen(
        image = n.VAEDecode(samples = latent, vae = ckpt.vae),
        sharpen_radius = 1,
    );
    img
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "diags: {diags:?}"
    );
    let pv = node(&graph, "PreviewImage");
    assert!(
        graph.outputs.contains(&pv.id),
        "outputs: {:?}",
        graph.outputs
    );
}

#[test]
fn subgraph_return_exposes_outputs_without_preview_sink() {
    // `@subgraph` 宣言 (issue #33): Preview シンクを合成せず、戻り値の
    // ノード出力を return_outputs / outputs として露出する。
    let src = r#"use comfy.nodes as n;

@subgraph
pub graph g(width: int = 512) -> Latent {
    let latent = n.EmptyLatentImage(width = width, height = 512, batch_size = 1);
    latent
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "diags: {diags:?}"
    );
    let empty = node(&graph, "EmptyLatentImage");
    assert!(
        graph.outputs.contains(&empty.id),
        "outputs: {:?}",
        graph.outputs
    );
    assert_eq!(
        graph.return_outputs,
        vec![(empty.id.clone(), 0)],
        "return_outputs: {:?}",
        graph.return_outputs
    );
    assert!(nodes_of(&graph, "PreviewImage").is_empty());
}

#[test]
fn subgraph_record_return_exposes_all_handles() {
    // 戻り値が record の場合は各フィールドのノード出力がすべて露出される。
    let src = r#"use comfy.nodes as n;

@subgraph
pub graph g() -> {model: Model, clip: Clip} {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    {model: ckpt.model, clip: ckpt.clip}
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "diags: {diags:?}"
    );
    assert_eq!(graph.return_outputs.len(), 2, "{:?}", graph.return_outputs);
    let ckpt = node(&graph, "CheckpointLoaderSimple");
    assert!(graph.return_outputs.contains(&(ckpt.id.clone(), 0)));
    assert!(graph.return_outputs.contains(&(ckpt.id.clone(), 1)));
}

#[test]
fn return_list_image_without_sink_gets_auto_preview_per_element() {
    // `list<Image>` の戻り値は要素ごとに PreviewImage が合成され、複数画像の出力になる。
    let src = r#"use comfy.nodes as n;

pub graph g() -> list<Image> {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let img = n.VAEDecode(samples = latent, vae = ckpt.vae);
    let up = n.ImageSharpen(image = img, sharpen_radius = 1);
    [img, up]
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "diags: {diags:?}"
    );
    let previews = nodes_of(&graph, "PreviewImage");
    assert_eq!(previews.len(), 2, "outputs: {:?}", graph.outputs);
    for pv in &previews {
        assert!(
            graph.outputs.contains(&pv.id),
            "outputs: {:?}",
            graph.outputs
        );
    }
}

#[test]
fn return_record_without_sink_gets_auto_preview_per_field() {
    // record 戻り値はフィールドごとにシンクされ、IMAGE フィールドだけが Preview になる。
    let src = r#"use comfy.nodes as n;

pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let img = n.VAEDecode(samples = latent, vae = ckpt.vae);
    let up = n.ImageSharpen(image = img, sharpen_radius = 1);
    {left: img, right: up, raw: latent}
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "diags: {diags:?}"
    );
    let previews = nodes_of(&graph, "PreviewImage");
    assert_eq!(previews.len(), 2, "outputs: {:?}", graph.outputs);
    // latent フィールドはシンクされない (出力は Preview のみ)。
    assert!(
        graph.outputs.iter().all(|id| id.contains("PreviewImage")),
        "outputs: {:?}",
        graph.outputs
    );
}

#[test]
fn tuple_positional_access_lowering() {
    // `(a, b).0` は先頭要素を指す (Rust 流の位置アクセス)。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let img = n.VAEDecode(samples = latent, vae = ckpt.vae);
    let pair = (img, n.ImageSharpen(image = img, sharpen_radius = 1));
    pair.0
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "diags: {diags:?}"
    );
    let pv = node(&graph, "PreviewImage");
    assert!(
        graph.outputs.contains(&pv.id),
        "outputs: {:?}",
        graph.outputs
    );
    // pair.0 は img (VAEDecode) を指すので、Sharpen は到達不能として落ちる。
    assert!(nodes_of(&graph, "ImageSharpen").is_empty());
}

#[test]
fn tuple_return_gets_auto_preview_per_element() {
    let src = r#"use comfy.nodes as n;

pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let img = n.VAEDecode(samples = latent, vae = ckpt.vae);
    let up = n.ImageSharpen(image = img, sharpen_radius = 1);
    (img, up)
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "diags: {diags:?}"
    );
    assert_eq!(nodes_of(&graph, "PreviewImage").len(), 2);
}

#[test]
fn list_index_lowering() {
    // `xs[1]` はリストの2番目の要素を指す。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let img = n.VAEDecode(samples = latent, vae = ckpt.vae);
    let xs = [img, n.ImageSharpen(image = img, sharpen_radius = 1)];
    xs[1]
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "diags: {diags:?}"
    );
    let pv = node(&graph, "PreviewImage");
    // Preview の入力は ImageSharpen (xs[1]) を指す。
    match pv.inputs.get("images") {
        Some(InputValue::Link { node, .. }) => {
            assert!(node.contains("ImageSharpen"), "link: {node}");
        }
        other => panic!("unexpected preview input: {other:?}"),
    }
}

#[test]
fn unreachable_nodes_are_pruned_with_ccp0402() {
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let extra = n.CLIPTextEncode(text = "unused", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    let (graph, diags) = lower(src);
    assert_eq!(
        nodes_of(&graph, "CLIPTextEncode").len(),
        0,
        "unused node must be pruned"
    );
    assert!(diags.iter().any(|d| d.code == "CCP0402"), "{diags:?}");
}

#[test]
fn bypass_returns_pass_through_handle() {
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    @bypass(if = true)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    let (graph, _diags) = lower(src);
    assert_eq!(
        nodes_of(&graph, "VAEDecode").len(),
        0,
        "bypassed node must not be emitted"
    );
    let save = node(&graph, "SaveImage");
    match &save.inputs["images"] {
        InputValue::Link { node, .. } => {
            assert!(
                node.contains("EmptyLatentImage"),
                "bypass must pass samples through: {node}"
            )
        }
        other => panic!("images must be a link, got {other:?}"),
    }
}

#[test]
fn const_arithmetic_folds_in_lowering() {
    let src = r#"use comfy.nodes as n;

fn doubled(x: int) -> int {
    x * 2
}

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = "cat", clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let base = 256;
    let latent = n.EmptyLatentImage(width = base * 2 + 512 / 2, height = doubled(x = 512), batch_size = 1 + 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = 42 + 1,
        steps = 10 * 2,
        cfg = 7.5 + 0.5,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 0.5 + 0.25,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = f"w{base * 2}");
    image
}
"#;
    let (graph, diags) = lower(src);
    assert!(diags.is_empty(), "{diags:?}");
    let latent = node(&graph, "EmptyLatentImage");
    assert_eq!(
        latent.inputs["width"],
        InputValue::Const(ConstValue::Int(768))
    );
    assert_eq!(
        latent.inputs["height"],
        InputValue::Const(ConstValue::Int(1024))
    );
    assert_eq!(
        latent.inputs["batch_size"],
        InputValue::Const(ConstValue::Int(2))
    );
    let sampler = node(&graph, "KSampler");
    assert_eq!(
        sampler.inputs["seed"],
        InputValue::Const(ConstValue::Int(43))
    );
    assert_eq!(
        sampler.inputs["steps"],
        InputValue::Const(ConstValue::Int(20))
    );
    assert_eq!(
        sampler.inputs["cfg"],
        InputValue::Const(ConstValue::Float(8.0))
    );
    assert_eq!(
        sampler.inputs["denoise"],
        InputValue::Const(ConstValue::Float(0.75))
    );
    let save = node(&graph, "SaveImage");
    assert_eq!(
        save.inputs["filename_prefix"],
        InputValue::Const(ConstValue::Str("w512".into()))
    );
}

#[test]
fn const_arithmetic_failure_is_ccp0316_in_lowering() {
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512 / 0, height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    let (_graph, diags) = lower(src);
    assert!(
        diags.iter().any(|d| d.code == "CCP0316"),
        "division by zero must be CCP0316, got {diags:?}"
    );
}

const MATH_RUNTIME_SRC: &str = r#"use comfy.nodes as n;
use math;

pub graph g(width: int = 512) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let wide = math.add(a = width, b = 768);
    let latent = n.EmptyLatentImage(width = wide, height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;

#[test]
fn math_runtime_operands_emit_expression_node() {
    let (graph, diags) = lower(MATH_RUNTIME_SRC);
    assert!(diags.is_empty(), "{diags:?}");
    let math_node = node(&graph, "ComfyMathExpression");
    assert_eq!(
        math_node.inputs["expression"],
        InputValue::Const(ConstValue::Str("a + b".into()))
    );
    assert_eq!(
        math_node.inputs["values.a"],
        InputValue::Param {
            index: 0,
            format: None
        }
    );
    assert_eq!(
        math_node.inputs["values.b"],
        InputValue::Const(ConstValue::Int(768))
    );
    // 結果は INT 出力スロット (1) へリンクされる。
    let latent = node(&graph, "EmptyLatentImage");
    match &latent.inputs["width"] {
        InputValue::Link { node, slot } => {
            assert!(node.contains("ComfyMathExpression"), "{node}");
            assert_eq!(*slot, 1);
        }
        other => panic!("width must link to math node INT output, got {other:?}"),
    }
}

#[test]
fn math_positional_arguments_emit_same_node() {
    let src = MATH_RUNTIME_SRC.replace("math.add(a = width, b = 768)", "math.add(width, 768)");
    let (graph, diags) = lower(&src);
    assert!(diags.is_empty(), "{diags:?}");
    let math_node = node(&graph, "ComfyMathExpression");
    assert_eq!(
        math_node.inputs["values.a"],
        InputValue::Param {
            index: 0,
            format: None
        }
    );
    assert_eq!(
        math_node.inputs["values.b"],
        InputValue::Const(ConstValue::Int(768))
    );
}

#[test]
fn runtime_operator_emits_math_node() {
    // 演算子でも実行時オペランドは ComfyMathExpression へ低下する。
    let src = MATH_RUNTIME_SRC.replace(
        "let wide = math.add(a = width, b = 768)",
        "let wide = width * 2 + 768",
    );
    let (graph, diags) = lower(&src);
    assert!(diags.is_empty(), "{diags:?}");
    let math_nodes = nodes_of(&graph, "ComfyMathExpression");
    assert_eq!(
        math_nodes.len(),
        2,
        "chained ops must create two nodes: {math_nodes:?}"
    );
    let first = math_nodes
        .iter()
        .find(|n| n.inputs["expression"] == InputValue::Const(ConstValue::Str("a * b".into())))
        .expect("mul node");
    assert_eq!(
        first.inputs["values.a"],
        InputValue::Param {
            index: 0,
            format: None
        }
    );
    assert_eq!(
        first.inputs["values.b"],
        InputValue::Const(ConstValue::Int(2))
    );
    // 単項 `-` の実行時演算もノード化される。
    let src_neg = MATH_RUNTIME_SRC.replace(
        "let wide = math.add(a = width, b = 768)",
        "let wide = -width",
    );
    let (graph2, diags2) = lower(&src_neg);
    assert!(diags2.is_empty(), "{diags2:?}");
    let neg_node = node(&graph2, "ComfyMathExpression");
    assert_eq!(
        neg_node.inputs["expression"],
        InputValue::Const(ConstValue::Str("-a".into()))
    );
}

#[test]
fn runtime_compare_in_lowering_is_ccp0314() {
    // 既定値の無い param / ノード出力との比較は定数専用のまま (CCP0314)。
    // 既定値つき param は issue #40 で const context に限り許可される。
    let src = MATH_RUNTIME_SRC
        .replace("width: int = 512", "width: int")
        .replace(
            "let wide = math.add(a = width, b = 768)",
            "let wide = width;\n    let flag = width > 0",
        );
    let (_graph, diags) = lower(&src);
    assert!(
        diags.iter().any(|d| d.code == "CCP0314"),
        "runtime compare must be CCP0314, got {diags:?}"
    );
}

#[test]
fn math_const_operands_fold_without_node() {
    let src = MATH_RUNTIME_SRC.replace(
        "let wide = math.add(a = width, b = 768)",
        "let wide = math.mul(a = 256, b = 2)",
    );
    let (graph, diags) = lower(&src);
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(nodes_of(&graph, "ComfyMathExpression").len(), 0);
    let latent = node(&graph, "EmptyLatentImage");
    assert_eq!(
        latent.inputs["width"],
        InputValue::Const(ConstValue::Int(512))
    );
}

#[test]
fn math_without_expression_node_in_schema_is_ccp0503() {
    // ComfyMathExpression を含まないスキーマでは実行時 math は CCP0503。
    let schema = comfyc_schema::normalize_object_info(&json!({
        "CheckpointLoaderSimple": {
            "input": { "required": {
                "ckpt_name": ["COMBO", {"options": ["v1-5-pruned-emaonly.safetensors"]}]
            }},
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
    }));
    let (file, parse_diags) = comfyc_syntax::parse_source(MATH_RUNTIME_SRC);
    assert!(parse_diags.is_empty(), "{parse_diags:?}");
    let (_graph, diags) = lower_file(&file, &schema, None);
    assert!(
        diags.iter().any(|d| d.code == "CCP0503"),
        "missing ComfyMathExpression must be CCP0503, got {diags:?}"
    );
}

#[test]
fn math_expanded_runtime_result_slots() {
    // sqrt(int) は FLOAT スロット (0) へリンクされる。
    let src = MATH_RUNTIME_SRC
        .replace("width: int = 512", "width: float = 512.0")
        .replace(
            "let wide = math.add(a = width, b = 768)",
            "let wide = math.floor(a = math.sqrt(a = width))",
        );
    let (graph, diags) = lower(&src);
    assert!(diags.is_empty(), "{diags:?}");
    let sqrt_node = nodes_of(&graph, "ComfyMathExpression")
        .into_iter()
        .find(|n| n.inputs["expression"] == InputValue::Const(ConstValue::Str("sqrt(a)".into())))
        .expect("sqrt node");
    assert_eq!(
        sqrt_node.inputs["values.a"],
        InputValue::Param {
            index: 0,
            format: None
        }
    );
    // floor は INT スロット (1) へリンクされる。
    let latent = node(&graph, "EmptyLatentImage");
    match &latent.inputs["width"] {
        InputValue::Link { node, slot } => {
            assert!(node.contains("ComfyMathExpression"), "{node}");
            assert_eq!(*slot, 1);
        }
        other => panic!("width must link to math node INT output, got {other:?}"),
    }
    // clamp は values.c まで渡す。
    let src2 = MATH_RUNTIME_SRC.replace(
        "math.add(a = width, b = 768)",
        "math.clamp(a = width, b = 64, c = 768)",
    );
    let (graph2, diags2) = lower(&src2);
    assert!(diags2.is_empty(), "{diags2:?}");
    let clamp_node = node(&graph2, "ComfyMathExpression");
    assert_eq!(
        clamp_node.inputs["expression"],
        InputValue::Const(ConstValue::Str("min(max(a, b), c)".into()))
    );
    assert_eq!(
        clamp_node.inputs["values.c"],
        InputValue::Const(ConstValue::Int(768))
    );
}

#[test]
fn math_gcd_runtime_is_ccp0314_without_node() {
    // gcd は定数専用: 実行時オペランドではノードを作らず CCP0314。
    let src = MATH_RUNTIME_SRC.replace(
        "math.add(a = width, b = 768)",
        "math.gcd(a = width, b = 768)",
    );
    let (graph, diags) = lower(&src);
    assert!(
        diags.iter().any(|d| d.code == "CCP0314"),
        "runtime gcd must be CCP0314, got {diags:?}"
    );
    assert_eq!(nodes_of(&graph, "ComfyMathExpression").len(), 0);
}

const STRING_RUNTIME_SRC: &str = r#"use comfy.nodes as n;
use string;

pub graph g(prompt: str = "cat") -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = string.trim(string = prompt), clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let sampled = n.KSampler(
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
    let image = n.VAEDecode(samples = sampled, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;

#[test]
fn string_runtime_trim_emits_node() {
    let (graph, diags) = lower(STRING_RUNTIME_SRC);
    assert!(diags.is_empty(), "{diags:?}");
    let trim = node(&graph, "StringTrim");
    assert_eq!(
        trim.inputs["string"],
        InputValue::Param {
            index: 0,
            format: None
        }
    );
    // mode の既定値が補完される。
    assert_eq!(
        trim.inputs["mode"],
        InputValue::Const(ConstValue::Str("Both".into()))
    );
    let enc = node(&graph, "CLIPTextEncode");
    match &enc.inputs["text"] {
        InputValue::Link { node, slot } => {
            assert!(node.contains("StringTrim"), "{node}");
            assert_eq!(*slot, 0);
        }
        other => panic!("text must link to StringTrim, got {other:?}"),
    }
}

#[test]
fn string_const_operands_fold_without_node() {
    let src = STRING_RUNTIME_SRC.replace(
        "string.trim(string = prompt)",
        "string.trim(string = \"  cat  \")",
    );
    let (graph, diags) = lower(&src);
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(nodes_of(&graph, "StringTrim").len(), 0);
    let enc = node(&graph, "CLIPTextEncode");
    assert_eq!(
        enc.inputs["text"],
        InputValue::Const(ConstValue::Str("cat".into()))
    );
}

#[test]
fn string_format_runtime_values_expand_to_autogrow() {
    let src = STRING_RUNTIME_SRC.replace(
        "filename_prefix = \"x\"",
        "filename_prefix = string.format(f_string = \"{a}_{b}\", values = [\"x\", prompt])",
    );
    let (graph, diags) = lower(&src);
    assert!(diags.is_empty(), "{diags:?}");
    let fmt = node(&graph, "StringFormat");
    assert_eq!(
        fmt.inputs["f_string"],
        InputValue::Const(ConstValue::Str("{a}_{b}".into()))
    );
    assert_eq!(
        fmt.inputs["values.a"],
        InputValue::Const(ConstValue::Str("x".into()))
    );
    assert_eq!(
        fmt.inputs["values.b"],
        InputValue::Param {
            index: 0,
            format: None
        }
    );
    let save = node(&graph, "SaveImage");
    match &save.inputs["filename_prefix"] {
        InputValue::Link { node, slot } => {
            assert!(node.contains("StringFormat"), "{node}");
            assert_eq!(*slot, 0);
        }
        other => panic!("prefix must link to StringFormat, got {other:?}"),
    }
}

#[test]
fn string_join_runtime_chain_and_const_fold() {
    // 要素が実行時でも StringConcatenate チェーンへ低下する。
    let src = STRING_RUNTIME_SRC.replace(
        "filename_prefix = \"x\"",
        "filename_prefix = string.join(values = [prompt, \"tail\"], delimiter = \"-\")",
    );
    let (graph, diags) = lower(&src);
    assert!(diags.is_empty(), "{diags:?}");
    let cat = node(&graph, "StringConcatenate");
    assert_eq!(
        cat.inputs["string_a"],
        InputValue::Param {
            index: 0,
            format: None
        }
    );
    assert_eq!(
        cat.inputs["string_b"],
        InputValue::Const(ConstValue::Str("tail".into()))
    );
    assert_eq!(
        cat.inputs["delimiter"],
        InputValue::Const(ConstValue::Str("-".into()))
    );
    // 定数リストは fold され、ノードは生えない。
    let src2 = STRING_RUNTIME_SRC.replace(
        "filename_prefix = \"x\"",
        "filename_prefix = string.join(values = [\"a\", \"b\"])",
    );
    let (graph2, diags2) = lower(&src2);
    assert!(diags2.is_empty(), "{diags2:?}");
    assert_eq!(nodes_of(&graph2, "StringConcatenate").len(), 0);
    let save2 = node(&graph2, "SaveImage");
    assert_eq!(
        save2.inputs["filename_prefix"],
        InputValue::Const(ConstValue::Str("a, b".into()))
    );
}

#[test]
fn string_regex_runtime_only_emits_node_with_replace_input_name() {
    let src = STRING_RUNTIME_SRC.replace(
        "filename_prefix = \"x\"",
        "filename_prefix = string.regex_replace(string = prompt, regex_pattern = \"a\", replacement = \"b\", count = 2)",
    );
    let (graph, diags) = lower(&src);
    assert!(diags.is_empty(), "{diags:?}");
    let re_node = node(&graph, "RegexReplace");
    // replacement 引数はノード入力 `replace` へ写像される。
    assert_eq!(
        re_node.inputs["replace"],
        InputValue::Const(ConstValue::Str("b".into()))
    );
    assert_eq!(
        re_node.inputs["count"],
        InputValue::Const(ConstValue::Int(2))
    );
    assert_eq!(
        re_node.inputs["string"],
        InputValue::Param {
            index: 0,
            format: None
        }
    );
}

#[test]
fn string_without_node_in_schema_is_ccp0503() {
    // StringTrim を含まないスキーマでは実行時 string は CCP0503。
    let schema = comfyc_schema::normalize_object_info(&json!({
        "CheckpointLoaderSimple": {
            "input": { "required": {
                "ckpt_name": ["COMBO", {"options": ["v1-5-pruned-emaonly.safetensors"]}]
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
    }));
    let (file, parse_diags) = comfyc_syntax::parse_source(STRING_RUNTIME_SRC);
    assert!(parse_diags.is_empty(), "{parse_diags:?}");
    let (_graph, diags) = lower_file(&file, &schema, None);
    assert!(
        diags.iter().any(|d| d.code == "CCP0503"),
        "missing StringTrim must be CCP0503, got {diags:?}"
    );
}

#[test]
fn ui_hint_params_record_kind_range_and_color() {
    // `@ui` ヒントは Param.widget に種別が合成され、値は宣言型のまま低下する。
    let src = TXT2IMG
            .replace(
                "pub graph txt2img(prompt: str, seed: seed = random) -> Image {",
                "pub graph txt2img(prompt: str, seed: seed = random, @ui(slider, range = 1..=50) steps_w: int = 20, @ui(checkbox) flag: bool = true, @ui(toggle) tg: bool = false, @ui(color_chart) pal: list<color> = [\"#ff0000\"], tint: color = \"#ff0000\") -> Image {",
            )
            .replace("steps = 20", "steps = steps_w")
            .replace("text = prompt", "text = tint.to_str(fmt = \"0x\")");
    let (graph, _diags) = lower(&src);
    let by_name = |n: &str| {
        graph
            .params
            .iter()
            .find(|p| p.name == n)
            .unwrap_or_else(|| panic!("param {n}"))
    };
    let steps_w = by_name("steps_w");
    assert_eq!(steps_w.widget.as_deref(), Some("slider"));
    assert_eq!(steps_w.ty, "int");
    assert_eq!(steps_w.min, Some(ConstValue::Int(1)));
    assert_eq!(steps_w.max, Some(ConstValue::Int(50)));
    let flag = by_name("flag");
    assert_eq!(flag.widget.as_deref(), Some("checkbox"));
    assert_eq!(flag.ty, "bool");
    let tg = by_name("tg");
    assert_eq!(tg.widget.as_deref(), Some("toggle"));
    assert_eq!(tg.ty, "bool");
    let pal = by_name("pal");
    assert_eq!(pal.widget.as_deref(), Some("color_chart"));
    assert_eq!(pal.ty, "list");
    assert_eq!(pal.element_ty.as_deref(), Some("color"));
    // プレーンな型は widget=None のまま (既定写像は emit 側で決まる)。
    assert_eq!(by_name("prompt").widget, None);
    // ヒント付きパラメータも通常の Param 入力に低下する。
    let sampler = node(&graph, "KSampler");
    assert_eq!(
        sampler.inputs["steps"],
        InputValue::Param {
            index: steps_w.index,
            format: None
        }
    );
    // color param は型名 "color" で記録され (種別は型から決まる)、
    // `.to_str(fmt = "0x")` の形式が Param と使用箇所の両方に残る。
    let tint = by_name("tint");
    assert_eq!(tint.ty, "color");
    assert_eq!(tint.widget, None);
    assert_eq!(tint.format.as_deref(), Some("0x"));
    let pos = nodes_of(&graph, "CLIPTextEncode")[0];
    assert_eq!(
        pos.inputs["text"],
        InputValue::Param {
            index: tint.index,
            format: Some("0x".to_owned()),
        }
    );
}

#[test]
fn ui_custom_hint_records_plugin_and_options() {
    // `@ui(custom, plugin = ..., ...)` は Param.custom_widget へ合成され、
    // 宣言型・既定値はそのまま記録される (values のドメインは宣言型のまま)。
    let src = TXT2IMG.replace(
        "pub graph txt2img(prompt: str, seed: seed = random) -> Image {",
        "pub graph txt2img(prompt: str, seed: seed = random, @ui(textarea) _note: str = \"hi\", @ui(commentable_textarea) _lines: str = \"a\\nb\", @ui(radio) _sel: DynamicEnum = \"euler\", @ui(tags) _tags: list<str> = [\"a\"], @ui(custom, plugin = \"xy-curve\", width = 220, label = \"curve\", bounds = {min: 0.0, max: 1.0}, points = [-1, 0.5]) _curve: list<float> = [0.0, 0.0, 1.0, 1.0]) -> Image {",
    );
    let (graph, _diags) = lower(&src);
    let by_name = |n: &str| {
        graph
            .params
            .iter()
            .find(|p| p.name == n)
            .unwrap_or_else(|| panic!("param {n}"))
    };
    assert_eq!(by_name("_note").widget.as_deref(), Some("textarea"));
    assert_eq!(
        by_name("_lines").widget.as_deref(),
        Some("commentable_textarea")
    );
    assert_eq!(by_name("_sel").widget.as_deref(), Some("radio"));
    assert_eq!(by_name("_tags").widget.as_deref(), Some("tags"));
    let curve = by_name("_curve");
    assert_eq!(curve.widget.as_deref(), Some("custom"));
    assert_eq!(curve.ty, "list");
    assert_eq!(
        curve.default,
        Some(ConstValue::List(vec![
            ConstValue::Float(0.0),
            ConstValue::Float(0.0),
            ConstValue::Float(1.0),
            ConstValue::Float(1.0),
        ]))
    );
    let cw = curve.custom_widget.as_ref().expect("custom_widget");
    assert_eq!(cw.plugin, "xy-curve");
    assert_eq!(
        cw.options,
        serde_json::json!({
            "width": 220,
            "label": "curve",
            "bounds": {"min": 0.0, "max": 1.0},
            "points": [-1, 0.5],
        })
    );
    // ヒント無しのパラメータには custom_widget が付かない。
    assert!(by_name("prompt").custom_widget.is_none());
}

#[test]
fn ui_step_hint_records_param_step() {
    // issue #38: `@ui(step = ...)` は Param.step に記録される。
    let src = TXT2IMG.replace(
        "pub graph txt2img(prompt: str, seed: seed = random) -> Image {",
        "pub graph txt2img(prompt: str, seed: seed = random, @ui(slider, step = 8, range = 1..=100) _a: int = 20, @ui(number, step = 0.1) _b: float = 0.5) -> Image {",
    );
    let (graph, diags) = lower(&src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "{diags:?}"
    );
    let by_name = |n: &str| graph.params.iter().find(|p| p.name == n).expect(n);
    assert_eq!(by_name("_a").step, Some(8.0));
    assert_eq!(by_name("_a").min, Some(ConstValue::Int(1)));
    assert_eq!(by_name("_a").max, Some(ConstValue::Int(100)));
    assert_eq!(by_name("_b").step, Some(0.1));
    assert_eq!(by_name("prompt").step, None);
}

#[test]
fn color_to_int_records_int_format_and_folds_const() {
    // `.to_int(fmt = "rgba32")` は使用箇所と Param の両方に `int:rgba32` が残る。
    let src = TXT2IMG
            .replace(
                "pub graph txt2img(prompt: str, seed: seed = random) -> Image {",
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#2266ff\") -> Image {",
            )
            .replace("seed = seed", "seed = tint.to_int(fmt = \"rgba32\")");
    let (graph, _diags) = lower(&src);
    let tint = graph
        .params
        .iter()
        .find(|p| p.name == "tint")
        .expect("tint param");
    assert_eq!(tint.format.as_deref(), Some("int:rgba32"));
    let sampler = node(&graph, "KSampler");
    assert_eq!(
        sampler.inputs["seed"],
        InputValue::Param {
            index: tint.index,
            format: Some("int:rgba32".to_owned()),
        }
    );
    // 定数色の `.to_int()` (既定 rgb24) は定数へ折り込まれる。
    let src = TXT2IMG
        .replace("let pos =", "let c: color = \"#000028\";\n    let pos =")
        .replace("steps = 20", "steps = c.to_int()");
    let (graph, diags) = lower(&src);
    assert!(diags.is_empty(), "{diags:?}");
    let sampler = node(&graph, "KSampler");
    assert_eq!(
        sampler.inputs["steps"],
        InputValue::Const(ConstValue::Int(40))
    );
}

#[test]
fn bool_param_if_uses_default_and_values_switch_branch() {
    // issue #40: `if` 条件の bool param は既定値で決定的に低下し、
    // 実行時は入力値で置換して再 compile すると枝が切り替わる。
    let src = TXT2IMG.replace(
            "pub graph txt2img(prompt: str, seed: seed = random) -> Image {",
            "pub graph txt2img(prompt: str, seed: seed = random, hires: bool = true) -> Image {",
        )
        .replace(
            "    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);",
            "    let decoded = n.VAEDecode(samples = latent, vae = ckpt.vae);\n    let image = if hires {\n        n.ImageSharpen(image = decoded, sharpen_radius = 1)\n    } else {\n        decoded\n    };",
        );
    let (graph, diags) = lower(&src);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Warning),
        "toggle if must not error: {diags:?}"
    );
    // 既定 (true) のグラフには Sharpen がある。
    assert_eq!(nodes_of(&graph, "ImageSharpen").len(), 1);
    let hires = graph
        .params
        .iter()
        .find(|p| p.name == "hires")
        .expect("hires param");
    assert_eq!(hires.default, Some(ConstValue::Bool(true)));
    // 実値 hires=false で再 compile すると Sharpen が無くなり、
    // param 一覧と index は安定したまま (emit が置換後の既定値を埋める)。
    let (file, parse_diags) = comfyc_syntax::parse_source(&src);
    assert!(parse_diags.is_empty(), "{parse_diags:?}");
    let values = parse_param_values(&json!({ "hires": false })).expect("values");
    let (graph, diags) = lower_file_with_values(&file, &test_schema(), None, &values);
    assert!(diags.is_empty(), "{diags:?}");
    let graph = graph.expect("graph");
    assert!(nodes_of(&graph, "ImageSharpen").is_empty());
    assert_eq!(graph.params.len(), 3);
    assert_eq!(graph.param_default(2), Some(&ConstValue::Bool(false)));
}

#[test]
fn bool_param_if_without_default_is_ccp0314() {
    let src = TXT2IMG.replace(
            "pub graph txt2img(prompt: str, seed: seed = random) -> Image {",
            "pub graph txt2img(prompt: str, seed: seed = random, hires: bool) -> Image {",
        )
        .replace(
            "    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);",
            "    let decoded = n.VAEDecode(samples = latent, vae = ckpt.vae);\n    let image = if hires {\n        n.ImageSharpen(image = decoded, sharpen_radius = 1)\n    } else {\n        decoded\n    };",
        );
    let (_graph, diags) = lower(&src);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "CCP0314" && d.message.contains("needs a default value")),
        "missing-default toggle must be CCP0314 with guidance: {diags:?}"
    );
}

#[test]
fn bool_param_if_compound_condition_and_alias() {
    // `!param` と `&&`、let エイリアスでも const context で決まる。
    let src = TXT2IMG.replace(
            "pub graph txt2img(prompt: str, seed: seed = random) -> Image {",
            "pub graph txt2img(prompt: str, seed: seed = random, hires: bool = false, extra: bool = true) -> Image {",
        )
        .replace(
            "    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);",
            "    let decoded = n.VAEDecode(samples = latent, vae = ckpt.vae);\n    let on = hires;\n    let image = if on && !extra {\n        n.ImageSharpen(image = decoded, sharpen_radius = 1)\n    } else {\n        decoded\n    };",
        );
    let (graph, diags) = lower(&src);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Warning),
        "compound toggle must not error: {diags:?}"
    );
    // 既定: false && !true = false → Sharpen なし。
    assert!(nodes_of(&graph, "ImageSharpen").is_empty());
    // hires=true かつ extra=false の値で再 compile したときだけ Sharpen がある。
    let (file, parse_diags) = comfyc_syntax::parse_source(&src);
    assert!(parse_diags.is_empty(), "{parse_diags:?}");
    let on_values = parse_param_values(&json!({ "hires": true, "extra": false })).unwrap();
    let (on_graph, on_diags) = lower_file_with_values(&file, &test_schema(), None, &on_values);
    assert!(on_diags.is_empty(), "{on_diags:?}");
    assert_eq!(nodes_of(&on_graph.expect("graph"), "ImageSharpen").len(), 1);
    let off_values = parse_param_values(&json!({ "hires": true, "extra": true })).unwrap();
    let (off_graph, off_diags) = lower_file_with_values(&file, &test_schema(), None, &off_values);
    assert!(off_diags.is_empty(), "{off_diags:?}");
    assert!(nodes_of(&off_graph.expect("graph"), "ImageSharpen").is_empty());
}

#[test]
fn stmt_if_branch_let_does_not_update_outer() {
    // 枝内の `let` は枝のローカルシャドーイングであり、外側の latent は変わらない。
    let src = r#"use comfy.nodes as n;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    if true {
        let latent = n.EmptyLatentImage(width = 768, height = 768, batch_size = 1);
        let branch_img = n.VAEDecode(samples = latent, vae = ckpt.vae);
        n.SaveImage(images = branch_img, filename_prefix = "branch");
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "outer");
    image
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Warning),
        "{diags:?}"
    );
    fn sample_width(graph: &Graph, decode: &Node) -> i64 {
        let InputValue::Link { node, .. } = &decode.inputs["samples"] else {
            panic!("decode samples must link");
        };
        let latent = graph
            .nodes
            .iter()
            .find(|n| &n.id == node)
            .expect("latent node");
        match &latent.inputs["width"] {
            InputValue::Const(ConstValue::Int(w)) => *w,
            other => panic!("width must be const int, got {other:?}"),
        }
    }
    let decodes = nodes_of(&graph, "VAEDecode");
    assert_eq!(decodes.len(), 2);
    let widths: Vec<i64> = decodes.iter().map(|d| sample_width(&graph, d)).collect();
    assert!(widths.contains(&512), "outer latent stays 512: {widths:?}");
    assert!(widths.contains(&768), "branch latent uses 768: {widths:?}");
}

#[test]
fn if_expr_const_condition_selects_branch() {
    for (cond, expected) in [("true", 768), ("false", 256)] {
        let src = format!(
            r#"use comfy.nodes as n;

pub graph g() -> Image {{
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = if {cond} {{
        n.EmptyLatentImage(width = 768, height = 768, batch_size = 1)
    }} else {{
        n.EmptyLatentImage(width = 256, height = 256, batch_size = 1)
    }};
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}}
"#
        );
        let (graph, diags) = lower(&src);
        assert!(
            diags.iter().all(|d| d.severity == Severity::Warning),
            "{diags:?}"
        );
        let empties = nodes_of(&graph, "EmptyLatentImage");
        assert_eq!(empties.len(), 1, "only the taken branch materializes");
        assert_eq!(
            empties[0].inputs["width"],
            InputValue::Const(ConstValue::Int(expected))
        );
    }
}

#[test]
fn const_value_flows_into_node_args() {
    let src = r#"use comfy.nodes as n;

const W = 320 * 2;

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = W, height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Warning),
        "{diags:?}"
    );
    let empty = node(&graph, "EmptyLatentImage");
    assert_eq!(
        empty.inputs["width"],
        InputValue::Const(ConstValue::Int(640))
    );
}

#[test]
fn mut_for_accumulation_chains_links() {
    // `let mut` への代入で反復をまたいで値が引き継がれる (2段目の入力が1段目)。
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
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Warning),
        "{diags:?}"
    );
    let ups = nodes_of(&graph, "LatentUpscaleBy");
    assert_eq!(ups.len(), 2);
    let link_of = |n: &Node| match &n.inputs["samples"] {
        InputValue::Link { node, .. } => node.clone(),
        other => panic!("samples must link, got {other:?}"),
    };
    let first = &ups[0].id;
    let second = &ups[1].id;
    assert_eq!(
        &link_of(ups[1]),
        first,
        "second upscale must chain from first"
    );
    let decode = node(&graph, "VAEDecode");
    assert_eq!(
        &link_of(decode),
        second,
        "decode must consume the accumulated latent"
    );
}

#[test]
fn mut_list_accumulation_collects_handles() {
    // リスト累積 (`acc = acc + [elem]`) で各反復のハンドルが集まる。
    let src = r#"use comfy.nodes as n;

pub graph g() -> list<IMAGE> {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let mut imgs: list<IMAGE> = [];
    for w in [512, 768] {
        let latent = n.EmptyLatentImage(width = w, height = 512, batch_size = 1);
        let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
        imgs = imgs + [image];
    }
    imgs
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Warning),
        "{diags:?}"
    );
    assert_eq!(nodes_of(&graph, "VAEDecode").len(), 2);
    assert_eq!(nodes_of(&graph, "PreviewImage").len(), 2);
    assert_eq!(graph.outputs.len(), 2);
}

#[test]
fn dynamiccombo_dotted_subs_lower_to_flat_keys() {
    // ドット付き kwarg は平坦ドットキーになり、autogrow 子は展開され、
    // 入れ子 DYNAMICCOMBO の子も解決される。
    let src = r#"use comfy.nodes as n;
pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let out = n.DynExtender(
        model = "a",
        model.video = ckpt.model,
        model.refs = [ckpt.clip],
        model.format = "mp4",
        model.format.crf = 20,
    );
    n.SaveImage(images = out);
    out
}
"#;
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Warning),
        "lowering must not error: {diags:?}"
    );
    let ext = node(&graph, "DynExtender");
    assert!(matches!(
        ext.inputs.get("model"),
        Some(InputValue::Const(ConstValue::Str(s))) if s == "a"
    ));
    assert!(
        matches!(ext.inputs.get("model.video"), Some(InputValue::Link { .. })),
        "inputs={:?}",
        ext.inputs.keys().collect::<Vec<_>>()
    );
    assert!(
        matches!(
            ext.inputs.get("model.refs.ref0"),
            Some(InputValue::Link { .. })
        ),
        "inputs={:?}",
        ext.inputs.keys().collect::<Vec<_>>()
    );
    assert!(matches!(
        ext.inputs.get("model.format"),
        Some(InputValue::Const(ConstValue::Str(s))) if s == "mp4"
    ));
    assert!(matches!(
        ext.inputs.get("model.format.crf"),
        Some(InputValue::Const(ConstValue::Int(20)))
    ));
}

#[test]
fn dynamicgroup_rows_lower_to_indexed_keys() {
    let src = r#"use comfy.nodes as n;
pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let m = n.LoraLoader(
        model = ckpt.model,
        loras.0.lora_name = "a.safetensors",
        loras.0.strength = 0.8,
        loras.1.lora_name = "a.safetensors",
        loras.1.enabled = false,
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
    let (graph, diags) = lower(src);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Warning),
        "lowering must not error: {diags:?}"
    );
    let node = node(&graph, "LoraLoader");
    assert!(matches!(
        node.inputs.get("loras.0.lora_name"),
        Some(InputValue::Const(ConstValue::Str(s))) if s == "a.safetensors"
    ));
    assert!(matches!(
        node.inputs.get("loras.0.strength"),
        Some(InputValue::Const(ConstValue::Float(v))) if *v == 0.8
    ));
    assert!(matches!(
        node.inputs.get("loras.1.enabled"),
        Some(InputValue::Const(ConstValue::Bool(false)))
    ));
    assert!(node.inputs.contains_key("model"));
}

#[test]
fn compile_per_run_substitutes_values_and_changes_structure() {
    // issue #40: 実行値で param 表を置換し、if / for / f-string / .len を再展開する。
    let src = r#"use comfy.nodes as n;

pub graph g(@ui(slider, range = 16..=2048) width: int = 512, count: int = 1, tag: str = "a", sizes: list<int> = [64]) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let mut latent = n.EmptyLatentImage(width = width, height = 512, batch_size = sizes.len);
    if count > 2 {
        for i in 0 .. count {
            latent = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 1.25);
        }
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = f"out_{tag}_{width}");
    image
}
"#;
    let (file, parse_diags) = comfyc_syntax::parse_source(src);
    assert!(parse_diags.is_empty(), "{parse_diags:?}");
    let schema = test_schema();

    // 既定値: count=1 → if 枝なし / upscale 0 件
    let (g0, diags0) = lower_file(&file, &schema, None);
    assert!(diags0.is_empty(), "{diags0:?}");
    let g0 = g0.expect("graph");
    assert_eq!(nodes_of(&g0, "LatentUpscaleBy").len(), 0);
    assert_eq!(g0.param_default(0), Some(&ConstValue::Int(512)));
    match &node(&g0, "EmptyLatentImage").inputs["width"] {
        InputValue::Param { index, .. } => assert_eq!(*index, 0),
        other => panic!("param identity must be preserved: {other:?}"),
    }

    // 実値: count=3, width=1024, tag="hi", sizes=[64,128] → upscale 3 件
    let values = parse_param_values(&json!({
        "width": 1024,
        "count": 3,
        "tag": "hi",
        "sizes": [64, 128]
    }))
    .expect("values");
    let (g1, diags1) = lower_file_with_values(&file, &schema, None, &values);
    assert!(diags1.is_empty(), "{diags1:?}");
    let g1 = g1.expect("graph");
    assert_eq!(nodes_of(&g1, "LatentUpscaleBy").len(), 3);
    assert_eq!(g1.param_default(0), Some(&ConstValue::Int(1024)));
    assert_eq!(
        g1.param_default(3),
        Some(&ConstValue::List(vec![
            ConstValue::Int(64),
            ConstValue::Int(128)
        ]))
    );
    // param identity は変わらず、emit が置換後の既定値を埋める
    assert_eq!(
        node(&g1, "EmptyLatentImage").inputs["width"],
        InputValue::Param {
            index: 0,
            format: None
        }
    );
    assert_eq!(
        node(&g1, "EmptyLatentImage").inputs["batch_size"],
        InputValue::Const(ConstValue::Int(2))
    );
    assert_eq!(
        node(&g1, "SaveImage").inputs["filename_prefix"],
        InputValue::Const(ConstValue::Str("out_hi_1024".into()))
    );
}

#[test]
fn enum_param_records_options_and_lower_variants() {
    // issue #49: enum 型 param は候補を Param.enum_options に持ち、
    // `Enum.Variant` は文字列定数に低下する。
    let src = r#"use comfy.nodes as n;

enum Style { Pop, Anime }

pub graph g(style: Style = Style.Pop) -> Image {
    let latent = n.EmptyLatentImage(width = 64, height = 64, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    let tag: str = if style == Style.Pop { "pop" } else { "anime" };
    let sharp = n.ImageSharpen(image = image, sharpen_radius = 1.0);
    n.SaveImage(images = sharp, filename_prefix = tag);
    sharp
}
"#;
    let (graph, diags) = lower(&src);
    assert!(
        diags.iter().all(|d| d.severity != Severity::Error),
        "{diags:?}"
    );
    let style = graph
        .params
        .iter()
        .find(|p| p.name == "style")
        .expect("style param");
    assert_eq!(style.ty, "Style");
    assert_eq!(
        style.enum_options,
        vec!["Pop".to_owned(), "Anime".to_owned()]
    );
    assert_eq!(style.default, Some(ConstValue::Str("Pop".into())));
    // 既定値で評価した分岐の文字列が定数に折り込まれる。
    assert_eq!(
        node(&graph, "SaveImage").inputs["filename_prefix"],
        InputValue::Const(ConstValue::Str("pop".into()))
    );
}

#[test]
fn enum_param_rejects_out_of_variant_values() {
    // issue #49: 実行値が enum の候補外なら param 名つきで拒否される。
    let src = r#"use comfy.nodes as n;

enum Style { Pop, Anime }

pub graph g(style: Style = Style.Pop) -> Image {
    let latent = n.EmptyLatentImage(width = 64, height = 64, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    let sharp = n.ImageSharpen(image = image, sharpen_radius = 1.0);
    n.SaveImage(images = sharp, filename_prefix = f"{style}");
    sharp
}
"#;
    let (file, parse_diags) = comfyc_syntax::parse_source(src);
    assert!(parse_diags.is_empty(), "{parse_diags:?}");
    let schema = test_schema();

    // 候補内の値は通る。
    let ok_values = parse_param_values(&json!({ "style": "Anime" })).unwrap();
    let (g, diags) = lower_file_with_values(&file, &schema, None, &ok_values);
    assert!(diags.is_empty(), "{diags:?}");
    let g = g.expect("graph");
    assert_eq!(g.param_default(0), Some(&ConstValue::Str("Anime".into())));

    // 候補外の値は CCP0302 (param 名つき)。
    let bad_values = parse_param_values(&json!({ "style": "Photo" })).unwrap();
    let (_, diags) = lower_file_with_values(&file, &schema, None, &bad_values);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "CCP0302" && d.message.contains("`style`")),
        "{diags:?}"
    );
}

#[test]
fn compile_per_run_rejects_invalid_values_with_param_name() {
    let src = r#"use comfy.nodes as n;

pub graph g(@ui(slider, range = 64..=2048) width: int = 512, flag: bool = true) -> Image {
    let latent = n.EmptyLatentImage(width = width, height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors").vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
    let (file, parse_diags) = comfyc_syntax::parse_source(src);
    assert!(parse_diags.is_empty(), "{parse_diags:?}");
    let schema = test_schema();

    let values = parse_param_values(&json!({ "width": 4096, "flag": "yes", "extra": 1 })).unwrap();
    let (_, diags) = lower_file_with_values(&file, &schema, None, &values);
    let msgs: Vec<&str> = diags.iter().map(|d| d.message.as_str()).collect();
    assert!(diags.iter().all(|d| d.code == "CCP0302"), "{diags:?}");
    assert!(msgs.iter().any(|m| m.contains("`width`")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m.contains("`flag`")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m.contains("`extra`")), "{msgs:?}");
}

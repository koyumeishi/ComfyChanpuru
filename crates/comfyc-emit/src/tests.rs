use super::*;
use comfyc_graph::{ConstValue as C, CustomWidget, GraphVariant, Node, Param};

fn txt2img_graph() -> Graph {
    Graph {
        nodes: vec![
            Node::new("txt2img/pos#0", "CLIPTextEncode")
                .with_input("text", InputValue::Const(C::Str("a cat".into())))
                .with_input(
                    "clip",
                    InputValue::Link {
                        node: "txt2img/ckpt#0".into(),
                        slot: 1,
                    },
                ),
            Node::new("txt2img/ckpt#0", "CheckpointLoaderSimple").with_input(
                "ckpt_name",
                InputValue::Const(C::Str("v1-5-pruned-emaonly.safetensors".into())),
            ),
            Node::new("txt2img/ksampler#0", "KSampler")
                .with_input("seed", InputValue::Const(C::Int(42)))
                .with_input("steps", InputValue::Const(C::Int(20)))
                .with_input(
                    "model",
                    InputValue::Link {
                        node: "txt2img/ckpt#0".into(),
                        slot: 0,
                    },
                )
                .with_input(
                    "positive",
                    InputValue::Link {
                        node: "txt2img/pos#0".into(),
                        slot: 0,
                    },
                )
                .with_input("denoise", InputValue::Defaulted),
        ],
        params: vec![Param {
            index: 0,
            name: "prompt".into(),
            ty: "str".into(),
            default: Some(C::Str("a cat".into())),
            min: None,
            max: None,
            max_exclusive: false,
            element_ty: None,
            widget: None,
            format: None,
            custom_widget: None,
            step: None,
        }],
        outputs: vec!["txt2img/ksampler#0".into()],
        variants: vec![],
        return_outputs: vec![],
    }
}

#[test]
fn emits_links_consts_and_skips_defaulted() {
    let graph = txt2img_graph();
    let prompt = to_prompt_json(&graph).expect("emit");
    assert_eq!(prompt["txt2img/ksampler#0"]["class_type"], "KSampler");
    assert_eq!(prompt["txt2img/ksampler#0"]["inputs"]["seed"], 42);
    assert_eq!(
        prompt["txt2img/ksampler#0"]["inputs"]["model"],
        json!(["txt2img/ckpt#0", 0])
    );
    assert!(
        prompt["txt2img/ksampler#0"]["inputs"]
            .get("denoise")
            .is_none(),
        "Defaulted input must be omitted"
    );
    // トポロジカル順: ckpt が pos より先に出る
    let keys: Vec<&String> = prompt.as_object().expect("object").keys().collect();
    let pos_of = |id: &str| keys.iter().position(|k| *k == id).expect("key");
    assert!(pos_of("txt2img/ckpt#0") < pos_of("txt2img/pos#0"));
    assert!(pos_of("txt2img/pos#0") < pos_of("txt2img/ksampler#0"));
}

#[test]
fn wraps_list_const_with_value_key() {
    let graph = Graph {
        nodes: vec![Node::new("n", "SomeNode").with_input(
            "items",
            InputValue::Const(C::List(vec![C::Int(1), C::Int(2)])),
        )],
        params: Vec::new(),
        outputs: vec!["n".into()],
        variants: vec![],
        return_outputs: vec![],
    };
    let prompt = to_prompt_json(&graph).expect("emit");
    assert_eq!(
        prompt["n"]["inputs"]["items"],
        json!({ "__value__": [1, 2] })
    );
}

#[test]
fn param_uses_declared_default() {
    let graph = Graph {
        nodes: vec![Node::new("n", "SomeNode").with_input(
            "text",
            InputValue::Param {
                index: 0,
                format: None,
            },
        )],
        params: vec![Param {
            index: 0,
            name: "prompt".into(),
            ty: "str".into(),
            default: Some(C::Str("hello".into())),
            min: None,
            max: None,
            max_exclusive: false,
            element_ty: None,
            widget: None,
            format: None,
            custom_widget: None,
            step: None,
        }],
        outputs: vec!["n".into()],
        variants: vec![],
        return_outputs: vec![],
    };
    let prompt = to_prompt_json(&graph).expect("emit");
    assert_eq!(prompt["n"]["inputs"]["text"], "hello");
}

fn workflow_fixture_schema() -> comfyc_schema::SchemaSet {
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
        "KSampler": {
            "input": { "required": {
                "model": ["MODEL", {}],
                "seed": ["INT", {"default": 0, "min": 0, "control_after_generate": true}],
                "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
                "cfg": ["FLOAT", {"default": 8.0, "min": 0.0, "max": 100.0, "step": 0.1}],
                "sampler_name": [["euler", "heun", "dpmpp_2m"]],
                "scheduler": ["COMBO", {"options": ["normal", "karras"]}],
                "denoise": ["FLOAT", {"default": 1.0, "min": 0.0, "max": 1.0, "step": 0.01}],
                "positive": ["CONDITIONING", {}],
                "negative": ["CONDITIONING", {}],
                "latent_image": ["LATENT", {}]
            }},
            "input_order": { "required": [
                "model", "seed", "steps", "cfg", "sampler_name", "scheduler",
                "denoise", "positive", "negative", "latent_image"
            ]},
            "output": ["LATENT"],
            "output_name": ["LATENT"]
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
        "GLSLShader": {
            "input": { "required": {
                "fragment_shader": ["STRING", {"default": ""}],
                "images": ["COMFY_AUTOGROW_V3", {"template": {
                    "input": {"required": {"image": ["IMAGE", {}]}},
                    "prefix": "image", "min": 0, "max": 5
                }}]
            }},
            "output": ["IMAGE"],
            "output_name": ["IMAGE0"]
        }
    }))
}

fn workflow_graph() -> Graph {
    let link = |node: &str, slot: u32| InputValue::Link {
        node: node.into(),
        slot,
    };
    Graph {
        nodes: vec![
            Node::new("txt2img/ckpt#0", "CheckpointLoaderSimple").with_input(
                "ckpt_name",
                InputValue::Const(C::Str("v1-5-pruned-emaonly.safetensors".into())),
            ),
            Node::new("txt2img/pos#0", "CLIPTextEncode")
                .with_input("text", InputValue::Const(C::Str("a cat".into())))
                .with_input("clip", link("txt2img/ckpt#0", 1)),
            Node::new("txt2img/neg#0", "CLIPTextEncode")
                .with_input("text", InputValue::Const(C::Str("blurry".into())))
                .with_input("clip", link("txt2img/ckpt#0", 1)),
            Node::new("txt2img/ksampler#0", "KSampler")
                .with_input("seed", InputValue::Const(C::Int(42)))
                .with_input("steps", InputValue::Const(C::Int(20)))
                .with_input("cfg", InputValue::Const(C::Float(8.0)))
                .with_input("sampler_name", InputValue::Const(C::Str("euler".into())))
                .with_input("scheduler", InputValue::Const(C::Str("normal".into())))
                .with_input("denoise", InputValue::Defaulted)
                .with_input("model", link("txt2img/ckpt#0", 0))
                .with_input("positive", link("txt2img/pos#0", 0))
                .with_input("negative", link("txt2img/neg#0", 0)),
            Node::new("txt2img/save#0", "SaveImage")
                .with_input("images", link("txt2img/ksampler#0", 0))
                .with_input("filename_prefix", InputValue::Const(C::Str("test".into()))),
        ],
        params: Vec::new(),
        outputs: vec!["txt2img/save#0".into()],
        variants: vec![],
        return_outputs: vec![],
    }
}

fn find_node<'a>(workflow: &'a Value, ty: &str) -> &'a Value {
    workflow["nodes"]
        .as_array()
        .expect("nodes array")
        .iter()
        .find(|n| n["type"] == ty)
        .unwrap_or_else(|| panic!("node {ty} must exist"))
}

#[test]
fn workflow_widgets_values_follow_input_order_with_randomize() {
    let schema = workflow_fixture_schema();
    let workflow = to_workflow_json(&workflow_graph(), &schema).expect("emit");
    assert_eq!(workflow["last_node_id"], 5);
    let ksampler = find_node(&workflow, "KSampler");
    // seed の直後に control_after_generate の "randomize"。
    // denoise は Defaulted なのでスキーマ既定値 1.0 が入る。
    assert_eq!(
        ksampler["widgets_values"],
        json!([42, "randomize", 20, 8.0, "euler", "normal", 1.0])
    );
    let save = find_node(&workflow, "SaveImage");
    assert_eq!(save["widgets_values"], json!(["test"]));
}

#[test]
fn workflow_links_and_outputs_are_consistent() {
    let schema = workflow_fixture_schema();
    let workflow = to_workflow_json(&workflow_graph(), &schema).expect("emit");
    let ckpt_id = find_node(&workflow, "CheckpointLoaderSimple")["id"].clone();
    let ksampler_id = find_node(&workflow, "KSampler")["id"].clone();

    // MODEL リンク: ckpt slot0 → ksampler
    let model_link = workflow["links"]
        .as_array()
        .expect("links")
        .iter()
        .find(|l| l[1] == ckpt_id && l[2] == 0 && l[3] == ksampler_id)
        .expect("model link");
    assert_eq!(model_link[5], "MODEL");

    // ckpt の CLIP 出力 (slot1) には pos/neg へのリンクが2本ぶら下がる
    let ckpt = find_node(&workflow, "CheckpointLoaderSimple");
    assert_eq!(ckpt["outputs"][1]["type"], "CLIP");
    assert_eq!(
        ckpt["outputs"][1]["links"].as_array().expect("links").len(),
        2
    );

    // 整数 id は 1..=5 の連番
    let mut ids: Vec<i64> = workflow["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .map(|n| n["id"].as_i64().expect("id"))
        .collect();
    ids.sort();
    assert_eq!(ids, vec![1, 2, 3, 4, 5]);
}

#[test]
fn workflow_subgraph_return_outputs_wrap_in_definitions() {
    // `@subgraph` 宣言 (issue #33): return_outputs を持つ graph は UI 形式の
    // subgraph 定義 (definitions.subgraphs) として出力され、境界 outputNode
    // (-20) に戻り値が接続される。param は proxyWidgets として露出する。
    let schema = workflow_fixture_schema();
    let link = |node: &str, slot: u32| InputValue::Link {
        node: node.into(),
        slot,
    };
    let graph = Graph {
        nodes: vec![
            Node::new("g/ckpt#0", "CheckpointLoaderSimple").with_input(
                "ckpt_name",
                InputValue::Const(C::Str("v1-5-pruned-emaonly.safetensors".into())),
            ),
            Node::new("g/ksampler#0", "KSampler")
                .with_input(
                    "seed",
                    InputValue::Param {
                        index: 0,
                        format: None,
                    },
                )
                .with_input("steps", InputValue::Const(C::Int(20)))
                .with_input("model", link("g/ckpt#0", 0)),
        ],
        params: vec![Param {
            index: 0,
            name: "seed".into(),
            ty: "seed".into(),
            default: Some(C::Int(42)),
            min: None,
            max: None,
            max_exclusive: false,
            element_ty: None,
            widget: None,
            format: None,
            custom_widget: None,
            step: None,
        }],
        outputs: vec!["g/ksampler#0".into()],
        variants: vec![],
        return_outputs: vec![("g/ksampler#0".into(), 0)],
    };
    let embed = SourceEmbed {
        text: "pub graph g() {}",
        filename: "g.chanpuru",
        graph: "g",
        modules: &[],
    };
    let workflow = to_workflow_json_with_source(&graph, &schema, Some(embed)).expect("emit");

    // 外側は subgraph instance 1 ノードだけ。
    assert_eq!(workflow["last_node_id"], 1);
    assert_eq!(
        workflow["nodes"].as_array().expect("nodes").len(),
        1,
        "nodes: {}",
        workflow["nodes"]
    );
    let instance = &workflow["nodes"][0];
    let sg = &workflow["definitions"]["subgraphs"][0];
    assert_eq!(instance["type"], sg["id"], "instance type is subgraph id");
    assert_eq!(sg["name"], "g");
    assert_eq!(instance["title"], "g");

    // 境界出力: KSampler の LATENT (slot 0) が outputNode (-20) に接続される。
    assert_eq!(sg["outputs"][0]["type"], "LATENT");
    assert_eq!(sg["outputs"][0]["label"], "g/ksampler#0");
    let boundary = sg["links"]
        .as_array()
        .expect("links")
        .iter()
        .find(|l| l["target_id"] == json!(-20))
        .expect("boundary link to outputNode");
    assert_eq!(boundary["origin_id"], 2, "ksampler int id");
    assert_eq!(boundary["origin_slot"], 0);
    assert_eq!(boundary["type"], "LATENT");
    assert_eq!(instance["outputs"][0]["type"], "LATENT");

    // 内部リンクはオブジェクト形式。
    let inner = sg["links"]
        .as_array()
        .expect("links")
        .iter()
        .find(|l| l["target_id"] == json!(2) && l["origin_id"] == json!(1))
        .expect("model link");
    assert_eq!(inner["type"], "MODEL");

    // param (seed) は proxyWidgets として外側に入力露出される。
    assert_eq!(
        instance["properties"]["proxyWidgets"],
        json!([["2", "seed"]])
    );
    assert_eq!(instance["inputs"][0]["type"], "INT");
    assert_eq!(instance["inputs"][0]["label"], "seed");

    // 同梱ソース (Note) は subgraph 内ノードに入る。
    assert_eq!(sg["state"]["lastNodeId"], 3, "ckpt+ksampler+Note");
    assert!(
        sg["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .any(|n| n["type"] == "Note"),
        "source Note node must be inside the subgraph"
    );
}

#[test]
fn workflow_autogrow_expanded_link_does_not_panic() {
    // autogrow 展開名 (`images.image0`) へのリンクで panic せず emit できること。
    let schema = workflow_fixture_schema();
    let link = |node: &str, slot: u32| InputValue::Link {
        node: node.into(),
        slot,
    };
    let graph = Graph {
        nodes: vec![
            Node::new("g/img#0", "GLSLShader")
                .with_input(
                    "fragment_shader",
                    InputValue::Const(C::Str("void main() {}".into())),
                )
                .with_input("images.image0", link("g/ckpt#0", 0)),
            Node::new("g/ckpt#0", "CheckpointLoaderSimple").with_input(
                "ckpt_name",
                InputValue::Const(C::Str("v1-5-pruned-emaonly.safetensors".into())),
            ),
            Node::new("g/save#0", "SaveImage")
                .with_input("images", link("g/img#0", 0))
                .with_input("filename_prefix", InputValue::Const(C::Str("x".into()))),
        ],
        params: Vec::new(),
        outputs: vec!["g/save#0".into()],
        variants: vec![],
        return_outputs: vec![],
    };
    let workflow = to_workflow_json(&graph, &schema).expect("emit autogrow workflow");
    let glsl = find_node(&workflow, "GLSLShader");
    let input = glsl["inputs"]
        .as_array()
        .expect("inputs")
        .iter()
        .find(|i| i["name"] == "images.image0")
        .expect("expanded autogrow input in workflow");
    assert!(input["link"].as_i64().is_some(), "link id present: {input}");
}

#[test]
fn workflow_rejects_unknown_class_and_input() {
    let schema = workflow_fixture_schema();
    let bad_class = Graph {
        nodes: vec![Node::new("n", "NoSuchNode")],
        params: Vec::new(),
        outputs: vec!["n".into()],
        variants: vec![],
        return_outputs: vec![],
    };
    assert!(matches!(
        to_workflow_json(&bad_class, &schema),
        Err(EmitError::UnknownClass(_))
    ));

    let bad_input = Graph {
        nodes: vec![
            Node::new("n", "SaveImage").with_input("nope", InputValue::Const(C::Str("x".into())))
        ],
        params: Vec::new(),
        outputs: vec!["n".into()],
        variants: vec![],
        return_outputs: vec![],
    };
    assert!(matches!(
        to_workflow_json(&bad_input, &schema),
        Err(EmitError::UnknownInput { .. })
    ));
}

#[test]
fn recipe_records_param_paths_outputs_and_fingerprint() {
    let schema = workflow_fixture_schema();
    let mut graph = txt2img_graph();
    // seed param を追加し KSampler.seed に差す (index 1)
    graph.params.push(Param {
        index: 1,
        name: "seed".into(),
        ty: "seed".into(),
        default: None,
        min: None,
        max: None,
        max_exclusive: false,
        element_ty: None,
        widget: None,
        format: None,
        custom_widget: None,
        step: None,
    });
    let ksampler = graph
        .nodes
        .iter_mut()
        .find(|n| n.class == "KSampler")
        .expect("KSampler node");
    ksampler.inputs.insert(
        "seed".into(),
        InputValue::Param {
            index: 1,
            format: None,
        },
    );
    // 列挙型 widget に刺さる param (sampler) を追加する
    graph.params.push(Param {
        index: 2,
        name: "sampler".into(),
        ty: "str".into(),
        default: Some(C::Str("euler".into())),
        min: None,
        max: None,
        max_exclusive: false,
        element_ty: None,
        widget: None,
        format: None,
        custom_widget: None,
        step: None,
    });
    ksampler.inputs.insert(
        "sampler_name".into(),
        InputValue::Param {
            index: 2,
            format: None,
        },
    );
    // SaveImage を出力に登録する (CheckpointLoaderSimple の出力ではない)
    graph.outputs = vec!["save".into()];
    graph.nodes.push(Node::new("save", "SaveImage").with_input(
        "images",
        InputValue::Link {
            node: "txt2img/ksampler#0".into(),
            slot: 0,
        },
    ));

    let recipe = to_recipe_json(&graph, &schema, "txt2img").expect("recipe");
    assert_eq!(recipe["comfyc_version"], "0.1.0");
    assert_eq!(recipe["schema_fingerprint"].as_str().unwrap().len(), 7 + 64);
    assert_eq!(recipe["meta"]["name"], "txt2img");

    let params = recipe["params"].as_array().expect("params");
    assert_eq!(params.len(), 3, "params: {params:?}");
    let prompt_param = &params[0];
    assert_eq!(prompt_param["name"], "prompt");
    assert_eq!(prompt_param["default"], "a cat");
    let seed_param = &params[1];
    assert_eq!(seed_param["name"], "seed");
    assert_eq!(seed_param["type"]["kind"], "seed");
    assert_eq!(seed_param["control"], "randomize");
    assert_eq!(
        seed_param["json_path"],
        json!(["txt2img/ksampler#0", "inputs", "seed"])
    );
    // 列挙型 widget への param は enum 記述子になる (型名 str でも)
    let sampler_param = &params[2];
    assert_eq!(sampler_param["type"]["kind"], "enum");
    assert!(sampler_param["type"]["options"]
        .as_array()
        .expect("options")
        .iter()
        .any(|o| o == "euler"));

    let outputs = recipe["outputs"].as_array().expect("outputs");
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0]["node"], "save");
    assert_eq!(outputs[0]["kind"], "image");

    // 出力種別の対応表 (image 以外も判別できること)
    assert_eq!(output_kind(&["VIDEO".into()]), "video");
    assert_eq!(output_kind(&["AUDIO".into()]), "audio");
    assert_eq!(output_kind(&["STRING".into()]), "text");
    assert_eq!(output_kind(&["INT".into()]), "int");
    assert_eq!(output_kind(&["FLOAT".into()]), "float");
    assert_eq!(output_kind(&["BOOLEAN".into()]), "bool");
    assert_eq!(output_kind(&["LATENT".into()]), "latent");
    assert_eq!(output_kind(&["MASK".into()]), "mask");
    assert_eq!(output_kind(&["MODEL".into(), "CLIP".into()]), "model");
    assert_eq!(output_kind(&["SOMETHING_ELSE".into()]), "value");

    // graph 本体は prompt.json と同内容 (param 既定値で埋まる)
    assert_eq!(
        recipe["graph"]["txt2img/ksampler#0"]["class_type"],
        "KSampler"
    );
}

#[test]
fn recipe_emits_toggle_variants_and_marks_param() {
    // bool トグルのバリアントは `variants` に同梱され、param には "toggle" が付く。
    let schema = workflow_fixture_schema();
    let mut graph = txt2img_graph();
    graph.params.push(Param {
        index: 1,
        name: "hires".into(),
        ty: "bool".into(),
        default: Some(C::Bool(true)),
        min: None,
        max: None,
        max_exclusive: false,
        element_ty: None,
        widget: None,
        format: None,
        custom_widget: None,
        step: None,
    });
    let mut variant_graph = graph.clone();
    {
        let ksampler = variant_graph
            .nodes
            .iter_mut()
            .find(|n| n.class == "KSampler")
            .expect("KSampler node");
        ksampler
            .inputs
            .insert("steps".into(), InputValue::Const(C::Int(33)));
    }
    graph.variants.push(GraphVariant {
        when: vec![(1, false)],
        graph: Box::new(variant_graph),
    });

    let recipe = to_recipe_json(&graph, &schema, "txt2img").expect("recipe");
    let variants = recipe["variants"].as_array().expect("variants");
    assert_eq!(variants.len(), 1);
    assert_eq!(variants[0]["when"]["hires"], json!(false));
    assert_eq!(
        variants[0]["graph"]["txt2img/ksampler#0"]["inputs"]["steps"],
        json!(33),
        "variant graph must carry the toggled-off shape: {variants:?}"
    );
    assert_eq!(
        recipe["graph"]["txt2img/ksampler#0"]["inputs"]["steps"],
        json!(20),
        "default graph stays deterministic on the declared default"
    );
    let hires = &recipe["params"].as_array().expect("params")[1];
    assert_eq!(hires["name"], "hires");
    assert_eq!(hires["toggle"], json!(true));
    assert_eq!(hires["type"]["kind"], "bool");
    let prompt_param = &recipe["params"].as_array().expect("params")[0];
    assert!(prompt_param.get("toggle").is_none());
    let variant_hires = &variants[0]["params"].as_array().expect("variant params")[1];
    assert_eq!(variant_hires["toggle"], json!(true));

    // バリアントが無いグラフでは `variants` キー自体を出さない (旧形式のまま)。
    let mut plain = txt2img_graph();
    plain.variants.clear();
    let plain_recipe = to_recipe_json(&plain, &schema, "txt2img").expect("recipe");
    assert!(plain_recipe.get("variants").is_none());
}

#[test]
fn recipe_dynamic_enum_param_kind_follows_usage() {
    // DynamicEnum param: enum widget 使用先では enum、STRING widget では str。
    let schema = workflow_fixture_schema();
    let mut graph = txt2img_graph();
    graph.params[0].ty = "DynamicEnum".into();
    let pos = graph
        .nodes
        .iter_mut()
        .find(|n| n.class == "CLIPTextEncode")
        .expect("pos node");
    pos.inputs.insert(
        "text".into(),
        InputValue::Param {
            index: 0,
            format: None,
        },
    );
    graph.params.push(Param {
        index: 1,
        name: "sampler".into(),
        ty: "DynamicEnum".into(),
        default: Some(C::Str("euler".into())),
        min: None,
        max: None,
        max_exclusive: false,
        element_ty: None,
        widget: None,
        format: None,
        custom_widget: None,
        step: None,
    });
    let ksampler = graph
        .nodes
        .iter_mut()
        .find(|n| n.class == "KSampler")
        .expect("KSampler node");
    ksampler.inputs.insert(
        "sampler_name".into(),
        InputValue::Param {
            index: 1,
            format: None,
        },
    );

    let recipe = to_recipe_json(&graph, &schema, "txt2img").expect("recipe");
    let params = recipe["params"].as_array().expect("params");
    let by_name = |name: &str| {
        params
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("param {name} must exist: {params:?}"))
    };
    assert_eq!(by_name("prompt")["type"]["kind"], "str");
    assert_eq!(by_name("sampler")["type"]["kind"], "enum");
}

#[test]
fn recipe_dynamiccombo_sub_param_gets_variant_condition() {
    // 親 param (DynamicEnum) で選択肢が決まるサブ入力 param には
    // `variant` 条件が付き、生成フォームが表示を切り替えられる。
    let schema = comfyc_schema::normalize_object_info(&json!({
        "Shader": {
            "input": { "required": {
                "size_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                    {"key": "from_input", "inputs": {"required": {}}},
                    {"key": "custom", "inputs": {"required": {
                        "width": ["INT", {"default": 512, "min": 1, "max": 16384}]
                    }}}
                ]}]
            }},
            "output": ["IMAGE"],
            "output_name": ["IMAGE"]
        }
    }));
    let graph = Graph {
        nodes: vec![Node::new("g/shader#0", "Shader")
            .with_input(
                "size_mode",
                InputValue::Param {
                    index: 0,
                    format: None,
                },
            )
            .with_input(
                "size_mode.width",
                InputValue::Param {
                    index: 1,
                    format: None,
                },
            )],
        params: vec![
            Param {
                index: 0,
                name: "mode".into(),
                ty: "DynamicEnum".into(),
                default: None,
                min: None,
                max: None,
                max_exclusive: false,
                element_ty: None,
                widget: None,
                format: None,
                custom_widget: None,
                step: None,
            },
            Param {
                index: 1,
                name: "w".into(),
                ty: "int".into(),
                default: Some(C::Int(640)),
                min: None,
                max: None,
                max_exclusive: false,
                element_ty: None,
                widget: None,
                format: None,
                custom_widget: None,
                step: None,
            },
        ],
        outputs: vec!["g/shader#0".into()],
        variants: vec![],
        return_outputs: vec![],
    };
    let recipe = to_recipe_json(&graph, &schema, "g").expect("recipe");
    let params = recipe["params"].as_array().expect("params");
    let by_name = |name: &str| {
        params
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("param {name} must exist: {params:?}"))
    };
    let w = by_name("w");
    assert_eq!(w["variant"], json!({"param": "mode", "values": ["custom"]}));
    // width の範囲はサブ入力仕様から解決される
    assert_eq!(w["type"]["min"], json!(1));
    assert_eq!(w["type"]["max"], json!(16384));
    // 親 param 自体には条件は付かない
    assert!(by_name("mode").get("variant").is_none());
}

#[test]
fn recipe_merges_widget_and_declared_ranges() {
    let schema = workflow_fixture_schema();
    let mut graph = txt2img_graph();
    // steps: widget 1..=10000 × 宣言 5..=20000 → 5..=10000
    graph.params.push(Param {
        index: 1,
        name: "steps".into(),
        ty: "int".into(),
        default: Some(C::Int(20)),
        min: Some(C::Int(5)),
        max: Some(C::Int(20000)),
        max_exclusive: false,
        element_ty: None,
        widget: None,
        format: None,
        custom_widget: None,
        step: None,
    });
    // cfg: widget 0..100 step 0.1 × 宣言 float<0.0..20.0> (排他) → 0..20 排他
    graph.params.push(Param {
        index: 2,
        name: "cfg".into(),
        ty: "float".into(),
        default: Some(C::Float(8.0)),
        min: Some(C::Float(0.0)),
        max: Some(C::Float(20.0)),
        max_exclusive: true,
        element_ty: None,
        widget: None,
        format: None,
        custom_widget: None,
        step: None,
    });
    let ksampler = graph
        .nodes
        .iter_mut()
        .find(|n| n.class == "KSampler")
        .expect("KSampler node");
    ksampler.inputs.insert(
        "steps".into(),
        InputValue::Param {
            index: 1,
            format: None,
        },
    );
    ksampler.inputs.insert(
        "cfg".into(),
        InputValue::Param {
            index: 2,
            format: None,
        },
    );

    let recipe = to_recipe_json(&graph, &schema, "txt2img").expect("recipe");
    let params = recipe["params"].as_array().expect("params");
    let steps = params
        .iter()
        .find(|p| p["name"] == "steps")
        .expect("steps param");
    assert_eq!(steps["type"]["kind"], "int");
    assert_eq!(steps["type"]["min"], json!(5));
    assert_eq!(steps["type"]["max"], json!(10000));
    let cfg = params
        .iter()
        .find(|p| p["name"] == "cfg")
        .expect("cfg param");
    assert_eq!(cfg["type"]["kind"], "float");
    assert_eq!(cfg["type"]["min"], json!(0.0));
    assert_eq!(cfg["type"]["max"], json!(20.0));
    assert_eq!(cfg["type"]["max_exclusive"], json!(true));
    assert_eq!(cfg["type"]["step"], json!(0.1));
}

#[test]
fn recipe_param_step_hint_overrides_widget_step() {
    // issue #38: `@ui(step = ...)` が widget 側の step より優先される。
    let schema = workflow_fixture_schema();
    let mut graph = txt2img_graph();
    graph.params.push(Param {
        index: 0,
        name: "cfg".into(),
        ty: "float".into(),
        default: Some(C::Float(8.0)),
        min: None,
        max: None,
        max_exclusive: false,
        element_ty: None,
        widget: None,
        format: None,
        custom_widget: None,
        step: Some(0.5),
    });
    let ksampler = graph
        .nodes
        .iter_mut()
        .find(|n| n.class == "KSampler")
        .expect("KSampler node");
    ksampler.inputs.insert(
        "cfg".into(),
        InputValue::Param {
            index: 0,
            format: None,
        },
    );
    let recipe = to_recipe_json(&graph, &schema, "txt2img").expect("recipe");
    let cfg = recipe["params"]
        .as_array()
        .expect("params")
        .iter()
        .find(|p| p["name"] == "cfg")
        .expect("cfg");
    assert_eq!(cfg["type"]["step"], json!(0.5), "param: {cfg}");
}

const SAMPLE_SOURCE: &str = r#"use comfy.nodes as n;

// SDXL txt2img のサンプル。
/// 2行目。
pub graph txt2img() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
}
"#;

fn sample_embed() -> SourceEmbed<'static> {
    SourceEmbed {
        text: SAMPLE_SOURCE,
        filename: "examples/txt2img.chanpuru",
        graph: "txt2img",
        modules: &[],
    }
}

#[test]
fn source_sha256_known_vector() {
    assert_eq!(
        source_sha256(""),
        "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        source_sha256("abc"),
        "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn workflow_with_source_embeds_note_and_extra() {
    let schema = workflow_fixture_schema();
    let workflow = to_workflow_json_with_source(&workflow_graph(), &schema, Some(sample_embed()))
        .expect("emit");
    let nodes = workflow["nodes"].as_array().expect("nodes");
    // 実ノード5件 + Note 1件。Note は末尾 (id は last_node_id と一致)。
    assert_eq!(nodes.len(), 6);
    assert_eq!(workflow["last_node_id"], 6);
    let note = nodes.last().expect("note node");
    assert_eq!(note["type"], "Note");
    assert_eq!(note["id"], 6);
    assert_eq!(note["widgets_values"], json!([SAMPLE_SOURCE]));
    assert_eq!(note["inputs"], json!([]));
    assert_eq!(note["links"], Value::Null);
    // properties にはメタだけ (全文はウィジェットと extra の2か所のみ)。
    let meta = &note["properties"]["comfyc_source"];
    assert_eq!(meta["format"], SOURCE_FORMAT);
    assert_eq!(meta["filename"], "txt2img.chanpuru");
    assert_eq!(meta["graph"], "txt2img");
    assert_eq!(meta["schema_fingerprint"], schema.fingerprint());
    assert_eq!(meta["source_sha256"], source_sha256(SAMPLE_SOURCE));
    assert!(
        meta.get("text").is_none(),
        "meta must not duplicate text: {meta}"
    );
    // extra 側が機械可読な正本。
    let extra_src = &workflow["extra"]["comfyc"]["source"];
    assert_eq!(extra_src["text"], SAMPLE_SOURCE);
    assert_eq!(extra_src["source_bytes"], SAMPLE_SOURCE.len());
    // 実ノード側は従来どおり (id 連番・リンク整合は既存テストが担保)。
    assert!(nodes[..5].iter().all(|n| n["type"] != "Note"));
}

#[test]
fn workflow_without_source_has_no_note() {
    let schema = workflow_fixture_schema();
    let workflow = to_workflow_json(&workflow_graph(), &schema).expect("emit");
    assert_eq!(workflow["last_node_id"], 5);
    assert_eq!(workflow["extra"], json!({}));
    assert!(workflow["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .all(|n| n["type"] != "Note"));
    // 空ソースも同梱しない。
    let empty = SourceEmbed {
        text: "  \n",
        filename: "x.chanpuru",
        graph: "g",
        modules: &[],
    };
    let workflow =
        to_workflow_json_with_source(&workflow_graph(), &schema, Some(empty)).expect("emit");
    assert_eq!(workflow["extra"], json!({}));
    assert_eq!(workflow["last_node_id"], 5);
}

#[test]
fn recipe_with_source_keeps_graph_prompt_pure() {
    let schema = workflow_fixture_schema();
    let recipe =
        to_recipe_json_with_source(&txt2img_graph(), &schema, "txt2img", Some(sample_embed()))
            .expect("recipe");
    assert_eq!(recipe["source"]["format"], SOURCE_FORMAT);
    assert_eq!(recipe["source"]["text"], SAMPLE_SOURCE);
    assert_eq!(recipe["source"]["filename"], "txt2img.chanpuru");
    assert_eq!(recipe["meta"]["source_format"], SOURCE_FORMAT);
    assert_eq!(recipe["meta"]["source_filename"], "txt2img.chanpuru");
    assert_eq!(
        recipe["meta"]["source_sha256"],
        source_sha256(SAMPLE_SOURCE)
    );
    // 宣言直前コメントが meta.description になる。
    assert_eq!(
        recipe["meta"]["description"],
        "SDXL txt2img のサンプル。\n2行目。"
    );
    // graph 本体には Note もソース全文も入らない (実行経路の純度)。
    let graph_text = recipe["graph"].to_string();
    assert!(
        !graph_text.contains("Note"),
        "graph must not contain Note: {graph_text}"
    );
    assert!(
        !graph_text.contains("pub graph"),
        "graph must not contain source text: {graph_text}"
    );
    let prompt = to_prompt_json(&txt2img_graph()).expect("prompt");
    assert_eq!(recipe["graph"], prompt);
}

#[test]
fn graph_doc_comment_rules() {
    // 空行で途切れるコメントは拾わない。
    assert_eq!(
        graph_doc_comment("// detached\n\npub graph g() {}\n", "g"),
        ""
    );
    // 他のグラフ名へのコメントは拾わない。
    assert_eq!(
        graph_doc_comment("// for g\npub graph g() {}\npub graph h() {}\n", "h"),
        ""
    );
    // 属性行を挟んでも拾う。
    assert_eq!(
        graph_doc_comment("// doc\n@some_attr\npub graph g() {}\n", "g"),
        "doc"
    );
    // `pub graphfoo` は別語として弾く。
    assert_eq!(
        graph_doc_comment("// doc\npub graphfoo() {}\n", "graphfoo"),
        ""
    );
    assert_eq!(graph_doc_comment("pub graph g() {}\n", "g"), "");
}

#[test]
fn recipe_without_source_has_no_source_key() {
    let schema = workflow_fixture_schema();
    let recipe = to_recipe_json(&txt2img_graph(), &schema, "txt2img").expect("recipe");
    assert!(recipe.get("source").is_none(), "recipe: {recipe}");
    assert!(recipe["meta"].get("source_format").is_none());
    assert_eq!(recipe["meta"]["description"], "");
}

#[test]
fn extract_roundtrips_workflow() {
    let schema = workflow_fixture_schema();
    let workflow = to_workflow_json_with_source(&workflow_graph(), &schema, Some(sample_embed()))
        .expect("workflow");
    let got = extract_embedded_source(&workflow).expect("extract workflow");
    assert_eq!(got["text"], SAMPLE_SOURCE);
    assert_eq!(got["filename"], "txt2img.chanpuru");
    assert_eq!(got["source_sha256"], source_sha256(SAMPLE_SOURCE));

    // recipe.json 経路は廃止 (issue #40)。descriptor にも source は同梱されない。
    let descriptor = to_descriptor_with_source(
        &txt2img_graph(),
        &schema,
        "txt2img",
        Some(sample_embed()),
    )
    .expect("descriptor");
    assert!(extract_embedded_source(&descriptor).is_none());

    // prompt.json や通常 workflow には無い。
    assert!(extract_embedded_source(&to_prompt_json(&txt2img_graph()).unwrap()).is_none());
    let plain = to_workflow_json(&workflow_graph(), &schema).expect("workflow");
    assert!(extract_embedded_source(&plain).is_none());
}

#[test]
fn extract_falls_back_to_note_widget() {
    // extra が GUI 保存で落ちたケース: properties メタ + Note ウィジェットから復元。
    // (raw 文字列の行頭空白は内容に混ざるため、明示的な "\n" で組む)
    let src_g = "pub graph g() {}\n";
    let workflow = json!({
        "last_node_id": 2,
        "nodes": [
            {"id": 1, "type": "KSampler", "pos": [0, 0], "size": [315, 262],
             "flags": {}, "order": 0, "mode": 0, "inputs": [], "outputs": [],
             "properties": {"Node name for S&R": "KSampler"}, "widgets_values": []},
            {"id": 2, "type": "Note", "pos": [-460, 0], "size": [400, 300],
             "flags": {}, "order": 5, "mode": 0, "inputs": [], "outputs": [],
             "properties": {"comfyc_source": {
                 "format": SOURCE_FORMAT, "filename": "g.chanpuru", "graph": "g",
                 "source_sha256": source_sha256(src_g)
             }},
             "widgets_values": [src_g]}
        ],
        "links": [], "groups": [], "config": {}, "extra": {}, "version": 0.4
    });
    let got = extract_embedded_source(&workflow).expect("extract from Note");
    assert_eq!(got["text"], src_g);
    assert_eq!(got["filename"], "g.chanpuru");

    // メタ無しでも `pub graph` を含む Note が1件だけなら拾う。
    let src_h = "pub graph h() {}\n";
    let bare = json!({
        "nodes": [
            {"id": 1, "type": "Note", "widgets_values": [src_h]},
            {"id": 2, "type": "Note", "widgets_values": ["ただのメモ"]}
        ]
    });
    let got = extract_embedded_source(&bare).expect("extract bare Note");
    assert_eq!(got["text"], src_h);
}

fn widget_fixture_schema() -> comfyc_schema::SchemaSet {
    comfyc_schema::normalize_object_info(&json!({
        "BoolEnumNode": {
            "input": { "required": {
                "enable_preview": [["enable", "disable"]],
                "flag": ["BOOLEAN", {"default": true}]
            }},
            "output": ["IMAGE"],
            "output_name": ["IMAGE"]
        },
        "ColorNode": {
            "input": { "required": {
                "background": ["COLOR", {"default": "#000000", "socketless": true}]
            }},
            "output": ["IMAGE"],
            "output_name": ["IMAGE"]
        },
        "LoadImage": {
            "input": { "required": {
                "image": [["a.png", "b.jpg"], {"image_upload": true}]
            }},
            "output": ["IMAGE"],
            "output_name": ["IMAGE"]
        },
        "ListNode": {
            "input": { "required": {
                "items": ["STRING", {"default": ""}]
            }},
            "output": ["IMAGE"],
            "output_name": ["IMAGE"]
        }
    }))
}

fn widget_param(index: u32, name: &str, ty: &str, default: Option<C>) -> Param {
    Param {
        index,
        name: name.into(),
        ty: ty.into(),
        default,
        min: None,
        max: None,
        max_exclusive: false,
        element_ty: None,
        widget: None,
        format: None,
        custom_widget: None,
        step: None,
    }
}

#[test]
fn recipe_descriptor_marks_checkbox_color_file_and_color_chart() {
    let schema = widget_fixture_schema();
    let graph = Graph {
        nodes: vec![
            Node::new("g/enum", "BoolEnumNode").with_input(
                "enable_preview",
                InputValue::Param {
                    index: 0,
                    format: None,
                },
            ),
            Node::new("g/flag", "BoolEnumNode").with_input(
                "flag",
                InputValue::Param {
                    index: 1,
                    format: None,
                },
            ),
            Node::new("g/color", "ColorNode").with_input(
                "background",
                InputValue::Param {
                    index: 2,
                    format: None,
                },
            ),
            Node::new("g/img", "LoadImage").with_input(
                "image",
                InputValue::Param {
                    index: 3,
                    format: None,
                },
            ),
            Node::new("g/list", "ListNode").with_input(
                "items",
                InputValue::Param {
                    index: 4,
                    format: None,
                },
            ),
            Node::new("g/img2", "LoadImage").with_input(
                "image",
                InputValue::Param {
                    index: 5,
                    format: None,
                },
            ),
        ],
        params: vec![
            widget_param(0, "preview", "bool", Some(C::Bool(false))),
            widget_param(1, "flag", "bool", Some(C::Bool(true))),
            {
                // color 型は型名 "color" + widget 種別で宣言する (推定なし)
                let mut p = widget_param(2, "bg", "color", Some(C::Str("#112233".into())));
                p.widget = Some("color".into());
                p
            },
            {
                let mut p = widget_param(3, "src", "dynamicenum", Some(C::Str("a.png".into())));
                p.widget = Some("image".into());
                p
            },
            {
                let mut p = widget_param(
                    4,
                    "palette",
                    "list",
                    Some(C::List(vec![
                        C::Str("#ff0000".into()),
                        C::Str("#00ff00".into()),
                    ])),
                );
                p.element_ty = Some("str".into());
                p.widget = Some("color_chart".into());
                p
            },
            // 明示なしの DynamicEnum は画像 widget でも select (推定しない)
            widget_param(5, "plain", "dynamicenum", Some(C::Str("a.png".into()))),
        ],
        outputs: vec!["g/enum".into()],
        variants: vec![],
        return_outputs: vec![],
    };
    let recipe = to_recipe_json(&graph, &schema, "g").expect("recipe");
    let by_name = |n: &str| {
        recipe["params"]
            .as_array()
            .expect("params")
            .iter()
            .find(|p| p["name"] == n)
            .unwrap_or_else(|| panic!("param {n}"))
            .clone()
    };
    // checkbox + on/off (bool-enum) と、変換済み既定値 (recipe graph)
    let preview = by_name("preview");
    assert_eq!(preview["type"]["kind"], "bool");
    assert_eq!(preview["type"]["widget"], "checkbox");
    assert_eq!(preview["type"]["on"], "enable");
    assert_eq!(preview["type"]["off"], "disable");
    assert_eq!(
        recipe["graph"]["g/enum"]["inputs"]["enable_preview"],
        "disable"
    );
    // BOOLEAN widget は checkbox のみで on/off は載らない
    let flag = by_name("flag");
    assert_eq!(flag["type"]["widget"], "checkbox");
    assert!(flag["type"].get("on").is_none(), "flag type: {flag}");
    assert_eq!(recipe["graph"]["g/flag"]["inputs"]["flag"], true);
    // COLOR widget は widget: color
    let bg = by_name("bg");
    assert_eq!(bg["type"]["widget"], "color");
    assert_eq!(bg["type"]["format"], "hex");
    // 画像 COMBO は widget: file + media: image
    let src = by_name("src");
    assert_eq!(src["type"]["widget"], "file");
    assert_eq!(src["type"]["media"], "image");
    // list の色既定値は element_widget: color (color chart)
    let palette = by_name("palette");
    assert_eq!(palette["type"]["kind"], "list");
    assert_eq!(palette["type"]["widget"], "list");
    assert_eq!(palette["type"]["element_widget"], "color");
    assert_eq!(
        recipe["graph"]["g/list"]["inputs"]["items"],
        json!({ "__value__": ["#ff0000", "#00ff00"] })
    );
    // 明示なしは画像 widget でも select (種別からの推定はしない)
    let plain = by_name("plain");
    assert_eq!(plain["type"]["widget"], "select");
    assert!(plain["type"].get("media").is_none(), "plain type: {plain}");
}

#[test]
fn prompt_with_schema_converts_bool_param_to_on_off_string() {
    let schema = widget_fixture_schema();
    let graph = Graph {
        nodes: vec![Node::new("g/enum", "BoolEnumNode").with_input(
            "enable_preview",
            InputValue::Param {
                index: 0,
                format: None,
            },
        )],
        params: vec![widget_param(0, "preview", "bool", Some(C::Bool(true)))],
        outputs: vec!["g/enum".into()],
        variants: vec![],
        return_outputs: vec![],
    };
    let with = to_prompt_json_with_schema(&graph, Some(&schema)).expect("prompt");
    assert_eq!(with["g/enum"]["inputs"]["enable_preview"], "enable");
    // スキーマ無しでは従来動作 (bool のまま) を保つ。
    let without = to_prompt_json(&graph).expect("prompt");
    assert_eq!(without["g/enum"]["inputs"]["enable_preview"], true);
}

#[test]
fn workflow_widgets_values_keep_bool_enum_and_color_forms() {
    let schema = widget_fixture_schema();
    let graph = Graph {
        nodes: vec![
            Node::new("g/enum", "BoolEnumNode").with_input(
                "enable_preview",
                InputValue::Param {
                    index: 0,
                    format: None,
                },
            ),
            Node::new("g/color", "ColorNode").with_input(
                "background",
                InputValue::Param {
                    index: 1,
                    format: None,
                },
            ),
        ],
        params: vec![
            widget_param(0, "preview", "bool", Some(C::Bool(false))),
            widget_param(1, "bg", "str", Some(C::Str("#aabbcc".into()))),
        ],
        outputs: vec!["g/enum".into()],
        variants: vec![],
        return_outputs: vec![],
    };
    let workflow = to_workflow_json(&graph, &schema).expect("workflow");
    let enum_node = find_node(&workflow, "BoolEnumNode");
    assert_eq!(enum_node["widgets_values"][0], "disable");
    let color_node = find_node(&workflow, "ColorNode");
    assert_eq!(color_node["widgets_values"][0], "#aabbcc");
}

#[test]
fn explicit_widget_kind_overrides_inference() {
    // 明示 widget.* 型 (Param.widget) は名前・既定値・使用先からの推定より優先する。
    let schema = widget_fixture_schema();
    let mut bg = widget_param(0, "bg", "str", Some(C::Str("#112233".into())));
    bg.widget = Some("color".into());
    let mut count = widget_param(1, "count", "int", Some(C::Int(5)));
    count.min = Some(C::Int(0));
    count.max = Some(C::Int(10));
    count.widget = Some("number".into());
    let mut pal = widget_param(2, "pal", "list", Some(C::List(vec![])));
    pal.element_ty = Some("str".into());
    pal.widget = Some("color_chart".into());
    let graph = Graph {
        nodes: vec![
            // COLOR でない通常の STRING widget への接続でも明示が勝つ
            Node::new("g/list", "ListNode").with_input(
                "items",
                InputValue::Param {
                    index: 0,
                    format: None,
                },
            ),
            Node::new("g/num", "ListNode").with_input(
                "items",
                InputValue::Param {
                    index: 1,
                    format: None,
                },
            ),
            Node::new("g/pal", "ListNode").with_input(
                "items",
                InputValue::Param {
                    index: 2,
                    format: None,
                },
            ),
        ],
        params: vec![bg, count, pal],
        outputs: vec!["g/list".into()],
        variants: vec![],
        return_outputs: vec![],
    };
    let recipe = to_recipe_json(&graph, &schema, "g").expect("recipe");
    let by_name = |n: &str| {
        recipe["params"]
            .as_array()
            .expect("params")
            .iter()
            .find(|p| p["name"] == n)
            .unwrap_or_else(|| panic!("param {n}"))
            .clone()
    };
    assert_eq!(by_name("bg")["type"]["widget"], "color");
    assert_eq!(by_name("bg")["type"]["format"], "hex");
    // 範囲があっても明示 number が slider 推定に勝つ
    assert_eq!(by_name("count")["type"]["widget"], "number");
    assert_eq!(by_name("count")["type"]["min"], json!(0));
    // 空リストでも明示 color_chart が element_widget: color になる
    assert_eq!(by_name("pal")["type"]["element_widget"], "color");
}

#[test]
fn recipe_descriptor_marks_custom_textarea_radio_and_tags() {
    // 10-custom-widgets.md §6/§7: 新種別は descriptor の widget として伝わり、
    // custom では plugin/options が足されるだけで kind は宣言型のまま。
    let schema = widget_fixture_schema();
    let mut note = widget_param(0, "note", "str", Some(C::Str("hi".into())));
    note.widget = Some("textarea".into());
    let mut lines = widget_param(1, "lines", "str", Some(C::Str("a\nb".into())));
    lines.widget = Some("commentable_textarea".into());
    let mut sel = widget_param(2, "sel", "DynamicEnum", Some(C::Str("euler".into())));
    sel.widget = Some("radio".into());
    let mut tags = widget_param(3, "tags", "list", Some(C::List(vec![C::Str("a".into())])));
    tags.element_ty = Some("str".into());
    tags.widget = Some("tags".into());
    let mut curve = widget_param(
        4,
        "curve",
        "list",
        Some(C::List(vec![C::Float(0.0), C::Float(1.0)])),
    );
    curve.element_ty = Some("float".into());
    curve.widget = Some("custom".into());
    curve.custom_widget = Some(CustomWidget {
        plugin: "xy-curve".into(),
        options: json!({"width": 220, "bounds": {"min": 0.0, "max": 1.0}}),
    });
    let graph = Graph {
        nodes: vec![],
        params: vec![note, lines, sel, tags, curve],
        outputs: vec![],
        variants: vec![],
        return_outputs: vec![],
    };
    let recipe = to_recipe_json(&graph, &schema, "g").expect("recipe");
    let by_name = |n: &str| {
        recipe["params"]
            .as_array()
            .expect("params")
            .iter()
            .find(|p| p["name"] == n)
            .unwrap_or_else(|| panic!("param {n}"))
            .clone()
    };
    assert_eq!(by_name("note")["type"]["widget"], "textarea");
    assert_eq!(by_name("note")["type"]["multiline"], true);
    assert_eq!(by_name("lines")["type"]["widget"], "commentable_textarea");
    assert_eq!(by_name("lines")["type"]["multiline"], true);
    assert_eq!(by_name("lines")["type"]["kind"], "str");
    assert_eq!(by_name("sel")["type"]["widget"], "radio");
    assert_eq!(by_name("tags")["type"]["widget"], "tags");
    assert_eq!(by_name("tags")["type"]["kind"], "list");
    let cw = by_name("curve");
    assert_eq!(cw["type"]["widget"], "custom");
    assert_eq!(cw["type"]["kind"], "list");
    assert_eq!(cw["type"]["plugin"], "xy-curve");
    assert_eq!(
        cw["type"]["options"],
        json!({"width": 220, "bounds": {"min": 0.0, "max": 1.0}})
    );
    // 既定値は従来通り (10 §7 の不変条件)。
    assert_eq!(cw["default"], json!([0.0, 1.0]));
}

#[test]
fn descriptor_contains_only_form_projection() {
    // issue #40: descriptor は graph / variants / json_path を含まない。
    let schema = workflow_fixture_schema();
    let graph = txt2img_graph();
    let d = to_descriptor_with_source(&graph, &schema, "txt2img", Some(sample_embed()))
        .expect("descriptor");
    assert!(d.get("graph").is_none());
    assert!(d.get("variants").is_none());
    assert!(d.get("source").is_none());
    assert_eq!(d["schema_fingerprint"], json!(schema.fingerprint()));
    assert_eq!(d["meta"]["source_filename"], json!("txt2img.chanpuru"));
    let params = d["params"].as_array().expect("params");
    assert!(!params.is_empty());
    for p in params {
        assert!(p.get("json_path").is_none());
        assert!(p.get("json_paths").is_none());
        assert!(p.get("toggle").is_none());
        assert!(p.get("type").and_then(Value::as_object).is_some());
    }
    assert!(d["outputs"].as_array().is_some_and(|a| !a.is_empty()));
}
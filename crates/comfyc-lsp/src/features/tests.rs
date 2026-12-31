use super::*;
use crate::features::text::word_at;
use comfyc_schema::SchemaSet;
use serde_json::json;
use tower_lsp_server::ls_types::*;

fn test_schema() -> SchemaSet {
    comfyc_schema::normalize_object_info(&json!({
        "CheckpointLoaderSimple": {
            "input": { "required": {
                "ckpt_name": ["COMBO", {"options": ["v1-5.safetensors"]}]
            }},
            "output": ["MODEL", "CLIP", "VAE"],
            "output_name": ["MODEL", "CLIP", "VAE"],
            "description": "Loads a diffusion checkpoint.",
            "display_name": "Load Checkpoint",
            "category": "model/loaders"
        },
        "CLIPTextEncode": {
            "input": { "required": {
                "text": ["STRING", {"default": ""}],
                "clip": ["CLIP", {}]
            }},
            "output": ["CONDITIONING"],
            "output_name": ["CONDITIONING"]
        },
        "KSampler": {
            "input": { "required": {
                "model": ["MODEL", {}],
                "seed": ["INT", {"default": 0, "min": 0, "max": 1000000000000000i64, "control_after_generate": true, "tooltip": "The random seed."}],
                "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
                "sampler_name": [["euler", "heun"]],
                "positive": ["CONDITIONING", {}]
            }},
            "output": ["LATENT"],
            "output_name": ["LATENT"],
            "description": "Samples latent noise.",
            "display_name": "KSampler",
            "category": "model/sampling"
        }
    }))
}

fn labels(items: &[CompletionItem]) -> Vec<&str> {
    items.iter().map(|i| i.label.as_str()).collect()
}

#[test]
fn completion_tolerates_non_boundary_and_utf16_offsets() {
    // 日本語コメントがあるソースで、文字の途中を指すオフセットや
    // UTF-16 単位のオフセット (旧 Web editor の selectionStart そのまま) が
    // 来ても panic しないこと (2026-12-10 の実機パニック再発防止)。
    let src = r"// 画像を拡大とか・日本語コメントです
use comfy.nodes as n;

pub graph g() {
    let x = n.KS;
}
";
    let schema = test_schema();
    let inside = src.find('・').unwrap() + 1; // '・' (3 bytes) の途中
    let _ = completion_items(src, inside, Some(&schema));
    let _ = completion_items(src, inside + 1, Some(&schema));
    let _ = completion_items(src, usize::MAX, Some(&schema));
    // UTF-16 列をバイト列と誤って渡された場合でも落とさない
    let utf16_offset = src[..src.find("n.KS").unwrap() + 4].encode_utf16().count();
    let _ = completion_items(src, utf16_offset, Some(&schema));
    // 正しいバイトオフセットなら従来通り候補が出る
    let offset = src.find("n.KS").unwrap() + 4;
    let items = completion_items(src, offset, Some(&schema));
    assert!(labels(&items).contains(&"KSampler"), "{:?}", labels(&items));
    // word_at も境界外オフセットで panic しない
    let _ = word_at(src, inside);
    let _ = definition_at(src, inside);
}

#[test]
fn completes_classes_after_alias_dot() {
    let src = r"use comfy.nodes as n;

pub graph g() {
    let x = n.KS;
}
";
    let offset = src.find("n.KS").unwrap() + 4;
    let items = completion_items(src, offset, Some(&test_schema()));
    assert!(labels(&items).contains(&"KSampler"), "{:?}", labels(&items));
}

#[test]
fn completes_classes_after_fully_qualified_comfy_nodes_dot() {
    // issue #12: `use` のalias が無くても `comfy.nodes.` でノードクラスを補完する。
    let src = r"pub graph g() {
    let x = comfy.nodes.KS;
}
";
    let offset = src.find("comfy.nodes.KS").unwrap() + "comfy.nodes.KS".len();
    let items = completion_items(src, offset, Some(&test_schema()));
    assert!(labels(&items).contains(&"KSampler"), "{:?}", labels(&items));
}

#[test]
fn completes_math_library_functions_and_args() {
    let schema = test_schema();
    let src = "use math\npub graph g(width: int = 512) { let x = math. }";
    let offset = src.rfind("math.").unwrap() + 5;
    let items = completion_items(src, offset, Some(&schema));
    let got = labels(&items);
    assert!(got.contains(&"add"), "{got:?}");
    assert!(got.contains(&"mul"), "{got:?}");
    assert!(got.contains(&"neg"), "{got:?}");
    // 拡充された関数も候補に出る。
    assert!(got.contains(&"sqrt"), "{got:?}");
    assert!(got.contains(&"clamp"), "{got:?}");
    assert!(got.contains(&"gcd"), "{got:?}");
    assert!(!got.contains(&"KSampler"), "{got:?}");

    // 引数名位置では a/b が候補に出る。
    let src2 = "use math\npub graph g(width: int = 512) { let x = math.add(";
    let items2 = completion_items(src2, src2.len(), Some(&schema));
    let got2 = labels(&items2);
    assert!(got2.contains(&"a"), "{got2:?}");
    assert!(got2.contains(&"b"), "{got2:?}");

    // neg は a だけ提案される (a 使用済みの次引数位置では候補無し)。
    let src3 = "use math\npub graph g(width: int = 512) { let x = math.neg(a = width,";
    let items3 = completion_items(src3, src3.len(), Some(&schema));
    assert!(labels(&items3).is_empty(), "{:?}", labels(&items3));
}

#[test]
fn completes_string_library_functions_and_args() {
    let schema = test_schema();
    let src = "use string\npub graph g(prompt: str = \"x\") { let y = string. }";
    let offset = src.rfind("string.").unwrap() + 7;
    let items = completion_items(src, offset, Some(&schema));
    let got = labels(&items);
    assert!(got.contains(&"trim"), "{got:?}");
    assert!(got.contains(&"contains"), "{got:?}");
    assert!(got.contains(&"regex_match"), "{got:?}");
    assert!(got.contains(&"join"), "{got:?}");
    assert!(!got.contains(&"KSampler"), "{got:?}");

    // 引数名位置では定義表のパラメータが候補に出る。
    let src2 = "use string\npub graph g(prompt: str = \"x\") { let y = string.trim(";
    let items2 = completion_items(src2, src2.len(), Some(&schema));
    let got2 = labels(&items2);
    assert!(got2.contains(&"string"), "{got2:?}");
    assert!(got2.contains(&"mode"), "{got2:?}");

    // signature help: string.trim のラベルと active parameter。
    let src3 =
        "use string\npub graph g(prompt: str = \"x\") { let y = string.trim(string = prompt, }";
    let offset3 = src3.rfind(", }").unwrap() + 1;
    let help = signature_help(src3, offset3, Some(&schema)).expect("string signature");
    assert!(
        help.signatures[0]
            .label
            .contains("string.trim(string, mode) -> str"),
        "{help:?}"
    );
    assert_eq!(help.active_parameter, Some(1));
}

#[test]
fn completes_arg_names_inside_call() {
    let src = "use comfy.nodes as n\npub graph g() { let x = n.KSampler(";
    let items = completion_items(src, src.len(), Some(&test_schema()));
    let labels = labels(&items);
    assert!(labels.contains(&"model"), "{labels:?}");
    assert!(labels.contains(&"seed"), "{labels:?}");
    assert!(labels.contains(&"steps"), "{labels:?}");
}

#[test]
fn completes_node_output_fields_after_dot() {
    let schema = test_schema();
    // let 変数経由 (`ckpt.` → model / clip / vae)
    let src = "use comfy.nodes as n\npub graph g() { let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"m\"); let c = ckpt. }";
    let offset = src.find("ckpt. }").unwrap() + "ckpt.".len();
    let items = completion_items(src, offset, Some(&schema));
    let got = labels(&items);
    assert!(got.contains(&"model"), "{got:?}");
    assert!(got.contains(&"clip"), "{got:?}");
    assert!(got.contains(&"vae"), "{got:?}");
    let model = items.iter().find(|i| i.label == "model").unwrap();
    assert_eq!(model.detail.as_deref(), Some("MODEL"), "{model:?}");
    // 絞り込み: `ckpt.cl` → clip のみ
    let src2 = r#"use comfy.nodes as n;

pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m");
    let c = ckpt.cl;
}
"#;
    let offset2 = src2.find("ckpt.cl").unwrap() + "ckpt.cl".len();
    let items2 = completion_items(src2, offset2, Some(&schema));
    assert_eq!(labels(&items2), vec!["clip"], "{:?}", labels(&items2));
    // ノード呼び出し直後 (`n.CheckpointLoaderSimple(...).`)
    let src3 = "use comfy.nodes as n\npub graph g() { let c = n.CheckpointLoaderSimple(ckpt_name = \"m\"). }";
    let offset3 = src3.find("\").").unwrap() + 3;
    let items3 = completion_items(src3, offset3, Some(&schema));
    let got3 = labels(&items3);
    assert!(got3.contains(&"clip"), "{got3:?}");
    // ブロック末尾式 (`ckpt.` の回復で AST から消える位置) でもテキスト走査で拾う
    let src4 = "use comfy.nodes as n\npub graph g() { let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"m\"); ckpt. }";
    let offset4 = src4.rfind("ckpt.").unwrap() + "ckpt.".len();
    let items4 = completion_items(src4, offset4, Some(&schema));
    assert!(labels(&items4).contains(&"vae"), "{:?}", labels(&items4));
}

#[test]
fn completes_record_typed_param_fields() {
    let src = "fn h(pt: {x: int, y: float}) -> int { let v = pt. }";
    let offset = src.find("pt.").unwrap() + 3;
    let items = completion_items(src, offset, None);
    let got = labels(&items);
    assert!(got.contains(&"x"), "{got:?}");
    assert!(got.contains(&"y"), "{got:?}");
    // fn の戻り値がレコードの場合も呼び出し直後で拾える
    let src2 = "fn make() -> {x: int, y: int} { 1 }\npub graph g() { let p = make(). }";
    let offset2 = src2.find("make().").unwrap() + "make().".len();
    let items2 = completion_items(src2, offset2, None);
    let got2 = labels(&items2);
    assert!(got2.contains(&"x"), "{got2:?}");
    assert!(got2.contains(&"y"), "{got2:?}");
}

#[test]
fn completes_color_methods() {
    let schema = test_schema();
    // color 変数: to_str のみ (`.get()` は無い)
    let src = "pub graph g(tint: color = \"#ffffff\") { let x = tint. }";
    let offset = src.find("tint.").unwrap() + 5;
    let items = completion_items(src, offset, Some(&schema));
    let got = labels(&items);
    assert!(got.contains(&"to_str"), "{got:?}");
    assert!(got.contains(&"to_int"), "{got:?}");
    assert!(!got.contains(&"get"), "{got:?}");
    let to_str = items.iter().find(|i| i.label == "to_str").unwrap();
    assert!(
        to_str.detail.as_deref().unwrap_or("").contains("-> str"),
        "{to_str:?}"
    );
    // bool 変数: メンバーなし
    let src2 = "pub graph g(outline: bool = true) { let x = outline. }";
    let offset2 = src2.find("outline.").unwrap() + 8;
    let items2 = completion_items(src2, offset2, Some(&schema));
    let got2 = labels(&items2);
    assert!(!got2.contains(&"get"), "{got2:?}");
    assert!(!got2.contains(&"to_str"), "{got2:?}");
    // let で受けた色値にも to_str が出る
    let src4 = "pub graph g(tint: color = \"#ffffff\") { let c = tint; let x = c. }";
    let offset4 = src4.rfind("c.").unwrap() + 2;
    let items4 = completion_items(src4, offset4, Some(&schema));
    assert!(labels(&items4).contains(&"to_str"), "{:?}", labels(&items4));
    // 数値型 (int) の後には変換メソッドが出る
    let src5 = "pub graph g(width: int = 512) { let x = width. }";
    let offset5 = src5.find("width.").unwrap() + 6;
    let items5 = completion_items(src5, offset5, Some(&schema));
    let got5 = labels(&items5);
    assert!(got5.contains(&"to_int"), "{got5:?}");
    assert!(got5.contains(&"to_float"), "{got5:?}");
    assert!(got5.contains(&"to_str"), "{got5:?}");
}

#[test]
fn completes_to_str_fmt_argument_and_formats() {
    let schema = test_schema();
    // `to_str(` の直後: fmt 引数名
    let src = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(";
    let items = completion_items(src, src.len(), Some(&schema));
    assert!(labels(&items).contains(&"fmt"), "{:?}", labels(&items));
    // `fmt = ` の後: 形式名すべて
    let src2 = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(fmt = ";
    let items2 = completion_items(src2, src2.len(), Some(&schema));
    let got2 = labels(&items2);
    for f in [
        "hex",
        "hex_alpha",
        "0x",
        "0x_alpha",
        "rgb",
        "rgba",
        "hsv",
        "hsva",
    ] {
        assert!(got2.contains(&f), "{f} not in {got2:?}");
    }
    // 文字列の中: プレフィックスで絞る (`"0` → 0x 系のみ)
    let src3 = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(fmt = \"0\") }";
    let offset3 = src3.find("fmt = \"0").unwrap() + "fmt = \"0".len();
    let items3 = completion_items(src3, offset3, Some(&schema));
    assert_eq!(
        labels(&items3),
        vec!["0x", "0x_alpha"],
        "{:?}",
        labels(&items3)
    );
}

#[test]
fn hover_shows_method_and_fmt_docs() {
    let schema = test_schema();
    let src = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(fmt = \"0x\") }";
    // `.to_str` のメソッド名
    let off_to_str = src.find(".to_str").unwrap() + 1;
    let text_ts = hover_text(src, off_to_str, Some(&schema));
    assert!(text_ts.contains("to_str(fmt"), "{text_ts}");
    assert!(text_ts.contains("0x_alpha"), "{text_ts}");
    // `fmt` 引数名
    let off_fmt = src.find("fmt =").unwrap() + 1;
    let text_fmt = hover_text(src, off_fmt, Some(&schema));
    assert!(text_fmt.contains("only argument"), "{text_fmt}");
    // 形式値の文字列 `"0x"`
    let off_val = src.find("\"0x\"").unwrap() + 1;
    let text_val = hover_text(src, off_val, Some(&schema));
    assert!(text_val.contains("0xrrggbb"), "{text_val}");
}

#[test]
fn signature_help_shows_methods_math_and_user_fn() {
    let schema = test_schema();
    // to_str (スキーマ無しでも出る)
    let src = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(fmt = \"0x\") }";
    let offset = src.find("\"0x\"").unwrap() + 1;
    let help = signature_help(src, offset, None).expect("to_str signature");
    assert!(
        help.signatures[0].label.contains("to_str(fmt: str) -> str"),
        "{help:?}"
    );
    assert_eq!(help.active_parameter, Some(0));
    // math 関数: 2 番目の引数で active = 1
    let src3 = "use math\npub graph g(width: int = 512) { let x = math.add(a = width, }";
    let offset3 = src3.rfind(", }").unwrap() + 1;
    let help3 = signature_help(src3, offset3, Some(&schema)).expect("math signature");
    assert!(help3.signatures[0].label.contains("math.add"), "{help3:?}");
    assert_eq!(help3.active_parameter, Some(1));
    // ユーザー fn
    let src4 = "fn helper(x: int, y: int) -> int { x }\npub graph g() { let z = helper(x = 1, }";
    let offset4 = src4.rfind(", }").unwrap() + 1;
    let help4 = signature_help(src4, offset4, Some(&schema)).expect("fn signature");
    assert!(
        help4.signatures[0]
            .label
            .contains("fn helper(x: int, y: int)"),
        "{help4:?}"
    );
    assert_eq!(help4.active_parameter, Some(1));
}

#[test]
fn completes_enum_values_in_string() {
    let src = r#"use comfy.nodes as n;

pub graph g() {
    let x = n.KSampler(sampler_name = "eu");
}
"#;
    let offset = src.find("\"eu\"").unwrap() + 3;
    let items = completion_items(src, offset, Some(&test_schema()));
    assert!(labels(&items).contains(&"euler"), "{:?}", labels(&items));
}

#[test]
fn completes_variables_in_value_position() {
    let src = "use comfy.nodes as n\npub graph g(prompt: str) { let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5.safetensors\")\n let x = n.CLIPTextEncode(text = prompt, clip = ) }";
    let offset = src.find("clip = )").unwrap() + "clip = ".len();
    let items = completion_items(src, offset, Some(&test_schema()));
    let labels = labels(&items);
    assert!(labels.contains(&"ckpt"), "{labels:?}");
    assert!(labels.contains(&"prompt"), "{labels:?}");
}

#[test]
fn hover_shows_class_documentation() {
    let src = r"use comfy.nodes as n;

pub graph g() {
    let x = n.KSampler(seed = 1);
}
";
    let offset = src.find("KSampler").unwrap() + 2;
    let hover = hover_at(src, offset, Some(&test_schema())).expect("hover");
    let HoverContents::Markup(m) = hover.contents else {
        panic!("expected markup hover");
    };
    assert!(m.value.contains("KSampler"), "{}", m.value);
    assert!(m.value.contains("Samples latent noise"), "{}", m.value);
    assert!(m.value.contains("seed"), "{}", m.value);
}

#[test]
fn hover_at_token_start_boundary_shows_class_and_arg() {
    // エディタは単語頭オフセットで hover を呼ぶ。`n.CLIPTextEncode` の
    // クラス名頭は `.` の終了位置と一致するため、境界で前のトークンを
    // 掴むと情報が返らなくなる (実機報告の再現)。
    let schema = test_schema();
    let src = r#"use comfy.nodes as n;

pub graph g() {
    let x = n.CLIPTextEncode(text = "x", clip = ckpt.clip);
}
"#;
    let off_class = src.find("CLIPTextEncode").unwrap();
    let text = hover_text(src, off_class, Some(&schema));
    assert!(text.contains("CLIPTextEncode"), "{text}");
    assert!(text.contains("**Inputs**"), "{text}");
    assert!(text.contains("`text`"), "{text}");

    let off_arg = src.find("text =").unwrap();
    let text_arg = hover_text(src, off_arg, Some(&schema));
    assert!(text_arg.contains("CLIPTextEncode.text"), "{text_arg}");
}

#[test]
fn hover_shows_arg_documentation() {
    let src = r"use comfy.nodes as n;

pub graph g() {
    let x = n.KSampler(seed = 1);
}
";
    let offset = src.find("seed =").unwrap() + 2;
    let hover = hover_at(src, offset, Some(&test_schema())).expect("hover");
    let HoverContents::Markup(m) = hover.contents else {
        panic!("expected markup hover");
    };
    assert!(m.value.contains("KSampler.seed"), "{}", m.value);
    assert!(m.value.contains("The random seed."), "{}", m.value);
}

#[test]
fn hover_shows_param_type() {
    let src = r"pub graph g(@ui(slider, range = 64..=2048) width: int = 512) {
    width
}
";
    let offset = src.find("width:").unwrap() + 2;
    let hover = hover_at(src, offset, None).expect("hover");
    let HoverContents::Markup(m) = hover.contents else {
        panic!("expected markup hover");
    };
    assert!(m.value.contains("`width: int`"), "{}", m.value);
    assert!(m.value.contains("range = 64..=2048"), "{}", m.value);
    assert!(m.value.contains("Generate widget"), "{}", m.value);
}

#[test]
fn hover_shows_primitive_type_doc() {
    let src = "pub graph g(width: int = 512, tint: color = \"#ff0000\", seed: seed = random) {\n    width\n}\n";
    for (word, expect) in [
        ("int =", "Integer primitive"),
        ("color =", "Color primitive"),
        ("seed =", "Seed-only primitive"),
    ] {
        let offset = src.find(word).unwrap();
        let hover = hover_at(src, offset, None).expect("hover on primitive type");
        let HoverContents::Markup(m) = hover.contents else {
            panic!("expected markup hover");
        };
        assert!(m.value.contains(expect), "{}", m.value);
        assert!(m.value.contains("Generate widget"), "{}", m.value);
    }
}

#[test]
fn completion_in_type_annotation_lists_primitive_types() {
    let src = "pub graph g(width: ) {\n    width\n}\n";
    let offset = src.find("width: )").unwrap() + "width: ".len();
    let items = completion_items(src, offset, None);
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert!(labels.contains(&"int"), "type completion: {labels:?}");
    assert!(labels.contains(&"float"), "type completion: {labels:?}");
    assert!(labels.contains(&"seed"), "type completion: {labels:?}");
    assert!(labels.contains(&"color"), "type completion: {labels:?}");
}

fn hover_text(src: &str, offset: usize, schema: Option<&SchemaSet>) -> String {
    let hover = hover_at(src, offset, schema).expect("hover expected");
    let HoverContents::Markup(m) = hover.contents else {
        panic!("expected markup hover");
    };
    m.value
}

#[test]
fn hover_shows_variable_usage_type_and_definition() {
    let schema = test_schema();
    // パラメータ使用箇所: 宣言型と既定値が見える
    let src = r"pub graph g(@ui(slider, range = 64..=2048) width: int = 512) {
    let w = width;
}
";
    let off = src.find("= width").unwrap() + 3;
    let text = hover_text(src, off, Some(&schema));
    assert!(text.contains("`width: int`"), "{text}");
    assert!(text.contains("parameter of `g`"), "{text}");
    assert!(text.contains("512"), "{text}");

    // let 使用箇所: ノード呼び出しの出力型が推論される
    let src2 = r#"use comfy.nodes as n;

pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m");
    ckpt
}
"#;
    let off2 = src2.rfind("ckpt\n}").unwrap() + 2;
    let text2 = hover_text(src2, off2, Some(&schema));
    assert!(text2.contains("(MODEL, CLIP, VAE)"), "{text2}");
    assert!(text2.contains("let binding in `g`"), "{text2}");
    assert!(text2.contains("CheckpointLoaderSimple"), "{text2}");
}

#[test]
fn hover_shows_field_output_type() {
    let schema = test_schema();
    let src = r#"use comfy.nodes as n;

pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m");
    let c = ckpt.clip;
    c
}
"#;
    let off = src.find("ckpt.clip").unwrap() + "ckpt.".len() + 1;
    let text = hover_text(src, off, Some(&schema));
    assert!(text.contains("ckpt.clip"), "{text}");
    assert!(text.contains("CLIP"), "{text}");
    assert!(text.contains("CheckpointLoaderSimple"), "{text}");
}

#[test]
fn hover_shows_fn_signature_and_alias() {
    let src = r"use comfy.nodes as n;

pub fn helper(x: int) -> float {
    x
}

pub graph main() {
    let y = helper(1);
    let z = n.KSampler(seed = y);
}
";
    // helper 呼び出し箇所
    let off = src.find("helper(1)").unwrap() + 2;
    let text = hover_text(src, off, None);
    assert!(text.contains("fn helper(x: int) -> float"), "{text}");
    // alias 基部
    let off2 = src.find("n.KSampler").unwrap();
    let text2 = hover_text(src, off2, None);
    assert!(text2.contains("use comfy.nodes as n"), "{text2}");
}

#[test]
fn signature_help_tracks_current_arg() {
    let schema = test_schema();
    // seed の値位置 → active は seed (index 1)
    let src = r"use comfy.nodes as n;

pub graph g() {
    let x = n.KSampler(seed = 1);
}
";
    let offset = src.find("seed = 1").unwrap() + "seed = ".len();
    let help = signature_help(src, offset, Some(&schema)).expect("signature help");
    assert_eq!(help.active_parameter, Some(1));
    assert!(help.signatures[0]
        .label
        .contains("KSampler(model, seed, steps"));

    // カンマの後 (st...) → 次の未使用引数 steps (index 2)
    let src2 = "use comfy.nodes as n\npub graph g() { let x = n.KSampler(model = m, st }";
    let offset2 = src2.find("st }").unwrap() + 2;
    let help2 = signature_help(src2, offset2, Some(&schema)).expect("signature help");
    assert_eq!(help2.active_parameter, Some(2));
}

#[test]
fn offset_position_roundtrip() {
    let src = "ab\n日本語cd\nx";
    for off in [0usize, 1, 3, 6, 12, 14, 16] {
        if off > src.len() {
            continue;
        }
        let pos = position_at(src, off);
        assert_eq!(offset_at(src, pos), off, "offset {off} via {pos:?}");
    }
}

#[test]
fn definition_jumps_to_let_and_param() {
    let src = r#"use comfy.nodes as n;

pub graph g(prompt: str) {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5.safetensors");
    let t = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
}
"#;
    // prompt 使用箇所 → パラメータ宣言
    let off = src.find("text = prompt").unwrap() + "text = ".len() + 2;
    let (s, e) = definition_at(src, off).expect("prompt def");
    assert_eq!(&src[s..e], "prompt");
    assert!(s < src.find("text = prompt").unwrap());
    // ckpt.clip の ckpt → let 宣言
    let off2 = src.find("clip = ckpt").unwrap() + "clip = ".len() + 2;
    let (s2, e2) = definition_at(src, off2).expect("ckpt def");
    assert_eq!(&src[s2..e2], "ckpt");
    assert!(
        s2 < src.find("clip = ckpt").unwrap(),
        "def must precede use"
    );
}

#[test]
fn definition_jumps_alias_and_decl() {
    let src = r"use comfy.nodes as n;

pub fn helper(x: int) {
    x
}

pub graph main() {
    let y = helper(1);
    let z = n.KSampler(seed = y);
}
";
    // n → use エイリアス ("n.KSampler" の 'n' の上にカーソルがある場合)
    let off = src.rfind("n.KSampler").unwrap();
    let (s, e) = definition_at(src, off).expect("alias def");
    assert_eq!(&src[s..e], "n");
    assert!(
        src[..e].contains("use comfy.nodes as n"),
        "alias def before use: s={s}"
    );
    // helper(...) → 宣言名
    let off2 = src.find("helper(1)").unwrap() + 2;
    let (s2, e2) = definition_at(src, off2).expect("fn def");
    assert_eq!(&src[s2..e2], "helper");
    assert!(s2 < src.find("helper(1)").unwrap());
}

#[test]
fn document_symbols_are_hierarchical() {
    let src = r#"use comfy.nodes as n;

pub fn helper(x: int) {
    x
}

pub graph main(width: int = 512) {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m");
    for i in 0 .. 3 {
        let y = n.KSampler(seed = i);
    }
    ckpt
}
"#;
    let syms = document_symbols(src);
    assert_eq!(syms.len(), 3, "use + fn + graph: {syms:?}");
    assert_eq!(syms[0].name, "n");
    assert_eq!(syms[0].kind, SymbolKind::NAMESPACE);
    assert_eq!(syms[1].name, "helper");
    assert_eq!(syms[1].kind, SymbolKind::FUNCTION);
    let main_sym = &syms[2];
    assert_eq!(main_sym.name, "main");
    assert_eq!(main_sym.kind, SymbolKind::MODULE);
    let children = main_sym.children.as_ref().expect("children");
    let names: Vec<&str> = children.iter().map(|c| c.name.as_str()).collect();
    assert!(names.contains(&"width"), "{names:?}");
    assert!(names.contains(&"ckpt"), "{names:?}");
    assert!(names.contains(&"i"), "{names:?}");
    // for 変数の子 (y) も階層化される
    let for_sym = children.iter().find(|c| c.name == "i").expect("for var");
    let for_children = for_sym.children.as_ref().expect("for children");
    assert!(for_children.iter().any(|c| c.name == "y"));
}

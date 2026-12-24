//! 補完・hover・シグネチャヘルプで共有する表示用フォーマット。

use comfyc_schema::{InputKind, InputSpec};
use comfyc_syntax::ast::*;
use tower_lsp_server::ls_types::*;

use super::schema_info::spec_detail;

/// math 関数の結果型ラベル。
pub(crate) fn math_result_label(b: &comfyc_graph::MathBuiltin) -> &'static str {
    if b.kind.result_always_float() {
        "float"
    } else if b.kind.result_always_int() {
        "int"
    } else {
        "int | float"
    }
}

/// string パラメータの型ラベル (補完・signature help 用)。
pub(crate) fn string_param_detail(kind: comfyc_graph::StringKind, param: &str) -> String {
    if comfyc_graph::string_param_is_list(kind, param) {
        return "list<str>".to_owned();
    }
    match (kind, param) {
        (comfyc_graph::StringKind::Substring, "start" | "end")
        | (comfyc_graph::StringKind::RegexExtract, "group_index")
        | (comfyc_graph::StringKind::RegexReplace, "count") => "int".to_owned(),
        (_, "case_sensitive" | "case_insensitive" | "multiline" | "dotall") => "bool".to_owned(),
        (_, "mode") => match comfyc_graph::string_mode_options(kind) {
            Some(opts) => format!("str ({})", opts.join(" | ")),
            None => "str".to_owned(),
        },
        _ => "str".to_owned(),
    }
}

/// string 関数の結果型ラベル。
pub(crate) fn string_ret_label(b: &comfyc_graph::StringBuiltin) -> &'static str {
    match b.ret {
        comfyc_graph::StringRet::Str => "str",
        comfyc_graph::StringRet::Int => "int",
        comfyc_graph::StringRet::Bool => "bool",
    }
}

/// 色形式名 → 出力例 (`.to_str(fmt = ...)` の候補表示用)。
pub(crate) fn color_format_example(fmt: &str) -> &'static str {
    match fmt {
        "hex" => "\"#rrggbb\"",
        "hex_alpha" => "\"#rrggbbaa\"",
        "0x" => "\"0xrrggbb\"",
        "0x_alpha" => "\"0xrrggbbaa\"",
        "rgb" => "\"rgb(r, g, b)\"",
        "rgba" => "\"rgba(r, g, b, a)\"",
        "hsv" => "\"hsv(h, s%, v%)\"",
        "hsva" => "\"hsva(h, s%, v%, a)\"",
        _ => "",
    }
}

pub(crate) fn color_format_doc() -> String {
    let mut s = String::from("Color output format (constant string; default `\"hex\"`):\n");
    for fmt in comfyc_graph::COLOR_FORMATS {
        s.push_str(&format!("- `{fmt}` → `{}`\n", color_format_example(fmt)));
    }
    s.trim_end().to_owned()
}

pub(crate) fn to_str_method_doc() -> String {
    format!(
        "Converts a color value to `str` (no implicit conversion exists).\n\n{}",
        color_format_doc()
    )
}

pub(crate) fn color_int_format_example(fmt: &str) -> &'static str {
    match fmt {
        "rgb24" => "0xff0000",
        "rgba32" => "0xff0000ff",
        _ => "0xffff0000",
    }
}

pub(crate) fn color_int_format_doc() -> String {
    let mut s = "Integer output formats for `.to_int(fmt = ...)`:\n".to_owned();
    for fmt in comfyc_graph::COLOR_INT_FORMATS {
        s.push_str(&format!(
            "- `{fmt}` → `{}` (example for #ff0000)\n",
            color_int_format_example(fmt)
        ));
    }
    s.trim_end().to_owned()
}

pub(crate) fn to_int_method_doc() -> String {
    format!(
        "Converts a color value to `int` (24bit RGB or 32bit RGBA/ARGB).\n\n{}",
        color_int_format_doc()
    )
}

pub(crate) fn numeric_conversion_doc(name: &str) -> String {
    match name {
        "to_int" => "Converts to `int` (floats truncate toward zero; constants fold at \
                     compile time, runtime values lower to a ComfyMathExpression INT slot; \
                     seed values convert via their integer)"
            .to_owned(),
        "to_float" => "Converts to `float` (constants fold at compile time; runtime values \
                       lower to a ComfyMathExpression FLOAT slot)"
            .to_owned(),
        _ => "Converts a compile-time constant number to `str` (runtime conversion is not \
              supported: ComfyUI core has no string conversion node)"
            .to_owned(),
    }
}

/// プリミティブ型 / socket 型の LSP hint (issue #29, #15)。
/// ノードの引数 hint と同じ Markdown 形式で、Generate の input widget 対応を説明する。
pub(crate) fn primitive_type_doc(name: &str) -> Option<String> {
    let body = match name {
        "int" => "Integer primitive for numeric widget inputs (`steps`, `width`, …).\n\n- Range refinement: `int<64..=2048>`\n- Generate widget: number input (or slider with `@ui(slider)` / node range)\n- Default: integer literal",
        "float" => "Floating-point primitive for numeric widget inputs (`cfg`, `denoise`, …).\n\n- Range refinement: `float<0.0..=1.0>`\n- Generate widget: number input (or slider with `@ui(slider)` / node range)\n- Default: float literal",
        "str" | "string" => "String primitive for text / file / combo widget inputs (`prompt`, `ckpt_name`, …).\n\n- Generate widget: text input, `@ui(textarea)`, `@ui(file)`, or enum/combo select\n- Default: string literal (e.g. `\"hello\"`)",
        "bool" => "Boolean primitive for on/off inputs.\n\n- Generate widget: checkbox (`@ui(checkbox)`), or graph variant toggle (`@ui(toggle)`)\n- Default: `true` / `false`",
        "color" => "Color primitive (uses ComfyUI color widgets).\n\n- Literals: `\"#rrggbb\"`, `\"#rrggbbaa\"`, `\"rgb(r, g, b)\"`, `\"hsv(h, s%, v%)\"`, …\n- Generate widget: color picker / color chart (`list<color>`)\n- Conversions: `.to_str(fmt = \"hex\")`, `.to_int(fmt = \"rgb24\")`",
        "seed" => "Seed-only primitive for randomizable sampler seeds.\n\n- Values: `random`, `fixed(42)`, `increment(0)` (or an integer constant)\n- Generate widget: number input with randomize (dice) button; `random` is filled with a fresh integer at run time\n- Default: `random` or `fixed(n)`",
        "list" => "List type (`list<T>`).\n\n- `list<str>` / `list<DynamicEnum>`: file list / string list widget\n- `list<color>`: color chart widget\n- Generate widget: editable list of items",
        "image" | "Image" => "ComfyUI `IMAGE` socket type (batched image tensor). Connect from a node output; not a scalar input widget.",
        "mask" | "Mask" => "ComfyUI `MASK` socket type. Connect from a node output; not a scalar input widget.",
        "latent" | "Latent" => "ComfyUI `LATENT` socket type. Connect from a node output; not a scalar input widget.",
        "MODEL" | "CLIP" | "VAE" | "CONDITIONING" | "AUDIO" | "GUIDER" | "SIGMAS" | "CONTROL_NET" => {
            "ComfyUI socket type. Connect from a node output; not a scalar input widget."
        }
        _ => return None,
    };
    Some(format!("### `{name}`\n\n{body}"))
}

/// 型注釈位置でのプリミティブ型補完候補 (issue #29)。
pub(crate) fn primitive_type_items(prefix: &str) -> Vec<CompletionItem> {
    const TYPES: &[(&str, &str)] = &[
        ("int", "integer widget (int<min..=max>)"),
        ("float", "floating-point widget (float<min..=max>)"),
        ("str", "text / file / combo widget"),
        ("bool", "checkbox / graph toggle"),
        ("color", "color picker widget"),
        ("seed", "randomize / fixed(n) / increment(n)"),
        ("list", "list<T> widget"),
        ("Image", "IMAGE socket"),
        ("Mask", "MASK socket"),
        ("Latent", "LATENT socket"),
    ];
    TYPES
        .iter()
        .filter(|(name, _)| name.starts_with(prefix))
        .map(|(name, detail)| CompletionItem {
            label: (*name).to_owned(),
            kind: Some(CompletionItemKind::TYPE_PARAMETER),
            detail: Some((*detail).to_owned()),
            documentation: primitive_type_doc(name).and_then(|s| markdown_doc(&s)),
            ..Default::default()
        })
        .collect()
}

pub(crate) fn markdown_doc(text: &str) -> Option<Documentation> {
    if text.trim().is_empty() {
        None
    } else {
        Some(Documentation::MarkupContent(MarkupContent {
            kind: MarkupKind::Markdown,
            value: text.to_owned(),
        }))
    }
}

pub(crate) fn decl_signature_hover(source: &str, d: &Decl) -> String {
    let kind_word = match d.kind {
        DeclKind::Graph => "pub graph",
        DeclKind::Fn => "fn",
    };
    let params: Vec<String> = d
        .params
        .iter()
        .map(|p| {
            let mut s = format!("{}: {}", p.name, fmt_type(&p.ty));
            if let Some(def) = &p.default {
                if let Some(slice) = source.get(def.span.start..def.span.end) {
                    let one = slice.split_whitespace().collect::<Vec<_>>().join(" ");
                    let shown: String = one.chars().take(40).collect();
                    s.push_str(&format!(" = {shown}"));
                }
            }
            s
        })
        .collect();
    let ret = match &d.ret_ty {
        Some(t) => format!(" -> {}", fmt_type(t)),
        None => String::new(),
    };
    let mut value = format!(
        "### `{}`\n\n`{} {}({}){}`",
        d.name,
        kind_word,
        d.name,
        params.join(", "),
        ret
    );
    if d.kind == DeclKind::Graph {
        value.push_str("\n\nparameters become the recipe/generate form fields");
    }
    value
}

pub(crate) fn class_hover(ns: &comfyc_schema::NodeSchema) -> String {
    let mut out = format!("### `{}`\n", ns.class);
    let subtitle = if ns.display_name == ns.class {
        ns.category.clone()
    } else {
        format!("{} · {}", ns.display_name, ns.category)
    };
    out.push_str(&format!("\n{subtitle}"));
    if !ns.description.trim().is_empty() {
        out.push_str(&format!("\n\n{}", ns.description));
    }
    if !ns.inputs_required.is_empty() || !ns.inputs_optional.is_empty() {
        out.push_str("\n\n**Inputs**\n");
        for (spec, required) in ns
            .inputs_required
            .iter()
            .map(|s| (s, true))
            .chain(ns.inputs_optional.iter().map(|s| (s, false)))
        {
            out.push_str(&format!(
                "- `{}`: {}\n",
                spec.name,
                spec_detail(spec, required)
            ));
        }
    }
    if !ns.outputs.is_empty() {
        out.push_str("\n**Outputs**\n");
        for (name, ty) in ns.output_names.iter().zip(ns.outputs.iter()) {
            if ns.outputs.len() == 1 {
                out.push_str(&format!("- `{ty}`\n"));
            } else {
                out.push_str(&format!("- `{name}`: `{ty}`\n"));
            }
        }
    }
    out.trim_end().to_owned()
}

pub(crate) fn arg_hover(class: &str, spec: &InputSpec, required: bool) -> String {
    let mut out = format!("### `{class}.{}`\n", spec.name);
    if let InputKind::Widget { spec: w, .. } = &spec.kind {
        if let Some(tip) = &w.tooltip {
            out.push_str(&format!("\n{tip}\n"));
        }
    }
    out.push_str(&format!("\n{}", spec_detail(spec, required)));
    out.trim_end().to_owned()
}

pub(crate) fn fmt_type(te: &TypeExpr) -> String {
    match &te.kind {
        TypeKind::Name(n) => n.clone(),
        TypeKind::Generic { base, arg } => format!("{base}<{}>", fmt_type(arg)),
        TypeKind::Refined { base, refinement } => {
            let inner = match refinement {
                Refinement::Range {
                    min,
                    max,
                    inclusive_end,
                } => {
                    let op = if *inclusive_end { "..=" } else { ".." };
                    let fmt_num = |n: &Option<NumLit>| match n {
                        Some(NumLit::Int(v)) => v.to_string(),
                        Some(NumLit::Float(v)) => {
                            if v.fract() == 0.0 {
                                format!("{v:.1}")
                            } else {
                                format!("{v}")
                            }
                        }
                        None => String::new(),
                    };
                    format!("{}{}{}", fmt_num(min), op, fmt_num(max))
                }
                Refinement::LenCmp { op, value } => {
                    let sym = match op {
                        CmpOp::Lt => "<",
                        CmpOp::Le => "<=",
                        CmpOp::Gt => ">",
                        CmpOp::Ge => ">=",
                        CmpOp::Eq => "==",
                        CmpOp::Ne => "!=",
                    };
                    let v = match value {
                        NumLit::Int(n) => n.to_string(),
                        NumLit::Float(f) => f.to_string(),
                    };
                    format!("len{sym}{v}")
                }
            };
            format!("{base}<{inner}>")
        }
        TypeKind::Tuple(items) => {
            let parts: Vec<String> = items.iter().map(fmt_type).collect();
            format!("({})", parts.join(", "))
        }
        TypeKind::Record(fields) => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(n, _, t)| format!("{n}: {}", fmt_type(t)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

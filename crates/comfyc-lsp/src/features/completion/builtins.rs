//! 組み込みライブラリ・色形式・メソッドの補完候補。

use comfyc_typeck::Ty;
use tower_lsp_server::ls_types::*;

use crate::features::display::{
    color_format_doc, color_format_example, color_int_format_doc, color_int_format_example,
    markdown_doc, math_result_label, numeric_conversion_doc, string_ret_label, to_int_method_doc,
    to_str_method_doc,
};

/// math ライブラリ組み込み関数の補完候補。
pub(crate) fn math_builtin_items(prefix: &str) -> Vec<CompletionItem> {
    comfyc_graph::MATH_BUILTINS
        .iter()
        .filter(|b| b.name.starts_with(prefix))
        .map(|b| {
            let params = b.params.join(", ");
            let doc = if b.kind.const_only() {
                format!(
                    "ComfyChanpuru math library (`{}`). Constant operands only \
                     (no runtime lowering).",
                    b.name
                )
            } else {
                format!(
                    "ComfyChanpuru math library (`{}`). Constant operands fold at \
                     compile time; runtime operands lower to a \
                     `ComfyMathExpression` node.",
                    b.expression
                )
            };
            CompletionItem {
                label: b.name.to_owned(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some(format!(
                    "math.{}({params}) -> {}",
                    b.name,
                    math_result_label(&b)
                )),
                documentation: markdown_doc(&doc),
                ..Default::default()
            }
        })
        .collect()
}

/// string ライブラリ組み込み関数の補完候補。
pub(crate) fn string_builtin_items(prefix: &str) -> Vec<CompletionItem> {
    comfyc_graph::STRING_BUILTINS
        .iter()
        .filter(|b| b.name.starts_with(prefix))
        .map(|b| {
            let params = b.params.join(", ");
            CompletionItem {
                label: b.name.to_owned(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some(format!(
                    "string.{}({params}) -> {}",
                    b.name,
                    string_ret_label(&b)
                )),
                documentation: markdown_doc(&format!(
                    "ComfyChanpuru string library. Constant operands fold at \
                     compile time; runtime operands lower to a `{}` node.",
                    if b.node.is_empty() {
                        "StringConcatenate (chain)"
                    } else {
                        b.node
                    }
                )),
                ..Default::default()
            }
        })
        .collect()
}

pub(crate) fn color_format_items(prefix: &str) -> Vec<CompletionItem> {
    comfyc_graph::COLOR_FORMATS
        .iter()
        .filter(|f| f.starts_with(prefix))
        .map(|f| CompletionItem {
            label: (*f).to_owned(),
            kind: Some(CompletionItemKind::ENUM_MEMBER),
            detail: Some(color_format_example(f).to_owned()),
            documentation: markdown_doc(&format!(
                "`{f}` → {}\n\n{}",
                color_format_example(f),
                color_format_doc()
            )),
            ..Default::default()
        })
        .collect()
}

pub(crate) fn to_str_fmt_item() -> CompletionItem {
    CompletionItem {
        label: "fmt".to_owned(),
        kind: Some(CompletionItemKind::PROPERTY),
        detail: Some("str · optional".to_owned()),
        documentation: markdown_doc(&format!(
            "The only argument of `.to_str()` — the color output format.\n\n{}",
            color_format_doc()
        )),
        ..Default::default()
    }
}

fn to_str_method_item() -> CompletionItem {
    CompletionItem {
        label: "to_str".to_owned(),
        kind: Some(CompletionItemKind::METHOD),
        detail: Some("to_str(fmt = \"hex\") -> str".to_owned()),
        documentation: markdown_doc(&to_str_method_doc()),
        ..Default::default()
    }
}

pub(crate) fn color_int_format_items(prefix: &str) -> Vec<CompletionItem> {
    comfyc_graph::COLOR_INT_FORMATS
        .iter()
        .filter(|f| f.starts_with(prefix))
        .map(|f| CompletionItem {
            label: (*f).to_owned(),
            kind: Some(CompletionItemKind::ENUM_MEMBER),
            detail: Some(color_int_format_example(f).to_owned()),
            documentation: markdown_doc(&format!(
                "`{f}` → {}\n\n{}",
                color_int_format_example(f),
                color_int_format_doc()
            )),
            ..Default::default()
        })
        .collect()
}

fn to_int_method_item() -> CompletionItem {
    CompletionItem {
        label: "to_int".to_owned(),
        kind: Some(CompletionItemKind::METHOD),
        detail: Some("to_int(fmt = \"rgb24\") -> int".to_owned()),
        documentation: markdown_doc(&to_int_method_doc()),
        ..Default::default()
    }
}

/// 数値・seed の引数なし変換メソッド (`.to_int()` 等) の候補。
fn conversion_method_item(name: &str, ret: &str) -> CompletionItem {
    CompletionItem {
        label: name.to_owned(),
        kind: Some(CompletionItemKind::METHOD),
        detail: Some(format!("{name}() -> {ret}")),
        documentation: markdown_doc(&numeric_conversion_doc(name)),
        ..Default::default()
    }
}

fn len_member_item() -> CompletionItem {
    CompletionItem {
        label: "len".to_owned(),
        kind: Some(CompletionItemKind::FIELD),
        detail: Some("len: int".to_owned()),
        documentation: markdown_doc(
            "Length of a compile-time constant list/string (or tuple). \
             Runtime list parameters have no compile-time length (CCP0314).",
        ),
        ..Default::default()
    }
}

/// 型からメンバーの候補を作る (レコードのフィールド / widget のメソッド / 色のメソッド)。
pub(crate) fn members_of_ty(ty: &Ty, prefix: &str) -> Vec<CompletionItem> {
    let lower = prefix.to_lowercase();
    let mut items = Vec::new();
    match ty {
        Ty::Color => {
            items.push(to_str_method_item());
            items.push(to_int_method_item());
        }
        Ty::Int | Ty::RefinedInt { .. } | Ty::Float | Ty::RefinedFloat { .. } => {
            items.push(conversion_method_item("to_int", "int"));
            items.push(conversion_method_item("to_float", "float"));
            items.push(conversion_method_item("to_str", "str"));
        }
        Ty::Seed => {
            items.push(conversion_method_item("to_int", "int"));
        }
        Ty::List(_) | Ty::Str | Ty::RefinedStr { .. } | Ty::Tuple(_) => {
            items.push(len_member_item());
        }
        Ty::Record(fields) => {
            for (name, fty) in fields {
                items.push(CompletionItem {
                    label: name.clone(),
                    kind: Some(CompletionItemKind::FIELD),
                    detail: Some(fty.to_string()),
                    ..Default::default()
                });
            }
        }
        _ => {}
    }
    items
        .into_iter()
        .filter(|i| i.label.to_lowercase().starts_with(&lower))
        .collect()
}

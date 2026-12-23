//! signature help (呼び出し中の引数ハイライトとシグネチャ表示)。

use std::collections::HashSet;

use comfyc_schema::{InputKind, InputSpec, SchemaSet};
use comfyc_syntax::ast::*;
use comfyc_syntax::cst::{parse_cst, SyntaxKind, SyntaxNode};
use comfyc_typeck::Ty;
use rowan::NodeOrToken;
use tower_lsp_server::ls_types::*;

use crate::features::analysis::bindings::{
    alias_path_of, aliases_of, bindings_upto, parse_expr_text,
};
use crate::features::analysis::infer::infer_typed;
use crate::features::cst::{
    ancestor_of_kind, arg_name, callee_class, collect_ident_tokens, last_arg_before, node_range,
    sig_children, token_at,
};
use crate::features::display::{
    color_format_doc, color_int_format_doc, decl_signature_hover, fmt_type, markdown_doc,
    math_result_label, numeric_conversion_doc, string_param_detail, string_ret_label,
    to_int_method_doc, to_str_method_doc,
};
use crate::features::position::snap_offset;
use crate::features::schema_info::spec_detail;

// ---- signature help ----

pub fn signature_help(
    source: &str,
    offset: usize,
    schema: Option<&SchemaSet>,
) -> Option<SignatureHelp> {
    let offset = snap_offset(source, offset);
    let (green, _diags) = parse_cst(source);
    let root = SyntaxNode::new_root(green);
    let (_tok, path) = token_at(&root, offset)?;
    let arg_list = ancestor_of_kind(&path, SyntaxKind::ArgList)?;
    // メソッド (`.get()` / `.to_str()`)・math 関数・ユーザー fn を先に見る
    // (スキーマなしでもヒントが出る)。
    if let Some(help) = method_or_fn_signature_help(source, offset, &path, arg_list, schema) {
        return Some(help);
    }
    let schema = schema?;
    let class = ancestor_of_kind(&path, SyntaxKind::CallExpr).and_then(callee_class)?;
    let ns = schema.get(&class)?;

    // パラメータは input_order 順 (required→optional でなければ宣言順にフォールバック)
    let mut ordered: Vec<&InputSpec> = Vec::new();
    for name in &ns.input_order {
        if let Some(spec) = ns
            .inputs_required
            .iter()
            .chain(ns.inputs_optional.iter())
            .find(|s| &s.name == name)
        {
            ordered.push(spec);
        }
    }
    if ordered.is_empty() {
        ordered.extend(ns.inputs_required.iter().chain(ns.inputs_optional.iter()));
    }
    if ordered.is_empty() {
        return None;
    }

    // 使用済み引数名
    let mut used: HashSet<String> = HashSet::new();
    for elem in sig_children(arg_list) {
        if let NodeOrToken::Node(n) = &elem {
            if n.kind() == SyntaxKind::Arg {
                if let Some((name, _)) = arg_name(n) {
                    used.insert(name);
                }
            }
        }
    }

    // 現在の引数 (祖先 ARG、無ければ直前の ARG)
    let current_arg_node = ancestor_of_kind(&path, SyntaxKind::Arg)
        .cloned()
        .or_else(|| last_arg_before(arg_list, offset));
    let current_name = current_arg_node
        .as_ref()
        .and_then(|a| arg_name(a))
        .map(|(n, _)| n);
    // `=` まで未入力の引数名の断片 (例: "st" → steps)
    let current_partial = current_arg_node.as_ref().and_then(|a| {
        sig_children(a).iter().find_map(|e| match e {
            NodeOrToken::Token(t) if t.kind() == SyntaxKind::Ident => Some(t.text().to_owned()),
            _ => None,
        })
    });
    let active = current_name
        .as_ref()
        .and_then(|cn| ordered.iter().position(|s| &s.name == cn))
        .or_else(|| {
            current_partial
                .as_ref()
                .and_then(|p| ordered.iter().position(|s| s.name.starts_with(p.as_str())))
        })
        .or_else(|| ordered.iter().position(|s| !used.contains(&s.name)))
        .unwrap_or(0);

    let parameters: Vec<ParameterInformation> = ordered
        .iter()
        .map(|spec| {
            let required = ns.inputs_required.iter().any(|s| &s.name == &spec.name);
            let tooltip = match &spec.kind {
                InputKind::Widget { spec: w, .. } => w.tooltip.clone(),
                _ => None,
            };
            let documentation = tooltip
                .filter(|t| !t.trim().is_empty())
                .map(|t| {
                    Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: t,
                    })
                })
                .or_else(|| {
                    Some(Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: spec_detail(spec, required),
                    }))
                });
            ParameterInformation {
                label: ParameterLabel::Simple(spec.name.clone()),
                documentation,
            }
        })
        .collect();
    let param_names: Vec<&str> = ordered.iter().map(|s| s.name.as_str()).collect();
    let label = format!("{class}({})", param_names.join(", "));
    Some(SignatureHelp {
        signatures: vec![SignatureInformation {
            label,
            documentation: markdown_doc(&ns.description),
            parameters: Some(parameters),
            active_parameter: Some(active as u32),
        }],
        active_signature: Some(0),
        active_parameter: Some(active as u32),
    })
}

fn make_signature_help(
    label: String,
    documentation: Option<String>,
    parameters: Vec<ParameterInformation>,
    active: Option<u32>,
) -> SignatureHelp {
    SignatureHelp {
        signatures: vec![SignatureInformation {
            label,
            documentation: documentation.and_then(|d| markdown_doc(&d)),
            parameters: Some(parameters),
            active_parameter: active,
        }],
        active_signature: Some(0),
        active_parameter: active,
    }
}

/// 現在の引数のインデックス: 名前付き引数の位置 > 完了した引数の個数。
fn active_param_index(
    path: &[SyntaxNode],
    arg_list: &SyntaxNode,
    offset: usize,
    names: &[String],
) -> Option<u32> {
    let current = ancestor_of_kind(path, SyntaxKind::Arg)
        .and_then(|a| arg_name(a))
        .map(|(n, _)| n)
        .or_else(|| last_arg_before(arg_list, offset).and_then(|a| arg_name(&a).map(|(n, _)| n)));
    if let Some(name) = current {
        if let Some(pos) = names.iter().position(|n| n == &name) {
            return Some(pos as u32);
        }
    }
    let done = sig_children(arg_list)
        .iter()
        .filter(|e| match e {
            NodeOrToken::Node(n) if n.kind() == SyntaxKind::Arg => node_range(n).1 <= offset,
            _ => false,
        })
        .count();
    if names.is_empty() {
        None
    } else {
        Some((done.min(names.len() - 1)) as u32)
    }
}

/// `.get()` / `.to_str()` / math 関数 / ユーザー fn 呼び出しの signature help。
/// ノード呼び出しは呼び出し側 (スキーマ分岐) が処理する。
fn method_or_fn_signature_help(
    source: &str,
    offset: usize,
    path: &[SyntaxNode],
    arg_list: &SyntaxNode,
    schema: Option<&SchemaSet>,
) -> Option<SignatureHelp> {
    let call = ancestor_of_kind(path, SyntaxKind::CallExpr)?;
    let elems = sig_children(call);
    let callee = elems.first()?;
    match callee {
        NodeOrToken::Node(n) if n.kind() == SyntaxKind::FieldExpr => {
            let mut idents: Vec<(String, (usize, usize))> = Vec::new();
            collect_ident_tokens(n, &mut idents);
            if idents.len() < 2 {
                return None;
            }
            let (fname, (fname_start, _)) = idents.last()?;
            let (alias, _) = &idents[0];
            // math ライブラリ関数
            if alias_path_of_source(source, alias).as_deref()
                == Some(comfyc_graph::MATH_LIBRARY_NAMESPACE)
            {
                if let Some(b) = comfyc_graph::math_builtin(fname) {
                    let names: Vec<String> = b.params.iter().map(|p| (*p).to_owned()).collect();
                    let active = active_param_index(path, arg_list, offset, &names);
                    let params = names
                        .iter()
                        .map(|nm| ParameterInformation {
                            label: ParameterLabel::Simple(nm.clone()),
                            documentation: markdown_doc("int | float"),
                        })
                        .collect();
                    return Some(make_signature_help(
                        format!(
                            "math.{fname}({}) -> {}",
                            names.join(", "),
                            math_result_label(&b)
                        ),
                        Some(format!(
                            "ComfyChanpuru math library (`{}`). Constant operands fold at \
                             compile time; runtime operands lower to a \
                             `ComfyMathExpression` node.",
                            b.expression
                        )),
                        params,
                        active,
                    ));
                }
                return None;
            }
            // string ライブラリ関数
            if alias_path_of_source(source, alias).as_deref()
                == Some(comfyc_graph::STRING_LIBRARY_NAMESPACE)
            {
                if let Some(b) = comfyc_graph::string_builtin(fname) {
                    let names: Vec<String> = b.params.iter().map(|p| (*p).to_owned()).collect();
                    let active = active_param_index(path, arg_list, offset, &names);
                    let params = names
                        .iter()
                        .map(|nm| ParameterInformation {
                            label: ParameterLabel::Simple(nm.clone()),
                            documentation: markdown_doc(&string_param_detail(b.kind, nm)),
                        })
                        .collect();
                    return Some(make_signature_help(
                        format!(
                            "string.{fname}({}) -> {}",
                            names.join(", "),
                            string_ret_label(&b)
                        ),
                        Some(format!(
                            "ComfyChanpuru string library. Constant operands fold at \
                             compile time; runtime operands lower to a `{}` node.",
                            if b.node.is_empty() {
                                "StringConcatenate (chain)"
                            } else {
                                b.node
                            }
                        )),
                        params,
                        active,
                    ));
                }
                return None;
            }
            if fname != "to_str" && fname != "to_int" && fname != "to_float" {
                return None;
            }
            // レシーバ式を取り出して型を見る (例: `tint.get` → `tint`、
            // `make().to_str` → `make()`)。
            let (callee_start, _) = node_range(n);
            let receiver_text = source
                .get(callee_start..*fname_start)?
                .trim_end()
                .trim_end_matches('.');
            let receiver = parse_expr_text(receiver_text)?;
            let (file, _diags) = comfyc_syntax::parse_source(source);
            let bindings = bindings_upto(source, &file, offset);
            let aliases = aliases_of(&file);
            let base_ty = infer_typed(
                &receiver,
                &bindings,
                &file,
                schema,
                &aliases,
                0,
                &mut Vec::new(),
            )?;
            // to_str / to_int
            if matches!(base_ty.unraw(), Ty::Color) {
                let (label, doc, fmt_doc) = if fname == "to_int" {
                    (
                        "to_int(fmt: str) -> int".to_owned(),
                        to_int_method_doc(),
                        color_int_format_doc(),
                    )
                } else {
                    (
                        "to_str(fmt: str) -> str".to_owned(),
                        to_str_method_doc(),
                        color_format_doc(),
                    )
                };
                return Some(make_signature_help(
                    label,
                    Some(doc),
                    vec![ParameterInformation {
                        label: ParameterLabel::Simple("fmt".to_owned()),
                        documentation: markdown_doc(&fmt_doc),
                    }],
                    Some(0),
                ));
            }
            // 数値・seed の引数なし変換メソッド。
            let numeric = matches!(
                base_ty.unraw(),
                Ty::Int | Ty::RefinedInt { .. } | Ty::Float | Ty::RefinedFloat { .. }
            );
            let seed_ok = fname == "to_int" && matches!(base_ty.unraw(), Ty::Seed);
            if numeric || seed_ok {
                let ret = match fname.as_str() {
                    "to_int" => "int",
                    "to_float" => "float",
                    _ => "str",
                };
                return Some(make_signature_help(
                    format!("{fname}() -> {ret}"),
                    Some(numeric_conversion_doc(fname)),
                    Vec::new(),
                    None,
                ));
            }
            None
        }
        NodeOrToken::Token(t) if t.kind() == SyntaxKind::Ident => {
            let fname = t.text();
            let (file, _diags) = comfyc_syntax::parse_source(source);
            let decl = file.items.iter().find_map(|i| match i {
                Item::Decl(d) if d.name == fname => Some(d),
                _ => None,
            })?;
            let names: Vec<String> = decl.params.iter().map(|p| p.name.clone()).collect();
            let active = active_param_index(path, arg_list, offset, &names);
            let parameters: Vec<ParameterInformation> = decl
                .params
                .iter()
                .map(|p| {
                    let mut doc = format!("`{}: {}`", p.name, fmt_type(&p.ty));
                    if let Some(def) = &p.default {
                        if let Some(slice) = source.get(def.span.start..def.span.end) {
                            doc.push_str(&format!(
                                " = {}",
                                slice.split_whitespace().collect::<Vec<_>>().join(" ")
                            ));
                        }
                    }
                    ParameterInformation {
                        label: ParameterLabel::Simple(p.name.clone()),
                        documentation: markdown_doc(&doc),
                    }
                })
                .collect();
            let kind_word = match decl.kind {
                DeclKind::Graph => "pub graph",
                DeclKind::Fn => "fn",
            };
            let label_params: Vec<String> = decl
                .params
                .iter()
                .map(|p| format!("{}: {}", p.name, fmt_type(&p.ty)))
                .collect();
            let ret = match &decl.ret_ty {
                Some(rt) => format!(" -> {}", fmt_type(rt)),
                None => String::new(),
            };
            Some(make_signature_help(
                format!("{kind_word} {fname}({}){ret}", label_params.join(", ")),
                Some(decl_signature_hover(source, decl)),
                parameters,
                active,
            ))
        }
        _ => None,
    }
}

fn alias_path_of_source(source: &str, alias: &str) -> Option<String> {
    let (file, _diags) = comfyc_syntax::parse_source(source);
    alias_path_of(&file, alias)
}

//! hover (クラス・引数・変数・フィールド等のドキュメント表示)。

use comfyc_schema::SchemaSet;
use comfyc_syntax::ast::*;
use comfyc_syntax::cst::{parse_cst, SyntaxKind, SyntaxNode};
use comfyc_typeck::Ty;
use tower_lsp_server::ls_types::*;

use crate::features::analysis::bindings::{aliases_of, binding_at, bindings_upto, BindingKind};
use crate::features::analysis::infer::{
    binding_ty_display, call_class_of, infer_field_ty, infer_typed,
};
use crate::features::cst::{
    ancestor_of_kind, arg_name, callee_class, fmt_call_method, is_callee_token, token_at,
    token_range,
};
use crate::features::display::{
    arg_hover, class_hover, color_format_doc, color_format_example, color_int_format_doc,
    color_int_format_example, decl_signature_hover, fmt_type, numeric_conversion_doc,
    primitive_type_doc, to_int_method_doc, to_str_method_doc,
};
use crate::features::position::{range_of, snap_offset};
use crate::features::schema_info::spec_of;

// ---- hover ----

pub fn hover_at(source: &str, offset: usize, schema: Option<&SchemaSet>) -> Option<Hover> {
    let offset = snap_offset(source, offset);
    let (green, _diags) = parse_cst(source);
    let root = SyntaxNode::new_root(green);
    let (tok, path) = token_at(&root, offset)?;
    let (ts, te) = token_range(&tok);
    let range = range_of(source, ts, te);

    // 1. クラス名 (callee)
    if is_callee_token(&tok, &path) {
        if let Some(schema) = schema {
            if let Some(call) = ancestor_of_kind(&path, SyntaxKind::CallExpr) {
                if let Some(class) = callee_class(call) {
                    if let Some(ns) = schema.get(&class) {
                        return Some(Hover {
                            contents: HoverContents::Markup(MarkupContent {
                                kind: MarkupKind::Markdown,
                                value: class_hover(ns),
                            }),
                            range: Some(range),
                        });
                    }
                }
            }
        }
    }

    // 2. 引数名
    if let Some(schema) = schema {
        if let Some(arg) = ancestor_of_kind(&path, SyntaxKind::Arg) {
            if let Some((name, name_range)) = arg_name(arg) {
                if name_range == (ts, te) {
                    if let Some(class) =
                        ancestor_of_kind(&path, SyntaxKind::CallExpr).and_then(callee_class)
                    {
                        if let Some(spec) = spec_of(schema, &class, &name) {
                            let required = schema.get(&class).is_some_and(|ns| {
                                ns.inputs_required.iter().any(|s| s.name == name)
                            });
                            return Some(Hover {
                                contents: HoverContents::Markup(MarkupContent {
                                    kind: MarkupKind::Markdown,
                                    value: arg_hover(&class, spec, required),
                                }),
                                range: Some(range),
                            });
                        }
                    }
                }
            }
        }
    }

    let tok_text = tok.text().to_owned();

    // 3. パラメータ名 (宣言側) と型注釈 (issue #29)
    let (file, _diags) = comfyc_syntax::parse_source(source);
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        for p in &d.params {
            if p.name_span.start == ts && p.name_span.end == te {
                let mut value = format!("### `{}`\n\n`{}: {}`", p.name, p.name, fmt_type(&p.ty));
                if let Some(doc) = primitive_type_doc(base_type_name(&fmt_type(&p.ty))) {
                    value.push_str("\n\n");
                    value.push_str(doc.lines().skip(2).collect::<Vec<_>>().join("\n").trim());
                }
                return Some(Hover {
                    contents: HoverContents::Markup(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value,
                    }),
                    range: Some(range),
                });
            }
            if p.ty.span.start <= ts && te <= p.ty.span.end {
                if let Some(value) = primitive_type_doc(&tok_text) {
                    return Some(Hover {
                        contents: HoverContents::Markup(MarkupContent {
                            kind: MarkupKind::Markdown,
                            value,
                        }),
                        range: Some(range),
                    });
                }
            }
        }
        if let Some(ret) = &d.ret_ty {
            if ret.span.start <= ts && te <= ret.span.end {
                if let Some(value) = primitive_type_doc(&tok_text) {
                    return Some(Hover {
                        contents: HoverContents::Markup(MarkupContent {
                            kind: MarkupKind::Markdown,
                            value,
                        }),
                        range: Some(range),
                    });
                }
            }
        }
    }

    let mk_hover = |value: String| {
        Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value,
            }),
            range: Some(range),
        })
    };

    // 4a. `.to_str(fmt = ...)` / `.to_int(fmt = ...)` の `fmt` 引数名と形式値の文字列
    if let Some(method) = fmt_call_method(&path) {
        let on_fmt_name = ancestor_of_kind(&path, SyntaxKind::Arg)
            .and_then(|a| arg_name(a))
            .is_some_and(|(_, (s, e))| s == ts && e == te);
        if on_fmt_name {
            return mk_hover(if method == "to_int" {
                format!(
                    "### `to_int(fmt = ...)`\n\nThe only argument of `.to_int()` — the color integer format (constant string; omitted means `\"rgb24\"`).\n\n{}",
                    color_int_format_doc()
                )
            } else {
                format!(
                    "### `to_str(fmt = ...)`\n\nThe only argument of `.to_str()` — the color output format (constant string; omitted means `\"hex\"`).\n\n{}",
                    color_format_doc()
                )
            });
        }
        if matches!(tok.kind(), SyntaxKind::Str | SyntaxKind::FStr) {
            let value = tok.text().trim_matches('"');
            if method == "to_int" && comfyc_graph::COLOR_INT_FORMATS.contains(&value) {
                return mk_hover(format!(
                    "### `\"{value}\"`\n\nColor int format `{value}` → `{}` (example for #ff0000)\n\n{}",
                    color_int_format_example(value),
                    color_int_format_doc()
                ));
            }
            if comfyc_graph::COLOR_FORMATS.contains(&value) {
                return mk_hover(format!(
                    "### `\"{value}\"`\n\nColor format `{value}` → `{}`\n\n{}",
                    color_format_example(value),
                    color_format_doc()
                ));
            }
            return mk_hover(format!(
                "### color format\n\n{}\n\nUnknown format `{value}` — completion (`fmt = \"` の後) lists the accepted names.",
                color_format_doc()
            ));
        }
    }

    // 4b. メソッド名 `.to_str()` / `.to_int()` / `.to_float()`
    if tok_text == "to_str" || tok_text == "to_int" || tok_text == "to_float" {
        for item in &file.items {
            let Item::Decl(d) = item else { continue };
            if let Some((base, field)) = find_field_in_block(&d.body, ts, te) {
                if field != tok_text {
                    continue;
                }
                let bindings = bindings_upto(source, &file, ts);
                let aliases = aliases_of(&file);
                let Some(base_ty) = infer_typed(
                    &base,
                    &bindings,
                    &file,
                    schema,
                    &aliases,
                    0,
                    &mut Vec::new(),
                ) else {
                    continue;
                };
                if matches!(base_ty.unraw(), Ty::Color) {
                    return mk_hover(if tok_text == "to_int" {
                        format!(
                            "### `to_int(fmt = ...)`\n\n`{base_ty}` → `int`\n\n{}",
                            to_int_method_doc()
                        )
                    } else if tok_text == "to_float" {
                        format!("### `to_float()`\n\n`color` has no `to_float` method")
                    } else {
                        format!(
                            "### `to_str(fmt = ...)`\n\n`{base_ty}` → `str`\n\n{}",
                            to_str_method_doc()
                        )
                    });
                }
                let numeric_or_seed = matches!(
                    base_ty.unraw(),
                    Ty::Int
                        | Ty::RefinedInt { .. }
                        | Ty::Float
                        | Ty::RefinedFloat { .. }
                        | Ty::Seed
                );
                if numeric_or_seed {
                    let ret = match tok_text.as_str() {
                        "to_int" => "int",
                        "to_float" => "float",
                        _ => "str",
                    };
                    return mk_hover(format!(
                        "### `{tok_text}()`\n\n`{base_ty}` → `{ret}`\n\n{}",
                        numeric_conversion_doc(tok_text.as_str())
                    ));
                }
            }
        }
    }

    // 4. 宣言名 (graph/fn) と helper 呼び出し
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        let is_decl_name = d.name_span.start == ts && d.name_span.end == te;
        let is_call_site = d.name == tok_text && source[te..].trim_start().starts_with('(');
        if is_decl_name || is_call_site {
            return mk_hover(decl_signature_hover(source, d));
        }
    }

    // 5. フィールドアクセス (ckpt.model 等)
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        if let Some((base, field)) = find_field_in_block(&d.body, ts, te) {
            let bindings = bindings_upto(source, &file, ts);
            let aliases = aliases_of(&file);
            let ty = infer_field_ty(&base, &field, &bindings, &file, schema, &aliases);
            let base_text = source
                .get(base.span.start..base.span.end)
                .unwrap_or("")
                .trim()
                .to_owned();
            let mut value = format!("### `{}.{}`\n", base_text, field);
            if let Some(ty) = &ty {
                value.push_str(&format!("\n`{ty}`\n"));
            }
            if let Some(class) = call_class_of(&base, &bindings, &file, schema, &aliases) {
                let out_name = schema
                    .and_then(|s| s.get(&class))
                    .and_then(|ns| {
                        ns.output_names
                            .iter()
                            .find(|n| n.eq_ignore_ascii_case(&field))
                            .cloned()
                    })
                    .unwrap_or_else(|| field.clone());
                value.push_str(&format!("\n`{class}` output `{out_name}`"));
            } else if let ExprKind::Ident(base_name) = &base.kind {
                value.push_str(&format!("\nfield of `{base_name}`"));
            }
            return mk_hover(value.trim_end().to_owned());
        }
    }

    // 6. use エイリアス (宣言側と `alias.Class` の基部)
    {
        let aliases = aliases_of(&file);
        if aliases.contains(&tok_text) {
            let in_use = file.items.iter().any(|i| {
                let Item::Use(u) = i else { return false };
                u.span.start <= ts && te <= u.span.end
            });
            let before_dot = source[te..].starts_with('.');
            if in_use || before_dot {
                for item in &file.items {
                    let Item::Use(u) = item else { continue };
                    let alias = u
                        .alias
                        .clone()
                        .unwrap_or_else(|| u.path.last().cloned().unwrap_or_default());
                    if alias == tok_text {
                        let use_text = if u.alias.is_some() {
                            format!("use {} as {}", u.path.join("."), tok_text)
                        } else {
                            format!("use {}", u.path.join("."))
                        };
                        return mk_hover(format!("### `{}`\n\n`{}`", tok_text, use_text));
                    }
                }
            }
        }
    }

    // 7. 変数 (パラメータ / let / for の使用箇所と宣言箇所)
    if let Some(binding) = binding_at(&file, &tok_text, ts) {
        let bindings = bindings_upto(source, &file, ts);
        let aliases = aliases_of(&file);
        let ty = binding_ty_display(&binding, &bindings, &file, schema, &aliases);
        let mut value = format!("### `{}`\n", binding.name);
        if let Some(ty) = &ty {
            value.push_str(&format!("\n`{}: {}`\n", binding.name, ty));
        }
        let where_part = match binding.kind {
            BindingKind::Param => format!("parameter of `{}`", binding.decl_name),
            BindingKind::Let => format!("let binding in `{}`", binding.decl_name),
            BindingKind::For => format!("for variable in `{}`", binding.decl_name),
        };
        value.push_str(&format!("\n{where_part}"));
        let init_expr = match binding.kind {
            BindingKind::Let => binding.init.as_ref(),
            BindingKind::For => binding.iter.as_ref(),
            BindingKind::Param => binding.default.as_ref(),
        };
        if let Some(e) = init_expr {
            if let Some(slice) = source.get(e.span.start..e.span.end) {
                let one_line = slice.split_whitespace().collect::<Vec<_>>().join(" ");
                let shown: String = one_line.chars().take(80).collect();
                let suffix = if one_line.chars().count() > 80 {
                    "…"
                } else {
                    ""
                };
                let label = match binding.kind {
                    BindingKind::Param => "default",
                    BindingKind::For => "over",
                    BindingKind::Let => "=",
                };
                value.push_str(&format!("\n\n{label} `{shown}{suffix}`"));
            }
        }
        return mk_hover(value.trim_end().to_owned());
    }

    None
}

/// `int<1..=50>` や `list<color>` から基底型名を取り出す。
fn base_type_name(ty: &str) -> &str {
    ty.split('<').next().unwrap_or(ty).trim()
}

/// 名前スパンが一致するフィールド式を探し、(基部式, フィールド名) を返す。
fn find_field_in_block(block: &Block, start: usize, end: usize) -> Option<(Expr, String)> {
    for stmt in &block.stmts {
        let hit = match &stmt.kind {
            StmtKind::Let { value, .. } => find_field_in_expr(value, start, end),
            StmtKind::Assign { value, .. } => find_field_in_expr(value, start, end),
            StmtKind::Expr(e) => find_field_in_expr(e, start, end),
            StmtKind::For { iter, body, .. } => find_field_in_expr(iter, start, end)
                .or_else(|| find_field_in_block(body, start, end)),
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => find_field_in_expr(cond, start, end)
                .or_else(|| find_field_in_block(then_block, start, end))
                .or_else(|| {
                    else_block
                        .as_ref()
                        .and_then(|b| find_field_in_block(b, start, end))
                }),
        };
        if hit.is_some() {
            return hit;
        }
    }
    match &block.trailing {
        Some(t) => find_field_in_expr(t, start, end),
        None => None,
    }
}

fn find_field_in_expr(expr: &Expr, start: usize, end: usize) -> Option<(Expr, String)> {
    match &expr.kind {
        ExprKind::Field {
            base,
            name,
            name_span,
        } => {
            if name_span.start == start && name_span.end == end {
                return Some(((**base).clone(), name.clone()));
            }
            find_field_in_expr(base, start, end)
        }
        ExprKind::Call { callee, args } => find_field_in_expr(callee, start, end).or_else(|| {
            args.iter()
                .find_map(|a| find_field_in_expr(&a.value, start, end))
        }),
        ExprKind::List(items) => items.iter().find_map(|e| find_field_in_expr(e, start, end)),
        ExprKind::Range {
            start: s, end: e, ..
        } => find_field_in_expr(s, start, end).or_else(|| find_field_in_expr(e, start, end)),
        ExprKind::Unary { expr, .. } => find_field_in_expr(expr, start, end),
        ExprKind::Binary { lhs, rhs, .. } => {
            find_field_in_expr(lhs, start, end).or_else(|| find_field_in_expr(rhs, start, end))
        }
        _ => None,
    }
}

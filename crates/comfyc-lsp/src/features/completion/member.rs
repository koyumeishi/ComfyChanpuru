//! `.` の後のメンバー補完 (レシーバ式の型推論)。

use comfyc_schema::SchemaSet;
use comfyc_syntax::ast::*;
use comfyc_typeck::Ty;
use tower_lsp_server::ls_types::*;

use super::builtins::members_of_ty;
use crate::features::analysis::bindings::{aliases_of, bindings_upto, parse_expr_text};
use crate::features::analysis::infer::infer_typed;
use crate::features::text::receiver_text_span;
/// `.` の直前の式 (レシーバ) の型を推論する。
///
/// まず AST から「span の末尾が `.` の位置に一致する式」を探す (let 値や
/// 引数値の中ではパーサ回復後もレシーバが残る)。見つからない場合
/// (ブロック末尾式の `tint.` のように回復で消える位置) はテキストを
/// 後方走査してレシーバを取り出し、単独式としてパースし直す。
fn receiver_ty_at(source: &str, dot_pos: usize, schema: Option<&SchemaSet>) -> Option<Ty> {
    let (file, _diags) = comfyc_syntax::parse_source(source);
    let decl = file.items.iter().find_map(|i| match i {
        Item::Decl(d) if d.span.start <= dot_pos && dot_pos <= d.span.end => Some(d),
        _ => None,
    })?;
    let bindings = bindings_upto(source, &file, dot_pos);
    let aliases = aliases_of(&file);
    let expr = find_expr_ending_at_in_block(&decl.body, dot_pos).or_else(|| {
        let (s, e) = receiver_text_span(source, dot_pos)?;
        parse_expr_text(&source[s..e])
    })?;
    infer_typed(
        &expr,
        &bindings,
        &file,
        schema,
        &aliases,
        0,
        &mut Vec::new(),
    )
}

pub(crate) fn member_items(
    source: &str,
    dot_pos: usize,
    prefix: &str,
    schema: Option<&SchemaSet>,
) -> Vec<CompletionItem> {
    let Some(ty) = receiver_ty_at(source, dot_pos, schema) else {
        return Vec::new();
    };
    members_of_ty(&ty, prefix)
}

fn find_expr_ending_at_in_block(block: &Block, end: usize) -> Option<Expr> {
    for stmt in &block.stmts {
        let hit = match &stmt.kind {
            StmtKind::Let { value, .. } => find_expr_ending_at(value, end),
            StmtKind::Assign { value, .. } => find_expr_ending_at(value, end),
            StmtKind::Expr(e) => find_expr_ending_at(e, end),
            StmtKind::For { iter, body, .. } => {
                find_expr_ending_at(iter, end).or_else(|| find_expr_ending_at_in_block(body, end))
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => find_expr_ending_at(cond, end)
                .or_else(|| find_expr_ending_at_in_block(then_block, end))
                .or_else(|| {
                    else_block
                        .as_ref()
                        .and_then(|b| find_expr_ending_at_in_block(b, end))
                }),
        };
        if hit.is_some() {
            return hit;
        }
    }
    block
        .trailing
        .as_ref()
        .and_then(|t| find_expr_ending_at(t, end))
}

fn find_expr_ending_at(expr: &Expr, end: usize) -> Option<Expr> {
    let child_hit = match &expr.kind {
        ExprKind::Field { base, .. } => find_expr_ending_at(base, end),
        ExprKind::Call { callee, args } => find_expr_ending_at(callee, end)
            .or_else(|| args.iter().find_map(|a| find_expr_ending_at(&a.value, end))),
        ExprKind::List(items) => items.iter().find_map(|e| find_expr_ending_at(e, end)),
        ExprKind::Range { start, end: e2, .. } => {
            find_expr_ending_at(start, end).or_else(|| find_expr_ending_at(e2, end))
        }
        ExprKind::Unary { expr, .. } => find_expr_ending_at(expr, end),
        ExprKind::Binary { lhs, rhs, .. } => {
            find_expr_ending_at(lhs, end).or_else(|| find_expr_ending_at(rhs, end))
        }
        _ => None,
    };
    if child_hit.is_some() {
        return child_hit;
    }
    if expr.span.end == end {
        Some(expr.clone())
    } else {
        None
    }
}

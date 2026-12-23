//! カーソル位置で参照できる変数名の補完。

use comfyc_syntax::ast::*;
use tower_lsp_server::ls_types::*;
pub(crate) fn variable_items(source: &str, offset: usize, prefix: &str) -> Vec<CompletionItem> {
    let names = scope_variables(source, offset);
    names
        .into_iter()
        .filter(|n| n.starts_with(prefix))
        .map(|name| CompletionItem {
            label: name,
            kind: Some(CompletionItemKind::VARIABLE),
            ..Default::default()
        })
        .collect()
}

/// カーソル位置で見える変数名 (パラメータと、それまでに束縛された名前)。
fn scope_variables(source: &str, offset: usize) -> Vec<String> {
    let (file, _diags) = comfyc_syntax::parse_source(source);
    let mut names: Vec<String> = Vec::new();
    let push = |names: &mut Vec<String>, name: &str| {
        if !name.is_empty() && !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
    };
    for item in &file.items {
        if let Item::Const(c) = item {
            if c.span.start <= offset {
                push(&mut names, &c.name);
            }
        }
    }
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        if !(d.span.start <= offset && offset <= d.span.end) {
            continue;
        }
        for p in &d.params {
            push(&mut names, &p.name);
        }
        collect_block_vars(&d.body, offset, &mut names);
    }
    names
}

fn collect_block_vars(block: &Block, offset: usize, names: &mut Vec<String>) {
    for stmt in &block.stmts {
        if stmt.span.start > offset && !(stmt.span.start <= offset && offset <= stmt.span.end) {
            continue;
        }
        match &stmt.kind {
            StmtKind::Let { name, value, .. } => {
                if !names.iter().any(|n| n == name) {
                    names.push(name.clone());
                }
                collect_expr_vars(value, offset, names);
            }
            StmtKind::For { var, body, .. } => {
                if stmt.span.start <= offset && offset <= stmt.span.end {
                    if !names.iter().any(|n| n == var) {
                        names.push(var.clone());
                    }
                    collect_block_vars(body, offset, names);
                }
            }
            StmtKind::If {
                then_block,
                else_block,
                ..
            } => {
                if stmt.span.start <= offset && offset <= stmt.span.end {
                    collect_block_vars(then_block, offset, names);
                    if let Some(eb) = else_block {
                        collect_block_vars(eb, offset, names);
                    }
                }
            }
            StmtKind::Expr(e) => {
                collect_expr_vars(e, offset, names);
            }
            StmtKind::Assign { value, .. } => {
                collect_expr_vars(value, offset, names);
            }
        }
    }
}

/// `if` 式の枝の中の束縛名を集める (カーソルが式の内側にあるときだけ)。
fn collect_expr_vars(expr: &Expr, offset: usize, names: &mut Vec<String>) {
    match &expr.kind {
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => {
            collect_expr_vars(cond, offset, names);
            if expr.span.start <= offset && offset <= expr.span.end {
                collect_block_vars(then_block, offset, names);
                collect_block_vars(else_block, offset, names);
                if let Some(t) = &then_block.trailing {
                    collect_expr_vars(t, offset, names);
                }
                if let Some(t) = &else_block.trailing {
                    collect_expr_vars(t, offset, names);
                }
            }
        }
        ExprKind::Call { callee, args } => {
            collect_expr_vars(callee, offset, names);
            for a in args {
                collect_expr_vars(&a.value, offset, names);
            }
        }
        ExprKind::Field { base, .. } => collect_expr_vars(base, offset, names),
        ExprKind::List(items) | ExprKind::Tuple(items) => {
            for it in items {
                collect_expr_vars(it, offset, names);
            }
        }
        ExprKind::Record(fields) => {
            for (_, _, v) in fields {
                collect_expr_vars(v, offset, names);
            }
        }
        ExprKind::Index { base, index } => {
            collect_expr_vars(base, offset, names);
            collect_expr_vars(index, offset, names);
        }
        ExprKind::Range { start, end, .. } => {
            collect_expr_vars(start, offset, names);
            collect_expr_vars(end, offset, names);
        }
        ExprKind::Unary { expr: inner, .. } => collect_expr_vars(inner, offset, names),
        ExprKind::Binary { lhs, rhs, .. } => {
            collect_expr_vars(lhs, offset, names);
            collect_expr_vars(rhs, offset, names);
        }
        _ => {}
    }
}

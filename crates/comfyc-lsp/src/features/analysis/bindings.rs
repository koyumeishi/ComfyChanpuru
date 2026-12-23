//! スコープ内の束縛 (`let` / パラメータ / `for` 変数 / `const`) と別名の解決。

use std::collections::HashSet;

use comfyc_syntax::ast::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BindingKind {
    Param,
    Let,
    For,
}

#[derive(Debug, Clone)]
pub(crate) struct BindingInfo {
    pub(crate) name: String,
    pub(crate) span: Span,
    pub(crate) kind: BindingKind,
    pub(crate) ty: Option<TypeExpr>,
    pub(crate) init: Option<Expr>,
    pub(crate) iter: Option<Expr>,
    pub(crate) default: Option<Expr>,
    pub(crate) decl_name: String,
}

pub(crate) fn aliases_of(file: &File) -> HashSet<String> {
    let mut aliases = HashSet::new();
    for item in &file.items {
        if let Item::Use(u) = item {
            if let Some(alias) = &u.alias {
                aliases.insert(alias.clone());
            } else if let Some(last) = u.path.last() {
                aliases.insert(last.clone());
            }
        }
    }
    aliases
}

fn const_binding(c: &comfyc_syntax::ast::ConstDecl) -> BindingInfo {
    BindingInfo {
        name: c.name.clone(),
        span: c.name_span,
        kind: BindingKind::Let,
        ty: c.ty.clone(),
        init: Some(c.value.clone()),
        iter: None,
        default: None,
        decl_name: String::new(),
    }
}

/// `offset` を含む宣言のスコープで見える束縛を出現順に集める
/// (const→パラメータ→文の順。入れ子はおよその近似でよい hover 用途)。
pub(crate) fn bindings_upto(_source: &str, file: &File, offset: usize) -> Vec<BindingInfo> {
    let mut out = Vec::new();
    for item in &file.items {
        if let Item::Const(c) = item {
            out.push(const_binding(c));
        }
    }
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        if !(d.span.start <= offset && offset <= d.span.end) {
            continue;
        }
        for p in &d.params {
            out.push(BindingInfo {
                name: p.name.clone(),
                span: p.name_span,
                kind: BindingKind::Param,
                ty: Some(p.ty.clone()),
                init: None,
                iter: None,
                default: p.default.clone(),
                decl_name: d.name.clone(),
            });
        }
        collect_bindings(&d.body, offset, &d.name, &mut out);
    }
    out
}

fn collect_bindings(block: &Block, offset: usize, decl_name: &str, out: &mut Vec<BindingInfo>) {
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Let {
                name,
                name_span,
                ty,
                value,
                ..
            } => {
                if name_span.start <= offset {
                    out.push(BindingInfo {
                        name: name.clone(),
                        span: *name_span,
                        kind: BindingKind::Let,
                        ty: ty.clone(),
                        init: Some(value.clone()),
                        iter: None,
                        default: None,
                        decl_name: decl_name.to_owned(),
                    });
                }
                collect_expr_bindings(value, offset, decl_name, out);
            }
            StmtKind::For {
                var,
                var_span,
                iter,
                body,
            } => {
                if var_span.start <= offset {
                    out.push(BindingInfo {
                        name: var.clone(),
                        span: *var_span,
                        kind: BindingKind::For,
                        ty: None,
                        init: None,
                        iter: Some(iter.clone()),
                        default: None,
                        decl_name: decl_name.to_owned(),
                    });
                    collect_bindings(body, offset, decl_name, out);
                }
            }
            StmtKind::If {
                then_block,
                else_block,
                ..
            } => {
                collect_bindings(then_block, offset, decl_name, out);
                if let Some(eb) = else_block {
                    collect_bindings(eb, offset, decl_name, out);
                }
            }
            StmtKind::Expr(e) => {
                collect_expr_bindings(e, offset, decl_name, out);
            }
            StmtKind::Assign { value, .. } => {
                collect_expr_bindings(value, offset, decl_name, out);
            }
        }
    }
}

/// 式中の `if` 枝の束縛を集める (枝の `let` はカーソルが枝内にあるときだけ)。
fn collect_expr_bindings(expr: &Expr, offset: usize, decl_name: &str, out: &mut Vec<BindingInfo>) {
    match &expr.kind {
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => {
            collect_expr_bindings(cond, offset, decl_name, out);
            if expr.span.start <= offset && offset <= expr.span.end {
                collect_bindings(then_block, offset, decl_name, out);
                collect_bindings(else_block, offset, decl_name, out);
            }
        }
        ExprKind::Call { callee, args } => {
            collect_expr_bindings(callee, offset, decl_name, out);
            for a in args {
                collect_expr_bindings(&a.value, offset, decl_name, out);
            }
        }
        ExprKind::Field { base, .. } => collect_expr_bindings(base, offset, decl_name, out),
        ExprKind::List(items) | ExprKind::Tuple(items) => {
            for it in items {
                collect_expr_bindings(it, offset, decl_name, out);
            }
        }
        ExprKind::Record(fields) => {
            for (_, _, v) in fields {
                collect_expr_bindings(v, offset, decl_name, out);
            }
        }
        ExprKind::Index { base, index } => {
            collect_expr_bindings(base, offset, decl_name, out);
            collect_expr_bindings(index, offset, decl_name, out);
        }
        ExprKind::Range { start, end, .. } => {
            collect_expr_bindings(start, offset, decl_name, out);
            collect_expr_bindings(end, offset, decl_name, out);
        }
        ExprKind::Unary { expr: inner, .. } => collect_expr_bindings(inner, offset, decl_name, out),
        ExprKind::Binary { lhs, rhs, .. } => {
            collect_expr_bindings(lhs, offset, decl_name, out);
            collect_expr_bindings(rhs, offset, decl_name, out);
        }
        _ => {}
    }
}

/// カーソルの単語を最も近い束縛へ解決する (宣言箇所そのものも含む)。
pub(crate) fn binding_at(file: &File, word: &str, word_start: usize) -> Option<BindingInfo> {
    let mut best: Option<BindingInfo> = None;
    for item in &file.items {
        if let Item::Const(c) = item {
            let b = const_binding(c);
            if b.name == word && b.span.start <= word_start {
                best = Some(b);
            }
        }
    }
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        let mut all = Vec::new();
        for p in &d.params {
            all.push(BindingInfo {
                name: p.name.clone(),
                span: p.name_span,
                kind: BindingKind::Param,
                ty: Some(p.ty.clone()),
                init: None,
                iter: None,
                default: p.default.clone(),
                decl_name: d.name.clone(),
            });
        }
        collect_bindings(&d.body, usize::MAX, &d.name, &mut all);
        for b in all {
            if b.name == word && b.span.start <= word_start {
                let better = match &best {
                    None => true,
                    Some(prev) => b.span.start >= prev.span.start,
                };
                if better {
                    best = Some(b);
                }
            }
        }
    }
    best
}

pub(crate) fn alias_path_of(file: &File, alias: &str) -> Option<String> {
    for item in &file.items {
        if let Item::Use(u) = item {
            let a = u
                .alias
                .clone()
                .or_else(|| u.path.last().cloned())
                .unwrap_or_default();
            if a == alias {
                return Some(u.path.join("."));
            }
        }
    }
    None
}

/// 式テキストを単独でパースして AST 式を取り出す (レシーバ評価用)。
pub(crate) fn parse_expr_text(text: &str) -> Option<Expr> {
    if text.trim().is_empty() {
        return None;
    }
    let wrapped = format!("pub graph __member_probe__() {{ let __r = {text} }}");
    let (file, _diags) = comfyc_syntax::parse_source(&wrapped);
    for item in &file.items {
        if let Item::Decl(d) = item {
            for stmt in &d.body.stmts {
                if let StmtKind::Let { value, .. } = &stmt.kind {
                    if matches!(&value.kind, ExprKind::Ident(n) if n.is_empty() || n == ".") {
                        return None;
                    }
                    return Some(value.clone());
                }
            }
        }
    }
    None
}

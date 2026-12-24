//! AST 静的解析ヘルパ (呼び出し収集・出力有無・代入名前・色/媒体判定)。

use super::*;

/// 呼び出し参照 (本体走査用)。
#[allow(dead_code)]
pub(super) enum CallRef {
    /// `name(...)` (ユーザー宣言または組込み)
    Bare(String),
    /// `alias.name(...)` (ノードクラスの可能性)
    Qualified(String),
}

/// `comfy.nodes.<Class>` の完全修飾 callee から `<Class>` を取り出す (issue #12)。
pub(super) fn builtin_node_class_of(callee: &Expr) -> Option<&str> {
    let ExprKind::Field {
        base, name: class, ..
    } = &callee.kind
    else {
        return None;
    };
    let ExprKind::Field {
        base: root,
        name: segment,
        ..
    } = &base.kind
    else {
        return None;
    };
    let ExprKind::Ident(root_name) = &root.kind else {
        return None;
    };
    (root_name == "comfy" && segment == "nodes").then_some(class.as_str())
}

pub(super) fn collect_calls_expr(e: &Expr, out: &mut Vec<CallRef>) {
    match &e.kind {
        ExprKind::Call { callee, args } => {
            match &callee.kind {
                ExprKind::Ident(n) => out.push(CallRef::Bare(n.clone())),
                ExprKind::Field { base, name, .. } => {
                    out.push(CallRef::Qualified(name.clone()));
                    collect_calls_expr(base, out);
                }
                _ => collect_calls_expr(callee, out),
            }
            for a in args {
                collect_calls_expr(&a.value, out);
            }
        }
        ExprKind::Field { base, .. } => collect_calls_expr(base, out),
        ExprKind::Index { base, index } => {
            collect_calls_expr(base, out);
            collect_calls_expr(index, out);
        }
        ExprKind::List(items) | ExprKind::Tuple(items) => {
            for it in items {
                collect_calls_expr(it, out);
            }
        }
        ExprKind::Record(fields) => {
            for (_, _, value) in fields {
                collect_calls_expr(value, out);
            }
        }
        ExprKind::Range { start, end, .. } => {
            collect_calls_expr(start, out);
            collect_calls_expr(end, out);
        }
        ExprKind::Unary { expr, .. } => collect_calls_expr(expr, out),
        ExprKind::Binary { lhs, rhs, .. } => {
            collect_calls_expr(lhs, out);
            collect_calls_expr(rhs, out);
        }
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => {
            collect_calls_expr(cond, out);
            collect_calls_block(then_block, out);
            collect_calls_block(else_block, out);
        }
        _ => {}
    }
}

pub(super) fn collect_calls_block(b: &Block, out: &mut Vec<CallRef>) {
    for s in &b.stmts {
        match &s.kind {
            StmtKind::Let { value, .. } => collect_calls_expr(value, out),
            StmtKind::Assign { value, .. } => collect_calls_expr(value, out),
            StmtKind::Expr(e) => collect_calls_expr(e, out),
            StmtKind::For { iter, body, .. } => {
                collect_calls_expr(iter, out);
                collect_calls_block(body, out);
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                collect_calls_expr(cond, out);
                collect_calls_block(then_block, out);
                if let Some(eb) = else_block {
                    collect_calls_block(eb, out);
                }
            }
        }
    }
    if let Some(t) = &b.trailing {
        collect_calls_expr(t, out);
    }
}

pub(super) fn decl_has_output(
    name: &str,
    decls: &HashMap<String, Decl>,
    schema: &SchemaSet,
    visited: &mut HashSet<String>,
) -> bool {
    if visited.contains(name) {
        return false;
    }
    let Some(decl) = decls.get(name) else {
        return false;
    };
    visited.insert(name.to_owned());
    let found = block_has_output(&decl.body, decls, schema, visited);
    visited.remove(name);
    found
}

/// 出力ノードを含むか (字句走査。リテラル定数条件の死に枝・空の `for` 本体・
/// `@mute(if = true)` の文は数えない)。
pub(super) fn block_has_output(
    b: &Block,
    decls: &HashMap<String, Decl>,
    schema: &SchemaSet,
    visited: &mut HashSet<String>,
) -> bool {
    b.stmts
        .iter()
        .any(|s| stmt_has_output(s, decls, schema, visited))
        || b.trailing
            .as_ref()
            .is_some_and(|e| expr_has_output(e, decls, schema, visited))
}

pub(super) fn attr_if_bool(a: &Attr) -> Option<bool> {
    a.args.iter().find_map(|x| {
        if x.name.as_deref() == Some("if") {
            match &x.value.kind {
                ExprKind::Bool(v) => Some(*v),
                _ => None,
            }
        } else {
            None
        }
    })
}

pub(super) fn stmt_has_output(
    stmt: &Stmt,
    decls: &HashMap<String, Decl>,
    schema: &SchemaSet,
    visited: &mut HashSet<String>,
) -> bool {
    if stmt
        .attrs
        .iter()
        .any(|a| a.name == "mute" && attr_if_bool(a) == Some(true))
    {
        return false;
    }
    match &stmt.kind {
        StmtKind::Let { value, .. } => expr_has_output(value, decls, schema, visited),
        StmtKind::Assign { value, .. } => expr_has_output(value, decls, schema, visited),
        StmtKind::Expr(e) => expr_has_output(e, decls, schema, visited),
        StmtKind::For { iter, body, .. } => {
            if matches!(&iter.kind, ExprKind::List(items) if items.is_empty()) {
                false
            } else {
                block_has_output(body, decls, schema, visited)
            }
        }
        StmtKind::If {
            cond,
            then_block,
            else_block,
        } => match &cond.kind {
            ExprKind::Bool(true) => block_has_output(then_block, decls, schema, visited),
            ExprKind::Bool(false) => else_block
                .as_ref()
                .is_some_and(|eb| block_has_output(eb, decls, schema, visited)),
            _ => {
                block_has_output(then_block, decls, schema, visited)
                    || else_block
                        .as_ref()
                        .is_some_and(|eb| block_has_output(eb, decls, schema, visited))
            }
        },
    }
}

pub(super) fn expr_has_output(
    e: &Expr,
    decls: &HashMap<String, Decl>,
    schema: &SchemaSet,
    visited: &mut HashSet<String>,
) -> bool {
    match &e.kind {
        ExprKind::Call { callee, args } => {
            let hit = match &callee.kind {
                ExprKind::Ident(n) => {
                    decls.contains_key(n) && decl_has_output(n, decls, schema, visited)
                }
                ExprKind::Field { base, name, .. } => {
                    (schema.get(name).is_some_and(|n| n.output_node)
                        && matches!(&base.kind, ExprKind::Ident(_)))
                        || expr_has_output(base, decls, schema, visited)
                }
                _ => expr_has_output(callee, decls, schema, visited),
            };
            hit || args
                .iter()
                .any(|a| expr_has_output(&a.value, decls, schema, visited))
        }
        ExprKind::Field { base, .. } => expr_has_output(base, decls, schema, visited),
        ExprKind::Index { base, index } => {
            expr_has_output(base, decls, schema, visited)
                || expr_has_output(index, decls, schema, visited)
        }
        ExprKind::List(items) | ExprKind::Tuple(items) => items
            .iter()
            .any(|it| expr_has_output(it, decls, schema, visited)),
        ExprKind::Record(fields) => fields
            .iter()
            .any(|(_, _, value)| expr_has_output(value, decls, schema, visited)),
        ExprKind::Range { start, end, .. } => {
            expr_has_output(start, decls, schema, visited)
                || expr_has_output(end, decls, schema, visited)
        }
        ExprKind::Unary { expr, .. } => expr_has_output(expr, decls, schema, visited),
        ExprKind::Binary { lhs, rhs, .. } => {
            expr_has_output(lhs, decls, schema, visited)
                || expr_has_output(rhs, decls, schema, visited)
        }
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => match &cond.kind {
            ExprKind::Bool(true) => block_has_output(then_block, decls, schema, visited),
            ExprKind::Bool(false) => block_has_output(else_block, decls, schema, visited),
            _ => {
                expr_has_output(cond, decls, schema, visited)
                    || block_has_output(then_block, decls, schema, visited)
                    || block_has_output(else_block, decls, schema, visited)
            }
        },
        _ => false,
    }
}

/// `graph` パラメータに宣言できない型 (ソケット型・レコード・タプル) を
/// 入れ子含み (list / Unchecked の内側) で探す。
pub(super) fn ty_contains_forbidden_param_ty(ty: &Ty) -> bool {
    match ty {
        Ty::Socket(_) | Ty::Record(_) | Ty::Tuple(_) => true,
        Ty::List(inner) | Ty::Raw(inner) => ty_contains_forbidden_param_ty(inner),
        _ => false,
    }
}
/// autogrow 入力へ渡せる値か。低下層は list リテラル (実行時要素可) と
/// 定数リストのみを展開できるため、型検査でも同じ境界で診断する
/// (実行時 `list<T>` パラメータ等は長さがコンパイル時に決まらない)。
pub(super) fn autogrow_expandable(expr: &Expr, typed: &Typed) -> bool {
    typed.konst.is_some() || matches!(expr.kind, ExprKind::List(_) | ExprKind::Call { .. })
}

/// 色文字列か。定義はグラフ側の `parse_color_str` に一本化する
/// (`#rgb` / `#rrggbb` / `#rrggbbaa`、`0x...`、`rgb(...)` / `rgba(...)`)。
pub(super) fn is_color_string(s: &str) -> bool {
    comfyc_graph::parse_color_str(s).is_some()
}

/// ファイル名の拡張子が `@ui(file, media = ...)` の媒体に合うか (既定値検証用)。
pub(super) fn media_ext_matches(media: &str, filename: &str) -> bool {
    let base = filename.rsplit('/').next().unwrap_or(filename);
    let Some(ext) = base.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()) else {
        return false;
    };
    let exts: &[&str] = match media {
        "image" => &["png", "jpg", "jpeg", "webp", "gif", "bmp", "avif"],
        "audio" => &["wav", "mp3", "flac", "ogg", "m4a", "aac"],
        "video" => &["mp4", "webm", "mov", "mkv", "avi", "m4v"],
        _ => &[
            "png", "jpg", "jpeg", "webp", "gif", "bmp", "avif", "wav", "mp3", "flac", "ogg", "m4a",
            "aac", "mp4", "webm", "mov", "mkv", "avi", "m4v",
        ],
    };
    exts.contains(&ext.as_str())
}
/// ブロック (入れ子になった式の枝を含む) で代入される名前を集める。
/// 純粋評価で `let mut` への代入だけを外側環境へ伝播するために使う。
pub(super) fn assigned_names_block(block: &Block, out: &mut HashSet<String>) {
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Assign { name, value, .. } => {
                out.insert(name.clone());
                assigned_names_expr(value, out);
            }
            StmtKind::Let { value, .. } => assigned_names_expr(value, out),
            StmtKind::Expr(e) => assigned_names_expr(e, out),
            StmtKind::For { iter, body, .. } => {
                assigned_names_expr(iter, out);
                assigned_names_block(body, out);
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                assigned_names_expr(cond, out);
                assigned_names_block(then_block, out);
                if let Some(b) = else_block {
                    assigned_names_block(b, out);
                }
            }
        }
    }
    if let Some(t) = &block.trailing {
        assigned_names_expr(t, out);
    }
}

pub(super) fn assigned_names_expr(expr: &Expr, out: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => {
            assigned_names_expr(cond, out);
            assigned_names_block(then_block, out);
            assigned_names_block(else_block, out);
        }
        ExprKind::Call { callee, args } => {
            assigned_names_expr(callee, out);
            for a in args {
                assigned_names_expr(&a.value, out);
            }
        }
        ExprKind::Field { base, .. } => assigned_names_expr(base, out),
        ExprKind::List(items) | ExprKind::Tuple(items) => {
            for it in items {
                assigned_names_expr(it, out);
            }
        }
        ExprKind::Record(fields) => {
            for (_, _, v) in fields {
                assigned_names_expr(v, out);
            }
        }
        ExprKind::Index { base, index } => {
            assigned_names_expr(base, out);
            assigned_names_expr(index, out);
        }
        ExprKind::Range { start, end, .. } => {
            assigned_names_expr(start, out);
            assigned_names_expr(end, out);
        }
        ExprKind::Unary { expr: inner, .. } => assigned_names_expr(inner, out),
        ExprKind::Binary { lhs, rhs, .. } => {
            assigned_names_expr(lhs, out);
            assigned_names_expr(rhs, out);
        }
        _ => {}
    }
}

/// `from` のうち代入された名前の値だけを `into` へ移す。
pub(super) fn commit_assigned(
    from: &HashMap<String, PureEval>,
    assigned: &HashSet<String>,
    into: &mut HashMap<String, PureEval>,
) {
    for name in assigned {
        if let Some(v) = from.get(name) {
            into.insert(name.clone(), v.clone());
        }
    }
}

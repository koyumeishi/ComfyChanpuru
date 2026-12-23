//! 補完・hover・シグネチャヘルプ用の浅い型推論。

use std::collections::HashSet;

use comfyc_schema::SchemaSet;
use comfyc_syntax::ast::*;
use comfyc_typeck::{ty_from_type_expr, Ty};

use super::bindings::{alias_path_of, BindingInfo, BindingKind};
use crate::features::display::fmt_type;

fn socket_ty_like(name: &str) -> Ty {
    // comfyc-typeck の socket_ty と同じ規則 (プリミティブ出力の写像)。
    match name {
        "*" => Ty::Any,
        "INT" => Ty::Int,
        "FLOAT" => Ty::Float,
        "STRING" => Ty::Str,
        "BOOLEAN" => Ty::Bool,
        other => Ty::Socket(other.to_uppercase()),
    }
}

fn node_call_ty(class: &str, schema: &SchemaSet) -> Option<Ty> {
    let ns = schema.get(class)?;
    Some(match ns.outputs.len() {
        0 => Ty::Unit,
        1 => socket_ty_like(&ns.outputs[0]),
        _ => Ty::Record(
            ns.output_names
                .iter()
                .zip(ns.outputs.iter())
                .map(|(n, t)| (n.to_lowercase(), socket_ty_like(t)))
                .collect(),
        ),
    })
}

/// 補完/hover/signature 用の浅い型推論 (`Ty` を返す版)。
/// 型検査そのものは typeck の領分で、ここは「候補を出すために十分な精度」でよい。
pub(crate) fn infer_typed(
    expr: &Expr,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
    depth: usize,
    seen: &mut Vec<usize>,
) -> Option<Ty> {
    if depth > 8 {
        return None;
    }
    match &expr.kind {
        ExprKind::Int(_) => Some(Ty::Int),
        ExprKind::Float(_) => Some(Ty::Float),
        ExprKind::Str(_) | ExprKind::FString(_) => Some(Ty::Str),
        ExprKind::Bool(_) => Some(Ty::Bool),
        ExprKind::If {
            then_block,
            else_block,
            ..
        } => {
            let branch_ty = |b: &Block, seen: &mut Vec<usize>| {
                b.trailing
                    .as_ref()
                    .and_then(|t| infer_typed(t, bindings, file, schema, aliases, depth + 1, seen))
            };
            branch_ty(then_block, seen).or_else(|| branch_ty(else_block, seen))
        }
        ExprKind::Ident(name) => {
            let Some(b) = bindings.iter().rev().find(|b| &b.name == name) else {
                // 束縛が無い `random` は seed リテラル (typeck と同じ規則)。
                return if name == "random" {
                    Some(Ty::Seed)
                } else {
                    None
                };
            };
            if seen.contains(&b.span.start) {
                return None;
            }
            if let Some(te) = &b.ty {
                return Some(ty_from_type_expr(te));
            }
            seen.push(b.span.start);
            let out = match b.kind {
                BindingKind::Let => b.init.as_ref().and_then(|init| {
                    infer_typed(init, bindings, file, schema, aliases, depth + 1, seen)
                }),
                BindingKind::For => match b.iter.as_ref() {
                    Some(iter) => {
                        match infer_typed(iter, bindings, file, schema, aliases, depth + 1, seen) {
                            Some(Ty::List(elem)) => Some(*elem),
                            _ => None,
                        }
                    }
                    None => None,
                },
                BindingKind::Param => None,
            };
            seen.pop();
            out
        }
        ExprKind::Field { base, name, .. } => {
            if let ExprKind::Ident(a) = &base.kind {
                if aliases.contains(a) {
                    return None; // 名前空間パスは値ではない
                }
            }
            let bt = infer_typed(base, bindings, file, schema, aliases, depth + 1, seen)?;
            match bt.unraw().clone() {
                Ty::Tuple(elems) => name
                    .parse::<usize>()
                    .ok()
                    .and_then(|pos| elems.get(pos).cloned()),
                Ty::Record(fields) => {
                    if let Ok(pos) = name.parse::<usize>() {
                        fields.get(pos).map(|(_, t)| t.clone())
                    } else {
                        fields
                            .iter()
                            .find(|(n, _)| n.eq_ignore_ascii_case(name))
                            .map(|(_, t)| t.clone())
                    }
                }
                _ => None,
            }
        }
        ExprKind::Tuple(elems) => {
            let mut tys = Vec::new();
            for e in elems {
                tys.push(infer_typed(
                    e,
                    bindings,
                    file,
                    schema,
                    aliases,
                    depth + 1,
                    seen,
                )?);
            }
            Some(Ty::Tuple(tys))
        }
        ExprKind::Index { base, index } => {
            let bt = infer_typed(base, bindings, file, schema, aliases, depth + 1, seen)?;
            match bt.unraw().clone() {
                Ty::List(inner) => Some((*inner).clone()),
                Ty::Tuple(elems) => match &index.kind {
                    ExprKind::Int(i) if *i >= 0 => elems.get(*i as usize).cloned(),
                    _ => None,
                },
                _ => None,
            }
        }
        ExprKind::Call { callee, args } => {
            match &callee.kind {
                ExprKind::Field { base, name, .. } => {
                    if name == "to_str" || name == "to_int" {
                        let want_int = name == "to_int";
                        return match infer_typed(
                            base,
                            bindings,
                            file,
                            schema,
                            aliases,
                            depth + 1,
                            seen,
                        )? {
                            t if matches!(t.unraw(), Ty::Color) => {
                                Some(if want_int { Ty::Int } else { Ty::Str })
                            }
                            _ => None,
                        };
                    }
                    if let ExprKind::Ident(alias) = &base.kind {
                        if aliases.contains(alias) {
                            if alias_path_of(file, alias).as_deref()
                                == Some(comfyc_graph::MATH_LIBRARY_NAMESPACE)
                            {
                                // math 関数の戻り値を結果型規則で決める。
                                if let Some(b) = comfyc_graph::math_builtin(name) {
                                    if b.kind.result_always_float() {
                                        return Some(Ty::Float);
                                    }
                                    if b.kind.result_always_int() {
                                        return Some(Ty::Int);
                                    }
                                }
                                let any_float = args.iter().any(|a| {
                                    matches!(
                                        infer_typed(
                                            &a.value,
                                            bindings,
                                            file,
                                            schema,
                                            aliases,
                                            depth + 1,
                                            &mut Vec::new(),
                                        ),
                                        Some(Ty::Float) | Some(Ty::RefinedFloat { .. })
                                    )
                                });
                                return Some(if any_float { Ty::Float } else { Ty::Int });
                            }
                            if alias_path_of(file, alias).as_deref()
                                == Some(comfyc_graph::STRING_LIBRARY_NAMESPACE)
                            {
                                if let Some(b) = comfyc_graph::string_builtin(name) {
                                    return Some(match b.ret {
                                        comfyc_graph::StringRet::Str => Ty::Str,
                                        comfyc_graph::StringRet::Int => Ty::Int,
                                        comfyc_graph::StringRet::Bool => Ty::Bool,
                                    });
                                }
                                return None;
                            }
                            let schema = schema?;
                            return node_call_ty(name, schema);
                        }
                    }
                    None
                }
                ExprKind::Ident(fname) => {
                    if fname == "fixed" || fname == "increment" {
                        return Some(Ty::Seed);
                    }
                    if let Some(decl) = file.items.iter().find_map(|i| match i {
                        Item::Decl(d) if &d.name == fname => Some(d),
                        _ => None,
                    }) {
                        if let Some(ret) = &decl.ret_ty {
                            return Some(ty_from_type_expr(ret));
                        }
                        return None;
                    }
                    let schema = schema?;
                    node_call_ty(fname, schema)
                }
                _ => None,
            }
        }
        ExprKind::List(items) => {
            let elem = items
                .first()
                .and_then(|e| infer_typed(e, bindings, file, schema, aliases, depth + 1, seen));
            Some(Ty::List(Box::new(elem.unwrap_or(Ty::Unknown))))
        }
        ExprKind::Record(fields) => {
            let tys = fields
                .iter()
                .map(|(name, _, value)| {
                    (
                        name.clone(),
                        infer_typed(value, bindings, file, schema, aliases, depth + 1, seen)
                            .unwrap_or(Ty::Unknown),
                    )
                })
                .collect();
            Some(Ty::Record(tys))
        }
        ExprKind::Range { start, .. } => {
            let is_float = matches!(
                infer_typed(start, bindings, file, schema, aliases, depth + 1, seen),
                Some(Ty::Float) | Some(Ty::RefinedFloat { .. })
            );
            Some(Ty::List(Box::new(if is_float {
                Ty::Float
            } else {
                Ty::Int
            })))
        }
        ExprKind::Unary { op, expr } => match op {
            UnOp::Not => Some(Ty::Bool),
            UnOp::Neg => infer_typed(expr, bindings, file, schema, aliases, depth + 1, seen),
        },
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Eq
            | BinOp::Ne
            | BinOp::Lt
            | BinOp::Le
            | BinOp::Gt
            | BinOp::Ge
            | BinOp::And
            | BinOp::Or => Some(Ty::Bool),
            _ => {
                let floatish = |e: &Expr| {
                    matches!(
                        infer_typed(
                            e,
                            bindings,
                            file,
                            schema,
                            aliases,
                            depth + 1,
                            &mut Vec::new()
                        ),
                        Some(Ty::Float) | Some(Ty::RefinedFloat { .. })
                    )
                };
                Some(if floatish(rhs) || floatish(lhs) {
                    Ty::Float
                } else {
                    Ty::Int
                })
            }
        },
    }
}

/// 式が (alias.)Class 形式のノード呼び出しならクラス名を返す。
/// 変数経由 (`let ckpt = n.CheckpointLoaderSimple(..); ckpt.model`) もたどる。
pub(crate) fn call_class_of(
    expr: &Expr,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
) -> Option<String> {
    match &expr.kind {
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Field { base, name, .. } => {
                if let ExprKind::Ident(a) = &base.kind {
                    if aliases.contains(a) {
                        return Some(name.clone());
                    }
                }
                None
            }
            ExprKind::Ident(name) => {
                if schema.is_some_and(|s| s.get(name).is_some()) {
                    Some(name.clone())
                } else {
                    None
                }
            }
            _ => None,
        },
        ExprKind::Ident(name) => {
            let binding = bindings.iter().rev().find(|b| &b.name == name)?;
            let init = binding.init.as_ref()?;
            // 変数自身の初期化式をたどる (循環は init が前方参照のため起きない範囲で)
            call_class_of(init, bindings, file, schema, aliases)
        }
        _ => {
            let _ = file;
            None
        }
    }
}

pub(crate) fn binding_ty_display(
    binding: &BindingInfo,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
) -> Option<String> {
    if let Some(ty) = &binding.ty {
        return Some(fmt_type(ty));
    }
    match binding.kind {
        BindingKind::Param => None,
        BindingKind::Let => {
            let init = binding.init.as_ref()?;
            let mut seen = vec![binding.span.start];
            infer_ty(init, bindings, file, schema, aliases, 0, &mut seen)
        }
        BindingKind::For => {
            let iter = binding.iter.as_ref()?;
            infer_iter_elem_ty(iter, bindings, file, schema, aliases)
        }
    }
}

fn infer_iter_elem_ty(
    iter: &Expr,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
) -> Option<String> {
    match &iter.kind {
        ExprKind::List(items) => {
            let first = items.first()?;
            let mut seen = Vec::new();
            infer_ty(first, bindings, file, schema, aliases, 0, &mut seen)
        }
        ExprKind::Range { start, .. } => {
            let mut seen = Vec::new();
            match infer_ty(start, bindings, file, schema, aliases, 0, &mut seen).as_deref() {
                Some("float") => Some("float".to_owned()),
                _ => Some("int".to_owned()),
            }
        }
        _ => None,
    }
}

pub(crate) fn infer_field_ty(
    base: &Expr,
    field: &str,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
) -> Option<String> {
    // ノード呼び出しの出力フィールド
    if let Some(class) = call_class_of(base, bindings, file, schema, aliases) {
        if let Some(ns) = schema.and_then(|s| s.get(&class)) {
            // 位置アクセス `.0` / `.1` (出力順)。
            if let Ok(pos) = field.parse::<usize>() {
                if let Some(ty) = ns.outputs.get(pos) {
                    return Some(ty.clone());
                }
            }
            if ns.outputs.len() == 1 {
                if ns
                    .output_names
                    .first()
                    .is_none_or(|n| n.eq_ignore_ascii_case(field))
                {
                    return ns.outputs.first().cloned();
                }
            } else if let Some(idx) = ns
                .output_names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(field))
            {
                return ns.outputs.get(idx).cloned();
            }
        }
    }
    // レコード型パラメータ / let のフィールド
    if let ExprKind::Ident(name) = &base.kind {
        if let Some(b) = bindings.iter().rev().find(|b| &b.name == name) {
            if let Some(TypeExpr {
                kind: TypeKind::Record(fields),
                ..
            }) = &b.ty
            {
                return fields
                    .iter()
                    .find(|(fname, _, _)| fname.eq_ignore_ascii_case(field))
                    .map(|(_, _, fty)| fmt_type(fty));
            }
            if let Some(init) = &b.init {
                if let ExprKind::Call { callee, .. } = &init.kind {
                    if let ExprKind::Ident(fname) = &callee.kind {
                        if let Some(decl) = file.items.iter().find_map(|i| match i {
                            Item::Decl(d) if &d.name == fname => Some(d),
                            _ => None,
                        }) {
                            if let Some(TypeExpr {
                                kind: TypeKind::Record(fields),
                                ..
                            }) = &decl.ret_ty
                            {
                                return fields
                                    .iter()
                                    .find(|(n, _, _)| n.eq_ignore_ascii_case(field))
                                    .map(|(_, _, fty)| fmt_type(fty));
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// 表示用の浅い型推論 (hover 専用。型検査そのものは typeck の領分)。
fn infer_ty(
    expr: &Expr,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
    depth: usize,
    seen: &mut Vec<usize>,
) -> Option<String> {
    if depth > 5 {
        return None;
    }
    match &expr.kind {
        ExprKind::Int(_) => Some("int".to_owned()),
        ExprKind::Float(_) => Some("float".to_owned()),
        ExprKind::Str(_) | ExprKind::FString(_) => Some("str".to_owned()),
        ExprKind::Bool(_) => Some("bool".to_owned()),
        ExprKind::If {
            then_block,
            else_block,
            ..
        } => {
            let branch_ty = |b: &Block, seen: &mut Vec<usize>| {
                b.trailing
                    .as_ref()
                    .and_then(|t| infer_ty(t, bindings, file, schema, aliases, depth + 1, seen))
            };
            branch_ty(then_block, seen).or_else(|| branch_ty(else_block, seen))
        }
        ExprKind::Ident(name) => {
            let b = bindings.iter().rev().find(|b| &b.name == name)?;
            if seen.contains(&b.span.start) {
                return None;
            }
            if let Some(ty) = &b.ty {
                return Some(fmt_type(ty));
            }
            seen.push(b.span.start);
            let out = match b.kind {
                BindingKind::Let => b.init.as_ref().and_then(|init| {
                    infer_ty(init, bindings, file, schema, aliases, depth + 1, seen)
                }),
                BindingKind::For => b
                    .iter
                    .as_ref()
                    .and_then(|iter| infer_iter_elem_ty(iter, bindings, file, schema, aliases)),
                BindingKind::Param => None,
            };
            seen.pop();
            out
        }
        ExprKind::Field { base, name, .. } => {
            infer_field_ty(base, name, bindings, file, schema, aliases)
        }
        ExprKind::Call { callee, .. } => {
            if let Some(class) = call_class_of(expr, bindings, file, schema, aliases) {
                let ns = schema.and_then(|s| s.get(&class))?;
                return Some(match ns.outputs.len() {
                    0 => "()".to_owned(),
                    1 => ns.outputs[0].clone(),
                    _ => format!("({})", ns.outputs.join(", ")),
                });
            }
            if let ExprKind::Ident(fname) = &callee.kind {
                if let Some(decl) = file.items.iter().find_map(|i| match i {
                    Item::Decl(d) if &d.name == fname => Some(d),
                    _ => None,
                }) {
                    return decl.ret_ty.as_ref().map(fmt_type);
                }
            }
            None
        }
        ExprKind::List(items) => {
            let elem = items
                .first()
                .and_then(|e| infer_ty(e, bindings, file, schema, aliases, depth + 1, seen));
            Some(match elem {
                Some(t) => format!("list<{t}>"),
                None => "list".to_owned(),
            })
        }
        ExprKind::Record(fields) => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(name, _, value)| {
                    let t = infer_ty(value, bindings, file, schema, aliases, depth + 1, seen)
                        .unwrap_or_else(|| "?".to_owned());
                    format!("{name}: {t}")
                })
                .collect();
            Some(format!("{{{}}}", parts.join(", ")))
        }
        ExprKind::Tuple(elems) => {
            let parts: Vec<String> = elems
                .iter()
                .map(|e| {
                    infer_ty(e, bindings, file, schema, aliases, depth + 1, seen)
                        .unwrap_or_else(|| "?".to_owned())
                })
                .collect();
            Some(format!("({})", parts.join(", ")))
        }
        ExprKind::Index { base, index } => {
            let bt = infer_ty(base, bindings, file, schema, aliases, depth + 1, seen)?;
            if let Some(inner) = bt.strip_prefix("list<").and_then(|s| s.strip_suffix('>')) {
                return Some(inner.to_owned());
            }
            if bt.starts_with('(') {
                if let ExprKind::Int(i) = &index.kind {
                    if *i >= 0 {
                        let inner = bt.trim_start_matches('(').trim_end_matches(')');
                        return inner.split(", ").nth(*i as usize).map(str::to_owned);
                    }
                }
            }
            None
        }
        ExprKind::Range { start, .. } => {
            match infer_ty(start, bindings, file, schema, aliases, depth + 1, seen).as_deref() {
                Some("float") => Some("list<float>".to_owned()),
                _ => Some("list<int>".to_owned()),
            }
        }
        ExprKind::Unary { op, expr } => match op {
            UnOp::Not => Some("bool".to_owned()),
            UnOp::Neg => infer_ty(expr, bindings, file, schema, aliases, depth + 1, seen),
        },
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Eq
            | BinOp::Ne
            | BinOp::Lt
            | BinOp::Le
            | BinOp::Gt
            | BinOp::Ge
            | BinOp::And
            | BinOp::Or => Some("bool".to_owned()),
            _ => {
                // 四則演算: 片側でも float なら float (型検査層の昇格規則に合わせる)。
                let rt = infer_ty(rhs, bindings, file, schema, aliases, depth + 1, seen);
                if rt.as_deref() == Some("float") {
                    return Some("float".to_owned());
                }
                infer_ty(lhs, bindings, file, schema, aliases, depth + 1, seen)
            }
        },
    }
}

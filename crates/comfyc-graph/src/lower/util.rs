//! 小さな共通ヘルパ (属性・演算子名・数値整形など)。

use super::*;

pub(super) fn find_attr<'x>(attrs: Option<&'x [Attr]>, name: &str) -> Option<&'x Attr> {
    attrs?.iter().find(|a| a.name == name)
}

pub(super) fn unroll_limit(attrs: &[Attr]) -> usize {
    for attr in attrs {
        if attr.name == "limit" {
            if let Some(arg) = attr
                .args
                .iter()
                .find(|a| a.name.as_deref() == Some("unroll"))
            {
                let value = match &arg.value.kind {
                    ExprKind::Int(n) => Some(*n),
                    ExprKind::Unary {
                        op: UnOp::Neg,
                        expr,
                    } => match &expr.kind {
                        ExprKind::Int(n) => n.checked_neg(),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(n) = value {
                    if n >= 0 {
                        // 絶対上限は 256 (型検査の CCP0404 と一致させる)。
                        return (n as usize).min(DEFAULT_UNROLL_LIMIT);
                    }
                }
            }
        }
    }
    DEFAULT_UNROLL_LIMIT
}

/// 演算子の ComfyMathExpression 式文字列 (`a`/`b` は values)。
pub(super) fn arith_expression(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "a + b",
        BinOp::Sub => "a - b",
        BinOp::Mul => "a * b",
        BinOp::Div => "a / b",
        BinOp::Mod => "a % b",
        _ => "a + b",
    }
}

pub(super) fn binop_str_of(op: BinOp) -> &'static str {
    match op {
        BinOp::Or => "||",
        BinOp::And => "&&",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
    }
}

pub(super) fn fmt_float(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

pub(super) fn parse_inner_expr(inner: &str) -> Option<Expr> {
    let src = format!("fn __comfyc_fstring() {{ {inner} }}");
    let (file, _) = comfyc_syntax::parse_source(&src);
    for item in &file.items {
        if let Item::Decl(d) = item {
            if let Some(t) = &d.body.trailing {
                return Some((**t).clone());
            }
        }
    }
    None
}

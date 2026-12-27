//! 型・数値レンジ・候補文字列などの小さな共通ヘルパ。

use super::*;

impl<'a> Checker<'a> {
    /// 式を const context として検査する (issue #40)。
    /// この間は graph param の `Ident` を宣言既定値の定数として伝播する。
    pub(super) fn check_in_const_context<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.const_param_mode;
        self.const_param_mode = true;
        let out = f(self);
        self.const_param_mode = saved;
        out
    }
}

/// RefinedFloat の否定 (符号反転で境界が入れ替わる。排他下限は型に保持できず包括側へ丸める)。
pub(super) fn negated_refined_float(ty: &Ty) -> Ty {
    match ty {
        Ty::RefinedFloat { min, max, .. } => Ty::RefinedFloat {
            min: max.map(|v| -v),
            max: min.map(|v| -v),
            max_exclusive: false,
        },
        other => other.clone(),
    }
}

/// RefinedInt の否定 (符号反転で境界が入れ替わる)。
pub(super) fn negated_refined_int(ty: &Ty) -> Ty {
    match ty {
        Ty::RefinedInt { min, max } => Ty::RefinedInt {
            min: max.map(|v| v.wrapping_neg()),
            max: min.map(|v| v.wrapping_neg()),
        },
        other => other.clone(),
    }
}

/// 整数リテラル (単項 `-` 含む) ならその値。属性引数の検証用。
/// widget に既定値があるか (サブ入力の欠落を許容するかどうかの判定用)。
pub(super) fn dyn_kind_has_default(kind: &InputKind) -> bool {
    matches!(kind, InputKind::Widget { spec, .. } if spec.default.is_some())
}

/// 表現できない既定を持つ socketless widget か (必須扱いを免除する)。
pub(super) fn dyn_kind_socketless_skip(kind: &InputKind) -> bool {
    matches!(kind, InputKind::Widget { spec, .. } if spec.socketless && spec.default.is_none())
}

/// 診断コード (`CCP` + 4桁) か。
pub(super) fn is_diag_code(s: &str) -> bool {
    s.len() == 7 && s.starts_with("CCP") && s[3..].chars().all(|c| c.is_ascii_digit())
}

pub(super) fn int_literal_value(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::Int(n) => Some(*n),
        ExprKind::Unary {
            op: UnOp::Neg,
            expr,
        } => match &expr.kind {
            ExprKind::Int(n) => n.checked_neg(),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn socket_ty(name: &str) -> Ty {
    // プリミティブ名の出力 (`INT`/`FLOAT`/`STRING`/`BOOLEAN`、例: PrimitiveInt や
    // ComfyMathExpression の出力) は言語のプリミティブ型として扱う。
    // これらはウィジェットへそのまま繋げられ、runtime 値として定数式には入らない。
    match name {
        "*" => Ty::Any,
        "INT" => Ty::Int,
        "FLOAT" => Ty::Float,
        "STRING" => Ty::Str,
        "BOOLEAN" => Ty::Bool,
        other => Ty::Socket(other.to_uppercase()),
    }
}

pub(super) fn int_bounds(spec: &WidgetSpec) -> (Option<i64>, Option<i64>) {
    let range = spec.range.as_ref();
    (
        range
            .and_then(|r| r.min.as_ref())
            .and_then(schema_const_i64),
        range
            .and_then(|r| r.max.as_ref())
            .and_then(schema_const_i64),
    )
}

pub(super) fn float_bounds(spec: &WidgetSpec) -> (Option<f64>, Option<f64>) {
    let range = spec.range.as_ref();
    (
        range
            .and_then(|r| r.min.as_ref())
            .and_then(schema_const_f64),
        range
            .and_then(|r| r.max.as_ref())
            .and_then(schema_const_f64),
    )
}

pub(super) fn schema_const_i64(v: &SchemaConst) -> Option<i64> {
    match v {
        SchemaConst::Int(n) => Some(*n),
        SchemaConst::Float(f) => Some(*f as i64),
        _ => None,
    }
}

pub(super) fn schema_const_f64(v: &SchemaConst) -> Option<f64> {
    match v {
        SchemaConst::Int(n) => Some(*n as f64),
        SchemaConst::Float(f) => Some(*f),
        _ => None,
    }
}

/// 診断文用の範囲表示 (`16..=16384`、`-1..`、`..=5`、両端なしは `..`)。
/// 従来の `Some(16)..=Some(16384)` という Rust Debug 漏れを出さない。
pub(super) fn fmt_range_i64(min: Option<i64>, max: Option<i64>) -> String {
    match (min, max) {
        (Some(a), Some(b)) => format!("{a}..={b}"),
        (Some(a), None) => format!("{a}.."),
        (None, Some(b)) => format!("..={b}"),
        (None, None) => "..".to_owned(),
    }
}

/// 診断文用の浮動小数範囲表示 (`0.0..=1.0`、排他上限は `0.0..<1.0`)。
pub(super) fn fmt_range_f64(min: Option<f64>, max: Option<f64>, max_exclusive: bool) -> String {
    let sep = if max_exclusive { "..<" } else { "..=" };
    match (min, max) {
        (Some(a), Some(b)) => format!("{}{sep}{}", fmt_const_float(a), fmt_const_float(b)),
        (Some(a), None) => format!("{}..", fmt_const_float(a)),
        (None, Some(b)) => format!(
            "{sep}{}",
            fmt_const_float(b),
            sep = if max_exclusive { "..<" } else { "..=" }
        ),
        (None, None) => "..".to_owned(),
    }
}

/// Damerau–Levenshtein (最適文字列アライメント) 距離。大文字小文字は無視する。
pub(super) fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().map(|c| c.to_ascii_lowercase()).collect();
    let b: Vec<char> = b.chars().map(|c| c.to_ascii_lowercase()).collect();
    let (n, m) = (a.len(), b.len());
    if n == 0 {
        return m;
    }
    if m == 0 {
        return n;
    }
    let mut d: Vec<Vec<usize>> = (0..=n)
        .map(|i| {
            (0..=m)
                .map(|j| {
                    if i == 0 {
                        j
                    } else if j == 0 {
                        i
                    } else {
                        0
                    }
                })
                .collect()
        })
        .collect();
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[n][m]
}

/// 名前に近い候補があれば「did you mean」用に最良の 1 件を返す。
/// 接頭辞一致 (大小無視) は距離 0 扱い、距離の閾値は長さ比例。
pub(super) fn did_you_mean<'a>(name: &str, candidates: &[&'a str]) -> Option<&'a str> {
    let lower = name.to_ascii_lowercase();
    let max_dist = (name.chars().count() / 3).max(2);
    let mut best: Option<(usize, &str)> = None;
    for &cand in candidates {
        let cl = cand.to_ascii_lowercase();
        let dist = if cl.starts_with(&lower) || lower.starts_with(&cl) {
            0
        } else {
            edit_distance(name, cand)
        };
        if dist > max_dist {
            continue;
        }
        let take = match best {
            None => true,
            Some((bd, bc)) => dist < bd || (dist == bd && cand < bc),
        };
        if take {
            best = Some((dist, cand));
        }
    }
    best.map(|(_, c)| c)
}

/// 「; did you mean `X`?」接尾辞 (候補が無ければ空)。
pub(super) fn suggestion_suffix(name: &str, candidates: &[&str]) -> String {
    match did_you_mean(name, candidates) {
        Some(c) => format!("; did you mean `{c}`?"),
        None => String::new(),
    }
}

/// 列挙値エラー用: 近い候補 + (候補が少ないときは一覧、多いときは総数)。
pub(super) fn enum_variant_suffix(value: &str, options: &[SchemaConst]) -> String {
    let strs: Vec<&str> = options
        .iter()
        .filter_map(|o| match o {
            SchemaConst::Str(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    let mut out = suggestion_suffix(value, &strs);
    if !strs.is_empty() && strs.len() <= 8 {
        out += &format!(" (available: {})", strs.join(", "));
    } else if !strs.is_empty() && out.is_empty() {
        out += &format!(" ({} variants)", strs.len());
    }
    out
}

pub(super) fn out_of_range_i64(v: i64, min: Option<i64>, max: Option<i64>) -> bool {
    min.is_some_and(|m| v < m) || max.is_some_and(|m| v > m)
}

pub(super) fn out_of_range_f64(v: f64, min: Option<f64>, max: Option<f64>) -> bool {
    min.is_some_and(|m| v < m) || max.is_some_and(|m| v > m)
}

pub(super) fn i64_subset(
    amin: Option<i64>,
    amax: Option<i64>,
    smin: Option<i64>,
    smax: Option<i64>,
) -> bool {
    let lo_ok = match (amin, smin) {
        (_, None) => true,
        (Some(a), Some(s)) => a >= s,
        (None, Some(_)) => false,
    };
    let hi_ok = match (amax, smax) {
        (_, None) => true,
        (Some(a), Some(s)) => a <= s,
        (None, Some(_)) => false,
    };
    lo_ok && hi_ok
}

/// 絞り込み float の包含判定 (排他上限を考慮する)。
pub(super) fn refined_float_subset(
    amin: Option<f64>,
    amax: Option<f64>,
    amax_exclusive: bool,
    smin: Option<f64>,
    smax: Option<f64>,
    smax_exclusive: bool,
) -> bool {
    let lo_ok = match (amin, smin) {
        (_, None) => true,
        (Some(a), Some(s)) => a >= s,
        (None, Some(_)) => false,
    };
    let hi_ok = match (amax, smax) {
        (_, None) => true,
        (Some(a), Some(s)) => {
            if smax_exclusive {
                a < s || (a == s && amax_exclusive)
            } else {
                a <= s
            }
        }
        (None, Some(_)) => false,
    };
    lo_ok && hi_ok
}

pub(super) fn f64_subset(
    amin: Option<f64>,
    amax: Option<f64>,
    smin: Option<f64>,
    smax: Option<f64>,
) -> bool {
    let lo_ok = match (amin, smin) {
        (_, None) => true,
        (Some(a), Some(s)) => a >= s,
        (None, Some(_)) => false,
    };
    let hi_ok = match (amax, smax) {
        (_, None) => true,
        (Some(a), Some(s)) => a <= s,
        (None, Some(_)) => false,
    };
    lo_ok && hi_ok
}

pub(super) fn same_options(a: &[SchemaConst], b: &[SchemaConst]) -> bool {
    a.len() == b.len()
        && a.iter().all(|x| {
            b.iter()
                .any(|y| schema_const_to_graph(x) == schema_const_to_graph(y))
        })
}

pub(super) fn is_int_ty(ty: &Ty) -> bool {
    matches!(ty, Ty::Int | Ty::RefinedInt { .. })
}

pub(super) fn is_float_ty(ty: &Ty) -> bool {
    matches!(ty, Ty::Float | Ty::RefinedFloat { .. })
}

pub(super) fn is_num_ty(ty: &Ty) -> bool {
    is_int_ty(ty) || is_float_ty(ty)
}

pub(super) fn is_str_ty(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. } | Ty::RemoteStr
    )
}

pub(super) fn binop_str(op: BinOp) -> &'static str {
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

//! graph param の宣言情報 (`@ui` ヒント・型・範囲) の抽出。

use super::*;

pub(super) fn param_is_seed(ty: &TypeExpr) -> bool {
    matches!(&ty.kind, TypeKind::Name(n) if n.eq_ignore_ascii_case("seed"))
}

/// `@ui(...)` ヒントから recipe descriptor 用の widget 種別名を合成する。
/// ヒントは型ではなく提示情報であり、生成元はここに集約される (仕様 language §7.4)。
/// 不正なヒントは型検査で CCP0317 として診断済みなので、ここでは無視してよい。
pub(super) fn ui_widget_kind(attrs: &[Attr]) -> Option<String> {
    let attr = attrs.iter().find(|a| a.name == "ui")?;
    let mut kind: Option<&str> = None;
    let mut media: &str = "file";
    for a in &attr.args {
        match a.name.as_deref() {
            None => {
                if let ExprKind::Ident(n) = &a.value.kind {
                    kind = Some(match n.as_str() {
                        "checkbox" => "checkbox",
                        "toggle" => "toggle",
                        "slider" => "slider",
                        "number" => "number",
                        "text" => "text",
                        "textarea" => "textarea",
                        "commentable_textarea" => "commentable_textarea",
                        "color" => "color",
                        "color_chart" => "color_chart",
                        "select" => "select",
                        "radio" => "radio",
                        "tags" => "tags",
                        "custom" => "custom",
                        "file" => "file",
                        "file_list" => "file_list",
                        _ => "",
                    });
                }
            }
            Some("media") => {
                if let ExprKind::Str(s) = &a.value.kind {
                    media = match s.as_str() {
                        "image" => "image",
                        "audio" => "audio",
                        "video" => "video",
                        _ => "file",
                    };
                }
            }
            _ => {}
        }
    }
    match kind {
        Some("file") => Some(match media {
            "image" => "image".to_owned(),
            "audio" => "audio".to_owned(),
            "video" => "video".to_owned(),
            _ => "file".to_owned(),
        }),
        Some("file_list") => Some(match media {
            "image" => "image_list".to_owned(),
            "audio" => "audio_list".to_owned(),
            "video" => "video_list".to_owned(),
            _ => "file_list".to_owned(),
        }),
        Some(other) if !other.is_empty() => Some(other.to_owned()),
        _ => None,
    }
}

/// `@ui(step = <正の数値リテラル>)` から明示ステップを取り出す (issue #38)。
/// 型検査で CCP0317 済みのため不正値は無視する。
pub(super) fn ui_step(attrs: &[Attr]) -> Option<f64> {
    let attr = attrs.iter().find(|a| a.name == "ui")?;
    for a in &attr.args {
        if a.name.as_deref() != Some("step") {
            continue;
        }
        return match &a.value.kind {
            ExprKind::Int(n) if *n > 0 => Some(*n as f64),
            ExprKind::Float(f) if f.is_finite() && *f > 0.0 => Some(*f),
            _ => None,
        };
    }
    None
}

/// `@ui(custom, plugin = "<id>", <option> = <定数>, ...)` を
/// [`CustomWidget`] へ合成する (10-custom-widgets.md §6)。
/// 不正なヒント (plugin 欠落・id 形式違反・非定数 option) は型検査で
/// CCP0317 として診断済みなので、ここでは該当部分を無視する。
pub(super) fn ui_custom_widget(attrs: &[Attr]) -> Option<CustomWidget> {
    let attr = attrs.iter().find(|a| a.name == "ui")?;
    let is_custom = attr
        .args
        .iter()
        .any(|a| a.name.is_none() && matches!(&a.value.kind, ExprKind::Ident(n) if n == "custom"));
    if !is_custom {
        return None;
    }
    let mut plugin: Option<String> = None;
    let mut options = serde_json::Map::new();
    for a in &attr.args {
        let Some(name) = a.name.as_deref() else {
            continue;
        };
        if name == "plugin" {
            if let ExprKind::Str(s) = &a.value.kind {
                if valid_widget_plugin_id(s) {
                    plugin = Some(s.clone());
                }
            }
            continue;
        }
        // `media` を含む他の名前はすべて通常の option として渡す。
        if let Some(v) = ui_option_value(&a.value) {
            options.entry(name.to_owned()).or_insert(v);
        }
    }
    Some(CustomWidget {
        plugin: plugin?,
        options: serde_json::Value::Object(options),
    })
}

/// `@ui(custom)` の option として書ける定数リテラル式を JSON へ変換する。
/// 型検査の検証範囲 (`is_ui_option_literal`) と揃えること。書けない形は None。
fn ui_option_value(expr: &Expr) -> Option<serde_json::Value> {
    match &expr.kind {
        ExprKind::Int(v) => Some(serde_json::json!(*v)),
        ExprKind::Float(v) if v.is_finite() => Some(serde_json::json!(*v)),
        ExprKind::Str(s) => Some(serde_json::json!(s)),
        ExprKind::Bool(b) => Some(serde_json::json!(*b)),
        ExprKind::Ident(n) if n == "true" => Some(serde_json::json!(true)),
        ExprKind::Ident(n) if n == "false" => Some(serde_json::json!(false)),
        ExprKind::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(ui_option_value(it)?);
            }
            Some(serde_json::Value::Array(out))
        }
        ExprKind::Record(fields) => {
            let mut map = serde_json::Map::new();
            for (name, _, value) in fields {
                if map.contains_key(name) {
                    return None;
                }
                map.insert(name.clone(), ui_option_value(value)?);
            }
            Some(serde_json::Value::Object(map))
        }
        ExprKind::Unary {
            op: UnOp::Neg,
            expr: inner,
        } => match &inner.kind {
            ExprKind::Int(v) => v.checked_neg().map(|n| serde_json::json!(n)),
            ExprKind::Float(v) if v.is_finite() => Some(serde_json::json!(-*v)),
            _ => None,
        },
        _ => None,
    }
}

/// パラメータ型が名前付き enum 型ならその候補を返す (issue #49)。
/// `Unchecked<EnumName>` は内側を見る。
pub(super) fn param_enum_options(
    ty: &TypeExpr,
    enums: &std::collections::HashMap<String, Vec<String>>,
) -> Vec<String> {
    match &ty.kind {
        TypeKind::Name(n) => enums.get(n).cloned().unwrap_or_default(),
        TypeKind::Generic { base, arg } if base == "Unchecked" => param_enum_options(arg, enums),
        _ => Vec::new(),
    }
}

pub(super) fn param_ty_string(ty: &TypeExpr) -> String {
    match &ty.kind {
        TypeKind::Name(n) => n.clone(),
        // Unchecked<T> は内側の型名で代表する。
        TypeKind::Generic { base, arg } if base == "Unchecked" => param_ty_string(arg),
        TypeKind::Generic { base, .. } => base.clone(),
        TypeKind::Tuple(_) => "tuple".to_owned(),
        TypeKind::Record(_) => "record".to_owned(),
    }
}

/// `@ui(range = 1..=100)` (issue #60) から値域 (min, max, max_exclusive) を取り出す。
/// `int` の排他的上限は max-1 へ丸めて包括的にし、排他は float のときだけ残す。
/// range 引数が無い場合は (None, None, false)。不正な形は型検査で CCP0317 済み。
pub(super) fn ui_param_range(
    ty: &TypeExpr,
    attrs: &[Attr],
) -> (Option<ConstValue>, Option<ConstValue>, bool) {
    let Some(attr) = attrs.iter().find(|a| a.name == "ui") else {
        return (None, None, false);
    };
    let Some(arg) = attr
        .args
        .iter()
        .find(|a| a.name.as_deref() == Some("range"))
    else {
        return (None, None, false);
    };
    let ExprKind::Range {
        start,
        end,
        inclusive,
    } = &arg.value.kind
    else {
        return (None, None, false);
    };
    fn bound(e: &Expr) -> Option<ConstValue> {
        match &e.kind {
            ExprKind::Int(v) => Some(ConstValue::Int(*v)),
            ExprKind::Float(v) if v.is_finite() => Some(ConstValue::Float(*v)),
            ExprKind::Unary {
                op: UnOp::Neg,
                expr: inner,
            } => match bound(inner) {
                Some(ConstValue::Int(v)) => v.checked_neg().map(ConstValue::Int),
                Some(ConstValue::Float(v)) => Some(ConstValue::Float(-v)),
                _ => None,
            },
            _ => None,
        }
    }
    // `Unchecked<T>` は内側の型を見る。
    fn base_is_int(ty: &TypeExpr) -> bool {
        match &ty.kind {
            TypeKind::Name(n) => n == "int",
            TypeKind::Generic { base, arg } if base == "Unchecked" => base_is_int(arg),
            _ => false,
        }
    }
    let is_int = base_is_int(ty);
    let normalize = |v: Option<ConstValue>| match (is_int, v) {
        (true, Some(ConstValue::Float(f))) if f.fract() == 0.0 && f.abs() < 9.0e18 => {
            Some(ConstValue::Int(f as i64))
        }
        (_, v) => v,
    };
    let min = normalize(bound(start));
    let mut max = normalize(bound(end));
    let mut max_exclusive = false;
    if !inclusive {
        if is_int {
            // 1..100 → 99 を包括的上限にする
            max = match &max {
                Some(ConstValue::Int(n)) => Some(ConstValue::Int(n - 1)),
                Some(ConstValue::Float(f)) => Some(ConstValue::Float(f.ceil() - 1.0)),
                _ => None,
            };
        } else {
            max_exclusive = true;
        }
    }
    (min, max, max_exclusive)
}

/// 型式1件を要素型の基本名にする (`float` / `list` / `tuple` …)。
fn element_ty_name(ty: &TypeExpr) -> Option<String> {
    match &ty.kind {
        TypeKind::Name(n) => Some(n.to_ascii_lowercase()),
        TypeKind::Generic { base, .. } => Some(base.to_ascii_lowercase()),
        TypeKind::Tuple(_) => Some("tuple".to_owned()),
        TypeKind::Record(_) => Some("record".to_owned()),
    }
}

/// `list<T>` の要素型の基本名。list 以外の Generic (`Unchecked<str>` 等) は None。
pub(super) fn param_element_ty(ty: &TypeExpr) -> Option<String> {
    let TypeKind::Generic { base, arg } = &ty.kind else {
        return None;
    };
    if base == "Unchecked" {
        return param_element_ty(arg);
    }
    if base != "list" {
        return None;
    }
    element_ty_name(arg)
}

/// JSON 値を [`ConstValue`] へ変換する (compile-per-run の values 入力)。
/// 整数値の float (`512.0`) は `Int` へ正規化する。
pub(super) fn const_value_from_json(v: &serde_json::Value) -> Option<ConstValue> {
    match v {
        serde_json::Value::Null | serde_json::Value::Object(_) => None,
        serde_json::Value::Bool(b) => Some(ConstValue::Bool(*b)),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(ConstValue::Int(i))
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f.fract() == 0.0 && (-9.0e18..9.0e18).contains(&f) {
                    Some(ConstValue::Int(f as i64))
                } else if f.is_finite() {
                    Some(ConstValue::Float(f))
                } else {
                    None
                }
            } else {
                None
            }
        }
        serde_json::Value::String(s) => Some(ConstValue::Str(s.clone())),
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(const_value_from_json(item)?);
            }
            Some(ConstValue::List(out))
        }
    }
}

fn const_as_f64(v: &ConstValue) -> Option<f64> {
    match v {
        ConstValue::Int(n) => Some(*n as f64),
        ConstValue::Float(f) => Some(*f),
        _ => None,
    }
}

fn in_range(
    v: &ConstValue,
    min: Option<&ConstValue>,
    max: Option<&ConstValue>,
    excl: bool,
) -> bool {
    let Some(x) = const_as_f64(v) else {
        return true;
    };
    if let Some(lo) = min {
        if let Some(lo) = const_as_f64(lo) {
            if x < lo {
                return false;
            }
        }
    }
    if let Some(hi) = max {
        if let Some(hi) = const_as_f64(hi) {
            if if excl { x >= hi } else { x > hi } {
                return false;
            }
        }
    }
    true
}

/// 実行値が宣言型 (基本型・絞り込み範囲・list 要素型) に適合するか検証する。
/// 最終防線として低下時に走る (descriptor 側の検証と二重になるが許容)。
pub(super) fn validate_param_value(
    ty: &TypeExpr,
    v: &ConstValue,
    min: Option<&ConstValue>,
    max: Option<&ConstValue>,
    max_exclusive: bool,
) -> Result<(), String> {
    let base = param_ty_string(ty).to_ascii_lowercase();
    let ok = match base.as_str() {
        "bool" => matches!(v, ConstValue::Bool(_)),
        "int" | "seed" => {
            if matches!(v, ConstValue::Int(_)) {
                in_range(v, min, max, max_exclusive)
            } else {
                false
            }
        }
        "float" => {
            if matches!(v, ConstValue::Int(_) | ConstValue::Float(_)) {
                in_range(v, min, max, max_exclusive)
            } else {
                false
            }
        }
        "str" | "color" => matches!(v, ConstValue::Str(_)),
        "list" => {
            let Some(elem_ty) = param_element_ty(ty) else {
                return Err("missing list element type".to_owned());
            };
            let ConstValue::List(items) = v else {
                return Err(format!("expected a list of `{elem_ty}`"));
            };
            let elem_ty_expr = TypeExpr {
                span: ty.span,
                kind: TypeKind::Name(elem_ty.clone()),
            };
            for item in items {
                validate_param_value(&elem_ty_expr, item, None, None, false)?;
            }
            return Ok(());
        }
        // 列挙型 / ファイル注釈 / その他の制約は emit・server 側の検証に委ねる。
        _ => matches!(v, ConstValue::Str(_)),
    };
    if ok {
        Ok(())
    } else {
        Err(format!("value does not match declared type `{base}`"))
    }
}

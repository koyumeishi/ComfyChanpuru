//! スキーマ (`SchemaSet`) の入力仕様を解決・表示するヘルパー。

use comfyc_schema::{
    ConstValue as SchemaConst, InputKind, InputSpec, SchemaSet, TypeRef as SchemaTypeRef,
};

pub(crate) fn spec_of<'a>(
    schema: &'a SchemaSet,
    class: &str,
    input: &str,
) -> Option<&'a InputSpec> {
    let ns = schema.get(class)?;
    ns.inputs_required
        .iter()
        .chain(ns.inputs_optional.iter())
        .find(|s| s.name == input)
}

/// ドット名 (`size_mode.width`) のサブ入力仕様を解決する (値補完用)。
pub(crate) fn spec_of_dotted(schema: &SchemaSet, class: &str, full: &str) -> Option<InputSpec> {
    let (head, rest) = full.split_once('.')?;
    let parent = spec_of(schema, class, head)?;
    let InputKind::Widget { spec: w, .. } = &parent.kind else {
        return None;
    };
    let segs: Vec<&str> = rest.split('.').collect();
    let kind = w.dynamic_sub_kind(&segs)?.clone();
    Some(InputSpec {
        name: full.to_owned(),
        kind,
    })
}

fn schema_type_display(ty: &SchemaTypeRef) -> String {
    match ty {
        SchemaTypeRef::Int => "int".to_owned(),
        SchemaTypeRef::Float => "float".to_owned(),
        SchemaTypeRef::Str => "str".to_owned(),
        SchemaTypeRef::Bool => "bool".to_owned(),
        SchemaTypeRef::Enum { .. } => "enum".to_owned(),
        SchemaTypeRef::RemoteCombo => "str (remote combo)".to_owned(),
        SchemaTypeRef::Any => "any".to_owned(),
    }
}

pub(crate) fn spec_detail(spec: &InputSpec, required: bool) -> String {
    let kind = match &spec.kind {
        InputKind::Socket { ty } => {
            if ty == "*" {
                "any".to_owned()
            } else {
                ty.clone()
            }
        }
        InputKind::Widget { ty, spec: w } => {
            let mut s = if w.dynamic_choices.is_some() {
                // 選択肢キーを添えて DYNAMICCOMBO であることを示す。
                let keys: Vec<String> = w
                    .options
                    .as_ref()
                    .map(|opts| opts.iter().map(const_display).collect())
                    .unwrap_or_default();
                if keys.is_empty() {
                    "dynamic combo".to_owned()
                } else {
                    format!("dynamic combo ({})", keys.join(" | "))
                }
            } else {
                schema_type_display(ty)
            };
            if let Some(def) = &w.default {
                s.push_str(&format!(" = {}", const_display(def)));
            }
            if let Some(range) = &w.range {
                let lo = range.min.as_ref().map(const_display).unwrap_or_default();
                let hi = range.max.as_ref().map(const_display).unwrap_or_default();
                s.push_str(&format!(" <{lo}..={hi}>"));
            }
            s
        }
        InputKind::Hidden => "hidden".to_owned(),
    };
    if required {
        format!("{kind} · required")
    } else {
        format!("{kind} · optional")
    }
}

pub(crate) fn const_display(v: &SchemaConst) -> String {
    match v {
        SchemaConst::Int(n) => n.to_string(),
        SchemaConst::Float(f) => {
            if f.fract() == 0.0 && f.is_finite() {
                format!("{f:.1}")
            } else {
                format!("{f}")
            }
        }
        SchemaConst::Str(s) => format!("\"{s}\""),
        SchemaConst::Bool(b) => b.to_string(),
        SchemaConst::List(items) => {
            let parts: Vec<String> = items.iter().map(const_display).collect();
            format!("[{}]", parts.join(", "))
        }
    }
}

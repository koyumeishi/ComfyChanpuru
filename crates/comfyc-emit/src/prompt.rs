use super::*;
use serde_json::{json, Map};

/// グラフを API 形式 prompt JSON に変換する。
/// ノードはトポロジカル順に挿入される (順序に意味はないが差分を見やすくする)。
pub fn to_prompt_json(graph: &Graph) -> Result<Value, EmitError> {
    to_prompt_json_with_schema(graph, None)
}

/// [`to_prompt_json`] + スキーマによる bool-enum 変換。
///
/// 定数リテラルは lowering で on/off 文字列へ変換されるが、param の既定値は
/// `Param` の宣言値 (bool) のままここへ来るため、使用先 widget の
/// `bool_map` を見て文字列へ変換する (08-generate-widgets.md §3)。
/// スキーマが無い / クラスが不明な場合は従来通り値をそのまま出す。
pub fn to_prompt_json_with_schema(
    graph: &Graph,
    schema: Option<&SchemaSet>,
) -> Result<Value, EmitError> {
    let order = topological_order(graph)?;
    let mut root = Map::new();
    for idx in order {
        let node = &graph.nodes[idx];
        let bool_map = |input: &str| -> Option<comfyc_schema::BoolMap> {
            let ns = schema?.get(&node.class)?;
            let spec = ns
                .inputs_required
                .iter()
                .chain(ns.inputs_optional.iter())
                .find(|s| s.name == input)?;
            match &spec.kind {
                InputKind::Widget { spec: ws, .. } => ws.bool_map.clone(),
                _ => None,
            }
        };
        let mut inputs = Map::new();
        for (name, value) in &node.inputs {
            match value {
                InputValue::Const(v) => {
                    inputs.insert(name.clone(), const_for_prompt(v, bool_map(name).as_ref()));
                }
                InputValue::Link { node: target, slot } => {
                    inputs.insert(name.clone(), json!([target, slot]));
                }
                InputValue::Param { index, format } => {
                    if let Some(default) = graph.param_default(*index) {
                        // color param の使用箇所の `.to_str(fmt = ...)` / `.to_int(fmt = ...)`
                        // は既定値をその形式へ変換する (widget 側の自動変換ではない)。
                        let converted;
                        let v = match (format, default) {
                            (Some(f), ConstValue::Str(s)) if f.starts_with("int:") => {
                                converted = comfyc_graph::format_color_int_value(s, f)
                                    .map(ConstValue::Int)
                                    .unwrap_or_else(|| default.clone());
                                &converted
                            }
                            (Some(f), ConstValue::Str(s)) => {
                                converted = format_color_value(s, f)
                                    .map(ConstValue::Str)
                                    .unwrap_or_else(|| default.clone());
                                &converted
                            }
                            _ => default,
                        };
                        inputs.insert(name.clone(), const_for_prompt(v, bool_map(name).as_ref()));
                    }
                }
                InputValue::Defaulted => {}
            }
        }
        // DYNAMICCOMBO: 選択中の選択肢の必須サブ入力が欠落しているとサーバ検証で
        // 弾かれるため、既定値を持つサブ入力はドットキーで補完する
        // (フロントエンドが常に全ウィジェット値を送る挙動に合わせる)。
        if let Some(ns) = schema.and_then(|s| s.get(&node.class)) {
            fill_dynamic_defaults(ns, &mut inputs);
        }
        let entry = json!({
            "class_type": node.class,
            "inputs": inputs,
            "_meta": { "title": node.class },
        });
        root.insert(node.id.clone(), entry);
    }
    Ok(Value::Object(root))
}

/// DYNAMICCOMBO 親入力について、選択中の選択肢のサブ入力のうち
/// 既定値を持つものをドットキーで補完する (入れ子も再帰)。
fn fill_dynamic_defaults(node_schema: &NodeSchema, inputs: &mut Map<String, Value>) {
    for spec in node_schema
        .inputs_required
        .iter()
        .chain(node_schema.inputs_optional.iter())
    {
        if let InputKind::Widget { spec: w, .. } = &spec.kind {
            if w.dynamic_choices.is_some() {
                fill_dyn_level(w, &spec.name.clone(), inputs);
            }
            if let Some(tpl) = &w.dynamic_group {
                fill_group_defaults(&spec.name.clone(), tpl, inputs);
            }
        }
    }
}

fn fill_dyn_level(w: &WidgetSpec, prefix: &str, inputs: &mut Map<String, Value>) {
    let Some(key) = inputs
        .get(prefix)
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return;
    };
    let Some(choice) = w.dynamic_choice(&key).cloned() else {
        return;
    };
    for sub in &choice.inputs {
        if let InputKind::Widget { ty: sty, spec: sw } = &sub.kind {
            if sw.autogrow.is_some() {
                continue;
            }
            let full = format!("{prefix}.{}", sub.name);
            if !inputs.contains_key(&full) && sw.default.is_some() {
                inputs.insert(full.clone(), schema_default_or_zero(sty, sw));
            }
            if sw.dynamic_choices.is_some() {
                fill_dyn_level(sw, &full, inputs);
            }
        }
    }
}

/// DYNAMICGROUP: 提示された各行について、既定値を持つ必須/任意フィールドの
/// 欠落を既定値で補完する (サーバはグループの既定値を注入しない)。
fn fill_group_defaults(
    prefix: &str,
    tpl: &comfyc_schema::DynamicGroupTemplate,
    inputs: &mut Map<String, Value>,
) {
    let dotted_prefix = format!("{prefix}.");
    let mut rows: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
    for k in inputs.keys() {
        if let Some(rest) = k.strip_prefix(&dotted_prefix) {
            if let Some(idx) = rest.split('.').next() {
                if let Ok(n) = idx.parse::<u32>() {
                    rows.insert(n);
                }
            }
        }
    }
    for idx in rows {
        for f in &tpl.fields {
            if let InputKind::Widget { ty: sty, spec: sw } = &f.kind {
                let full = format!("{prefix}.{idx}.{}", f.name);
                if !inputs.contains_key(&full) && sw.default.is_some() {
                    inputs.insert(full, schema_default_or_zero(sty, sw));
                }
            }
        }
    }
}


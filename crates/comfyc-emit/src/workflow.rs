use super::*;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// グラフを UI 形式 workflow.json に変換する (03 §3)。
///
/// - 整数 id をトポロジカル順に振る (1..=n)
/// - `widgets_values` はスキーマの `input_order` のうち widget 入力のみを
///   宣言順に並べ、`Defaulted` / リンク / Param の場合はスキーマ既定値
///   (無ければ型のゼロ値) を入れる
/// - `control_after_generate` な INT widget の直後に `"randomize"` を入れる
///   (API 形式には出さない。実 workflow.json との突き合わせはブロッカーA)
/// - bool-enum 吸収済み widget (`bool_map`) は `"enable"`/`"disable"` 等の
///   文字列として出す
/// - `pos` は深さ (x) × 深さ内順序 (y) の自動レイアウト、`size` は固定
///
/// 未検証事項 (実サーバ突き合わせで確認予定 — docs/en/agent/research/object-info-schema.md §8):
/// widgets_values の正確な順序と `"randomize"` の扱い、リンク付き widget の表現。
pub fn to_workflow_json(graph: &Graph, schema: &SchemaSet) -> Result<Value, EmitError> {
    to_workflow_json_with_source(graph, schema, None)
}

/// [`to_workflow_json`] + コンパイル前ソースの同梱 (03 §3.3)。
///
/// ソースは (1) フロントエンド専用 `Note` ノード (`isVirtualNode` のため prompt 変換で
/// 除外され実行に影響しない。GUI 上で目視・編集できる) と (2) `extra.comfyc.source`
/// の2か所に入る。`None` (または空のソース) では従来出力と同一になる。
pub fn to_workflow_json_with_source(
    graph: &Graph,
    schema: &SchemaSet,
    source: Option<SourceEmbed<'_>>,
) -> Result<Value, EmitError> {
    let order = topological_order(graph)?;

    // 整数 id (トポロジカル順 1..) と深さ (レイアウト x 用)
    let mut int_id: HashMap<&str, i64> = HashMap::new();
    let mut depth: HashMap<&str, usize> = HashMap::new();
    for (pos, &idx) in order.iter().enumerate() {
        let node = &graph.nodes[idx];
        int_id.insert(node.id.as_str(), pos as i64 + 1);
        let mut d = 0usize;
        for value in node.inputs.values() {
            if let InputValue::Link { node: src, .. } = value {
                if let Some(&sd) = depth.get(src.as_str()) {
                    d = d.max(sd + 1);
                }
            }
        }
        depth.insert(node.id.as_str(), d);
    }

    struct LinkRec {
        id: i64,
        src: String,
        src_slot: u32,
        dst: String,
        dst_slot: usize,
        ty: String,
    }
    let mut links: Vec<LinkRec> = Vec::new();
    let mut out_links: HashMap<(String, u32), Vec<i64>> = HashMap::new();
    let mut nodes_json: Vec<Value> = Vec::with_capacity(order.len());
    let mut y_counter: HashMap<usize, usize> = HashMap::new();

    for &idx in &order {
        let node = &graph.nodes[idx];
        let node_schema = schema
            .get(&node.class)
            .ok_or_else(|| EmitError::UnknownClass(node.class.clone()))?;
        let specs: HashMap<&str, &comfyc_schema::InputSpec> = node_schema
            .inputs_required
            .iter()
            .chain(node_schema.inputs_optional.iter())
            .map(|s| (s.name.as_str(), s))
            .collect();

        // グラフ中の全入力がスキーマに存在するか (hidden は含まれないので弾かれる)
        // autogrow 展開名 (`images.image0` 等) は親入力名で許容する。
        for name in node.inputs.keys() {
            if specs.contains_key(name.as_str()) {
                continue;
            }
            let autogrow_ok = specs.values().any(|spec| {
                spec.autogrow_template().is_some_and(|tpl| {
                    let Some(suffix) = name.strip_prefix(&format!("{}.", spec.name)) else {
                        return false;
                    };
                    tpl.names.iter().any(|n| n == suffix)
                        || (!tpl.prefix.is_empty() && suffix.starts_with(&tpl.prefix))
                })
            });
            if !autogrow_ok
                && !dynamiccombo_expanded_ok(&specs, name)
                && !dynamicgroup_expanded_ok(&specs, name)
            {
                return Err(EmitError::UnknownInput {
                    node: node.id.clone(),
                    input: name.clone(),
                });
            }
        }

        // リンク入力の順序: input_order 優先、残りは名前順 (BTreeMap 順)
        let mut link_names: Vec<String> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for name in &node_schema.input_order {
            if matches!(node.inputs.get(name), Some(InputValue::Link { .. }))
                && seen.insert(name.as_str())
            {
                link_names.push(name.clone());
            }
        }
        for (name, value) in &node.inputs {
            if matches!(value, InputValue::Link { .. }) && seen.insert(name.as_str()) {
                link_names.push(name.clone());
            }
        }

        let mut inputs_json: Vec<Value> = Vec::new();
        for (slot, name) in link_names.iter().enumerate() {
            let InputValue::Link {
                node: src,
                slot: src_slot,
            } = &node.inputs[name]
            else {
                unreachable!("link_names only contains links")
            };
            let link_id = links.len() as i64 + 1;
            let ty = match spec_for_expanded(&specs, name) {
                Some(spec) => link_type(schema, graph, spec, src, *src_slot),
                None => "*".to_owned(),
            };
            out_links
                .entry((src.clone(), *src_slot))
                .or_default()
                .push(link_id);
            links.push(LinkRec {
                id: link_id,
                src: src.clone(),
                src_slot: *src_slot,
                dst: node.id.clone(),
                dst_slot: slot,
                ty: ty.clone(),
            });
            inputs_json.push(json!({
                "name": name,
                "type": ty,
                "link": link_id,
            }));
        }

        // widgets_values: input_order の widget 入力のみ宣言順に。
        // input_order に載らない widget があれば宣言順で後ろに追加する。
        let mut widgets: Vec<Value> = Vec::new();
        let mut widget_seen: HashSet<&str> = HashSet::new();
        let push_widget =
            |spec: &WidgetSpec, ty: &TypeRef, name: &str, widgets: &mut Vec<Value>| {
                widgets.push(dynamic_widget_value(graph, node, spec, ty, name));
                if spec.control_after_generate {
                    widgets.push(json!("randomize"));
                }
                // DYNAMICCOMBO は親キーの直後に選択中サブ入力の値が続く。
                if spec.dynamic_choices.is_some() {
                    push_dynamic_sub_widgets(graph, node, spec, name, widgets);
                }
            };
        for name in &node_schema.input_order {
            if !widget_seen.insert(name.as_str()) {
                continue;
            }
            if let Some(input) = specs.get(name.as_str()) {
                if let InputKind::Widget { ty, spec } = &input.kind {
                    // autogrow / dynamic group は widgets_values に含まれない
                    // (行フィールドは展開名で出る)
                    if spec.autogrow.is_some() || spec.dynamic_group.is_some() {
                        continue;
                    }
                    push_widget(spec, ty, name, &mut widgets);
                }
            }
        }
        for input in node_schema
            .inputs_required
            .iter()
            .chain(node_schema.inputs_optional.iter())
        {
            if widget_seen.insert(input.name.as_str()) {
                if let InputKind::Widget { ty, spec } = &input.kind {
                    if spec.autogrow.is_some() || spec.dynamic_group.is_some() {
                        continue;
                    }
                    push_widget(spec, ty, &input.name, &mut widgets);
                }
            }
        }

        let d = depth[node.id.as_str()];
        let y = {
            let e = y_counter.entry(d).or_insert(0);
            let v = *e;
            *e += 1;
            v
        };

        nodes_json.push(json!({
            "id": int_id[node.id.as_str()],
            "type": node.class,
            "pos": [d as i64 * 360, y as i64 * 300],
            "size": [315, 262],
            "flags": {},
            "order": int_id[node.id.as_str()] - 1,
            "mode": 0,
            "inputs": inputs_json,
            "outputs": [], // 後段で links を埋める
            "properties": { "Node name for S&R": node.class },
            "widgets_values": widgets,
        }));
    }

    // outputs の links を埋める (リンクは後段ノードで作られるため2段)
    for node_json in &mut nodes_json {
        let class = node_json["type"].as_str().expect("type");
        let node_schema = schema.get(class).expect("validated above");
        let node_id = graph
            .nodes
            .iter()
            .find(|n| int_id[n.id.as_str()] == node_json["id"].as_i64().unwrap_or(-1))
            .expect("node exists")
            .id
            .clone();
        let mut outputs = Vec::new();
        for slot in 0..node_schema.outputs.len() {
            let ty = &node_schema.outputs[slot];
            let name = node_schema.output_names.get(slot).unwrap_or(ty);
            let slot_links = out_links
                .get(&(node_id.clone(), slot as u32))
                .cloned()
                .unwrap_or_default();
            outputs.push(json!({
                "name": name,
                "type": ty,
                "links": slot_links,
                "slot_index": slot,
            }));
        }
        node_json["outputs"] = Value::Array(outputs);
    }

    let links_json: Vec<Value> = links
        .iter()
        .map(|l| {
            json!([
                l.id,
                int_id[l.src.as_str()],
                l.src_slot,
                int_id[l.dst.as_str()],
                l.dst_slot,
                l.ty,
            ])
        })
        .collect();

    // ソース同梱: フロントエンド専用 Note ノード + extra.comfyc.source (03 §3.3)。
    // Note はスキーマに無いため、outputs 補完ループ (schema 引き) の後で追加する。
    let embed_json = source
        .filter(|s| s.is_active())
        .map(|s| s.to_json(&schema.fingerprint()));
    let mut last_node_id = order.len() as i64;
    let extra = match &embed_json {
        Some(embed) => {
            nodes_json.push(source_note_node(embed, order.len()));
            last_node_id += 1;
            json!({ "comfyc": { "source": embed } })
        }
        None => json!({}),
    };

    Ok(json!({
        "last_node_id": last_node_id,
        "last_link_id": links.len(),
        "nodes": nodes_json,
        "links": links_json,
        "groups": [],
        "config": {},
        "extra": extra,
        "version": 0.4,
    }))
}

/// 同梱ソースを表示する `Note` ノード (フロントエンド専用・実行には影響しない)。
///
/// - `type: "Note"` はフロントエンド登録ノードで `isVirtualNode` のため、
///   prompt API 変換時に除外される (サーバの object_info には存在しない)。
/// - ウィジェット値がソース全文。GUI で編集・削除されても `extra.comfyc.source`
///   が残る二重化にし、`properties.comfyc_source` には全文を含めずメタ情報だけを載せる。
fn source_note_node(embed: &Value, graph_node_count: usize) -> Value {
    let text = embed["text"].as_str().unwrap_or("");
    let lines = text.lines().count() as i64;
    let height = (lines * 20 + 80).clamp(220, 640);
    let mut meta = embed.clone();
    if let Some(obj) = meta.as_object_mut() {
        obj.remove("text");
    }
    let filename = embed["filename"].as_str().unwrap_or("workflow.chanpuru");
    json!({
        "id": graph_node_count as i64 + 1,
        "type": "Note",
        "title": format!("ComfyChanpuru source: {filename}"),
        "pos": [-460, 0],
        "size": [400, height],
        "flags": {},
        "order": graph_node_count as i64,
        "mode": 0,
        "inputs": [],
        "outputs": [],
        "properties": { "comfyc_source": meta },
        "widgets_values": [text],
    })
}

/// 入力名から spec を引く。autogrow 展開名 (`images.image0` 等) は親 spec を返す。
fn spec_for_expanded<'a>(
    specs: &std::collections::HashMap<&str, &'a comfyc_schema::InputSpec>,
    name: &str,
) -> Option<&'a comfyc_schema::InputSpec> {
    if let Some(s) = specs.get(name) {
        return Some(s);
    }
    let autogrow_parent = specs
        .values()
        .find(|spec| {
            spec.autogrow_template().is_some_and(|tpl| {
                name.strip_prefix(&format!("{}.", spec.name))
                    .is_some_and(|suffix| {
                        tpl.names.iter().any(|n| n == suffix)
                            || (!tpl.prefix.is_empty() && suffix.starts_with(&tpl.prefix))
                    })
            })
        })
        .copied();
    if autogrow_parent.is_some() {
        return autogrow_parent;
    }
    // DYNAMICCOMBO サブ入力名 (`size_mode.width`、autogrow 子の展開を含む) は親 spec。
    let (head, _) = name.split_once('.')?;
    let parent = specs.get(head).copied()?;
    match &parent.kind {
        InputKind::Widget { spec: w, .. }
            if w.dynamic_choices.is_some() || w.dynamic_group.is_some() =>
        {
            Some(parent)
        }
        _ => None,
    }
}

/// ドット名が DYNAMICCOMBO のサブ入力 (autogrow 子の展開名を含む) か。
fn dynamiccombo_expanded_ok(
    specs: &std::collections::HashMap<&str, &comfyc_schema::InputSpec>,
    name: &str,
) -> bool {
    let Some((head, rest)) = name.split_once('.') else {
        return false;
    };
    let Some(parent) = specs.get(head) else {
        return false;
    };
    let InputKind::Widget { spec: w, .. } = &parent.kind else {
        return false;
    };
    if w.dynamic_choices.is_none() {
        return false;
    }
    let segs: Vec<&str> = rest.split('.').collect();
    if w.dynamic_sub_kind(&segs).is_some() {
        return true;
    }
    // autogrow 子: プレフィックスまでが autogrow で、末尾1セグメントが展開名。
    for i in 1..segs.len() {
        if let Some(InputKind::Widget { spec: sw, .. }) = w.dynamic_sub_kind(&segs[..i]) {
            if let Some(tpl) = &sw.autogrow {
                let suffix = segs[i];
                if tpl.names.iter().any(|n| n == suffix)
                    || (!tpl.prefix.is_empty() && suffix.starts_with(&tpl.prefix))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// ドット名が DYNAMICGROUP の行フィールド (`loras.0.strength`) か。
fn dynamicgroup_expanded_ok(
    specs: &std::collections::HashMap<&str, &comfyc_schema::InputSpec>,
    name: &str,
) -> bool {
    let Some((head, rest)) = name.split_once('.') else {
        return false;
    };
    let Some(parent) = specs.get(head) else {
        return false;
    };
    let InputKind::Widget { spec: w, .. } = &parent.kind else {
        return false;
    };
    let Some(tpl) = &w.dynamic_group else {
        return false;
    };
    let segs: Vec<&str> = rest.split('.').collect();
    segs.len() == 2
        && !segs[0].is_empty()
        && segs[0].chars().all(|c| c.is_ascii_digit())
        && tpl.fields.iter().any(|f| f.name == segs[1])
}

/// widget 1 スロット分の値をグラフ入力から解決する (欠落時はスキーマ既定値)。
fn dynamic_widget_value(
    graph: &Graph,
    node: &comfyc_graph::Node,
    spec: &WidgetSpec,
    ty: &TypeRef,
    name: &str,
) -> Value {
    match node.inputs.get(name) {
        Some(InputValue::Const(v)) => graph_const_to_widget(v, spec),
        Some(InputValue::Link { .. }) => schema_default_or_zero(ty, spec),
        Some(InputValue::Param { index, format }) => match graph.param_default(*index) {
            Some(ConstValue::Str(s))
                if format.as_deref().is_some_and(|f| f.starts_with("int:")) =>
            {
                match format
                    .as_deref()
                    .and_then(|f| comfyc_graph::format_color_int_value(s, f))
                {
                    Some(n) => graph_const_to_widget(&ConstValue::Int(n), spec),
                    None => graph_const_to_widget(
                        graph.param_default(*index).expect("checked above"),
                        spec,
                    ),
                }
            }
            Some(v) => graph_const_to_widget(v, spec),
            None => schema_default_or_zero(ty, spec),
        },
        Some(InputValue::Defaulted) | None => schema_default_or_zero(ty, spec),
    }
}

/// DYNAMICCOMBO の選択中サブ入力の widget 値を、親キーの直後に積む。
/// 順序はフロントエンドのシリアライズ規則 (親キー → 子の値) に合わせる。
fn push_dynamic_sub_widgets(
    graph: &Graph,
    node: &comfyc_graph::Node,
    w: &WidgetSpec,
    prefix: &str,
    widgets: &mut Vec<Value>,
) {
    let key: Option<String> = match node.inputs.get(prefix) {
        Some(InputValue::Const(ConstValue::Str(s))) => Some(s.clone()),
        Some(InputValue::Param { index, .. }) => match graph.param_default(*index) {
            Some(ConstValue::Str(s)) => Some(s.clone()),
            _ => None,
        },
        _ => None,
    }
    .or_else(|| match &w.default {
        Some(SchemaConst::Str(s)) => Some(s.clone()),
        _ => None,
    })
    .or_else(|| {
        w.dynamic_choices
            .as_ref()
            .and_then(|cs| cs.first())
            .map(|c| c.key.clone())
    });
    let Some(key) = key else { return };
    let Some(choice) = w.dynamic_choice(&key) else {
        return;
    };
    for sub in &choice.inputs {
        if let InputKind::Widget { ty: sty, spec: sw } = &sub.kind {
            if sw.autogrow.is_some() {
                continue;
            }
            let full = format!("{prefix}.{}", sub.name);
            widgets.push(dynamic_widget_value(graph, node, sw, sty, &full));
            if sw.control_after_generate {
                widgets.push(json!("randomize"));
            }
            if sw.dynamic_choices.is_some() {
                push_dynamic_sub_widgets(graph, node, sw, &full, widgets);
            }
        }
    }
}

fn link_type(
    schema: &SchemaSet,
    graph: &Graph,
    dst_spec: &comfyc_schema::InputSpec,
    src: &str,
    src_slot: u32,
) -> String {
    // 宛先がソケット宣言ならその型を優先する。
    if let InputKind::Socket { ty } = &dst_spec.kind {
        return ty.clone();
    }
    // widget へのリンクは接続元の出力型を使う。
    if let Some(src_node) = graph.node(src) {
        if let Some(src_schema) = schema.get(&src_node.class) {
            if let Some(ty) = src_schema.outputs.get(src_slot as usize) {
                return ty.clone();
            }
        }
    }
    "*".to_owned()
}

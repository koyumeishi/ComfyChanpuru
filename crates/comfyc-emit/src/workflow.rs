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
    // `@subgraph` 宣言の名前 (境界 subgraph 定義の name 用)。同梱が無ければ汎用名。
    let decl_name = source
        .as_ref()
        .map(|s| s.graph)
        .unwrap_or("subgraph")
        .to_owned();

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
    // subgraph 化時の widget プロキシ: param index → (内部ノード int id, 入力名, 型)。
    // 最初に param を受けた widget 入力を 1 つ選ぶ (ComfyUI の proxyWidgets と同じ形)。
    let mut param_widget: Vec<Option<(i64, String, String)>> = vec![None; graph.params.len()];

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

        // subgraph 化に備えて param → widget 入力の対応を記録する。
        for (name, value) in &node.inputs {
            let InputValue::Param { index, .. } = value else {
                continue;
            };
            let idx = *index as usize;
            if idx >= param_widget.len() || param_widget[idx].is_some() {
                continue;
            }
            if let Some(spec) = spec_for_expanded(&specs, name) {
                if let InputKind::Widget { ty, .. } = &spec.kind {
                    param_widget[idx] = Some((
                        int_id[node.id.as_str()],
                        name.clone(),
                        widget_socket_type(ty),
                    ));
                }
            }
        }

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

    if graph.return_outputs.is_empty() {
        return Ok(json!({
            "last_node_id": last_node_id,
            "last_link_id": links.len(),
            "nodes": nodes_json,
            "links": links_json,
            "groups": [],
            "config": {},
            "extra": extra,
            "version": 0.4,
        }));
    }

    // `@subgraph` 宣言 (issue #33): Run 完結形でない graph を UI 形式の
    // subgraph 定義 (`definitions.subgraphs`) として出力する。境界
    // outputNode (-20) に戻り値のノード出力を接続し、graph param は
    // proxyWidgets で外側のノードに入力として露出する。
    // ComfyUI の GUI ではこの 1 ノードが subgraph として扱われ、他の
    // workflow へコピーして出力を配線できる。
    let sg_id = deterministic_uuid(&decl_name);
    let max_depth = depth.values().copied().max().unwrap_or(0);

    // 境界 outputNode へのリンク (id は内部リンクの続きから)。
    let mut boundary_links: Vec<Value> = Vec::new();
    let mut boundary_outputs: Vec<Value> = Vec::new();
    let mut outer_outputs: Vec<Value> = Vec::new();
    for (i, (node, slot)) in graph.return_outputs.iter().enumerate() {
        let src_class = graph
            .node(node)
            .map(|n| n.class.clone())
            .ok_or_else(|| EmitError::UnknownClass(node.clone()))?;
        let Some(src_schema) = schema.get(&src_class) else {
            return Err(EmitError::UnknownClass(src_class));
        };
        let ty = src_schema
            .outputs
            .get(*slot as usize)
            .cloned()
            .unwrap_or_else(|| "*".to_owned());
        let out_name = src_schema
            .output_names
            .get(*slot as usize)
            .cloned()
            .unwrap_or_else(|| ty.clone());
        let link_id = (links.len() + i + 1) as i64;
        boundary_links.push(json!({
            "id": link_id,
            "origin_id": int_id[node.as_str()],
            "origin_slot": slot,
            "target_id": -20,
            "target_slot": i,
            "type": ty,
        }));
        boundary_outputs.push(json!({
            "id": format!("{sg_id}-out{i}"),
            "name": format!("{ty}{i}"),
            "type": ty,
            "linkIds": [link_id],
            "localized_name": format!("{ty}{i}"),
            "label": node,
            "pos": [(max_depth as i64 + 1) * 360 + 40, i as i64 * 100],
        }));
        outer_outputs.push(json!({
            "name": out_name,
            "localized_name": out_name,
            "type": ty,
            "links": [],
        }));
    }

    // param → widget プロキシ (ComfyUI の proxyWidgets 形式:
    // ["<内部ノード id>", "<widget 入力名>"])。
    let mut proxy_widgets: Vec<Value> = Vec::new();
    let mut outer_inputs: Vec<Value> = Vec::new();
    for (i, p) in graph.params.iter().enumerate() {
        let Some((inner_id, input_name, ty)) = &param_widget[i] else {
            continue;
        };
        proxy_widgets.push(json!([inner_id.to_string(), input_name]));
        outer_inputs.push(json!({
            "label": p.name,
            "localized_name": input_name,
            "name": input_name,
            "type": ty,
            "widget": { "name": input_name },
            "link": null,
        }));
    }

    // subgraph 定義内の links はオブジェクト形式 (新フロントエンドの
    // `definitions.subgraphs` 形式)。内部リンクを変換してから境界を追加する。
    let mut inner_links: Vec<Value> = links
        .iter()
        .map(|l| {
            json!({
                "id": l.id,
                "origin_id": int_id[l.src.as_str()],
                "origin_slot": l.src_slot,
                "target_id": int_id[l.dst.as_str()],
                "target_slot": l.dst_slot,
                "type": l.ty,
            })
        })
        .collect();
    inner_links.extend(boundary_links);
    let inner_link_count = links.len() + graph.return_outputs.len();
    let subgraph = json!({
        "id": sg_id,
        "version": 1,
        "state": {
            "lastGroupId": 0,
            "lastNodeId": last_node_id,
            "lastLinkId": inner_link_count,
            "lastRerouteId": 0,
        },
        "revision": 0,
        "config": {},
        "name": decl_name,
        "inputNode": { "id": -10, "bounding": [0, 0, 120, 60] },
        "outputNode": {
            "id": -20,
            "bounding": [(max_depth as i64 + 1) * 360 + 40, 0, 120, 60],
        },
        "inputs": [],
        "outputs": boundary_outputs,
        "widgets": [],
        "nodes": nodes_json,
        "groups": [],
        "links": inner_links,
        "extra": {},
        "category": "ComfyChanpuru",
        "description": "",
    });
    let instance = json!({
        "id": 1,
        "type": sg_id,
        "title": decl_name,
        "pos": [0, 0],
        "size": [350, 200],
        "flags": {},
        "order": 0,
        "mode": 0,
        "inputs": outer_inputs,
        "outputs": outer_outputs,
        "properties": { "proxyWidgets": proxy_widgets },
        "widgets_values": [],
    });
    Ok(json!({
        "revision": 0,
        "last_node_id": 1,
        "last_link_id": 0,
        "nodes": [instance],
        "links": [],
        "version": 0.4,
        "definitions": { "subgraphs": [subgraph] },
        "extra": extra,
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

/// widget の型を subgraph 境界入力のソケット型名 (ComfyUI 表記) へ変換する。
fn widget_socket_type(ty: &TypeRef) -> String {
    match ty {
        TypeRef::Int => "INT",
        TypeRef::Float => "FLOAT",
        TypeRef::Str => "STRING",
        TypeRef::Bool => "BOOLEAN",
        TypeRef::Enum { .. } | TypeRef::RemoteCombo => "COMBO",
        TypeRef::Any => "*",
    }
    .to_owned()
}

/// 宣言名から決定的な subgraph id (UUID 形式の文字列) を作る。
/// 実行には影響せず GUI の参照のみに使うため、ランダムではなく
/// コンパイル結果が決定的・差分可能なようにハッシュから導く。
fn deterministic_uuid(name: &str) -> String {
    fn fnv1a(seed: u64, bytes: &[u8]) -> u64 {
        let mut h = seed;
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x00000100000001b3);
        }
        h
    }
    let a = fnv1a(0xcbf2_9ce4_8422_2325, name.as_bytes());
    let b = fnv1a(0x9e37_79b9_7f4a_7c15, name.as_bytes());
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (a >> 32) as u32,
        (a >> 16) as u16,
        a as u16,
        (b >> 48) as u16,
        b & 0xffff_ffff_ffff
    )
}

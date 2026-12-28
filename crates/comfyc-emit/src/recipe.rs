use super::*;
use serde_json::{json, Value};
use std::collections::HashMap;

/// `pub graph <name>` 宣言の直前にある連続コメント行 (`//` / `///`) を
/// ドキュメントとして集める (recipe の `meta.description` 用、03 §4)。
///
/// 宣言までの間にある属性行 (`@...`) は読み飛ばす。空行やコード行で
/// 連続が途切れたらそこで打ち切る (宣言と無関係なコメントを拾わない)。
/// 見つからなければ空文字列。
pub fn graph_doc_comment(text: &str, graph: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let decl_idx = lines.iter().position(|line| {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("pub graph") else {
            return false;
        };
        // `pub graphfoo` のような別語を弾き、直後の名前が目的のグラフかを見る。
        if !rest.starts_with(|c: char| c.is_whitespace()) {
            return false;
        }
        let name: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        name == graph
    });
    let Some(idx) = decl_idx else {
        return String::new();
    };
    let mut collected: Vec<&str> = Vec::new();
    for line in lines[..idx].iter().rev() {
        let t = line.trim();
        if t.starts_with('@') {
            continue;
        }
        let body = if let Some(b) = t.strip_prefix("///") {
            b
        } else if let Some(b) = t.strip_prefix("//") {
            b
        } else {
            break;
        };
        collected.push(body.strip_prefix(' ').unwrap_or(body).trim_end());
    }
    collected.reverse();
    collected.join("\n").trim().to_owned()
}

/// グラフを recipe.json (アプリ用: グラフ + param スキーマ) に変換する (03 §4)。
///
/// - `graph` は prompt.json と同内容 (param は宣言既定値で埋める)
/// - 各 param の使用箇所 (widget 入力) を `json_path` / `json_paths` に記録し、
///   アプリは JSON をパッチするだけで値を差し替えられる (再コンパイル不要)
/// - seed 型 param は `control: "randomize"` を付け、生成時の採番をアプリ側に委ねる
pub fn to_recipe_json(graph: &Graph, schema: &SchemaSet, name: &str) -> Result<Value, EmitError> {
    to_recipe_json_with_source(graph, schema, name, None)
}

/// [`to_recipe_json`] + コンパイル前ソースの同梱 (03 §4)。
///
/// ソースは `graph` (API 形式 prompt) には入れず、`source` フィールドと
/// `meta` の要約 (format / filename / sha256) に入れる。実行経路
/// (`apply_params` の graph パッチ) は `source` を無視するため影響しない。
pub fn to_recipe_json_with_source(
    graph: &Graph,
    schema: &SchemaSet,
    name: &str,
    source: Option<SourceEmbed<'_>>,
) -> Result<Value, EmitError> {
    let prompt = to_prompt_json_with_schema(graph, Some(schema))?;

    // bool トグル param (バリアントの `when` に現れるもの) は params へ印を付ける。
    let toggle_indices: std::collections::HashSet<u32> = graph
        .variants
        .iter()
        .flat_map(|v| v.when.iter().map(|(index, _)| *index))
        .collect();
    let params = recipe_params(graph, schema, &toggle_indices);
    let outputs = recipe_outputs(graph, schema);

    let fingerprint = schema.fingerprint();
    // 宣言直前コメントを説明文にする (同梱しない場合は空)。
    let description = source
        .as_ref()
        .filter(|s| s.is_active())
        .map(|s| graph_doc_comment(s.text, name))
        .unwrap_or_default();
    let embed_json = source
        .filter(|s| s.is_active())
        .map(|s| s.to_json(&fingerprint));
    let mut meta = json!({ "name": name, "description": description });
    if let Some(embed) = &embed_json {
        meta["source_format"] = json!(SOURCE_FORMAT);
        meta["source_filename"] = embed["filename"].clone();
        meta["source_sha256"] = embed["source_sha256"].clone();
    }

    let mut recipe = json!({
        "comfyc_version": COMFYC_VERSION,
        "schema_fingerprint": fingerprint,
        "graph": prompt,
        "params": params,
        "outputs": outputs,
        "meta": meta,
    });
    // bool トグル (`if` 条件) のバリアント。同梱があるときだけ `variants` を出す:
    // 各要素は {when: {param名: bool, ...}, graph, params, outputs} で、
    // `when` はそのバリアントが選ばれるトグル値の全組み合わせ。
    // 既定グラフ (トップレベル) は宣言既定値の組み合わせに対応する。
    if !graph.variants.is_empty() {
        let mut variant_values: Vec<Value> = Vec::new();
        for variant in &graph.variants {
            let variant_prompt = to_prompt_json_with_schema(&variant.graph, Some(schema))?;
            let mut when = serde_json::Map::new();
            for (index, value) in &variant.when {
                if let Some(param) = graph.params.iter().find(|p| p.index == *index) {
                    when.insert(param.name.clone(), json!(value));
                }
            }
            variant_values.push(json!({
                "when": when,
                "graph": variant_prompt,
                "params": recipe_params(&variant.graph, schema, &toggle_indices),
                "outputs": recipe_outputs(&variant.graph, schema),
            }));
        }
        recipe["variants"] = json!(variant_values);
    }
    if let Some(embed) = embed_json {
        recipe["source"] = embed;
    }
    Ok(recipe)
}

/// descriptor (recipe.json の後継: graph を含まない form 定義) を生成する (設計書 13 §5)。
///
/// `params` + `outputs` + `meta` のみ。`json_path` / `variants` / `graph` /
/// `source` は持たない。実行は常に `.chanpuru` を values で再 compile するため、
/// グラフやパッチ先は不要である。
pub fn to_descriptor(
    graph: &Graph,
    schema: &SchemaSet,
    name: &str,
) -> Result<Value, EmitError> {
    to_descriptor_with_source(graph, schema, name, None)
}

/// [`to_descriptor`] + 同梱ソースのメタ要約 (`meta.source_filename` 等)。
/// コンパイル前ソース本文は descriptor へは同梱しない。
pub fn to_descriptor_with_source(
    graph: &Graph,
    schema: &SchemaSet,
    name: &str,
    source: Option<SourceEmbed<'_>>,
) -> Result<Value, EmitError> {
    let params = recipe_params(
        graph,
        schema,
        &std::collections::HashSet::new(),
    );
    let params: Vec<Value> = params
        .into_iter()
        .map(|mut p| {
            if let Some(obj) = p.as_object_mut() {
                obj.remove("json_path");
                obj.remove("json_paths");
                obj.remove("toggle");
            }
            p
        })
        .collect();
    let outputs = recipe_outputs(graph, schema);
    let fingerprint = schema.fingerprint();
    let description = source
        .as_ref()
        .filter(|s| s.is_active())
        .map(|s| graph_doc_comment(s.text, name))
        .unwrap_or_default();
    let mut meta = json!({ "name": name, "description": description });
    if let Some(s) = source.filter(|s| s.is_active()) {
        meta["source_filename"] = json!(source_basename(s.filename));
        meta["source_sha256"] = json!(source_sha256(s.text));
    }
    Ok(json!({
        "comfyc_version": COMFYC_VERSION,
        "schema_fingerprint": fingerprint,
        "meta": meta,
        "params": params,
        "outputs": outputs,
    }))
}

/// recipe の `params` 配列を1グラフ分作る。
///
/// param 使用箇所 (index → [[node_id, "inputs", input_name], ...]) を集め、
/// `json_path` は prompt ルートからの完全パスとして記録する (patch が単純になる)。
/// 使用先 widget の仕様は全件集める (範囲は交差させ、tooltip 等は先頭のものを採用)。
/// widget 判定 (media 等) のためにクラス名も一緒に保持する。
/// `toggle_indices` に含まれる param には `"toggle": true` を付ける
/// (`if` 条件の bool param = 生成アプリでグラフ自体を切り替えるトグル)。
fn recipe_params(
    graph: &Graph,
    schema: &SchemaSet,
    toggle_indices: &std::collections::HashSet<u32>,
) -> Vec<Value> {
    let mut usages: HashMap<u32, Vec<Value>> = HashMap::new();
    let mut usage_records: HashMap<u32, Vec<(String, String)>> = HashMap::new();
    let mut param_specs: HashMap<u32, Vec<(&str, InputSpec)>> = HashMap::new();
    for node in &graph.nodes {
        for (input_name, value) in &node.inputs {
            if let InputValue::Param { index, .. } = value {
                usages
                    .entry(*index)
                    .or_default()
                    .push(json!([node.id, "inputs", input_name]));
                usage_records
                    .entry(*index)
                    .or_default()
                    .push((node.id.clone(), input_name.clone()));
                if let Some(spec) = recipe_spec_for(schema, &node.class, input_name) {
                    param_specs
                        .entry(*index)
                        .or_default()
                        .push((node.class.as_str(), spec));
                }
            }
        }
    }

    graph
        .params
        .iter()
        .map(|p| {
            let paths = usages.get(&p.index).cloned().unwrap_or_default();
            let first_path = paths.first().cloned().unwrap_or_else(|| json!([]));
            let mut entry = json!({
                "index": p.index,
                "name": p.name,
                "json_path": first_path,
                "json_paths": paths,
                "type": param_type_descriptor(p, param_specs.get(&p.index).map(Vec::as_slice).unwrap_or(&[])),
                "default": p.default.as_ref().map(graph_const_plain).unwrap_or(Value::Null),
            });
            if p.ty.eq_ignore_ascii_case("seed") && p.default.is_none() {
                entry["control"] = json!("randomize");
            }
            if toggle_indices.contains(&p.index) {
                entry["toggle"] = json!(true);
            }
            if let Some(variant) = param_variant_condition(
                graph,
                schema,
                usage_records
                    .get(&p.index)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
            ) {
                entry["variant"] = variant;
            }
            entry
        })
        .collect()
}

/// recipe 用に入力仕様を解決する。ドット名 (`size_mode.width`、
/// `loras.0.strength`) は DYNAMICCOMBO/DYNAMICGROUP のサブ仕様を返す。
fn recipe_spec_for(schema: &SchemaSet, class: &str, input_name: &str) -> Option<InputSpec> {
    let ns = schema.get(class)?;
    let direct = |name: &str| {
        ns.inputs_required
            .iter()
            .chain(ns.inputs_optional.iter())
            .find(|s| s.name == name)
    };
    if let Some(s) = direct(input_name) {
        return Some(s.clone());
    }
    let (head, rest) = input_name.split_once('.')?;
    let parent = direct(head)?;
    let InputKind::Widget { spec: w, .. } = &parent.kind else {
        return None;
    };
    let segs: Vec<&str> = rest.split('.').collect();
    if let Some(kind) = w.dynamic_sub_kind(&segs) {
        return Some(InputSpec {
            name: input_name.to_owned(),
            kind: kind.clone(),
        });
    }
    if let Some(tpl) = &w.dynamic_group {
        if segs.len() == 2 {
            if let Some(f) = tpl.fields.iter().find(|f| f.name == segs[1]) {
                return Some(InputSpec {
                    name: input_name.to_owned(),
                    kind: f.kind.clone(),
                });
            }
        }
    }
    None
}

/// param が DYNAMICCOMBO サブ入力としてのみ使われる場合に、親 param と
/// 適用される選択肢キーを条件として返す (`{"param": ..., "values": [...]}`)。
/// 生成フォームはこの条件でフィールドの表示を切り替える。
/// 全使用箇所が同じ親 param のサブ入力でない場合は条件を付けない (素通し)。
fn param_variant_condition(
    graph: &Graph,
    schema: &SchemaSet,
    usages: &[(String, String)],
) -> Option<Value> {
    if usages.is_empty() {
        return None;
    }
    let mut cond: Option<(String, Vec<String>)> = None;
    for (node_id, input_name) in usages {
        let (head, rest) = input_name.split_once('.')?;
        let node = graph.node(node_id)?;
        let ns = schema.get(&node.class)?;
        let parent = ns
            .inputs_required
            .iter()
            .chain(ns.inputs_optional.iter())
            .find(|s| s.name == head)?;
        let InputKind::Widget { spec: w, .. } = &parent.kind else {
            return None;
        };
        let choices = w.dynamic_choices.as_ref()?;
        let first_sub = rest.split('.').next()?;
        let values: Vec<String> = choices
            .iter()
            .filter(|c| c.inputs.iter().any(|s| s.name == first_sub))
            .map(|c| c.key.clone())
            .collect();
        if values.is_empty() {
            return None;
        }
        let pidx = match node.inputs.get(head)? {
            InputValue::Param { index, .. } => *index,
            _ => return None,
        };
        let pname = graph.params.iter().find(|p| p.index == pidx)?.name.clone();
        match &cond {
            None => cond = Some((pname, values)),
            Some((cp, cv)) => {
                if *cp != pname {
                    return None;
                }
                let mut merged = cv.clone();
                for v in values {
                    if !merged.contains(&v) {
                        merged.push(v);
                    }
                }
                cond = Some((pname, merged));
            }
        }
    }
    cond.map(|(param, values)| json!({"param": param, "values": values}))
}

/// recipe の `outputs` 配列を1グラフ分作る。
fn recipe_outputs(graph: &Graph, schema: &SchemaSet) -> Vec<Value> {
    graph
        .outputs
        .iter()
        .map(|id| {
            let ns = graph.node(id).and_then(|n| schema.get(&n.class));
            let kind = ns
                .map(node_output_kind)
                .unwrap_or_else(|| "value".to_owned());
            // 生の出力型 (例: "IMAGE" / "VIDEO" / "INT") も残し、kind の対応表に
            // 無い型でも消費側が判別できるようにする。
            let ty = ns.and_then(|s| s.outputs.first().cloned());
            let class = graph.node(id).map(|n| n.class.as_str()).unwrap_or("");
            let (sink, persistent) = if class.starts_with("Preview") {
                ("preview", false)
            } else if class.contains("Save") {
                ("save", true)
            } else {
                ("other", false)
            };
            json!({
                "node": id, "kind": kind, "type": ty, "json_id": id,
                "sink": sink, "persistent": persistent,
            })
        })
        .collect()
}

/// param の型記述子 (recipe の `type`)。
///
/// enum widget へ刺さる場合は enum 記述子になる (宣言型によらない)。
/// 数値型には使用先 widget の範囲と宣言型の絞り込みを交差させた
/// `min`/`max` (+排他上限フラグ) と `step` を載せ、アプリ側が slider を
/// 生成できるようにする。`tooltip` / `multiline` / `upload` /
/// `control_after_generate` はwidget 側の情報をそのまま伝える。
fn param_type_descriptor(param: &Param, specs: &[(&str, InputSpec)]) -> Value {
    let ty = param.ty.as_str();
    let widgets: Vec<&WidgetSpec> = specs
        .iter()
        .filter_map(|(_, s)| match &s.kind {
            InputKind::Widget { spec, .. } => Some(spec),
            _ => None,
        })
        .collect();

    let mut desc = if let Some(InputKind::Widget {
        ty: TypeRef::Enum { options },
        ..
    }) = specs.first().map(|(_, s)| &s.kind)
    {
        json!({
            "kind": "enum",
            "options": options.iter().map(schema_const_plain).collect::<Vec<_>>(),
        })
    } else {
        match ty.to_ascii_lowercase().as_str() {
            "seed" => json!({ "kind": "seed" }),
            "int" => json!({ "kind": "int" }),
            "float" => json!({ "kind": "float" }),
            "str" | "string" | "dynamicenum" => json!({
                "kind": "str",
                "multiline": widgets.iter().any(|w| w.multiline),
            }),
            "bool" => json!({ "kind": "bool" }),
            "color" => json!({ "kind": "color" }),
            "list" => {
                let mut d = json!({ "kind": "list" });
                if let Some(elem) = &param.element_ty {
                    d["element_kind"] = json!(elem);
                    // `list<color>` は要素型から決定的に色見本になる (language §7.2)。
                    if elem == "color" {
                        d["element_widget"] = json!("color");
                    }
                }
                d
            }
            other => json!({ "kind": "unknown", "type_name": other }),
        }
    };

    // 数値の範囲: widget 側 (全使用箇所で交差) と宣言側の交差。
    let kind_owned = desc
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let kind = kind_owned.as_str();
    if matches!(kind, "int" | "float" | "seed") {
        let widget_min = widgets
            .iter()
            .filter_map(|w| w.range.as_ref())
            .filter_map(|r| r.min.as_ref())
            .filter_map(|c| schema_const_plain(c).as_f64())
            .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |a: f64| a.max(v))));
        let widget_max = widgets
            .iter()
            .filter_map(|w| w.range.as_ref())
            .filter_map(|r| r.max.as_ref())
            .filter_map(|c| schema_const_plain(c).as_f64())
            .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |a: f64| a.min(v))));
        let declared_min = param
            .min
            .as_ref()
            .map(graph_const_plain)
            .and_then(|v| v.as_f64());
        let declared_max = param
            .max
            .as_ref()
            .map(graph_const_plain)
            .and_then(|v| v.as_f64());
        let eff_min = match (declared_min, widget_min) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let eff_max = match (declared_max, widget_max) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(mn) = eff_min {
            desc["min"] = number_json(mn, kind == "int");
        }
        if let Some(mx) = eff_max {
            desc["max"] = number_json(mx, kind == "int");
        }
        // 排他上限が実際に効くのは採用された上限が宣言側のときだけ。
        if param.max_exclusive && declared_max.is_some() && declared_max == eff_max {
            desc["max_exclusive"] = json!(true);
        }
        // `@ui(step = ...)` が宣言されていればそれが最優先 (issue #38)。
        if let Some(step) = param.step {
            desc["step"] = json!(step);
        } else if let Some(step) = widgets
            .iter()
            .filter_map(|w| w.range.as_ref())
            .filter_map(|r| r.step.as_ref())
            .next()
        {
            desc["step"] = schema_const_plain(step);
        }
    }

    // widget の決定 (08-generate-widgets.md §6): 名前・既定値・使用先からの
    // 推定はしない。宣言型 (kind) から決定的に写すだけにする。
    if kind == "bool" {
        desc["widget"] = json!("checkbox");
        // on/off は全使用先が同一 bool-enum のときだけ載せる
        // (BOOLEAN widget と混在すると prompt の値形式が両立しないため)。
        let mut maps = widgets.iter().filter_map(|w| w.bool_map.as_ref());
        if let Some(first) = maps.next() {
            if !widgets.iter().any(|w| w.bool_map.is_none()) && maps.all(|m| m == first) {
                desc["on"] = json!(first.on);
                desc["off"] = json!(first.off);
            }
        }
    } else if kind == "list" {
        desc["widget"] = json!("list");
    } else if kind == "color" {
        desc["widget"] = json!("color");
        desc["format"] = json!(param.format.as_deref().unwrap_or("hex"));
    } else if kind == "enum" {
        desc["widget"] = json!("select");
    } else if kind == "str" {
        desc["widget"] = json!("text");
    } else if matches!(kind, "int" | "float") {
        desc["widget"] = json!(if desc.get("min").is_some() && desc.get("max").is_some() {
            "slider"
        } else {
            "number"
        });
    } else if kind == "seed" {
        desc["widget"] = json!("seed");
    }

    // 明示 widget.* 型 (param.widget) があれば宣言型からの写像を上書きする。
    if let Some(w) = param.widget.as_deref() {
        apply_explicit_widget(&mut desc, w, &widgets, param.format.as_deref(), param);
    }

    if let Some(tooltip) = widgets
        .iter()
        .filter_map(|w| w.tooltip.as_deref())
        .find(|t| !t.trim().is_empty())
    {
        desc["tooltip"] = json!(tooltip);
    }
    if widgets.iter().any(|w| w.control_after_generate) {
        desc["control_after_generate"] = json!(true);
    }
    desc
}

/// `@ui(...)` ヒントから合成された種別 (`param.widget`) を descriptor に反映する。
/// 宣言がそのままコントロール種別を決める (推定はどこにも無い)。
/// 種別名は lower の `ui_widget_kind` が正規化済み。
fn apply_explicit_widget(
    desc: &mut Value,
    widget: &str,
    widgets: &[&WidgetSpec],
    color_format: Option<&str>,
    param: &Param,
) {
    let remove_media = |desc: &mut Value| {
        if let Some(obj) = desc.as_object_mut() {
            obj.remove("media");
        }
    };
    match widget {
        "checkbox" | "toggle" => {
            desc["widget"] = json!(widget);
            // on/off は全使用先が同一 bool-enum のときだけ (推定時と同じ規則)。
            let mut maps = widgets.iter().filter_map(|w| w.bool_map.as_ref());
            if let Some(first) = maps.next() {
                if !widgets.iter().any(|w| w.bool_map.is_none()) && maps.all(|m| m == first) {
                    desc["on"] = json!(first.on);
                    desc["off"] = json!(first.off);
                }
            }
        }
        "color" => {
            desc["widget"] = json!("color");
            desc["format"] = json!(color_format.unwrap_or("hex"));
            remove_media(desc);
        }
        "image" | "audio" | "video" | "file" => {
            desc["widget"] = json!("file");
            desc["media"] = json!(widget);
        }
        "image_list" | "audio_list" | "video_list" | "file_list" => {
            desc["widget"] = json!("list");
            desc["element_widget"] = json!("file");
            desc["media"] = json!(widget.strip_suffix("_list").unwrap_or(widget));
        }
        "color_chart" => {
            desc["widget"] = json!("list");
            desc["element_widget"] = json!("color");
            remove_media(desc);
        }
        "select" => {
            desc["widget"] = json!("select");
            remove_media(desc);
        }
        "slider" => desc["widget"] = json!("slider"),
        "number" => desc["widget"] = json!("number"),
        "text" => {
            desc["widget"] = json!("text");
            remove_media(desc);
        }
        "textarea" => {
            desc["widget"] = json!("textarea");
            desc["multiline"] = json!(true);
            remove_media(desc);
        }
        "commentable_textarea" => {
            desc["widget"] = json!("commentable_textarea");
            desc["multiline"] = json!(true);
            remove_media(desc);
        }
        "radio" => {
            desc["widget"] = json!("radio");
            remove_media(desc);
        }
        "tags" => {
            desc["widget"] = json!("tags");
            remove_media(desc);
        }
        // ユーザー定義ウィジェット (10-custom-widgets.md §3/§7):
        // kind・範囲・on/off・format 等は宣言型からの写像のまま残し、
        // plugin/options だけを足す。値は宣言型のままなので prompt への
        // 符号化 (apply_params) は従来通り kind で行われる。
        "custom" => {
            desc["widget"] = json!("custom");
            remove_media(desc);
            if let Some(cw) = &param.custom_widget {
                desc["plugin"] = json!(cw.plugin);
                desc["options"] = cw.options.clone();
            }
        }
        "list" => desc["widget"] = json!("list"),
        _ => {}
    }
}

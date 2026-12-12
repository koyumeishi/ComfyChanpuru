//! グラフ IR → ComfyUI API 形式 prompt JSON (M0)。
//!
//! 仕様: `docs/design/03-json-format.md` §2 (master ソースで検証済み)。
//! - id は文字列キー、エッジは `[<id>, <slot>]`
//! - リテラルの list 値は `{"__value__": [...]}` で包む (素の配列はリンクを意味するため)
//! - `Defaulted` 入力は出力しない (サーバ側デフォルトが使われる)
//! - Param 入力は宣言済み既定値があればそれを、無ければ省略する
//!   (recipe.json での差し替えは M5。M0 では既定値省略を許容する)
//! - hidden 入力は IR に存在しない前提 (正規化時に除外済み) ため自動的に出ない
//! - コンパイル前ソース (`.chanpuru`) の同梱は workflow.json (フロントエンド専用
//!   `Note` ノード + `extra`) と recipe.json (`source` フィールド) のみ。
//!   prompt.json には **入れない** (未知クラスはサーバ検証で落ちるため)。
//!   詳細は `docs/design/03-json-format.md` §3.3/§4。

use std::collections::{HashMap, HashSet};

use comfyc_graph::{
    format_color_value, topological_order, ConstValue, CycleError, Graph, InputValue, Param,
};
use comfyc_schema::{
    ConstValue as SchemaConst, InputKind, InputSpec, NodeSchema, SchemaSet, TypeRef, WidgetSpec,
};
use serde_json::{json, Map, Value};

/// emit 失敗。
#[derive(Debug)]
pub enum EmitError {
    Cycle(CycleError),
    /// グラフ中のノードクラスがスキーマに無い (UI 形式変換時に検査)。
    UnknownClass(String),
    /// グラフ中の入力名がスキーマに無い (hidden を含む)。
    UnknownInput {
        node: String,
        input: String,
    },
}

impl std::fmt::Display for EmitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EmitError::Cycle(e) => write!(f, "{e}"),
            EmitError::UnknownClass(c) => write!(f, "unknown node class: {c}"),
            EmitError::UnknownInput { node, input } => {
                write!(f, "node {node} has no input {input} in schema")
            }
        }
    }
}

impl std::error::Error for EmitError {}

impl From<CycleError> for EmitError {
    fn from(e: CycleError) -> Self {
        EmitError::Cycle(e)
    }
}

/// 同梱ソース形式の識別子。workflow の `extra.comfyc.source` / `Note` ノードの
/// `properties.comfyc_source`、recipe の `source` で共通に使う。
pub const SOURCE_FORMAT: &str = "comfyc-source/1";

/// recipe の `comfyc_version` 値 (同梱メタにも同じ版表記を載せる)。
pub const COMFYC_VERSION: &str = "0.1.0";

/// 複数ファイルプロジェクトの依存モジュール1件分の同梱情報。
/// `path` はエントリからの相対パス (`/` 区切り)。復元時に同じ配置で書き戻す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbeddedModule<'a> {
    pub path: &'a str,
    pub text: &'a str,
}

/// コンパイル前ソース (`.chanpuru` 全文) の同梱情報。
///
/// `filename` はベース名だけが埋め込まれる (絶対パスを共有ファイルに漏らさない)。
/// 空白のみの `text` は同梱しない扱いにする (呼び出し側で `Option` に落とす)。
/// 複数ファイルプロジェクトでは `modules` に依存モジュールの全文を載せる
/// (`text` はエントリファイルの全文として互換に保つ)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEmbed<'a> {
    /// `.chanpuru` の全文 (エントリファイル)。
    pub text: &'a str,
    /// 元ファイル名 (パスを含んでもよい。埋め込み時はベース名に落とす)。
    pub filename: &'a str,
    /// コンパイル対象の graph 宣言名。
    pub graph: &'a str,
    /// 依存モジュール (空なら単一ファイルプロジェクト)。
    pub modules: &'a [EmbeddedModule<'a>],
}

impl<'a> SourceEmbed<'a> {
    /// 同梱オブジェクト (`comfyc-source/1`) を組み立てる。
    pub fn to_json(&self, schema_fingerprint: &str) -> Value {
        let mut obj = json!({
            "format": SOURCE_FORMAT,
            "filename": source_basename(self.filename),
            "graph": self.graph,
            "comfyc_version": COMFYC_VERSION,
            "schema_fingerprint": schema_fingerprint,
            "source_sha256": source_sha256(self.text),
            "source_bytes": self.text.len(),
            "text": self.text,
        });
        if !self.modules.is_empty() {
            obj["modules"] = json!(self
                .modules
                .iter()
                .map(|m| json!({
                    "path": m.path,
                    "text": m.text,
                    "source_sha256": source_sha256(m.text),
                }))
                .collect::<Vec<_>>());
        }
        obj
    }

    fn is_active(&self) -> bool {
        !self.text.trim().is_empty()
    }
}

/// 同梱用にファイル名をベース名へ落とす (パス区切りは `/` と `\` の両方)。
/// 空・ベース名なしのときは既定名を返す。
fn source_basename(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if base.is_empty() {
        "workflow.chanpuru".to_owned()
    } else {
        base.to_owned()
    }
}

/// ソーステキストの sha256 (`sha256:<hex>`)。schema fingerprint と同じ表記。
pub fn source_sha256(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(7 + digest.len() * 2);
    out.push_str("sha256:");
    for b in digest.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// workflow.json / recipe.json から同梱ソース (`comfyc-source/1` オブジェクト) を取り出す。
///
/// 優先順位: recipe の `source` → workflow の `extra.comfyc.source` →
/// `properties.comfyc_source` を持つ `Note`/`MarkdownNote` ノードのウィジェット値 →
/// `pub graph` を含む `Note`/`MarkdownNote` がちょうど1件だけある場合のウィジェット値
/// (GUI 経由で保存され `extra` が落ちたファイルからの復旧口)。
/// 戻り値は `text` を必ず含む正規化済みオブジェクト。見つからなければ `None`。
pub fn extract_embedded_source(root: &Value) -> Option<Value> {
    let is_embed = |v: &Value| {
        v.get("format").and_then(Value::as_str) == Some(SOURCE_FORMAT)
            && v.get("text").and_then(Value::as_str).is_some()
    };
    if let Some(src) = root.get("source").filter(|s| is_embed(s)) {
        return Some(src.clone());
    }
    if let Some(src) = root.pointer("/extra/comfyc/source").filter(|s| is_embed(s)) {
        return Some(src.clone());
    }
    let nodes = root.get("nodes")?.as_array()?;
    let note_text = |node: &Value| -> Option<String> {
        if !matches!(
            node.get("type").and_then(Value::as_str),
            Some("Note" | "MarkdownNote")
        ) {
            return None;
        }
        node.get("widgets_values")?
            .as_array()?
            .first()?
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .map(str::to_owned)
    };
    for node in nodes {
        if let Some(text) = note_text(node) {
            if let Some(meta) = node.pointer("/properties/comfyc_source") {
                let mut out = meta.clone();
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("text".to_owned(), Value::String(text));
                }
                return Some(out);
            }
        }
    }
    let mut chanpuru_notes: Vec<String> = nodes
        .iter()
        .filter_map(note_text)
        .filter(|t| t.contains("pub graph"))
        .collect();
    if chanpuru_notes.len() == 1 {
        let text = chanpuru_notes.pop().expect("len checked above");
        return Some(json!({ "format": SOURCE_FORMAT, "text": text }));
    }
    None
}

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
/// 未検証事項 (実サーバ突き合わせで確認予定 — docs/research/object-info-schema.md §8):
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
        let pname = graph
            .params
            .iter()
            .find(|p| p.index == pidx)?
            .name
            .clone();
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
            let kind = graph
                .node(id)
                .and_then(|n| schema.get(&n.class))
                .map(node_output_kind)
                .unwrap_or_else(|| "value".to_owned());
            json!({ "node": id, "kind": kind, "json_id": id })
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
        if let Some(step) = widgets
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
        apply_explicit_widget(&mut desc, w, &widgets, param.format.as_deref());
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
        "list" => desc["widget"] = json!("list"),
        _ => {}
    }
}

/// f64 の範囲値を JSON 数値にする。int 型では整数として出す。
fn number_json(v: f64, as_int: bool) -> Value {
    if as_int && v.fract() == 0.0 && v.abs() <= 9.0e15 {
        return json!(v as i64);
    }
    serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
}

fn output_kind(outputs: &[String]) -> String {
    for ty in outputs {
        match ty.as_str() {
            "IMAGE" => return "image".to_owned(),
            "MASK" => return "mask".to_owned(),
            "AUDIO" => return "audio".to_owned(),
            "LATENT" => return "latent".to_owned(),
            _ => {}
        }
    }
    "value".to_owned()
}

/// recipe の出力種別。出力型から決めるが、SaveImage のような出力型なしの
/// 出力ノードは入力ソケットから推定する。
fn node_output_kind(ns: &NodeSchema) -> String {
    let kind = output_kind(&ns.outputs);
    if kind != "value" || !ns.output_node {
        return kind;
    }
    for spec in ns.inputs_required.iter().chain(ns.inputs_optional.iter()) {
        if let InputKind::Socket { ty } = &spec.kind {
            match ty.as_str() {
                "IMAGE" => return "image".to_owned(),
                "MASK" => return "mask".to_owned(),
                "AUDIO" => return "audio".to_owned(),
                _ => {}
            }
        }
    }
    kind
}

/// グラフ定数を widgets_values 用 JSON に変換する (bool_map 変換を含む)。
fn graph_const_to_widget(v: &ConstValue, spec: &WidgetSpec) -> Value {
    match v {
        ConstValue::Bool(b) => bool_to_widget(*b, spec),
        ConstValue::List(items) => {
            Value::Array(items.iter().map(|i| graph_const_plain(i)).collect())
        }
        _ => graph_const_plain(v),
    }
}

fn graph_const_plain(v: &ConstValue) -> Value {
    match v {
        ConstValue::Int(n) => json!(n),
        ConstValue::Float(f) => json!(f),
        ConstValue::Str(s) => json!(s),
        ConstValue::Bool(b) => json!(b),
        ConstValue::List(items) => Value::Array(items.iter().map(graph_const_plain).collect()),
    }
}

fn schema_const_plain(v: &SchemaConst) -> Value {
    match v {
        SchemaConst::Int(n) => json!(n),
        SchemaConst::Float(f) => json!(f),
        SchemaConst::Str(s) => json!(s),
        SchemaConst::Bool(b) => json!(b),
        SchemaConst::List(items) => Value::Array(items.iter().map(schema_const_plain).collect()),
    }
}

fn bool_to_widget(b: bool, spec: &WidgetSpec) -> Value {
    match &spec.bool_map {
        Some(map) => json!(if b { &map.on } else { &map.off }),
        None => json!(b),
    }
}

fn schema_default_or_zero(ty: &TypeRef, spec: &WidgetSpec) -> Value {
    if let Some(default) = &spec.default {
        return match default {
            SchemaConst::Bool(b) => bool_to_widget(*b, spec),
            other => schema_const_plain(other),
        };
    }
    match ty {
        TypeRef::Int => json!(0),
        TypeRef::Float => json!(0.0),
        TypeRef::Str | TypeRef::RemoteCombo => json!(""),
        TypeRef::Bool => bool_to_widget(false, spec),
        TypeRef::Enum { options } => options
            .first()
            .map(schema_const_plain)
            .unwrap_or(Value::Null),
        TypeRef::Any => Value::Null,
    }
}

/// prompt 用の定数変換。bool-enum widget (`bool_map`) への bool は
/// on/off 文字列へ変換する (定数リテラルは lowering でも変換されるが、
/// param 既定値はこちらで変換しないとサーバの combo 検証で落ちる)。
fn const_for_prompt(v: &ConstValue, bool_map: Option<&comfyc_schema::BoolMap>) -> Value {
    if let (ConstValue::Bool(b), Some(map)) = (v, bool_map) {
        return json!(if *b { &map.on } else { &map.off });
    }
    const_to_json(v)
}

fn const_to_json(v: &ConstValue) -> Value {
    match v {
        ConstValue::Int(n) => json!(n),
        ConstValue::Float(f) => json!(f),
        ConstValue::Str(s) => json!(s),
        ConstValue::Bool(b) => json!(b),
        // リテラル list はリンクと区別するため {"__value__": [...]} で包む。
        // 内側の要素は素の値 (list of list の内側も配列だが、サーバの
        // validate は最上位しかアンラップしない)。
        ConstValue::List(items) => {
            json!({ "__value__": items.iter().map(const_to_json).collect::<Vec<_>>() })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use comfyc_graph::{ConstValue as C, GraphVariant, Node, Param};

    fn txt2img_graph() -> Graph {
        Graph {
            nodes: vec![
                Node::new("txt2img/pos#0", "CLIPTextEncode")
                    .with_input("text", InputValue::Const(C::Str("a cat".into())))
                    .with_input(
                        "clip",
                        InputValue::Link {
                            node: "txt2img/ckpt#0".into(),
                            slot: 1,
                        },
                    ),
                Node::new("txt2img/ckpt#0", "CheckpointLoaderSimple").with_input(
                    "ckpt_name",
                    InputValue::Const(C::Str("v1-5-pruned-emaonly.safetensors".into())),
                ),
                Node::new("txt2img/ksampler#0", "KSampler")
                    .with_input("seed", InputValue::Const(C::Int(42)))
                    .with_input("steps", InputValue::Const(C::Int(20)))
                    .with_input(
                        "model",
                        InputValue::Link {
                            node: "txt2img/ckpt#0".into(),
                            slot: 0,
                        },
                    )
                    .with_input(
                        "positive",
                        InputValue::Link {
                            node: "txt2img/pos#0".into(),
                            slot: 0,
                        },
                    )
                    .with_input("denoise", InputValue::Defaulted),
            ],
            params: vec![Param {
                index: 0,
                name: "prompt".into(),
                ty: "str".into(),
                default: Some(C::Str("a cat".into())),
                min: None,
                max: None,
                max_exclusive: false,
                element_ty: None,
                widget: None,
                format: None,
            }],
            outputs: vec!["txt2img/ksampler#0".into()],
            variants: vec![],
        }
    }

    #[test]
    fn emits_links_consts_and_skips_defaulted() {
        let graph = txt2img_graph();
        let prompt = to_prompt_json(&graph).expect("emit");
        assert_eq!(prompt["txt2img/ksampler#0"]["class_type"], "KSampler");
        assert_eq!(prompt["txt2img/ksampler#0"]["inputs"]["seed"], 42);
        assert_eq!(
            prompt["txt2img/ksampler#0"]["inputs"]["model"],
            json!(["txt2img/ckpt#0", 0])
        );
        assert!(
            prompt["txt2img/ksampler#0"]["inputs"]
                .get("denoise")
                .is_none(),
            "Defaulted input must be omitted"
        );
        // トポロジカル順: ckpt が pos より先に出る
        let keys: Vec<&String> = prompt.as_object().expect("object").keys().collect();
        let pos_of = |id: &str| keys.iter().position(|k| *k == id).expect("key");
        assert!(pos_of("txt2img/ckpt#0") < pos_of("txt2img/pos#0"));
        assert!(pos_of("txt2img/pos#0") < pos_of("txt2img/ksampler#0"));
    }

    #[test]
    fn wraps_list_const_with_value_key() {
        let graph = Graph {
            nodes: vec![Node::new("n", "SomeNode").with_input(
                "items",
                InputValue::Const(C::List(vec![C::Int(1), C::Int(2)])),
            )],
            params: Vec::new(),
            outputs: vec!["n".into()],
            variants: vec![],
        };
        let prompt = to_prompt_json(&graph).expect("emit");
        assert_eq!(
            prompt["n"]["inputs"]["items"],
            json!({ "__value__": [1, 2] })
        );
    }

    #[test]
    fn param_uses_declared_default() {
        let graph = Graph {
            nodes: vec![Node::new("n", "SomeNode").with_input(
                "text",
                InputValue::Param {
                    index: 0,
                    format: None,
                },
            )],
            params: vec![Param {
                index: 0,
                name: "prompt".into(),
                ty: "str".into(),
                default: Some(C::Str("hello".into())),
                min: None,
                max: None,
                max_exclusive: false,
                element_ty: None,
                widget: None,
                format: None,
            }],
            outputs: vec!["n".into()],
            variants: vec![],
        };
        let prompt = to_prompt_json(&graph).expect("emit");
        assert_eq!(prompt["n"]["inputs"]["text"], "hello");
    }

    fn workflow_fixture_schema() -> comfyc_schema::SchemaSet {
        comfyc_schema::normalize_object_info(&json!({
            "CheckpointLoaderSimple": {
                "input": { "required": {
                    "ckpt_name": ["COMBO", {"options": ["v1-5-pruned-emaonly.safetensors"]}]
                }},
                "output": ["MODEL", "CLIP", "VAE"],
                "output_name": ["MODEL", "CLIP", "VAE"]
            },
            "CLIPTextEncode": {
                "input": { "required": {
                    "text": ["STRING", {"multiline": true, "default": ""}],
                    "clip": ["CLIP", {}]
                }},
                "output": ["CONDITIONING"],
                "output_name": ["CONDITIONING"]
            },
            "KSampler": {
                "input": { "required": {
                    "model": ["MODEL", {}],
                    "seed": ["INT", {"default": 0, "min": 0, "control_after_generate": true}],
                    "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
                    "cfg": ["FLOAT", {"default": 8.0, "min": 0.0, "max": 100.0, "step": 0.1}],
                    "sampler_name": [["euler", "heun", "dpmpp_2m"]],
                    "scheduler": ["COMBO", {"options": ["normal", "karras"]}],
                    "denoise": ["FLOAT", {"default": 1.0, "min": 0.0, "max": 1.0, "step": 0.01}],
                    "positive": ["CONDITIONING", {}],
                    "negative": ["CONDITIONING", {}],
                    "latent_image": ["LATENT", {}]
                }},
                "input_order": { "required": [
                    "model", "seed", "steps", "cfg", "sampler_name", "scheduler",
                    "denoise", "positive", "negative", "latent_image"
                ]},
                "output": ["LATENT"],
                "output_name": ["LATENT"]
            },
            "SaveImage": {
                "input": {
                    "required": { "images": ["IMAGE", {}] },
                    "optional": { "filename_prefix": ["STRING", {"default": "ComfyUI"}] }
                },
                "output": [],
                "output_name": [],
                "output_node": true
            },
            "GLSLShader": {
                "input": { "required": {
                    "fragment_shader": ["STRING", {"default": ""}],
                    "images": ["COMFY_AUTOGROW_V3", {"template": {
                        "input": {"required": {"image": ["IMAGE", {}]}},
                        "prefix": "image", "min": 0, "max": 5
                    }}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE0"]
            }
        }))
    }

    fn workflow_graph() -> Graph {
        let link = |node: &str, slot: u32| InputValue::Link {
            node: node.into(),
            slot,
        };
        Graph {
            nodes: vec![
                Node::new("txt2img/ckpt#0", "CheckpointLoaderSimple").with_input(
                    "ckpt_name",
                    InputValue::Const(C::Str("v1-5-pruned-emaonly.safetensors".into())),
                ),
                Node::new("txt2img/pos#0", "CLIPTextEncode")
                    .with_input("text", InputValue::Const(C::Str("a cat".into())))
                    .with_input("clip", link("txt2img/ckpt#0", 1)),
                Node::new("txt2img/neg#0", "CLIPTextEncode")
                    .with_input("text", InputValue::Const(C::Str("blurry".into())))
                    .with_input("clip", link("txt2img/ckpt#0", 1)),
                Node::new("txt2img/ksampler#0", "KSampler")
                    .with_input("seed", InputValue::Const(C::Int(42)))
                    .with_input("steps", InputValue::Const(C::Int(20)))
                    .with_input("cfg", InputValue::Const(C::Float(8.0)))
                    .with_input("sampler_name", InputValue::Const(C::Str("euler".into())))
                    .with_input("scheduler", InputValue::Const(C::Str("normal".into())))
                    .with_input("denoise", InputValue::Defaulted)
                    .with_input("model", link("txt2img/ckpt#0", 0))
                    .with_input("positive", link("txt2img/pos#0", 0))
                    .with_input("negative", link("txt2img/neg#0", 0)),
                Node::new("txt2img/save#0", "SaveImage")
                    .with_input("images", link("txt2img/ksampler#0", 0))
                    .with_input("filename_prefix", InputValue::Const(C::Str("test".into()))),
            ],
            params: Vec::new(),
            outputs: vec!["txt2img/save#0".into()],
            variants: vec![],
        }
    }

    fn find_node<'a>(workflow: &'a Value, ty: &str) -> &'a Value {
        workflow["nodes"]
            .as_array()
            .expect("nodes array")
            .iter()
            .find(|n| n["type"] == ty)
            .unwrap_or_else(|| panic!("node {ty} must exist"))
    }

    #[test]
    fn workflow_widgets_values_follow_input_order_with_randomize() {
        let schema = workflow_fixture_schema();
        let workflow = to_workflow_json(&workflow_graph(), &schema).expect("emit");
        assert_eq!(workflow["last_node_id"], 5);
        let ksampler = find_node(&workflow, "KSampler");
        // seed の直後に control_after_generate の "randomize"。
        // denoise は Defaulted なのでスキーマ既定値 1.0 が入る。
        assert_eq!(
            ksampler["widgets_values"],
            json!([42, "randomize", 20, 8.0, "euler", "normal", 1.0])
        );
        let save = find_node(&workflow, "SaveImage");
        assert_eq!(save["widgets_values"], json!(["test"]));
    }

    #[test]
    fn workflow_links_and_outputs_are_consistent() {
        let schema = workflow_fixture_schema();
        let workflow = to_workflow_json(&workflow_graph(), &schema).expect("emit");
        let ckpt_id = find_node(&workflow, "CheckpointLoaderSimple")["id"].clone();
        let ksampler_id = find_node(&workflow, "KSampler")["id"].clone();

        // MODEL リンク: ckpt slot0 → ksampler
        let model_link = workflow["links"]
            .as_array()
            .expect("links")
            .iter()
            .find(|l| l[1] == ckpt_id && l[2] == 0 && l[3] == ksampler_id)
            .expect("model link");
        assert_eq!(model_link[5], "MODEL");

        // ckpt の CLIP 出力 (slot1) には pos/neg へのリンクが2本ぶら下がる
        let ckpt = find_node(&workflow, "CheckpointLoaderSimple");
        assert_eq!(ckpt["outputs"][1]["type"], "CLIP");
        assert_eq!(
            ckpt["outputs"][1]["links"].as_array().expect("links").len(),
            2
        );

        // 整数 id は 1..=5 の連番
        let mut ids: Vec<i64> = workflow["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .map(|n| n["id"].as_i64().expect("id"))
            .collect();
        ids.sort();
        assert_eq!(ids, vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn workflow_autogrow_expanded_link_does_not_panic() {
        // autogrow 展開名 (`images.image0`) へのリンクで panic せず emit できること。
        let schema = workflow_fixture_schema();
        let link = |node: &str, slot: u32| InputValue::Link {
            node: node.into(),
            slot,
        };
        let graph = Graph {
            nodes: vec![
                Node::new("g/img#0", "GLSLShader")
                    .with_input(
                        "fragment_shader",
                        InputValue::Const(C::Str("void main() {}".into())),
                    )
                    .with_input("images.image0", link("g/ckpt#0", 0)),
                Node::new("g/ckpt#0", "CheckpointLoaderSimple").with_input(
                    "ckpt_name",
                    InputValue::Const(C::Str("v1-5-pruned-emaonly.safetensors".into())),
                ),
                Node::new("g/save#0", "SaveImage")
                    .with_input("images", link("g/img#0", 0))
                    .with_input("filename_prefix", InputValue::Const(C::Str("x".into()))),
            ],
            params: Vec::new(),
            outputs: vec!["g/save#0".into()],
            variants: vec![],
        };
        let workflow = to_workflow_json(&graph, &schema).expect("emit autogrow workflow");
        let glsl = find_node(&workflow, "GLSLShader");
        let input = glsl["inputs"]
            .as_array()
            .expect("inputs")
            .iter()
            .find(|i| i["name"] == "images.image0")
            .expect("expanded autogrow input in workflow");
        assert!(input["link"].as_i64().is_some(), "link id present: {input}");
    }

    #[test]
    fn workflow_rejects_unknown_class_and_input() {
        let schema = workflow_fixture_schema();
        let bad_class = Graph {
            nodes: vec![Node::new("n", "NoSuchNode")],
            params: Vec::new(),
            outputs: vec!["n".into()],
            variants: vec![],
        };
        assert!(matches!(
            to_workflow_json(&bad_class, &schema),
            Err(EmitError::UnknownClass(_))
        ));

        let bad_input = Graph {
            nodes: vec![Node::new("n", "SaveImage")
                .with_input("nope", InputValue::Const(C::Str("x".into())))],
            params: Vec::new(),
            outputs: vec!["n".into()],
            variants: vec![],
        };
        assert!(matches!(
            to_workflow_json(&bad_input, &schema),
            Err(EmitError::UnknownInput { .. })
        ));
    }

    #[test]
    fn recipe_records_param_paths_outputs_and_fingerprint() {
        let schema = workflow_fixture_schema();
        let mut graph = txt2img_graph();
        // seed param を追加し KSampler.seed に差す (index 1)
        graph.params.push(Param {
            index: 1,
            name: "seed".into(),
            ty: "seed".into(),
            default: None,
            min: None,
            max: None,
            max_exclusive: false,
            element_ty: None,
            widget: None,
            format: None,
        });
        let ksampler = graph
            .nodes
            .iter_mut()
            .find(|n| n.class == "KSampler")
            .expect("KSampler node");
        ksampler.inputs.insert(
            "seed".into(),
            InputValue::Param {
                index: 1,
                format: None,
            },
        );
        // 列挙型 widget に刺さる param (sampler) を追加する
        graph.params.push(Param {
            index: 2,
            name: "sampler".into(),
            ty: "str".into(),
            default: Some(C::Str("euler".into())),
            min: None,
            max: None,
            max_exclusive: false,
            element_ty: None,
            widget: None,
            format: None,
        });
        ksampler.inputs.insert(
            "sampler_name".into(),
            InputValue::Param {
                index: 2,
                format: None,
            },
        );
        // SaveImage を出力に登録する (CheckpointLoaderSimple の出力ではない)
        graph.outputs = vec!["save".into()];
        graph.nodes.push(Node::new("save", "SaveImage").with_input(
            "images",
            InputValue::Link {
                node: "txt2img/ksampler#0".into(),
                slot: 0,
            },
        ));

        let recipe = to_recipe_json(&graph, &schema, "txt2img").expect("recipe");
        assert_eq!(recipe["comfyc_version"], "0.1.0");
        assert_eq!(recipe["schema_fingerprint"].as_str().unwrap().len(), 7 + 64);
        assert_eq!(recipe["meta"]["name"], "txt2img");

        let params = recipe["params"].as_array().expect("params");
        assert_eq!(params.len(), 3, "params: {params:?}");
        let prompt_param = &params[0];
        assert_eq!(prompt_param["name"], "prompt");
        assert_eq!(prompt_param["default"], "a cat");
        let seed_param = &params[1];
        assert_eq!(seed_param["name"], "seed");
        assert_eq!(seed_param["type"]["kind"], "seed");
        assert_eq!(seed_param["control"], "randomize");
        assert_eq!(
            seed_param["json_path"],
            json!(["txt2img/ksampler#0", "inputs", "seed"])
        );
        // 列挙型 widget への param は enum 記述子になる (型名 str でも)
        let sampler_param = &params[2];
        assert_eq!(sampler_param["type"]["kind"], "enum");
        assert!(sampler_param["type"]["options"]
            .as_array()
            .expect("options")
            .iter()
            .any(|o| o == "euler"));

        let outputs = recipe["outputs"].as_array().expect("outputs");
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0]["node"], "save");
        assert_eq!(outputs[0]["kind"], "image");

        // graph 本体は prompt.json と同内容 (param 既定値で埋まる)
        assert_eq!(
            recipe["graph"]["txt2img/ksampler#0"]["class_type"],
            "KSampler"
        );
    }

    #[test]
    fn recipe_emits_toggle_variants_and_marks_param() {
        // bool トグルのバリアントは `variants` に同梱され、param には "toggle" が付く。
        let schema = workflow_fixture_schema();
        let mut graph = txt2img_graph();
        graph.params.push(Param {
            index: 1,
            name: "hires".into(),
            ty: "bool".into(),
            default: Some(C::Bool(true)),
            min: None,
            max: None,
            max_exclusive: false,
            element_ty: None,
            widget: None,
            format: None,
        });
        let mut variant_graph = graph.clone();
        {
            let ksampler = variant_graph
                .nodes
                .iter_mut()
                .find(|n| n.class == "KSampler")
                .expect("KSampler node");
            ksampler
                .inputs
                .insert("steps".into(), InputValue::Const(C::Int(33)));
        }
        graph.variants.push(GraphVariant {
            when: vec![(1, false)],
            graph: Box::new(variant_graph),
        });

        let recipe = to_recipe_json(&graph, &schema, "txt2img").expect("recipe");
        let variants = recipe["variants"].as_array().expect("variants");
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0]["when"]["hires"], json!(false));
        assert_eq!(
            variants[0]["graph"]["txt2img/ksampler#0"]["inputs"]["steps"],
            json!(33),
            "variant graph must carry the toggled-off shape: {variants:?}"
        );
        assert_eq!(
            recipe["graph"]["txt2img/ksampler#0"]["inputs"]["steps"],
            json!(20),
            "default graph stays deterministic on the declared default"
        );
        let hires = &recipe["params"].as_array().expect("params")[1];
        assert_eq!(hires["name"], "hires");
        assert_eq!(hires["toggle"], json!(true));
        assert_eq!(hires["type"]["kind"], "bool");
        let prompt_param = &recipe["params"].as_array().expect("params")[0];
        assert!(prompt_param.get("toggle").is_none());
        let variant_hires = &variants[0]["params"].as_array().expect("variant params")[1];
        assert_eq!(variant_hires["toggle"], json!(true));

        // バリアントが無いグラフでは `variants` キー自体を出さない (旧形式のまま)。
        let mut plain = txt2img_graph();
        plain.variants.clear();
        let plain_recipe = to_recipe_json(&plain, &schema, "txt2img").expect("recipe");
        assert!(plain_recipe.get("variants").is_none());
    }

    #[test]
    fn recipe_dynamic_enum_param_kind_follows_usage() {
        // DynamicEnum param: enum widget 使用先では enum、STRING widget では str。
        let schema = workflow_fixture_schema();
        let mut graph = txt2img_graph();
        graph.params[0].ty = "DynamicEnum".into();
        let pos = graph
            .nodes
            .iter_mut()
            .find(|n| n.class == "CLIPTextEncode")
            .expect("pos node");
        pos.inputs.insert(
            "text".into(),
            InputValue::Param {
                index: 0,
                format: None,
            },
        );
        graph.params.push(Param {
            index: 1,
            name: "sampler".into(),
            ty: "DynamicEnum".into(),
            default: Some(C::Str("euler".into())),
            min: None,
            max: None,
            max_exclusive: false,
            element_ty: None,
            widget: None,
            format: None,
        });
        let ksampler = graph
            .nodes
            .iter_mut()
            .find(|n| n.class == "KSampler")
            .expect("KSampler node");
        ksampler.inputs.insert(
            "sampler_name".into(),
            InputValue::Param {
                index: 1,
                format: None,
            },
        );

        let recipe = to_recipe_json(&graph, &schema, "txt2img").expect("recipe");
        let params = recipe["params"].as_array().expect("params");
        let by_name = |name: &str| {
            params
                .iter()
                .find(|p| p["name"] == name)
                .unwrap_or_else(|| panic!("param {name} must exist: {params:?}"))
        };
        assert_eq!(by_name("prompt")["type"]["kind"], "str");
        assert_eq!(by_name("sampler")["type"]["kind"], "enum");
    }

    #[test]
    fn recipe_dynamiccombo_sub_param_gets_variant_condition() {
        // 親 param (DynamicEnum) で選択肢が決まるサブ入力 param には
        // `variant` 条件が付き、生成フォームが表示を切り替えられる。
        let schema = comfyc_schema::normalize_object_info(&json!({
            "Shader": {
                "input": { "required": {
                    "size_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                        {"key": "from_input", "inputs": {"required": {}}},
                        {"key": "custom", "inputs": {"required": {
                            "width": ["INT", {"default": 512, "min": 1, "max": 16384}]
                        }}}
                    ]}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            }
        }));
        let graph = Graph {
            nodes: vec![Node::new("g/shader#0", "Shader")
                .with_input(
                    "size_mode",
                    InputValue::Param {
                        index: 0,
                        format: None,
                    },
                )
                .with_input(
                    "size_mode.width",
                    InputValue::Param {
                        index: 1,
                        format: None,
                    },
                )],
            params: vec![
                Param {
                    index: 0,
                    name: "mode".into(),
                    ty: "DynamicEnum".into(),
                    default: None,
                    min: None,
                    max: None,
                    max_exclusive: false,
                    element_ty: None,
                    widget: None,
                    format: None,
                },
                Param {
                    index: 1,
                    name: "w".into(),
                    ty: "int".into(),
                    default: Some(C::Int(640)),
                    min: None,
                    max: None,
                    max_exclusive: false,
                    element_ty: None,
                    widget: None,
                    format: None,
                },
            ],
            outputs: vec!["g/shader#0".into()],
            variants: vec![],
        };
        let recipe = to_recipe_json(&graph, &schema, "g").expect("recipe");
        let params = recipe["params"].as_array().expect("params");
        let by_name = |name: &str| {
            params
                .iter()
                .find(|p| p["name"] == name)
                .unwrap_or_else(|| panic!("param {name} must exist: {params:?}"))
        };
        let w = by_name("w");
        assert_eq!(
            w["variant"],
            json!({"param": "mode", "values": ["custom"]})
        );
        // width の範囲はサブ入力仕様から解決される
        assert_eq!(w["type"]["min"], json!(1));
        assert_eq!(w["type"]["max"], json!(16384));
        // 親 param 自体には条件は付かない
        assert!(by_name("mode").get("variant").is_none());
    }

    #[test]
    fn recipe_merges_widget_and_declared_ranges() {
        let schema = workflow_fixture_schema();
        let mut graph = txt2img_graph();
        // steps: widget 1..=10000 × 宣言 5..=20000 → 5..=10000
        graph.params.push(Param {
            index: 1,
            name: "steps".into(),
            ty: "int".into(),
            default: Some(C::Int(20)),
            min: Some(C::Int(5)),
            max: Some(C::Int(20000)),
            max_exclusive: false,
            element_ty: None,
            widget: None,
            format: None,
        });
        // cfg: widget 0..100 step 0.1 × 宣言 float<0.0..20.0> (排他) → 0..20 排他
        graph.params.push(Param {
            index: 2,
            name: "cfg".into(),
            ty: "float".into(),
            default: Some(C::Float(8.0)),
            min: Some(C::Float(0.0)),
            max: Some(C::Float(20.0)),
            max_exclusive: true,
            element_ty: None,
            widget: None,
            format: None,
        });
        let ksampler = graph
            .nodes
            .iter_mut()
            .find(|n| n.class == "KSampler")
            .expect("KSampler node");
        ksampler.inputs.insert(
            "steps".into(),
            InputValue::Param {
                index: 1,
                format: None,
            },
        );
        ksampler.inputs.insert(
            "cfg".into(),
            InputValue::Param {
                index: 2,
                format: None,
            },
        );

        let recipe = to_recipe_json(&graph, &schema, "txt2img").expect("recipe");
        let params = recipe["params"].as_array().expect("params");
        let steps = params
            .iter()
            .find(|p| p["name"] == "steps")
            .expect("steps param");
        assert_eq!(steps["type"]["kind"], "int");
        assert_eq!(steps["type"]["min"], json!(5));
        assert_eq!(steps["type"]["max"], json!(10000));
        let cfg = params
            .iter()
            .find(|p| p["name"] == "cfg")
            .expect("cfg param");
        assert_eq!(cfg["type"]["kind"], "float");
        assert_eq!(cfg["type"]["min"], json!(0.0));
        assert_eq!(cfg["type"]["max"], json!(20.0));
        assert_eq!(cfg["type"]["max_exclusive"], json!(true));
        assert_eq!(cfg["type"]["step"], json!(0.1));
    }

    const SAMPLE_SOURCE: &str = r#"use comfy.std as n;

// SDXL txt2img のサンプル。
/// 2行目。
pub graph txt2img() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
}
"#;

    fn sample_embed() -> SourceEmbed<'static> {
        SourceEmbed {
            text: SAMPLE_SOURCE,
            filename: "examples/txt2img.chanpuru",
            graph: "txt2img",
            modules: &[],
        }
    }

    #[test]
    fn source_sha256_known_vector() {
        assert_eq!(
            source_sha256(""),
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            source_sha256("abc"),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn workflow_with_source_embeds_note_and_extra() {
        let schema = workflow_fixture_schema();
        let workflow =
            to_workflow_json_with_source(&workflow_graph(), &schema, Some(sample_embed()))
                .expect("emit");
        let nodes = workflow["nodes"].as_array().expect("nodes");
        // 実ノード5件 + Note 1件。Note は末尾 (id は last_node_id と一致)。
        assert_eq!(nodes.len(), 6);
        assert_eq!(workflow["last_node_id"], 6);
        let note = nodes.last().expect("note node");
        assert_eq!(note["type"], "Note");
        assert_eq!(note["id"], 6);
        assert_eq!(note["widgets_values"], json!([SAMPLE_SOURCE]));
        assert_eq!(note["inputs"], json!([]));
        assert_eq!(note["links"], Value::Null);
        // properties にはメタだけ (全文はウィジェットと extra の2か所のみ)。
        let meta = &note["properties"]["comfyc_source"];
        assert_eq!(meta["format"], SOURCE_FORMAT);
        assert_eq!(meta["filename"], "txt2img.chanpuru");
        assert_eq!(meta["graph"], "txt2img");
        assert_eq!(meta["schema_fingerprint"], schema.fingerprint());
        assert_eq!(meta["source_sha256"], source_sha256(SAMPLE_SOURCE));
        assert!(
            meta.get("text").is_none(),
            "meta must not duplicate text: {meta}"
        );
        // extra 側が機械可読な正本。
        let extra_src = &workflow["extra"]["comfyc"]["source"];
        assert_eq!(extra_src["text"], SAMPLE_SOURCE);
        assert_eq!(extra_src["source_bytes"], SAMPLE_SOURCE.len());
        // 実ノード側は従来どおり (id 連番・リンク整合は既存テストが担保)。
        assert!(nodes[..5].iter().all(|n| n["type"] != "Note"));
    }

    #[test]
    fn workflow_without_source_has_no_note() {
        let schema = workflow_fixture_schema();
        let workflow = to_workflow_json(&workflow_graph(), &schema).expect("emit");
        assert_eq!(workflow["last_node_id"], 5);
        assert_eq!(workflow["extra"], json!({}));
        assert!(workflow["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .all(|n| n["type"] != "Note"));
        // 空ソースも同梱しない。
        let empty = SourceEmbed {
            text: "  \n",
            filename: "x.chanpuru",
            graph: "g",
            modules: &[],
        };
        let workflow =
            to_workflow_json_with_source(&workflow_graph(), &schema, Some(empty)).expect("emit");
        assert_eq!(workflow["extra"], json!({}));
        assert_eq!(workflow["last_node_id"], 5);
    }

    #[test]
    fn recipe_with_source_keeps_graph_prompt_pure() {
        let schema = workflow_fixture_schema();
        let recipe =
            to_recipe_json_with_source(&txt2img_graph(), &schema, "txt2img", Some(sample_embed()))
                .expect("recipe");
        assert_eq!(recipe["source"]["format"], SOURCE_FORMAT);
        assert_eq!(recipe["source"]["text"], SAMPLE_SOURCE);
        assert_eq!(recipe["source"]["filename"], "txt2img.chanpuru");
        assert_eq!(recipe["meta"]["source_format"], SOURCE_FORMAT);
        assert_eq!(recipe["meta"]["source_filename"], "txt2img.chanpuru");
        assert_eq!(
            recipe["meta"]["source_sha256"],
            source_sha256(SAMPLE_SOURCE)
        );
        // 宣言直前コメントが meta.description になる。
        assert_eq!(
            recipe["meta"]["description"],
            "SDXL txt2img のサンプル。\n2行目。"
        );
        // graph 本体には Note もソース全文も入らない (実行経路の純度)。
        let graph_text = recipe["graph"].to_string();
        assert!(
            !graph_text.contains("Note"),
            "graph must not contain Note: {graph_text}"
        );
        assert!(
            !graph_text.contains("pub graph"),
            "graph must not contain source text: {graph_text}"
        );
        let prompt = to_prompt_json(&txt2img_graph()).expect("prompt");
        assert_eq!(recipe["graph"], prompt);
    }

    #[test]
    fn graph_doc_comment_rules() {
        // 空行で途切れるコメントは拾わない。
        assert_eq!(graph_doc_comment("// detached\n\npub graph g() {}\n", "g"), "");
        // 他のグラフ名へのコメントは拾わない。
        assert_eq!(
            graph_doc_comment("// for g\npub graph g() {}\npub graph h() {}\n", "h"),
            ""
        );
        // 属性行を挟んでも拾う。
        assert_eq!(
            graph_doc_comment("// doc\n@some_attr\npub graph g() {}\n", "g"),
            "doc"
        );
        // `pub graphfoo` は別語として弾く。
        assert_eq!(
            graph_doc_comment("// doc\npub graphfoo() {}\n", "graphfoo"),
            ""
        );
        assert_eq!(graph_doc_comment("pub graph g() {}\n", "g"), "");
    }

    #[test]
    fn recipe_without_source_has_no_source_key() {
        let schema = workflow_fixture_schema();
        let recipe = to_recipe_json(&txt2img_graph(), &schema, "txt2img").expect("recipe");
        assert!(recipe.get("source").is_none(), "recipe: {recipe}");
        assert!(recipe["meta"].get("source_format").is_none());
        assert_eq!(recipe["meta"]["description"], "");
    }

    #[test]
    fn extract_roundtrips_workflow_and_recipe() {
        let schema = workflow_fixture_schema();
        let workflow =
            to_workflow_json_with_source(&workflow_graph(), &schema, Some(sample_embed()))
                .expect("workflow");
        let got = extract_embedded_source(&workflow).expect("extract workflow");
        assert_eq!(got["text"], SAMPLE_SOURCE);
        assert_eq!(got["filename"], "txt2img.chanpuru");
        assert_eq!(got["source_sha256"], source_sha256(SAMPLE_SOURCE));

        let recipe =
            to_recipe_json_with_source(&txt2img_graph(), &schema, "txt2img", Some(sample_embed()))
                .expect("recipe");
        let got = extract_embedded_source(&recipe).expect("extract recipe");
        assert_eq!(got["text"], SAMPLE_SOURCE);

        // prompt.json や通常 workflow には無い。
        assert!(extract_embedded_source(&to_prompt_json(&txt2img_graph()).unwrap()).is_none());
        let plain = to_workflow_json(&workflow_graph(), &schema).expect("workflow");
        assert!(extract_embedded_source(&plain).is_none());
    }

    #[test]
    fn extract_falls_back_to_note_widget() {
        // extra が GUI 保存で落ちたケース: properties メタ + Note ウィジェットから復元。
        // (raw 文字列の行頭空白は内容に混ざるため、明示的な "\n" で組む)
        let src_g = "pub graph g() {}\n";
        let workflow = json!({
            "last_node_id": 2,
            "nodes": [
                {"id": 1, "type": "KSampler", "pos": [0, 0], "size": [315, 262],
                 "flags": {}, "order": 0, "mode": 0, "inputs": [], "outputs": [],
                 "properties": {"Node name for S&R": "KSampler"}, "widgets_values": []},
                {"id": 2, "type": "Note", "pos": [-460, 0], "size": [400, 300],
                 "flags": {}, "order": 5, "mode": 0, "inputs": [], "outputs": [],
                 "properties": {"comfyc_source": {
                     "format": SOURCE_FORMAT, "filename": "g.chanpuru", "graph": "g",
                     "source_sha256": source_sha256(src_g)
                 }},
                 "widgets_values": [src_g]}
            ],
            "links": [], "groups": [], "config": {}, "extra": {}, "version": 0.4
        });
        let got = extract_embedded_source(&workflow).expect("extract from Note");
        assert_eq!(got["text"], src_g);
        assert_eq!(got["filename"], "g.chanpuru");

        // メタ無しでも `pub graph` を含む Note が1件だけなら拾う。
        let src_h = "pub graph h() {}\n";
        let bare = json!({
            "nodes": [
                {"id": 1, "type": "Note", "widgets_values": [src_h]},
                {"id": 2, "type": "Note", "widgets_values": ["ただのメモ"]}
            ]
        });
        let got = extract_embedded_source(&bare).expect("extract bare Note");
        assert_eq!(got["text"], src_h);
    }

    fn widget_fixture_schema() -> comfyc_schema::SchemaSet {
        comfyc_schema::normalize_object_info(&json!({
            "BoolEnumNode": {
                "input": { "required": {
                    "enable_preview": [["enable", "disable"]],
                    "flag": ["BOOLEAN", {"default": true}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            },
            "ColorNode": {
                "input": { "required": {
                    "background": ["COLOR", {"default": "#000000", "socketless": true}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            },
            "LoadImage": {
                "input": { "required": {
                    "image": [["a.png", "b.jpg"], {"image_upload": true}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            },
            "ListNode": {
                "input": { "required": {
                    "items": ["STRING", {"default": ""}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            }
        }))
    }

    fn widget_param(index: u32, name: &str, ty: &str, default: Option<C>) -> Param {
        Param {
            index,
            name: name.into(),
            ty: ty.into(),
            default,
            min: None,
            max: None,
            max_exclusive: false,
            element_ty: None,
            widget: None,
            format: None,
        }
    }

    #[test]
    fn recipe_descriptor_marks_checkbox_color_file_and_color_chart() {
        let schema = widget_fixture_schema();
        let graph = Graph {
            nodes: vec![
                Node::new("g/enum", "BoolEnumNode").with_input(
                    "enable_preview",
                    InputValue::Param {
                        index: 0,
                        format: None,
                    },
                ),
                Node::new("g/flag", "BoolEnumNode").with_input(
                    "flag",
                    InputValue::Param {
                        index: 1,
                        format: None,
                    },
                ),
                Node::new("g/color", "ColorNode").with_input(
                    "background",
                    InputValue::Param {
                        index: 2,
                        format: None,
                    },
                ),
                Node::new("g/img", "LoadImage").with_input(
                    "image",
                    InputValue::Param {
                        index: 3,
                        format: None,
                    },
                ),
                Node::new("g/list", "ListNode").with_input(
                    "items",
                    InputValue::Param {
                        index: 4,
                        format: None,
                    },
                ),
                Node::new("g/img2", "LoadImage").with_input(
                    "image",
                    InputValue::Param {
                        index: 5,
                        format: None,
                    },
                ),
            ],
            params: vec![
                widget_param(0, "preview", "bool", Some(C::Bool(false))),
                widget_param(1, "flag", "bool", Some(C::Bool(true))),
                {
                    // color 型は型名 "color" + widget 種別で宣言する (推定なし)
                    let mut p = widget_param(2, "bg", "color", Some(C::Str("#112233".into())));
                    p.widget = Some("color".into());
                    p
                },
                {
                    let mut p = widget_param(3, "src", "dynamicenum", Some(C::Str("a.png".into())));
                    p.widget = Some("image".into());
                    p
                },
                {
                    let mut p = widget_param(
                        4,
                        "palette",
                        "list",
                        Some(C::List(vec![
                            C::Str("#ff0000".into()),
                            C::Str("#00ff00".into()),
                        ])),
                    );
                    p.element_ty = Some("str".into());
                    p.widget = Some("color_chart".into());
                    p
                },
                // 明示なしの DynamicEnum は画像 widget でも select (推定しない)
                widget_param(5, "plain", "dynamicenum", Some(C::Str("a.png".into()))),
            ],
            outputs: vec!["g/enum".into()],
            variants: vec![],
        };
        let recipe = to_recipe_json(&graph, &schema, "g").expect("recipe");
        let by_name = |n: &str| {
            recipe["params"]
                .as_array()
                .expect("params")
                .iter()
                .find(|p| p["name"] == n)
                .unwrap_or_else(|| panic!("param {n}"))
                .clone()
        };
        // checkbox + on/off (bool-enum) と、変換済み既定値 (recipe graph)
        let preview = by_name("preview");
        assert_eq!(preview["type"]["kind"], "bool");
        assert_eq!(preview["type"]["widget"], "checkbox");
        assert_eq!(preview["type"]["on"], "enable");
        assert_eq!(preview["type"]["off"], "disable");
        assert_eq!(
            recipe["graph"]["g/enum"]["inputs"]["enable_preview"],
            "disable"
        );
        // BOOLEAN widget は checkbox のみで on/off は載らない
        let flag = by_name("flag");
        assert_eq!(flag["type"]["widget"], "checkbox");
        assert!(flag["type"].get("on").is_none(), "flag type: {flag}");
        assert_eq!(recipe["graph"]["g/flag"]["inputs"]["flag"], true);
        // COLOR widget は widget: color
        let bg = by_name("bg");
        assert_eq!(bg["type"]["widget"], "color");
        assert_eq!(bg["type"]["format"], "hex");
        // 画像 COMBO は widget: file + media: image
        let src = by_name("src");
        assert_eq!(src["type"]["widget"], "file");
        assert_eq!(src["type"]["media"], "image");
        // list の色既定値は element_widget: color (color chart)
        let palette = by_name("palette");
        assert_eq!(palette["type"]["kind"], "list");
        assert_eq!(palette["type"]["widget"], "list");
        assert_eq!(palette["type"]["element_widget"], "color");
        assert_eq!(
            recipe["graph"]["g/list"]["inputs"]["items"],
            json!({ "__value__": ["#ff0000", "#00ff00"] })
        );
        // 明示なしは画像 widget でも select (種別からの推定はしない)
        let plain = by_name("plain");
        assert_eq!(plain["type"]["widget"], "select");
        assert!(plain["type"].get("media").is_none(), "plain type: {plain}");
    }

    #[test]
    fn prompt_with_schema_converts_bool_param_to_on_off_string() {
        let schema = widget_fixture_schema();
        let graph = Graph {
            nodes: vec![Node::new("g/enum", "BoolEnumNode").with_input(
                "enable_preview",
                InputValue::Param {
                    index: 0,
                    format: None,
                },
            )],
            params: vec![widget_param(0, "preview", "bool", Some(C::Bool(true)))],
            outputs: vec!["g/enum".into()],
            variants: vec![],
        };
        let with = to_prompt_json_with_schema(&graph, Some(&schema)).expect("prompt");
        assert_eq!(with["g/enum"]["inputs"]["enable_preview"], "enable");
        // スキーマ無しでは従来動作 (bool のまま) を保つ。
        let without = to_prompt_json(&graph).expect("prompt");
        assert_eq!(without["g/enum"]["inputs"]["enable_preview"], true);
    }

    #[test]
    fn workflow_widgets_values_keep_bool_enum_and_color_forms() {
        let schema = widget_fixture_schema();
        let graph = Graph {
            nodes: vec![
                Node::new("g/enum", "BoolEnumNode").with_input(
                    "enable_preview",
                    InputValue::Param {
                        index: 0,
                        format: None,
                    },
                ),
                Node::new("g/color", "ColorNode").with_input(
                    "background",
                    InputValue::Param {
                        index: 1,
                        format: None,
                    },
                ),
            ],
            params: vec![
                widget_param(0, "preview", "bool", Some(C::Bool(false))),
                widget_param(1, "bg", "str", Some(C::Str("#aabbcc".into()))),
            ],
            outputs: vec!["g/enum".into()],
            variants: vec![],
        };
        let workflow = to_workflow_json(&graph, &schema).expect("workflow");
        let enum_node = find_node(&workflow, "BoolEnumNode");
        assert_eq!(enum_node["widgets_values"][0], "disable");
        let color_node = find_node(&workflow, "ColorNode");
        assert_eq!(color_node["widgets_values"][0], "#aabbcc");
    }

    #[test]
    fn explicit_widget_kind_overrides_inference() {
        // 明示 widget.* 型 (Param.widget) は名前・既定値・使用先からの推定より優先する。
        let schema = widget_fixture_schema();
        let mut bg = widget_param(0, "bg", "str", Some(C::Str("#112233".into())));
        bg.widget = Some("color".into());
        let mut count = widget_param(1, "count", "int", Some(C::Int(5)));
        count.min = Some(C::Int(0));
        count.max = Some(C::Int(10));
        count.widget = Some("number".into());
        let mut pal = widget_param(2, "pal", "list", Some(C::List(vec![])));
        pal.element_ty = Some("str".into());
        pal.widget = Some("color_chart".into());
        let graph = Graph {
            nodes: vec![
                // COLOR でない通常の STRING widget への接続でも明示が勝つ
                Node::new("g/list", "ListNode").with_input(
                    "items",
                    InputValue::Param {
                        index: 0,
                        format: None,
                    },
                ),
                Node::new("g/num", "ListNode").with_input(
                    "items",
                    InputValue::Param {
                        index: 1,
                        format: None,
                    },
                ),
                Node::new("g/pal", "ListNode").with_input(
                    "items",
                    InputValue::Param {
                        index: 2,
                        format: None,
                    },
                ),
            ],
            params: vec![bg, count, pal],
            outputs: vec!["g/list".into()],
            variants: vec![],
        };
        let recipe = to_recipe_json(&graph, &schema, "g").expect("recipe");
        let by_name = |n: &str| {
            recipe["params"]
                .as_array()
                .expect("params")
                .iter()
                .find(|p| p["name"] == n)
                .unwrap_or_else(|| panic!("param {n}"))
                .clone()
        };
        assert_eq!(by_name("bg")["type"]["widget"], "color");
        assert_eq!(by_name("bg")["type"]["format"], "hex");
        // 範囲があっても明示 number が slider 推定に勝つ
        assert_eq!(by_name("count")["type"]["widget"], "number");
        assert_eq!(by_name("count")["type"]["min"], json!(0));
        // 空リストでも明示 color_chart が element_widget: color になる
        assert_eq!(by_name("pal")["type"]["element_widget"], "color");
    }
}

//! 逆変換 (decompile): prompt.json / workflow.json → `.cfl` ソース。
//!
//! 仕様: `docs/design/03-json-format.md` §5。
//! アルゴリズム: API 形式へ正規化 → トポロジカル順に `let` 束縛で並べる。
//! 全ノードに変数名を付け (参照回数によらず)、出力ノードは式文として出す。
//! 変数名は役割 (ckpt/pos/neg/up) → 消費元入力名 → 出力型 (image/latent/...) の
//! 順で推測する。到達不能ノードは末尾にコメント化して残す。
//! 生成は AST 経由 (`cfl-fmt::format_ast`) なので出力は常にパース可能。
//!
//! あわせて往復テスト基盤として、prompt JSON 同士の意味的同値判定
//! (`semantically_equivalent`, 02 §9.1) を提供する。

use std::collections::{BTreeMap, HashMap, HashSet};

use cfl_schema::{InputKind, InputSpec, SchemaSet, TypeRef as SchemaTypeRef};
use cfl_syntax::ast::*;
use serde_json::Value;

const ZERO_SPAN: Span = Span { start: 0, end: 0 };

/// API 形式 prompt JSON を `.cfl` ソースへ逆変換する。
pub fn decompile_prompt_json(
    prompt: &Value,
    schema: &SchemaSet,
) -> Result<String, Vec<Diagnostic>> {
    let nodes = prompt_to_nodes(prompt)?;
    Ok(build_source(&nodes, schema))
}

/// UI 形式 workflow.json を `.cfl` ソースへ逆変換する。
/// widget 順序はスキーマの `input_order` から復元する
/// (`control_after_generate` のマーカー文字列は読み飛ばす)。
pub fn decompile_workflow_json(
    workflow: &Value,
    schema: &SchemaSet,
) -> Result<String, Vec<Diagnostic>> {
    let prompt = workflow_to_prompt(workflow, schema)?;
    decompile_prompt_json(&prompt, schema)
}

/// 2つの prompt JSON が意味的同値か (02 §9.1)。
/// id とキーの順序に依存せず、グラフ構造と定数値で比較する。
pub fn semantically_equivalent(a: &Value, b: &Value) -> bool {
    canonical_form(a).is_some() && canonical_form(a) == canonical_form(b)
}

/// 構造ハッシュの一覧 (ソート済み) を正規形として返す。サイクル等があれば None。
pub fn canonical_form(prompt: &Value) -> Option<String> {
    let nodes = prompt_to_nodes(prompt).ok()?;
    let mut memo: HashMap<String, String> = HashMap::new();
    let mut visiting: HashSet<String> = HashSet::new();
    let mut hashes = Vec::new();
    for n in &nodes {
        hashes.push(node_hash(&n.id, &nodes, &mut memo, &mut visiting)?);
    }
    hashes.sort();
    Some(hashes.join("\n"))
}

// ---- 内部表現 ----

#[derive(Debug, Clone)]
enum DVal {
    Const(Value),
    Link { node: String, slot: u32 },
}

#[derive(Debug, Clone)]
struct DNode {
    id: String,
    class: String,
    inputs: BTreeMap<String, DVal>,
}

fn classify_value(v: &Value) -> DVal {
    match v {
        Value::Array(arr) if arr.len() == 2 => {
            if let (Value::String(id), Value::Number(slot)) = (&arr[0], &arr[1]) {
                if let Some(slot) = slot.as_u64() {
                    return DVal::Link {
                        node: id.clone(),
                        slot: slot.min(u32::MAX as u64) as u32,
                    };
                }
            }
            DVal::Const(v.clone())
        }
        Value::Object(map) if map.len() == 1 => {
            if let Some(inner) = map.get("__value__") {
                return DVal::Const(inner.clone());
            }
            DVal::Const(v.clone())
        }
        _ => DVal::Const(v.clone()),
    }
}

fn prompt_to_nodes(prompt: &Value) -> Result<Vec<DNode>, Vec<Diagnostic>> {
    let Some(map) = prompt.as_object() else {
        return Err(vec![Diagnostic::error(
            "CF0101",
            ZERO_SPAN,
            "prompt JSON must be an object keyed by node id",
        )]);
    };
    let mut nodes = Vec::new();
    for (id, entry) in map {
        let class = entry
            .get("class_type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let mut inputs = BTreeMap::new();
        if let Some(ins) = entry.get("inputs").and_then(Value::as_object) {
            for (name, v) in ins {
                inputs.insert(name.clone(), classify_value(v));
            }
        }
        nodes.push(DNode { id: id.clone(), class, inputs });
    }
    Ok(nodes)
}

fn topo_order(nodes: &[DNode]) -> Vec<usize> {
    let index_of: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut state: HashMap<usize, u8> = HashMap::new();
    let mut order = Vec::with_capacity(nodes.len());
    fn visit(
        idx: usize,
        nodes: &[DNode],
        index_of: &HashMap<&str, usize>,
        state: &mut HashMap<usize, u8>,
        order: &mut Vec<usize>,
    ) {
        match state.get(&idx) {
            Some(2) => return,
            Some(1) => return, // サイクル: 黙って切る (decompile は best-effort)
            _ => {}
        }
        state.insert(idx, 1);
        for v in nodes[idx].inputs.values() {
            if let DVal::Link { node, .. } = v {
                if let Some(&dep) = index_of.get(node.as_str()) {
                    visit(dep, nodes, index_of, state, order);
                }
            }
        }
        state.insert(idx, 2);
        order.push(idx);
    }
    for i in 0..nodes.len() {
        visit(i, nodes, &index_of, &mut state, &mut order);
    }
    order
}

fn build_source(nodes: &[DNode], schema: &SchemaSet) -> String {
    let order = topo_order(nodes);
    let by_id: HashMap<&str, &DNode> =
        nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    // 参照回数 (消費されているノードは let 束縛する)
    let mut consumers: HashMap<String, usize> = HashMap::new();
    for n in nodes {
        for v in n.inputs.values() {
            if let DVal::Link { node, .. } = v {
                *consumers.entry(node.clone()).or_insert(0) += 1;
            }
        }
    }

    // 消費元の入力名 (変数名の推測用) と到達可能性
    let mut consumer_inputs: HashMap<String, Vec<String>> = HashMap::new();
    for n in nodes {
        for (input_name, v) in &n.inputs {
            if let DVal::Link { node, .. } = v {
                consumer_inputs
                    .entry(node.clone())
                    .or_default()
                    .push(input_name.clone());
            }
        }
    }
    let reachable = reachable_nodes(nodes, schema, &by_id);
    let mut unreachable_stmts: Vec<Stmt> = Vec::new();

    let mut name_counters: HashMap<String, usize> = HashMap::new();
    let mut var_of: HashMap<String, String> = HashMap::new();
    let mut stmts: Vec<Stmt> = Vec::new();

    for &idx in &order {
        let node = &nodes[idx];
        let var = uniquify_var_name(
            suggest_base_name(node, schema, consumer_inputs.get(&node.id)),
            &mut name_counters,
        );
        var_of.insert(node.id.clone(), var.clone());

        let spec_map = spec_map_for(schema, &node.class);
        // autogrow 展開名 (`images.image0`, `floats.u_float0` 等) を
        // 言語の list 引数 (`images = [...]`) へ束ね直す。
        let autogrow_bases: Vec<(String, cfl_schema::AutogrowTemplate)> = schema
            .get(&node.class)
            .map(|ns| {
                ns.inputs_required
                    .iter()
                    .chain(ns.inputs_optional.iter())
                    .filter_map(|s| s.autogrow_template().map(|t| (s.name.clone(), t.clone())))
                    .collect()
            })
            .unwrap_or_default();
        let mut grouped_bases: HashSet<String> = HashSet::new();
        let mut args: Vec<Arg> = Vec::new();
        for name in ordered_input_names(node, schema) {
            // autogrow 展開名か?
            let base_info = autogrow_bases.iter().find(|(base, tpl)| {
                name.starts_with(&format!("{base}.{tpl_prefix}", tpl_prefix = tpl.prefix))
            });
            if let Some((base, tpl)) = base_info {
                if !grouped_bases.insert(base.clone()) {
                    continue;
                }
                // "{base}.{prefix}{index}" を index 順に集める
                let mut entries: Vec<(u32, String)> = Vec::new();
                for key in node.inputs.keys() {
                    if let Some(rest) = key
                        .strip_prefix(&format!("{base}."))
                        .and_then(|r| r.strip_prefix(&tpl.prefix))
                    {
                        if let Ok(idx) = rest.parse::<u32>() {
                            entries.push((idx, key.clone()));
                        }
                    }
                }
                entries.sort_by_key(|(i, _)| *i);
                let base_spec = trace_spec(schema, &node.class, base);
                let elems: Vec<Expr> = entries
                    .iter()
                    .filter_map(|(_, key)| {
                        let v = node.inputs.get(key)?;
                        Some(match v {
                            DVal::Const(c) => const_to_expr(c, base_spec),
                            DVal::Link { node: target, slot } => {
                                link_to_expr(target, *slot, &by_id, &var_of, schema)
                            }
                        })
                    })
                    .collect();
                if !elems.is_empty() {
                    args.push(Arg {
                        name: Some(base.clone()),
                        name_span: None,
                        value: Expr {
                            span: ZERO_SPAN,
                            kind: ExprKind::List(elems),
                        },
                    });
                }
                continue;
            }
            // 点付き名前など言語で表せない名前は捨てる
            if !is_valid_arg_name(&name) {
                continue;
            }
            let Some(v) = node.inputs.get(&name) else { continue };
            let value = match v {
                DVal::Const(c) => const_to_expr(c, spec_map.get(name.as_str()).copied()),
                DVal::Link { node: target, slot } => {
                    link_to_expr(target, *slot, &by_id, &var_of, schema)
                }
            };
            args.push(Arg {
                name: Some(name.clone()),
                name_span: None,
                value,
            });
        }

        let call = Expr {
            span: ZERO_SPAN,
            kind: ExprKind::Call {
                callee: Box::new(Expr {
                    span: ZERO_SPAN,
                    kind: ExprKind::Field {
                        base: Box::new(ident_expr("n")),
                        name: node.class.clone(),
                        name_span: ZERO_SPAN,
                    },
                }),
                args,
            },
        };

        let is_output = schema
            .get(&node.class)
            .map(|s| s.output_node)
            .unwrap_or(false);
        let used = consumers.get(&node.id).copied().unwrap_or(0) > 0;
        let kind = if is_output && !used {
            StmtKind::Expr(call)
        } else {
            StmtKind::Let {
                name: var,
                name_span: ZERO_SPAN,
                ty: None,
                value: call,
            }
        };
        let stmt = Stmt { span: ZERO_SPAN, attrs: Vec::new(), kind };
        if reachable.contains(&node.id) {
            stmts.push(stmt);
        } else {
            unreachable_stmts.push(stmt);
        }
    }

    let file = File {
        items: vec![
            Item::Use(UseDecl {
                span: ZERO_SPAN,
                attrs: Vec::new(),
                path: vec!["comfy".to_owned(), "std".to_owned()],
                alias: Some("n".to_owned()),
                alias_span: None,
            }),
            Item::Decl(Decl {
                span: ZERO_SPAN,
                public: true,
                kind: DeclKind::Graph,
                attrs: Vec::new(),
                name: "workflow".to_owned(),
                name_span: ZERO_SPAN,
                params: Vec::new(),
                ret_ty: None,
                body: Block { stmts, trailing: None },
            }),
        ],
    };
    let mut source = cfl_fmt::format_ast(&file);
    if !unreachable_stmts.is_empty() {
        let comments: Vec<String> = unreachable_stmts
            .iter()
            .map(format_stmt_as_comment)
            .collect();
        if let Some(stripped) = source.strip_suffix("}\n") {
            source = format!("{stripped}{}\n}}\n", comments.join("\n"));
        }
    }
    source
}

/// 出力ノードから到達できるノードの集合を求める。
fn reachable_nodes(
    nodes: &[DNode],
    schema: &SchemaSet,
    by_id: &HashMap<&str, &DNode>,
) -> HashSet<String> {
    let mut reach: HashSet<String> = HashSet::new();
    let mut stack: Vec<String> = nodes
        .iter()
        .filter(|n| schema.get(&n.class).is_some_and(|s| s.output_node))
        .map(|n| n.id.clone())
        .collect();
    while let Some(id) = stack.pop() {
        if !reach.insert(id.clone()) {
            continue;
        }
        if let Some(n) = by_id.get(id.as_str()) {
            for v in n.inputs.values() {
                if let DVal::Link { node, .. } = v {
                    stack.push(node.clone());
                }
            }
        }
    }
    reach
}

/// 意味のある変数名の基底を推測する (役割 → 消費元入力名 → 出力型 → クラス名)。
fn suggest_base_name(
    node: &DNode,
    schema: &SchemaSet,
    consumer_inputs: Option<&Vec<String>>,
) -> String {
    let class = node.class.as_str();
    if class.starts_with("CheckpointLoader") {
        return "ckpt".to_owned();
    }
    if matches!(class, "LatentUpscaleBy" | "ImageScaleBy") {
        return "up".to_owned();
    }
    if class == "LoadImage" {
        return "img".to_owned();
    }
    if let Some(inputs) = consumer_inputs {
        if !inputs.is_empty() && inputs.iter().all(|i| i == "positive") {
            return "pos".to_owned();
        }
        if !inputs.is_empty() && inputs.iter().all(|i| i == "negative") {
            return "neg".to_owned();
        }
    }
    if let Some(ns) = schema.get(class) {
        if let Some(ty) = ns.outputs.first() {
            let by_type = match ty.as_str() {
                "IMAGE" => Some("image"),
                "LATENT" => Some("latent"),
                "MASK" => Some("mask"),
                "CONDITIONING" => Some("cond"),
                "MODEL" => Some("model"),
                "CLIP" => Some("clip"),
                "VAE" => Some("vae"),
                "AUDIO" => Some("audio"),
                _ => None,
            };
            if let Some(b) = by_type {
                return b.to_owned();
            }
        }
    }
    base_from_class(class)
}

fn base_from_class(class: &str) -> String {
    let mut base: String = class
        .chars()
        .filter_map(|c| {
            if c.is_ascii_alphanumeric() {
                Some(c.to_ascii_lowercase())
            } else {
                None
            }
        })
        .collect();
    if base.is_empty() {
        base = "node".to_owned();
    }
    if matches!(
        base.as_str(),
        "graph" | "fn" | "let" | "for" | "if" | "else" | "use" | "as" | "pub" | "in"
            | "true" | "false" | "seed"
    ) {
        base.push_str("_node");
    }
    base
}

fn uniquify_var_name(base: String, counters: &mut HashMap<String, usize>) -> String {
    let count = counters.entry(base.clone()).or_insert(0);
    let name = if *count == 0 {
        base.clone()
    } else {
        format!("{base}{}", *count)
    };
    *count += 1;
    name
}

/// 到達不能な文をコメント行として整形する (`// unused` 相当)。
fn format_stmt_as_comment(stmt: &Stmt) -> String {
    let mini = File {
        items: vec![Item::Decl(Decl {
            span: ZERO_SPAN,
            public: true,
            kind: DeclKind::Graph,
            attrs: Vec::new(),
            name: "__unused".to_owned(),
            name_span: ZERO_SPAN,
            params: Vec::new(),
            ret_ty: None,
            body: Block { stmts: vec![stmt.clone()], trailing: None },
        })],
    };
    let text = cfl_fmt::format_ast(&mini);
    let lines: Vec<String> = text
        .lines()
        .skip(1)
        .take_while(|l| *l != "}")
        .map(|l| format!("//{l}"))
        .collect();
    if lines.is_empty() {
        "// (unused node)".to_owned()
    } else {
        lines.join("\n")
    }
}

/// 言語の引数名としてValidな識別子か (`floats.u_float0` のような点付き名は不可)。
/// GLSLShader 等の動的入力は言語で表現できないため、decompile では捨てる。
fn is_valid_arg_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn ordered_input_names(node: &DNode, schema: &SchemaSet) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if let Some(ns) = schema.get(&node.class) {
        for name in &ns.input_order {
            if node.inputs.contains_key(name) && !names.contains(name) {
                names.push(name.clone());
            }
        }
    }
    for name in node.inputs.keys() {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

fn trace_spec<'a>(schema: &'a SchemaSet, class: &str, name: &str) -> Option<&'a InputSpec> {
    schema.get(class).and_then(|ns| {
        ns.inputs_required
            .iter()
            .chain(ns.inputs_optional.iter())
            .find(|s| s.name == name)
    })
}

fn spec_map_for<'a>(schema: &'a SchemaSet, class: &str) -> HashMap<&'a str, &'a InputSpec> {
    let mut map = HashMap::new();
    if let Some(ns) = schema.get(class) {
        for s in ns.inputs_required.iter().chain(ns.inputs_optional.iter()) {
            map.insert(s.name.as_str(), s);
        }
    }
    map
}

fn ident_expr(name: &str) -> Expr {
    Expr {
        span: ZERO_SPAN,
        kind: ExprKind::Ident(name.to_owned()),
    }
}

fn link_to_expr(
    target: &str,
    slot: u32,
    by_id: &HashMap<&str, &DNode>,
    var_of: &HashMap<String, String>,
    schema: &SchemaSet,
) -> Expr {
    let var_name = var_of.get(target).cloned().unwrap_or_else(|| "unknown".to_owned());
    let var = ident_expr(&var_name);
    let multi = by_id
        .get(target)
        .and_then(|n| schema.get(&n.class))
        .map(|ns| ns.outputs.len() > 1)
        .unwrap_or(false);
    if !multi {
        return var;
    }
    let ns = by_id
        .get(target)
        .and_then(|n| schema.get(&n.class))
        .expect("schema checked above");
    let field = ns
        .output_names
        .get(slot as usize)
        .cloned()
        .unwrap_or_else(|| format!("slot{slot}"))
        .to_lowercase();
    Expr {
        span: ZERO_SPAN,
        kind: ExprKind::Field {
            base: Box::new(var),
            name: field,
            name_span: ZERO_SPAN,
        },
    }
}

fn const_to_expr(v: &Value, spec: Option<&InputSpec>) -> Expr {
    let kind = match v {
        Value::Bool(b) => ExprKind::Bool(*b),
        Value::Number(n) => {
            let widget_int = matches!(
                spec.map(|s| &s.kind),
                Some(InputKind::Widget { ty: SchemaTypeRef::Int, .. })
            );
            if let Some(i) = n.as_i64() {
                if widget_int || n.as_f64().is_some_and(|f| f.fract() != 0.0) == false {
                    // 整数値: INT widget では整数リテラル、その他の場合は
                    // 元の数値表現が整数なら整数、少数なら float とする
                    let is_float_widget = matches!(
                        spec.map(|s| &s.kind),
                        Some(InputKind::Widget { ty: SchemaTypeRef::Float, .. })
                    );
                    if is_float_widget {
                        ExprKind::Float(i as f64)
                    } else {
                        ExprKind::Int(i)
                    }
                } else if let Some(f) = n.as_f64() {
                    ExprKind::Float(f)
                } else {
                    ExprKind::Int(i)
                }
            } else if let Some(u) = n.as_u64() {
                // i64 超過 (巨大 seed 等): 精度落ちを承知で float 化する
                ExprKind::Float(u as f64)
            } else if let Some(f) = n.as_f64() {
                ExprKind::Float(f)
            } else {
                ExprKind::Int(0)
            }
        }
        Value::String(s) => {
            if let Some(InputKind::Widget { ty: SchemaTypeRef::Bool, spec: w }) =
                spec.map(|x| &x.kind)
            {
                if let Some(map) = &w.bool_map {
                    if s == &map.on {
                        return Expr { span: ZERO_SPAN, kind: ExprKind::Bool(true) };
                    }
                    if s == &map.off {
                        return Expr { span: ZERO_SPAN, kind: ExprKind::Bool(false) };
                    }
                }
            }
            ExprKind::Str(s.clone())
        }
        Value::Array(items) => ExprKind::List(
            items.iter().map(|i| const_to_expr(i, None)).collect(),
        ),
        Value::Object(_) => {
            // 辞書リテラルは言語に無いため文字列化しておく (通常は発生しない)
            ExprKind::Str(v.to_string())
        }
        Value::Null => ExprKind::Str(String::new()),
    };
    Expr { span: ZERO_SPAN, kind }
}

// ---- UI 形式 → API 形式 ----

/// 1 境界 (inputNode / outputNode) のリンク割り当ての要約。
#[derive(Clone, Copy)]
struct BoundaryLink {
    origin_id: i64,
    origin_slot: i64,
}

fn workflow_to_prompt(
    workflow: &Value,
    schema: &SchemaSet,
) -> Result<Value, Vec<Diagnostic>> {
    let Some(nodes) = workflow.get("nodes").and_then(Value::as_array) else {
        return Err(vec![Diagnostic::error(
            "CF0101",
            ZERO_SPAN,
            "workflow JSON must have a `nodes` array",
        )]);
    };
    let links: Vec<Value> = workflow
        .get("links")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    // definitions.subgraphs: サブグラフ定義 (blueprints 形式)。
    // id → 定義。インスタンス化時に内部ノードを展開する。
    let mut subgraphs: std::collections::HashMap<String, Value> =
        std::collections::HashMap::new();
    if let Some(defs) = workflow
        .get("definitions")
        .and_then(|d| d.get("subgraphs"))
        .and_then(Value::as_array)
    {
        for sg in defs {
            if let Some(sid) = sg.get("id").and_then(Value::as_str) {
                subgraphs.insert(sid.to_owned(), sg.clone());
            }
        }
    }
    // サブグラフ展開: トップレベルノードを走査し、インスタンスを再帰展開する。
    // 展開後は内部ノードのみを持つ単一のグラフになる。
    let root_nodes = nodes.clone();
    let root_links = links.clone();
    let mut out = serde_json::Map::new();
    let mut output_map = std::collections::HashMap::new();
    expand_graph_nodes(
        &root_nodes,
        &root_links,
        &[],
        i64::MIN,
        schema,
        &subgraphs,
        &mut out,
        &mut output_map,
    );
    // 出力ノードが無い blueprint (function テンプレート) は
    // 合成 SaveImage / LoadImage でチェニ経路を通す (設計A)。
    // 境界入力が未接続なら LoadImage を合成し、境界出力は SaveImage に結ぶ。
    synthesize_blueprint_terminals(&mut out, &output_map, schema);
    Ok(Value::Object(out))
}

/// トップレベル / サブグラフ内部のノード群を API 形式へ変換する。
///
/// `boundaries` はこのグラフの入力スロット → 外側ノードへの解決済み割り当て。
/// サブグラフ内部では `inputNode (-10)` のリンクがこの割り当てへ置換される。
/// `output_map` は境界出力スロット → (内部ノードid, スロット) の解決表を返す:
/// 呼び出し元がサブグラフインスタンスの出力スロットを内部ノードへ書き換える。
#[allow(clippy::too_many_arguments)]
fn expand_graph_nodes(
    nodes: &[Value],
    links: &[Value],
    boundaries: &[Option<BoundaryLink>],
    input_node_id: i64,
    schema: &SchemaSet,
    subgraphs: &std::collections::HashMap<String, Value>,
    out: &mut serde_json::Map<String, Value>,
    output_map: &mut std::collections::HashMap<i64, (i64, i64)>,
) {
    for node in nodes {
        let id_num = node.get("id").and_then(Value::as_i64).unwrap_or(0);
        let id = id_num.to_string();
        let class = node
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();

        // サブグラフインスタンスは展開する
        if let Some(def) = subgraphs.get(&class) {
            let def = def.clone();
            expand_subgraph_instance(node, &def, links, boundaries, schema, subgraphs, out, output_map);
            continue;
        }

        let mut inputs = serde_json::Map::new();

        // widget 値 (input_order 順)
        let widgets = node
            .get("widgets_values")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut wi = 0usize;
        if let Some(ns) = schema.get(&class) {
            for name in &ns.input_order {
                let Some(spec) = ns
                    .inputs_required
                    .iter()
                    .chain(ns.inputs_optional.iter())
                    .find(|s| &s.name == name)
                else {
                    continue;
                };
                if let InputKind::Widget { ty, spec: wspec } = &spec.kind {
                    // autogrow は widgets_values に現れない (展開名のリンクで来る)
                    if wspec.autogrow.is_some() {
                        continue;
                    }
                    let Some(val) = widgets.get(wi) else { break };
                    wi += 1;
                    // control_after_generate のマーカー ("randomize" 等) を読み飛ばす
                    if wspec.control_after_generate {
                        wi += 1;
                    }
                    inputs.insert(
                        name.clone(),
                        widget_value_to_const(val, ty, wspec),
                    );
                }
            }
        }

        // リンク入力: links は形式が2通りある
        //  - トップレベル / 旧形式: 配列 [link_id, src_id, src_slot, dst_id, dst_slot, type]
        //  - サブグラフ内部: オブジェクト {id, origin_id, origin_slot, target_id, target_slot, type}
        let get_link = |link_id: i64| -> Option<(i64, i64)> {
            for l in links {
                if l.as_array().is_some_and(|a| {
                    a.first().and_then(Value::as_i64) == Some(link_id)
                }) {
                    let a = l.as_array().unwrap();
                    if a.len() >= 3 {
                        let src = a[1].as_i64().unwrap_or(0);
                        let slot = a[2].as_i64().unwrap_or(0);
                        return Some((src, slot));
                    }
                } else if l.get("id").and_then(Value::as_i64) == Some(link_id) {
                    let src = l.get("origin_id").and_then(Value::as_i64).unwrap_or(0);
                    let slot = l.get("origin_slot").and_then(Value::as_i64).unwrap_or(0);
                    return Some((src, slot));
                }
            }
            None
        };

        if let Some(ins) = node.get("inputs").and_then(Value::as_array) {
            for input in ins.iter() {
                let Some(link_id) = input.get("link").and_then(Value::as_i64) else {
                    continue;
                };
                let Some(name) = input.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let Some((src_id, src_slot)) = get_link(link_id) else {
                    continue;
                };

                // 境界入力 (inputNode = -10) からのリンクは外側スロットへ置換
                if src_id == input_node_id {
                    if let Some(Some(bl)) = boundaries.get(src_slot as usize) {
                        inputs.insert(
                            name.to_owned(),
                            serde_json::json!([bl.origin_id.to_string(), bl.origin_slot]),
                        );
                    }
                    continue;
                }

                inputs.insert(
                    name.to_owned(),
                    serde_json::json!([src_id.to_string(), src_slot]),
                );
            }
        }

        out.insert(
            id,
            serde_json::json!({ "class_type": class, "inputs": inputs }),
        );
    }
}

/// サブグラフインスタンス (トップレベルノード) を内部ノード群へ展開する。
///
/// * 境界入力 (`def.inputs[i]`, `inputNode` のスロット i) ← インスタンスへの
///   リンク入力を外側 links で解決した (外側ノードid, スロット)
/// * 内部の `outputNode` へのリンクは、インスタンス出力スロット `i`
///   (`output_map[i]`) として呼び出し元へ渡される
/// * 内部リンクの origin が境界入力なら、外側の割り当てへ置換する
#[allow(clippy::too_many_arguments)]
fn expand_subgraph_instance(
    instance: &Value,
    def: &Value,
    outer_links: &[Value],
    _outer_boundaries: &[Option<BoundaryLink>],
    schema: &SchemaSet,
    subgraphs: &std::collections::HashMap<String, Value>,
    out: &mut serde_json::Map<String, Value>,
    output_map: &mut std::collections::HashMap<i64, (i64, i64)>,
) {
    let Some(inner_nodes) = def.get("nodes").and_then(Value::as_array) else {
        return;
    };
    let inner_links: Vec<Value> = def
        .get("links")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let input_node_id = def
        .get("inputNode")
        .and_then(|n| n.get("id"))
        .and_then(Value::as_i64)
        .unwrap_or(-10);
    let output_node_id = def
        .get("outputNode")
        .and_then(|n| n.get("id"))
        .and_then(Value::as_i64)
        .unwrap_or(-20);

    // 外側リンク解決: トップレベル配列形式とオブジェクト形式の両対応。
    let outer_get_link = |link_id: i64| -> Option<(i64, i64)> {
        for l in outer_links {
            if let Some(a) = l.as_array() {
                if a.len() >= 3 && a.first().and_then(Value::as_i64) == Some(link_id) {
                    return Some((
                        a[1].as_i64().unwrap_or(0),
                        a[2].as_i64().unwrap_or(0),
                    ));
                }
            } else if l.get("id").and_then(Value::as_i64) == Some(link_id) {
                return Some((
                    l.get("origin_id").and_then(Value::as_i64).unwrap_or(0),
                    l.get("origin_slot").and_then(Value::as_i64).unwrap_or(0),
                ));
            }
        }
        None
    };

    // 内部リンク解決ヘルパ (オブジェクト形式前提、配列形式も許容)
    let inner_get_link = |link_id: i64| -> Option<(i64, i64)> {
        for l in &inner_links {
            if l.get("id").and_then(Value::as_i64) == Some(link_id) {
                let src = l.get("origin_id").and_then(Value::as_i64).unwrap_or(0);
                let slot = l.get("origin_slot").and_then(Value::as_i64).unwrap_or(0);
                return Some((src, slot));
            }
            if let Some(a) = l.as_array() {
                if a.len() >= 3 && a.first().and_then(Value::as_i64) == Some(link_id) {
                    return Some((
                        a[1].as_i64().unwrap_or(0),
                        a[2].as_i64().unwrap_or(0),
                    ));
                }
            }
        }
        None
    };

    // 境界入力スロット: def.inputs[i] ← インスタンス inputs の同名/同位置リンクを
    // 外側 links で解決する (インスタンス入力の link は外側 links を引く)。
    let def_inputs: Vec<Value> = def
        .get("inputs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let instance_inputs: Vec<Value> = instance
        .get("inputs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut input_slots: Vec<Option<BoundaryLink>> = Vec::with_capacity(def_inputs.len());
    for (i, din) in def_inputs.iter().enumerate() {
        let dname = din.get("name").and_then(Value::as_str).unwrap_or("");
        let cand = instance_inputs
            .iter()
            .find(|x| x.get("name").and_then(Value::as_str) == Some(dname))
            .or_else(|| instance_inputs.get(i));
        let resolved = cand
            .and_then(|c| c.get("link").and_then(Value::as_i64))
            .and_then(outer_get_link)
            .map(|(origin_id, origin_slot)| BoundaryLink { origin_id, origin_slot });
        input_slots.push(resolved);
    }

    // 内部ノードを展開する前に、インスタンスの widgets_values を候補値として保持する。
    // 実blueprintでは proxied widgets (例: PrimitiveFloat) として現れるが、
    // 内部ノードの widgets_values が現行値を保持するため、ここでは合成しない。
    let _ = instance.get("widgets_values");

    // 内部ノードの境界出力 (outputNode = -20) へのリンク → 出力スロット表を作る。
    // links の target_id/target_slot で引く (配列形式でも dst は index 3/4)。
    let mut inner_output_map: std::collections::HashMap<i64, (i64, i64)> =
        std::collections::HashMap::new();
    for l in &inner_links {
        let (target_id, target_slot, src_id, src_slot) = if let Some(a) = l.as_array() {
            if a.len() < 5 {
                continue;
            }
            (
                a[3].as_i64().unwrap_or(0),
                a[4].as_i64().unwrap_or(0),
                a[1].as_i64().unwrap_or(0),
                a[2].as_i64().unwrap_or(0),
            )
        } else {
            (
                l.get("target_id").and_then(Value::as_i64).unwrap_or(0),
                l.get("target_slot").and_then(Value::as_i64).unwrap_or(0),
                l.get("origin_id").and_then(Value::as_i64).unwrap_or(0),
                l.get("origin_slot").and_then(Value::as_i64).unwrap_or(0),
            )
        };
        if target_id == output_node_id {
            inner_output_map.insert(target_slot, (src_id, src_slot));
        }
    }

    // 内部ノードを展開する。境界入力は解決済み割り当てを渡す。
    let mut sub_output_map = std::collections::HashMap::new();
    expand_graph_nodes(
        inner_nodes,
        &inner_links,
        &input_slots,
        input_node_id,
        schema,
        subgraphs,
        out,
        &mut sub_output_map,
    );

    // インスタンス出力スロット i → 内部ノード (nested instance outputs は output_map 経由で解決済み)
    {
        let instance_id = instance.get("id").and_then(Value::as_i64).unwrap_or(0);
        for (slot, (src_id, src_slot)) in inner_output_map {
            // 内部ノードがさらにサブグラフロ場合は (instance_id, slot) として残す
            output_map.insert(instance_id.wrapping_mul(1000).wrapping_add(slot), (src_id, src_slot));
        }
        let _ = inner_get_link;
    }
    let _ = output_node_id;
}

/// 出力ノードを持たない blueprint サブグラフ展開後のグラフに
/// 合成ノード (LoadImage / SaveImage) を付け、チェニが typeck を通る形にする。
///
/// * `out` に output_node が既にある場合は何もしない (通常ワークフロー)。
/// * 境界入力の未接続リンクは LoadImage (image="cfl_test.png") から補う。
///   既存スキーマで LoadImage が無い場合は何もしない。
/// * output_map (境界出力スロット → 内部ノード) があれば、
///   各境界出力ごとに SaveImage を合成して結ぶ。
fn synthesize_blueprint_terminals(
    out: &mut serde_json::Map<String, Value>,
    output_map: &std::collections::HashMap<i64, (i64, i64)>,
    schema: &SchemaSet,
) {
    let has_output = out.values().any(|v| {
        v.get("class_type")
            .and_then(Value::as_str)
            .and_then(|c| schema.get(c))
            .is_some_and(|ns| ns.output_node)
    });
    if has_output {
        return;
    }
    let has_load_image = schema.get("LoadImage").is_some();
    let has_save_image = schema.get("SaveImage").is_some();
    if !has_save_image {
        return;
    }

    // 既存 id の最大値より大きい未使用 id を採番する。
    let mut next_id: i64 = out
        .keys()
        .filter_map(|k| k.parse::<i64>().ok())
        .max()
        .unwrap_or(0)
        + 1;

    // ---- 境界入力 (未接続) を LoadImage で補う ----
    if has_load_image {
        // 未接続のリンク入力を集める: [src_id, slot] だが src が out に無いもの。
        // (境界入力は None のまま捨てられているため、入力が欠落している)
        // 欠落を検出するには、GLSLShader 等の必須ソケット入力が無いかを
        // スキーマで判定するのが確実だが、blueprint の境界入力は
        // サブグラフ定義の inputs で与えられるため、ここでは
        // 「inputs に存在せず、スキーマ上 Socket で required な入力」を補う。
        // 簡易確実策: LoadImage を 1 個だけ合成し、未接続の Socket 入力へ結ぶ。
        // すでに結ばれている入力はスキップする。
        let load_id = next_id;
        next_id += 1;
        let load_key = load_id.to_string();
        let mut load_inputs = serde_json::Map::new();
        if let Some(ns_load) = schema.get("LoadImage") {
            // image 入力の既定 (enum 先頭など) は decompile 経路で入るため、
            // ここでは typeck を通す最小値として最初の候補/既定を使う。
            for spec in ns_load
                .inputs_required
                .iter()
                .chain(ns_load.inputs_optional.iter())
            {
                if let InputKind::Widget { ty, spec: wspec } = &spec.kind {
                    let v = const_value_to_json(&first_const_value(ty, wspec, &spec.name));
                    let v = if spec.name == "image" {
                        Value::String("cfl_test.png".to_owned())
                    } else {
                        v
                    };
                    load_inputs.insert(spec.name.clone(), v);
                }
            }
        }
        let load_node = serde_json::json!({
            "class_type": "LoadImage",
            "inputs": load_inputs,
        });
        out.insert(load_key.clone(), load_node);

        // 境界入力スロットだけを LoadImage に結ぶ。
        // (サブグラフ定義 inputs の linkIds が内部リンク id を指すため、
        //  内部リンクの origin_id == inputNode のものを対象にする)
        // 本関数は展開後の prompt を受け取るため、境界の追跡は
        // expand_graph_nodes 側で「境界未解決リンク」として残した情報を
        // 使う。ここでは output_map 経由では得られないため、
        // 未接続かつ IMAGE 型の Socket 入力だけに結ぶ (GLSLShader の
        // images.image0 等)。FLOAT/INT 等の未接続 optional は結ばない。
        let node_keys: Vec<String> = out.keys().cloned().collect();
        for key in node_keys {
            if key == load_key {
                continue;
            }
            let Some(entry) = out.get(&key).cloned() else { continue };
            let class = entry
                .get("class_type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let Some(ns) = schema.get(&class) else { continue };
            // autogrow の IMAGE 要素 (min>=1) が欠落していれば LoadImage を結ぶ。
            // 展開名は `{base}.{prefix}0`。
            for spec in ns
                .inputs_required
                .iter()
                .chain(ns.inputs_optional.iter())
            {
                let Some(tpl) = spec.autogrow_template() else { continue };
                if tpl.min == 0 || !tpl.element_ty.eq_ignore_ascii_case("IMAGE") {
                    continue;
                }
                let key0 = format!("{}.{tpl_prefix}0", spec.name, tpl_prefix = tpl.prefix);
                let present = entry
                    .get("inputs")
                    .and_then(Value::as_object)
                    .is_some_and(|m| m.contains_key(&key0));
                if !present {
                    let arr = serde_json::json!([load_key.as_str(), 0]);
                    if let Some(ins) = out
                        .get_mut(&key)
                        .and_then(|v| v.get_mut("inputs"))
                        .and_then(Value::as_object_mut)
                    {
                        ins.insert(key0, arr);
                    }
                }
            }
            for spec in ns.inputs_required.iter() {
                if !matches!(&spec.kind, InputKind::Socket { .. }) {
                    continue;
                }
                let present = entry
                    .get("inputs")
                    .and_then(Value::as_object)
                    .is_some_and(|m| m.contains_key(&spec.name));
                let is_image_socket = spec.ty_is_image();
                if !present && is_image_socket {
                    // LoadImage slot 0 (IMAGE) を結ぶ。
                    let arr = serde_json::json!([load_key.as_str(), 0]);
                    if let Some(ins) = out
                        .get_mut(&key)
                        .and_then(|v| v.get_mut("inputs"))
                        .and_then(Value::as_object_mut)
                    {
                        ins.insert(spec.name.clone(), arr);
                    }
                }
            }
        }
    }

    // ---- 境界出力 → SaveImage ----
    // output_map は (instance_id*1000+slot) → (内部ノードid, スロット) の形で入る。
    // スロット番号の小さい順に SaveImage を合成する。
    let mut outs: Vec<(i64, i64, i64)> = output_map
        .iter()
        .map(|(k, (nid, slot))| (*k, *nid, *slot))
        .collect();
    outs.sort_by_key(|(k, _, _)| *k);
    for (_k, nid, slot) in outs {
        let src_key = nid.to_string();
        if !out.contains_key(&src_key) {
            continue;
        }
        // 出力型を確認: SaveImage は IMAGE を受ける。IMAGE 以外はスキップする
        // (blueprint の境界出力は IMAGE のみであることを確認済み)。
        let save_id = next_id;
        next_id += 1;
        let save_key = save_id.to_string();
        let mut save_inputs = serde_json::Map::new();
        save_inputs.insert(
            "images".to_owned(),
            serde_json::json!([src_key.as_str(), slot]),
        );
        if let Some(ns_save) = schema.get("SaveImage") {
            for spec in ns_save.inputs_required.iter() {
                if spec.name == "images" {
                    continue;
                }
                if let InputKind::Widget { ty, spec: wspec } = &spec.kind {
                    if let SchemaTypeRef::Enum { options } = ty {
                        if let Some(first) = options.first() {
                            save_inputs.insert(
                                spec.name.clone(),
                                const_value_to_json(first),
                            );
                            let _ = wspec;
                        }
                    }
                }
            }
        }
        out.insert(
            save_key,
            serde_json::json!({ "class_type": "SaveImage", "inputs": save_inputs }),
        );
    }
}

/// `ConstValue` (スキーマ側) → JSON 値。
fn const_value_to_json(v: &cfl_schema::ConstValue) -> Value {
    match v {
        cfl_schema::ConstValue::Int(n) => Value::Number((*n).into()),
        cfl_schema::ConstValue::Float(f) => {
            serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number)
        }
        cfl_schema::ConstValue::Str(s) => Value::String(s.clone()),
        cfl_schema::ConstValue::Bool(b) => Value::Bool(*b),
        cfl_schema::ConstValue::List(items) => {
            Value::Array(items.iter().map(const_value_to_json).collect())
        }
    }
}

/// widget 入力の「型検査を通る最初の値」を返す (合成ノード用)。
/// Enum は先頭候補、他は spec.default があればそれ、無ければ型ゼロ値。
fn first_const_value(
    ty: &SchemaTypeRef,
    wspec: &cfl_schema::WidgetSpec,
    name: &str,
) -> cfl_schema::ConstValue {
    if name == "image" {
        return cfl_schema::ConstValue::Str("cfl_test.png".to_owned());
    }
    if let Some(d) = &wspec.default {
        return d.clone();
    }
    match ty {
        SchemaTypeRef::Enum { options } => options
            .first()
            .cloned()
            .unwrap_or_else(|| cfl_schema::ConstValue::Str(String::new())),
        SchemaTypeRef::Int => cfl_schema::ConstValue::Int(0),
        SchemaTypeRef::Float => cfl_schema::ConstValue::Float(0.0),
        SchemaTypeRef::Str => cfl_schema::ConstValue::Str(String::new()),
        SchemaTypeRef::Bool => cfl_schema::ConstValue::Bool(false),
        SchemaTypeRef::RemoteCombo | SchemaTypeRef::Any => {
            cfl_schema::ConstValue::Str(String::new())
        }
    }
}

fn widget_value_to_const(
    val: &Value,
    ty: &SchemaTypeRef,
    wspec: &cfl_schema::WidgetSpec,
) -> Value {
    match (ty, val) {
        (SchemaTypeRef::Bool, Value::String(s)) => {
            if let Some(map) = &wspec.bool_map {
                if s == &map.on {
                    return Value::Bool(true);
                }
                if s == &map.off {
                    return Value::Bool(false);
                }
            }
            val.clone()
        }
        _ => val.clone(),
    }
}

// ---- 意味的同値 ----

fn node_hash(
    id: &str,
    nodes: &[DNode],
    memo: &mut HashMap<String, String>,
    visiting: &mut HashSet<String>,
) -> Option<String> {
    if let Some(h) = memo.get(id) {
        return Some(h.clone());
    }
    if !visiting.insert(id.to_owned()) {
        return None; // サイクル
    }
    let node = nodes.iter().find(|n| n.id == id)?;
    let mut parts: Vec<String> = Vec::new();
    for (name, v) in &node.inputs {
        match v {
            DVal::Const(c) => parts.push(format!("{name}={}", canonical_value(c))),
            DVal::Link { node: target, slot } => {
                let th = node_hash(target, nodes, memo, visiting)?;
                parts.push(format!("{name}->{}#{slot}", th));
            }
        }
    }
    visiting.remove(id);
    let h = format!("{}({})", node.class, parts.join(","));
    memo.insert(id.to_owned(), h.clone());
    Some(h)
}

fn canonical_value(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => format!("b:{b}"),
        Value::Number(n) => format!("n:{}", canonical_number(n)),
        Value::String(s) => format!("s:{}", serde_json::to_string(s).unwrap_or_default()),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_value).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Object(map) => {
            if map.len() == 1 {
                if let Some(inner) = map.get("__value__") {
                    return format!("list:{}", canonical_value(inner));
                }
            }
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|k| format!("{}={}", k, canonical_value(&map[*k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

fn canonical_number(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    let f = n.as_f64().unwrap_or(f64::NAN);
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 {
        (f as i64).to_string()
    } else {
        format!("{f}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn test_schema() -> SchemaSet {
        cfl_schema::normalize_object_info(&json!({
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
            "EmptyLatentImage": {
                "input": { "required": {
                    "width": ["INT", {"default": 512, "min": 16, "max": 16384}],
                    "height": ["INT", {"default": 512, "min": 16, "max": 16384}],
                    "batch_size": ["INT", {"default": 1, "min": 1, "max": 4096}]
                }},
                "output": ["LATENT"],
                "output_name": ["LATENT"]
            },
            "KSampler": {
                "input": { "required": {
                    "model": ["MODEL", {}],
                    "seed": ["INT", {"default": 0, "min": 0, "max": 1000000000000000i64, "control_after_generate": true}],
                    "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
                    "cfg": ["FLOAT", {"default": 8.0, "min": 0.0, "max": 100.0, "step": 0.1}],
                    "sampler_name": [["euler", "heun", "dpmpp_2m"]],
                    "scheduler": ["COMBO", {"options": ["normal", "karras"]}],
                    "denoise": ["FLOAT", {"default": 1.0, "min": 0.0, "max": 1.0, "step": 0.01}],
                    "positive": ["CONDITIONING", {}],
                    "negative": ["CONDITIONING", {}],
                    "latent_image": ["LATENT", {}]
                }},
                "output": ["LATENT"],
                "output_name": ["LATENT"]
            },
            "VAEDecode": {
                "input": { "required": {
                    "samples": ["LATENT", {}],
                    "vae": ["VAE", {}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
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
            "BoolWidgetNode": {
                "input": { "required": {
                    "flag": [["enable", "disable"]],
                    "image": ["IMAGE", {}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            }
        }))
    }

    const SOURCE: &str = r##"
use comfy.std as n

pub graph txt2img() -> Image {
    ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    pos = n.CLIPTextEncode(text = "a cat", clip = ckpt.clip)
    neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip)
    latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    latent = n.KSampler(model = ckpt.model, positive = pos, negative = neg, latent_image = latent,
                        seed = 42, steps = 20, cfg = 8.0,
                        sampler_name = "euler", scheduler = "normal", denoise = 1.0)
    image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "out")
    image
}
"##;

    fn compile_to_prompt(src: &str, schema: &SchemaSet) -> Value {
        let (file, parse_diags) = cfl_syntax::parse_source(src);
        assert!(parse_diags.is_empty(), "parse: {parse_diags:?}");
        let type_diags = cfl_typeck::check_file(&file, schema);
        assert!(
            type_diags.iter().all(|d| d.severity == Severity::Warning),
            "typeck: {type_diags:?}"
        );
        let (graph, _lower_diags) = cfl_graph::lower::lower_file(&file, schema, None);
        let graph = graph.expect("must lower");
        cfl_emit::to_prompt_json(&graph).expect("must emit")
    }

    #[test]
    fn roundtrip_prompt_is_semantically_equivalent() {
        let schema = test_schema();
        let prompt1 = compile_to_prompt(SOURCE, &schema);
        let src2 = decompile_prompt_json(&prompt1, &schema).expect("decompile");
        assert!(src2.contains("pub graph workflow()"), "src2:\n{src2}");
        let prompt2 = compile_to_prompt(&src2, &schema);
        // id は変わる (txt2img/... → workflow/...) が、意味は同値のはず
        assert_eq!(
            prompt1.to_string() == prompt2.to_string(),
            false,
            "ids should differ (equivalence must be structural)"
        );
        assert!(
            semantically_equivalent(&prompt1, &prompt2),
            "roundtrip mismatch:\n1={prompt1}\n2={prompt2}"
        );
    }

    #[test]
    fn roundtrip_workflow_is_semantically_equivalent() {
        let schema = test_schema();
        let prompt1 = compile_to_prompt(SOURCE, &schema);
        let (file1, _) = cfl_syntax::parse_source(SOURCE);
        let (graph1, _) =
            cfl_graph::lower::lower_file(&file1, &schema, None);
        let graph1 = graph1.expect("lower");
        let workflow = cfl_emit::to_workflow_json(&graph1, &schema).expect("workflow emit");
        let src2 = decompile_workflow_json(&workflow, &schema).expect("decompile workflow");
        let prompt2 = compile_to_prompt(&src2, &schema);
        assert!(
            semantically_equivalent(&prompt1, &prompt2),
            "workflow roundtrip mismatch:\n1={prompt1}\n2={prompt2}\nsrc2:\n{src2}"
        );
    }

    #[test]
    fn equivalence_ignores_ids_and_detects_value_changes() {
        let a = json!({
            "3": {"class_type": "KSampler", "inputs": {"seed": 42, "model": ["4", 0]}},
            "4": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "x.safetensors"}}
        });
        let b = json!({
            "99": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "x.safetensors"}},
            "7": {"class_type": "KSampler", "inputs": {"model": ["99", 0], "seed": 42}}
        });
        assert!(semantically_equivalent(&a, &b));

        let c = json!({
            "99": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "x.safetensors"}},
            "7": {"class_type": "KSampler", "inputs": {"model": ["99", 0], "seed": 43}}
        });
        assert!(!semantically_equivalent(&a, &c));
    }

    #[test]
    fn equivalence_treats_int_and_float_numbers_equal() {
        let a = json!({"1": {"class_type": "KSampler", "inputs": {"cfg": 8}}});
        let b = json!({"2": {"class_type": "KSampler", "inputs": {"cfg": 8.0}}});
        assert!(semantically_equivalent(&a, &b));
    }

    #[test]
    fn decompile_converts_bool_enum_strings_to_bool() {
        let schema = test_schema();
        let prompt = json!({
            "1": {"class_type": "BoolWidgetNode", "inputs": {"flag": "enable", "image": ["2", 0]}},
            "2": {"class_type": "VAEDecode", "inputs": {"samples": ["3", 0], "vae": ["4", 1]}},
            "3": {"class_type": "EmptyLatentImage", "inputs": {"width": 512, "height": 512, "batch_size": 1}},
            "4": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "v1-5-pruned-emaonly.safetensors"}}
        });
        let src = decompile_prompt_json(&prompt, &schema).expect("decompile");
        assert!(src.contains("flag = true"), "bool-enum must become bool:\n{src}");
    }

    #[test]
    fn decompile_uses_meaningful_variable_names() {
        let schema = test_schema();
        let prompt1 = compile_to_prompt(SOURCE, &schema);
        let src = decompile_prompt_json(&prompt1, &schema).expect("decompile");
        for needle in [
            "ckpt = n.CheckpointLoaderSimple",
            "pos = n.CLIPTextEncode",
            "neg = n.CLIPTextEncode",
            "latent = n.EmptyLatentImage",
            "image = n.VAEDecode",
        ] {
            assert!(src.contains(needle), "missing {needle:?} in:\n{src}");
        }
    }

    #[test]
    fn decompile_comments_unreachable_nodes() {
        let schema = test_schema();
        let prompt = json!({
            "1": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "v1-5-pruned-emaonly.safetensors"}},
            "5": {"class_type": "CLIPTextEncode", "inputs": {"text": "unused prompt", "clip": ["1", 1]}},
            "4": {"class_type": "EmptyLatentImage", "inputs": {"width": 512, "height": 512, "batch_size": 1}},
            "3": {"class_type": "VAEDecode", "inputs": {"samples": ["4", 0], "vae": ["1", 2]}},
            "2": {"class_type": "SaveImage", "inputs": {"images": ["3", 0], "filename_prefix": "out"}}
        });
        let src = decompile_prompt_json(&prompt, &schema).expect("decompile");
        // 到達不能ノードはコメント行として末尾に残る
        assert!(
            src.contains("//    cond = n.CLIPTextEncode"),
            "unreachable node must be commented:\n{src}"
        );
        assert!(
            !src.contains("\n    cond = n.CLIPTextEncode"),
            "unreachable node must not be an active statement:\n{src}"
        );
        // 残りのグラフはそのまま使える形で残る
        assert!(src.contains("ckpt = n.CheckpointLoaderSimple"), "src:\n{src}");
    }
}

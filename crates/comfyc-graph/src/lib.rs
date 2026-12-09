//! グラフ IR (M0)。仕様: `docs/design/02-architecture.md` §5。
//!
//! 言語処理 (パース・型検査) を経ず、手書きでも組み立てられる純粋なデータモデル。
//! `comfyc-emit` がこれを API 形式 JSON に変換する。

pub mod lower;

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

/// グラフ内で一意な決定的 id (パスベース、01 §5.7)。API JSON では文字列キー。
pub type NodeId = String;
/// ノードクラス名 ("KSampler" 等)。
pub type ClassRef = String;
/// 入力名。
pub type InputName = String;

/// 定数値 (コンパイル時に確定する widget 値)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ConstValue {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    List(Vec<ConstValue>),
}

/// 入力値の種類。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InputValue {
    /// JSON にインラインされる定数。
    Const(ConstValue),
    /// 別ノードの出力へのリンク (slot は出力インデックス)。
    Link { node: NodeId, slot: u32 },
    /// アプリ側パラメータの穴 (bundle.json で差し替えられる)。
    Param { index: u32 },
    /// 省略 (JSON に出さない。サーバ側デフォルトが使われる)。
    Defaulted,
}

/// グラフ中の 1 ノード。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub class: ClassRef,
    pub inputs: BTreeMap<InputName, InputValue>,
}

impl Node {
    pub fn new(id: impl Into<NodeId>, class: impl Into<ClassRef>) -> Self {
        Node { id: id.into(), class: class.into(), inputs: BTreeMap::new() }
    }

    pub fn with_input(mut self, name: impl Into<InputName>, value: InputValue) -> Self {
        self.inputs.insert(name.into(), value);
        self
    }
}

/// アプリ用パラメータ (param の宣言)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub index: u32,
    pub name: String,
    /// 型の文字列表現 (基本名。`int<64..=2048>` の絞り込みは下記 min/max へ)。
    pub ty: String,
    /// prompt.json への暫定値。None の場合は入力自体を出力しない
    /// (bundle 化時に json_path で解決するため、M0 では未使用を許容)。
    pub default: Option<ConstValue>,
    /// 宣言型の絞り込み範囲の下限 (`int<64..=2048>` の 64)。bundle の
    /// slider 範囲として widget 側の範囲と交差させて使う。
    #[serde(default)]
    pub min: Option<ConstValue>,
    /// 宣言型の絞り込み範囲の上限。`int` の排他的上限 (`..<2048>`) は
    /// 取り込み時に max-1 へ丸めるため、排他なのは float のみ。
    #[serde(default)]
    pub max: Option<ConstValue>,
    /// float の上限が排他的 (`float<0.0..1.0>`) か。UI の検証に使う。
    #[serde(default)]
    pub max_exclusive: bool,
    /// `list<T>` の要素型の基本名 (`list<float>` → `"float"`)。list 型以外は None。
    #[serde(default)]
    pub element_ty: Option<String>,
}

/// グラフ全体。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub params: Vec<Param>,
    /// 出力ノード id (暗黙ルート収集の結果)。
    pub outputs: Vec<NodeId>,
}

impl Graph {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn param_default(&self, index: u32) -> Option<&ConstValue> {
        self.params
            .iter()
            .find(|p| p.index == index)
            .and_then(|p| p.default.as_ref())
    }
}

/// サイクル検出エラー。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleError {
    pub node: NodeId,
}

impl std::fmt::Display for CycleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "dependency cycle involving node {:?}", self.node)
    }
}

impl std::error::Error for CycleError {}

#[derive(Clone, Copy, PartialEq)]
enum Visit {
    Temporary,
    Permanent,
}

/// トポロジカル順 (DFS ポストオーダー、02 §5.1)。
/// リンク先が入力先より前に来る順序でノードのインデックス列を返す。
/// 参照先が存在しないリンクは辺として無視する (検証は emit 前自己検査の責務)。
pub fn topological_order(graph: &Graph) -> Result<Vec<usize>, CycleError> {
    let index_of: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut state: HashMap<usize, Visit> = HashMap::new();
    let mut order = Vec::with_capacity(graph.nodes.len());
    for start in 0..graph.nodes.len() {
        visit(start, graph, &index_of, &mut state, &mut order)?;
    }
    Ok(order)
}

fn visit(
    idx: usize,
    graph: &Graph,
    index_of: &HashMap<&str, usize>,
    state: &mut HashMap<usize, Visit>,
    order: &mut Vec<usize>,
) -> Result<(), CycleError> {
    match state.get(&idx) {
        Some(Visit::Permanent) => return Ok(()),
        Some(Visit::Temporary) => {
            return Err(CycleError { node: graph.nodes[idx].id.clone() });
        }
        None => {}
    }
    state.insert(idx, Visit::Temporary);
    for value in graph.nodes[idx].inputs.values() {
        if let InputValue::Link { node, .. } = value {
            if let Some(&dep) = index_of.get(node.as_str()) {
                visit(dep, graph, index_of, state, order)?;
            }
        }
    }
    state.insert(idx, Visit::Permanent);
    order.push(idx);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topological_order_puts_dependencies_first() {
        let graph = Graph {
            nodes: vec![
                Node::new("pos", "CLIPTextEncode")
                    .with_input("clip", InputValue::Link { node: "ckpt".into(), slot: 1 }),
                Node::new("ckpt", "CheckpointLoaderSimple"),
            ],
            params: Vec::new(),
            outputs: vec!["pos".into()],
        };
        let order = topological_order(&graph).expect("acyclic");
        assert_eq!(order, vec![1, 0]);
    }

    #[test]
    fn detects_cycle() {
        let graph = Graph {
            nodes: vec![
                Node::new("a", "X").with_input(
                    "in",
                    InputValue::Link { node: "b".into(), slot: 0 },
                ),
                Node::new("b", "Y").with_input(
                    "in",
                    InputValue::Link { node: "a".into(), slot: 0 },
                ),
            ],
            params: Vec::new(),
            outputs: vec!["a".into()],
        };
        assert!(topological_order(&graph).is_err());
    }
}

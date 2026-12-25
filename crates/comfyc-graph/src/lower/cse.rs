//! グラフ IR の CSE (共通部分式除去) と到達不能ノード剪定。

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::{topological_order, Graph, InputValue, Node};

/// CSE (共通部分式除去)。
///
/// `(class_type, resolved_inputs)` の構造ハッシュが一致するノードを併合する。
/// `Param` を含むノードと `no_cse` 指定ノードは併合しない。
/// 代表 id はトポロジカル順で最初に現れたノードの id。
pub fn cse(graph: &Graph, no_cse: &HashSet<String>) -> Graph {
    let order = topological_order(graph).unwrap_or_else(|_| (0..graph.nodes.len()).collect());
    let mut key_of: HashMap<&str, String> = HashMap::new();
    let mut rep_of: HashMap<String, String> = HashMap::new();
    let mut first_by_key: HashMap<String, String> = HashMap::new();

    for &idx in &order {
        let node = &graph.nodes[idx];
        let key = if no_cse.contains(&node.id) {
            None
        } else {
            structural_key(node, &key_of)
        };
        match key {
            Some(k) => {
                if let Some(rep) = first_by_key.get(&k) {
                    rep_of.insert(node.id.clone(), rep.clone());
                } else {
                    first_by_key.insert(k.clone(), node.id.clone());
                }
                key_of.insert(node.id.as_str(), k);
            }
            None => {
                key_of.insert(node.id.as_str(), format!("unique:{}", node.id));
            }
        }
    }

    let resolve = |id: &str| -> String { rep_of.get(id).cloned().unwrap_or_else(|| id.to_owned()) };
    let nodes: Vec<Node> = graph
        .nodes
        .iter()
        .filter(|n| !rep_of.contains_key(&n.id))
        .map(|n| {
            let mut inputs = BTreeMap::new();
            for (name, v) in &n.inputs {
                let nv = match v {
                    InputValue::Link { node, slot } => InputValue::Link {
                        node: resolve(node),
                        slot: *slot,
                    },
                    other => other.clone(),
                };
                inputs.insert(name.clone(), nv);
            }
            Node {
                id: n.id.clone(),
                class: n.class.clone(),
                inputs,
            }
        })
        .collect();
    let outputs: Vec<String> = graph.outputs.iter().map(|o| resolve(o)).collect();
    let mut outputs_dedup: Vec<String> = Vec::new();
    for o in outputs {
        if !outputs_dedup.contains(&o) {
            outputs_dedup.push(o);
        }
    }
    Graph {
        nodes,
        params: graph.params.clone(),
        outputs: outputs_dedup,
        variants: graph.variants.clone(),
        return_outputs: graph
            .return_outputs
            .iter()
            .map(|(n, s)| (resolve(n), *s))
            .collect(),
    }
}

/// 構造キーは FNV-1a 64bit ハッシュの16進文字列。
/// 以前はリンク先キーを文字列連結していたため、長い連鎖ではキーが
/// O(n^2) に肥大化し、メモリ枯渇を起こした (指数展開テストで顕在化)。
/// 決定的ハッシュを使う (`DefaultHasher::new` はインスタンスごとに
/// ランダム化されるため同一入力でも値が一致せず使えない)。
fn structural_key(node: &Node, key_of: &HashMap<&str, String>) -> Option<String> {
    // 独立な2つの64bitミキサで衝突確率を実質無視できる水準にする
    // (単一FNV-1aだと意図的な衝突の作り方次第で誤結合があり得るため)。
    fn mix1(h: &mut u64, bytes: &[u8]) {
        for &b in bytes {
            *h ^= b as u64;
            *h = h.wrapping_mul(0x100000001b3);
        }
    }
    fn mix2(h: &mut u64, bytes: &[u8]) {
        for &b in bytes {
            *h = h.rotate_left(1) ^ (b as u64).wrapping_add(0x9e3779b97f4a7c15);
            *h = h.wrapping_mul(0xbf58476d1ce4e5b9);
            *h ^= *h >> 27;
        }
    }
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x84222325cbf29ce4;
    macro_rules! mixboth {
        ($bytes:expr) => {{
            mix1(&mut h1, $bytes);
            mix2(&mut h2, $bytes);
        }};
    }
    mixboth!(node.class.as_bytes());
    for (name, v) in &node.inputs {
        mixboth!(name.as_bytes());
        match v {
            InputValue::Const(c) => {
                mixboth!(&[0x01]);
                mixboth!(format!("{c:?}").as_bytes());
            }
            InputValue::Link { node: target, slot } => {
                let tk = key_of.get(target.as_str())?;
                mixboth!(&[0x02]);
                mixboth!(tk.as_bytes());
                mixboth!(&slot.to_le_bytes());
            }
            InputValue::Param { .. } | InputValue::Defaulted => return None,
        }
    }
    Some(format!("{h1:016x}:{h2:016x}"))
}

/// 出力ノードから到達できないノードを落とし、落とした id 列を返す。
pub fn prune_unreachable(graph: &Graph) -> (Graph, Vec<String>) {
    let by_id: HashMap<&str, &Node> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut reachable: HashSet<String> = HashSet::new();
    let mut stack: Vec<String> = graph.outputs.clone();
    while let Some(id) = stack.pop() {
        if !reachable.insert(id.clone()) {
            continue;
        }
        if let Some(node) = by_id.get(id.as_str()) {
            for v in node.inputs.values() {
                if let InputValue::Link { node: src, .. } = v {
                    stack.push(src.clone());
                }
            }
        }
    }
    let mut removed = Vec::new();
    let nodes: Vec<Node> = graph
        .nodes
        .iter()
        .filter(|n| {
            if reachable.contains(&n.id) {
                true
            } else {
                removed.push(n.id.clone());
                false
            }
        })
        .cloned()
        .collect();
    (
        Graph {
            nodes,
            params: graph.params.clone(),
            outputs: graph.outputs.clone(),
            variants: graph.variants.clone(),
            return_outputs: graph.return_outputs.clone(),
        },
        removed,
    )
}

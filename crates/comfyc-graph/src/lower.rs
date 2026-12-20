//! AST → グラフ IR の低下 (lowering)。
//!
//! 仕様: `docs/en/agent/design/01-language.md` §5.2〜§5.7、`02-architecture.md` §5。
//! - 前提: 型検査済み (`comfyc-typeck`)。おかしな入力でも診断を出して続行するが、
//!   正常系では診断ゼロを想定する
//! - `for` / `if` はコンパイル時に展開する。展開上限は既定 256
//!   (`@limit(unroll = N)` アトリビュートで変更可)。超過分は CCP0404
//! - node id はパスベースで決定的: `<graph>/<文脈>/<Class>#<番号>`
//!   (例: `txt2img/for[1]/LatentUpscaleBy#0`)
//! - CSE は別レイヤ (`cse`)。`@no_cse` のノードは対象外
//! - 到達不能ノードは剪定し CCP0402 を出す
//! - bool-enum 吸収済み widget (`bool_map`) はこの段階で文字列へ変換する
//!   (emit 層がスキーマ非依存でいられるようにする)
//! - `seed` 値: `random` → 入力省略、`fixed(n)` / `increment(from)` → 定数化。
//!   ランタイムでの変化は recipe / アプリ側の責務 (M5)
//! - `@bypass(if = …)` は同型の入力を素通しし、`@mute(if = …)` はノードを消す
//!   (条件はコンパイル時定数のみ評価。非定数は CCP0314)

use std::collections::{BTreeMap, HashMap, HashSet};

use comfyc_schema::{InputKind, SchemaSet};
use comfyc_syntax::ast::*;

use crate::{
    topological_order, valid_widget_plugin_id, ConstValue, CustomWidget, Graph, GraphVariant,
    InputValue, Node, Param,
};

const DEFAULT_UNROLL_LIMIT: usize = 256;
const MAX_CALL_DEPTH: usize = 64;
/// コンパイル時展開の総仕事量と生成ノード数の上限。
/// ヘルパを多重にインライン展開する入力 (指数的膨張) や巨大な生成式で
/// コンパイラが無制限に時間/メモリを使うのを防ぐ (超過分は CCP0404)。
pub const MAX_EXPAND_WORK: usize = 2_000_000;
pub const MAX_GRAPH_NODES: usize = 100_000;
/// recipe toggle バリアントの上限 (`if` 条件に使える bool param の数)。
/// 全組み合わせ (2^n) を recipe に同梱するため小さく抑える。
pub const MAX_TOGGLE_PARAMS: usize = 4;

/// ファイル内の graph 宣言を1つ選び、低下して GraphIR にする。
/// `graph_name` 省略時は最初の graph 宣言。見つからなければ CCP0401。
pub fn lower_file(
    file: &File,
    schema: &SchemaSet,
    graph_name: Option<&str>,
) -> (Option<Graph>, Vec<Diagnostic>) {
    let decls: Vec<&Decl> = file
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Decl(d) if d.kind == DeclKind::Graph => Some(d),
            _ => None,
        })
        .collect();
    let chosen = match graph_name {
        Some(name) => decls.iter().find(|d| d.name == name).copied(),
        None => decls.first().copied(),
    };
    match chosen {
        Some(decl) => {
            let (graph, diags) = lower_decl(file, decl, schema);
            (Some(graph), diags)
        }
        None => {
            let span = file
                .items
                .first()
                .map(|i| i.span())
                .unwrap_or(Span::new(0, 0));
            (
                None,
                vec![Diagnostic::error(
                    "CCP0401",
                    span,
                    "no graph declaration found in file",
                )],
            )
        }
    }
}

/// 1つの graph 宣言を低下する (CSE + 到達不能剪定込み)。
pub fn lower_decl(file: &File, decl: &Decl, schema: &SchemaSet) -> (Graph, Vec<Diagnostic>) {
    let mut builder = Builder::new(file, schema);
    builder.run(decl)
}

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
        },
        removed,
    )
}

// ---- 内部表現 ----

#[derive(Debug, Clone)]
enum SeedKind {
    Random,
    Fixed(i64),
    Increment { from: i64 },
}

#[derive(Debug, Clone)]
enum Value {
    Const(ConstValue),
    Handle {
        node: String,
        slot: u32,
    },
    Record(Vec<(String, Value)>),
    /// list リテラル (autogrow 入力用)。定数だけの場合は Const(List) になる。
    Handles(Vec<Value>),
    /// タプルリテラル `(a, b)` の値。
    Tuple(Vec<Value>),
    /// graph の param (index は Param.index)
    Param(u32),
    /// color param (型 `color`)。`format` は `.to_str(fmt = ...)` の指定。
    ColorParam {
        index: u32,
        format: Option<String>,
    },
    /// seed 型 param、または int param を seed として使う場合
    SeedParam(u32),
    Seed(SeedKind),
    Unit,
}

struct Env {
    scopes: Vec<HashMap<String, Value>>,
}

impl Env {
    fn new() -> Self {
        Env {
            scopes: vec![HashMap::new()],
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn lookup(&self, name: &str) -> Option<Value> {
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                return Some(v.clone());
            }
        }
        None
    }

    /// 現在のブロックに束縛する (字句スコープ。外側の同名はシャドーイングされる
    /// だけで更新されない。条件に応じた値は `if` 式で受け渡す)。
    fn bind(&mut self, name: &str, value: Value) {
        self.bind_current(name, value);
    }

    fn bind_current(&mut self, name: &str, value: Value) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_owned(), value);
        }
    }

    /// `let mut` 束縛への代入 (最も近い可視束縛を更新する)。見つからなければ false。
    fn assign(&mut self, name: &str, value: Value) -> bool {
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                scope.insert(name.to_owned(), value);
                return true;
            }
        }
        false
    }
}

/// `if` 条件の bool 論理式 (定数と bool param の識別子のみ)。
#[derive(Debug, Clone)]
enum BoolFormula {
    Const(bool),
    Param(u32),
    Not(Box<BoolFormula>),
    And(Box<BoolFormula>, Box<BoolFormula>),
    Or(Box<BoolFormula>, Box<BoolFormula>),
    Eq(Box<BoolFormula>, Box<BoolFormula>),
    Ne(Box<BoolFormula>, Box<BoolFormula>),
}

impl BoolFormula {
    fn collect_params(&self, out: &mut Vec<u32>) {
        match self {
            BoolFormula::Const(_) => {}
            BoolFormula::Param(index) => {
                if !out.contains(index) {
                    out.push(*index);
                }
            }
            BoolFormula::Not(inner) => inner.collect_params(out),
            BoolFormula::And(a, b)
            | BoolFormula::Or(a, b)
            | BoolFormula::Eq(a, b)
            | BoolFormula::Ne(a, b) => {
                a.collect_params(out);
                b.collect_params(out);
            }
        }
    }

    /// param 値の解決子で評価する。解決できない param があれば None。
    fn eval(&self, resolve: &mut dyn FnMut(u32) -> Option<bool>) -> Option<bool> {
        match self {
            BoolFormula::Const(b) => Some(*b),
            BoolFormula::Param(index) => resolve(*index),
            BoolFormula::Not(inner) => inner.eval(resolve).map(|b| !b),
            BoolFormula::And(a, b) => match (a.eval(resolve), b.eval(resolve)) {
                (Some(x), Some(y)) => Some(x && y),
                _ => None,
            },
            BoolFormula::Or(a, b) => match (a.eval(resolve), b.eval(resolve)) {
                (Some(x), Some(y)) => Some(x || y),
                _ => None,
            },
            BoolFormula::Eq(a, b) => match (a.eval(resolve), b.eval(resolve)) {
                (Some(x), Some(y)) => Some(x == y),
                _ => None,
            },
            BoolFormula::Ne(a, b) => match (a.eval(resolve), b.eval(resolve)) {
                (Some(x), Some(y)) => Some(x != y),
                _ => None,
            },
        }
    }
}

/// 式を bool 論理式として解釈する (対象外なら None)。
/// `let` エイリアスは環境の値 (param / 定数) を引くことで解決される。
fn bool_formula_of(expr: &Expr, env: &Env) -> Option<BoolFormula> {
    match &expr.kind {
        ExprKind::Bool(b) => Some(BoolFormula::Const(*b)),
        ExprKind::Ident(name) => match env.lookup(name) {
            Some(Value::Const(ConstValue::Bool(b))) => Some(BoolFormula::Const(b)),
            Some(Value::Param(index)) => Some(BoolFormula::Param(index)),
            _ => None,
        },
        ExprKind::Unary {
            op: UnOp::Not,
            expr: inner,
        } => bool_formula_of(inner, env).map(|f| BoolFormula::Not(Box::new(f))),
        ExprKind::Binary { op, lhs, rhs } => {
            let l = bool_formula_of(lhs, env)?;
            let r = bool_formula_of(rhs, env)?;
            let (l, r) = (Box::new(l), Box::new(r));
            match op {
                BinOp::And => Some(BoolFormula::And(l, r)),
                BinOp::Or => Some(BoolFormula::Or(l, r)),
                BinOp::Eq => Some(BoolFormula::Eq(l, r)),
                BinOp::Ne => Some(BoolFormula::Ne(l, r)),
                _ => None,
            }
        }
        _ => None,
    }
}

struct Builder<'a> {
    file: &'a File,
    schema: &'a SchemaSet,
    decls: HashMap<String, &'a Decl>,
    /// `use` エイリアス → パス (`math` 判定用)。
    aliases: HashMap<String, String>,
    nodes: Vec<Node>,
    params: Vec<Param>,
    outputs: Vec<String>,
    origins: HashMap<String, Span>,
    no_cse: HashSet<String>,
    diags: Vec<Diagnostic>,
    graph_name: String,
    ctx: Vec<String>,
    counters: HashMap<(String, String), usize>,
    depth: usize,
    /// バリアント生成時のトグル上書き (param index → bool 値)。
    /// 上書き中の param は `if` 条件評価にその値で使われる。
    overrides: HashMap<u32, bool>,
    /// true のとき `if` 条件の bool param を発見してバリアントを生成する。
    generate_variants: bool,
    /// 発見したトグル param index (発見順、重複なし)。
    toggle_params: Vec<u32>,
    /// ファイルスコープの `const` の評価値 (宣言順)。
    consts: Vec<(String, Value)>,
    /// コンパイル時展開の総仕事量 (eval_expr 呼び出し回数)。
    expand_work: usize,
    /// 予算超過の診断を出したか (一度だけ出す)。
    budget_reported: bool,
}

impl<'a> Builder<'a> {
    fn new(file: &'a File, schema: &'a SchemaSet) -> Self {
        let mut decls = HashMap::new();
        let mut aliases = HashMap::new();
        for item in &file.items {
            match item {
                Item::Decl(d) => {
                    decls.entry(d.name.clone()).or_insert(d);
                }
                Item::Use(u) => {
                    let alias = u
                        .alias
                        .clone()
                        .or_else(|| u.path.last().cloned())
                        .unwrap_or_default();
                    if !alias.is_empty() {
                        aliases.insert(alias, u.path.join("."));
                    }
                }
                Item::Const(_) => {}
            }
        }
        let mut builder = Builder {
            file,
            schema,
            decls,
            aliases,
            nodes: Vec::new(),
            params: Vec::new(),
            outputs: Vec::new(),
            origins: HashMap::new(),
            no_cse: HashSet::new(),
            diags: Vec::new(),
            graph_name: String::new(),
            ctx: Vec::new(),
            counters: HashMap::new(),
            depth: 0,
            overrides: HashMap::new(),
            generate_variants: true,
            toggle_params: Vec::new(),
            consts: Vec::new(),
            expand_work: 0,
            budget_reported: false,
        };
        builder.init_consts();
        builder
    }

    /// `const` 宣言を宣言順に評価する (初期化式はコンパイル時定数のみ)。
    /// 評価で生じたノード等の構築状態は捨て、値だけを残す。
    fn init_consts(&mut self) {
        let file = self.file;
        let mut consts: Vec<(String, Value)> = Vec::new();
        for item in &file.items {
            let Item::Const(c) = item else { continue };
            let mut env = Env::new();
            for (n, v) in &consts {
                env.bind_current(n, v.clone());
            }
            let v = self.eval_expr(&c.value, &mut env, None);
            match v {
                Value::Const(_) => consts.push((c.name.clone(), v)),
                other => {
                    self.diag(
                        "CCP0314",
                        c.value.span,
                        format!(
                            "const `{}` must be initialized with a compile-time constant",
                            c.name
                        ),
                    );
                    let _ = other;
                    consts.push((c.name.clone(), Value::Unit));
                }
            }
        }
        // 初期化式の評価で生じた構築状態 (ノード・ID カウンタ等) は捨てる。
        self.nodes.clear();
        self.outputs.clear();
        self.params.clear();
        self.counters.clear();
        self.origins.clear();
        self.no_cse.clear();
        self.ctx.clear();
        self.consts = consts;
    }

    /// `const` を基底に束縛した環境 (パラメータ等で上書きされる)。
    fn const_env(&self) -> Env {
        let mut env = Env::new();
        for (n, v) in &self.consts {
            env.bind_current(n, v.clone());
        }
        env
    }

    fn diag(&mut self, code: &str, span: Span, message: String) {
        self.diags.push(Diagnostic::error(code, span, message));
    }

    /// 定数評価の失敗 (0 除算・オーバーフロー・非有限) は CCP0316、
    /// 型の組み合わせ不一致は CCP0314 として報告する。
    fn diag_const_eval(&mut self, span: Span, e: crate::ConstEvalError) {
        use crate::ConstEvalError;
        match e {
            ConstEvalError::UnsupportedOperands => self.diag(
                "CCP0314",
                span,
                "operands must be compile-time constants of compatible types".to_owned(),
            ),
            other => self.diag(
                "CCP0316",
                span,
                format!("constant arithmetic failed: {}", other.reason()),
            ),
        }
    }

    fn warn(&mut self, code: &str, span: Span, message: String) {
        self.diags.push(Diagnostic {
            code: code.to_owned(),
            span,
            message,
            severity: Severity::Warning,
        });
    }

    /// autogrow の list 値を `full_name.expanded0` … の展開名で格納する。
    /// トップレベル autogrow と、DYNAMICCOMBO サブ入力の autogrow で共用する。
    fn insert_expanded_autogrow(
        &mut self,
        inputs: &mut BTreeMap<String, InputValue>,
        owner_id: &str,
        full_name: &str,
        tpl: &comfyc_schema::AutogrowTemplate,
        value: &Value,
        span: Span,
    ) {
        match value {
            Value::Handles(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.insert_autogrow_row(inputs, owner_id, full_name, tpl, i, item);
                }
            }
            Value::Const(ConstValue::List(items)) => {
                for (i, item) in items.iter().enumerate() {
                    self.insert_autogrow_row(
                        inputs,
                        owner_id,
                        full_name,
                        tpl,
                        i,
                        &Value::Const(item.clone()),
                    );
                }
            }
            _ => {
                self.diag(
                    "CCP0314",
                    span,
                    format!(
                        "autogrow input `{full_name}` expects a list literal or a compile-time constant list (a runtime list value cannot be expanded)"
                    ),
                );
                inputs.insert(full_name.to_owned(), InputValue::Defaulted);
            }
        }
    }

    fn insert_autogrow_row(
        &mut self,
        inputs: &mut BTreeMap<String, InputValue>,
        owner_id: &str,
        full_name: &str,
        tpl: &comfyc_schema::AutogrowTemplate,
        row: usize,
        item: &Value,
    ) {
        let key = format!("{}.{}", full_name, tpl.expanded_name(row));
        match item {
            // 定数行は primitive ノードを介してリンクする (workflow.json で行を
            // リンクとして表現でき、実機の GLSLShader ワークフローと同じ形になる)。
            Value::Const(c) => {
                if let Some(class) = primitive_class_for_const(c) {
                    let node_id = self.push_primitive_node(
                        owner_id,
                        full_name,
                        row,
                        class,
                        InputValue::Const(c.clone()),
                    );
                    inputs.insert(
                        key,
                        InputValue::Link {
                            node: node_id,
                            slot: 0,
                        },
                    );
                } else {
                    inputs.insert(key, InputValue::Const(c.clone()));
                }
            }
            // graph param は値を持たないので、param への参照を value に持つ
            // primitive ノードを経由させる。これにより workflow では行がリンクになり、
            // prompt/recipe では primitive ノードの value が param として差し替え可能になる。
            Value::Param(index) => self.insert_autogrow_param_row(
                inputs,
                key,
                owner_id,
                full_name,
                row,
                tpl,
                *index,
                InputValue::Param {
                    index: *index,
                    format: None,
                },
            ),
            Value::ColorParam { index, format } => self.insert_autogrow_param_row(
                inputs,
                key,
                owner_id,
                full_name,
                row,
                tpl,
                *index,
                InputValue::Param {
                    index: *index,
                    format: format.clone(),
                },
            ),
            Value::SeedParam(index) => self.insert_autogrow_param_row(
                inputs,
                key,
                owner_id,
                full_name,
                row,
                tpl,
                *index,
                InputValue::Param {
                    index: *index,
                    format: None,
                },
            ),
            _ => {
                let elem_kind = autogrow_element_kind(tpl);
                inputs.insert(key, input_value_for(item, elem_kind.as_ref()));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_autogrow_param_row(
        &mut self,
        inputs: &mut BTreeMap<String, InputValue>,
        key: String,
        owner_id: &str,
        full_name: &str,
        row: usize,
        tpl: &comfyc_schema::AutogrowTemplate,
        index: u32,
        param_input: InputValue,
    ) {
        let default = self
            .params
            .iter()
            .find(|p| p.index == index)
            .and_then(|p| p.default.as_ref());
        let class = default
            .and_then(primitive_class_for_const)
            .or_else(|| primitive_class_for_element_ty(&tpl.element_ty));
        match class {
            Some(class) => {
                let node_id =
                    self.push_primitive_node(owner_id, full_name, row, class, param_input);
                inputs.insert(
                    key,
                    InputValue::Link {
                        node: node_id,
                        slot: 0,
                    },
                );
            }
            None => {
                inputs.insert(key, param_input);
            }
        }
    }

    fn push_primitive_node(
        &mut self,
        owner_id: &str,
        full_name: &str,
        row: usize,
        class: &str,
        value: InputValue,
    ) -> String {
        let node_id = format!("{owner_id}-{full_name}-{row}-primitive");
        let mut node_inputs = BTreeMap::new();
        node_inputs.insert("value".to_string(), value);
        self.nodes.push(Node {
            id: node_id.clone(),
            class: class.to_string(),
            inputs: node_inputs,
        });
        node_id
    }

    /// 既定グラフ (宣言既定値で決定的) を低下し、発見した bool トグルについて
    /// 全組み合わせのバリアントグラフを追加する。
    fn run(&mut self, decl: &Decl) -> (Graph, Vec<Diagnostic>) {
        let (mut graph, mut diags) = self.run_inner(decl);
        if !self.generate_variants || self.toggle_params.is_empty() {
            return (graph, diags);
        }
        if self.toggle_params.len() > MAX_TOGGLE_PARAMS {
            diags.push(Diagnostic::error(
                "CCP0314",
                decl.name_span,
                format!(
                    "too many bool parameters used in `if` conditions for recipe toggle variants \
                     (found {}, max {MAX_TOGGLE_PARAMS})",
                    self.toggle_params.len()
                ),
            ));
            return (graph, diags);
        }
        // トグル param の既定値 (既定値なしは各 `if` で診断済みなので生成しない)。
        let mut toggles: Vec<u32> = self.toggle_params.clone();
        toggles.sort_unstable();
        let mut defaults: Vec<(u32, bool)> = Vec::new();
        for &idx in &toggles {
            match graph
                .params
                .iter()
                .find(|p| p.index == idx)
                .and_then(|p| p.default.as_ref())
            {
                Some(ConstValue::Bool(b)) => defaults.push((idx, *b)),
                _ => return (graph, diags),
            }
        }
        let mut seen: HashSet<String> = diags
            .iter()
            .map(|d| format!("{}:{}:{}:{}", d.code, d.span.start, d.span.end, d.message))
            .collect();
        let n = toggles.len();
        for mask in 0..(1u32 << n) {
            let when: Vec<(u32, bool)> = toggles
                .iter()
                .enumerate()
                .map(|(i, &idx)| (idx, ((mask >> i) & 1) == 1))
                .collect();
            if when == defaults {
                continue;
            }
            let mut builder = Builder::new(self.file, self.schema);
            builder.generate_variants = false;
            builder.overrides = when.iter().copied().collect();
            let (variant_graph, variant_diags) = builder.run_inner(decl);
            for d in variant_diags {
                let key = format!("{}:{}:{}:{}", d.code, d.span.start, d.span.end, d.message);
                if seen.insert(key) {
                    diags.push(d);
                }
            }
            graph.variants.push(GraphVariant {
                when,
                graph: Box::new(variant_graph),
            });
        }
        // 既定グラフで到達不能でもバリアントに現れるノードは生きているため、
        // CCP0402 警告を取り下げる (「到達不能」という誤解を防ぐ)。
        if !graph.variants.is_empty() {
            let mut variant_ids: HashSet<&str> = HashSet::new();
            for v in &graph.variants {
                for node in &v.graph.nodes {
                    variant_ids.insert(node.id.as_str());
                }
            }
            diags.retain(|d| {
                if d.code != "CCP0402" {
                    return true;
                }
                // メッセージ `node `{id}` is not reachable ...` から id を拾う。
                let id = d.message.split('`').nth(1).unwrap_or_default();
                !variant_ids.contains(id)
            });
        }
        (graph, diags)
    }

    fn run_inner(&mut self, decl: &Decl) -> (Graph, Vec<Diagnostic>) {
        self.graph_name = decl.name.clone();
        let mut env = self.const_env();
        for (i, p) in decl.params.iter().enumerate() {
            let index = i as u32;
            let is_seed = param_is_seed(&p.ty);
            let default_value = match &p.default {
                Some(e) => {
                    let mut empty = self.const_env();
                    self.eval_expr(e, &mut empty, None)
                }
                None => Value::Unit,
            };
            let default_const = match &default_value {
                Value::Const(v) => Some(v.clone()),
                Value::Seed(SeedKind::Fixed(n)) => Some(ConstValue::Int(*n)),
                Value::Seed(SeedKind::Increment { from }) => Some(ConstValue::Int(*from)),
                _ => None,
            };
            let (declared_min, declared_max, max_exclusive) = param_declared_range(&p.ty);
            let widget_kind = ui_widget_kind(&p.attrs);
            let is_color = matches!(&p.ty.kind, TypeKind::Name(n) if n == "color");
            self.params.push(Param {
                index,
                name: p.name.clone(),
                ty: param_ty_string(&p.ty),
                default: default_const,
                min: declared_min,
                max: declared_max,
                max_exclusive,
                element_ty: param_element_ty(&p.ty),
                widget: widget_kind.clone(),
                format: None,
                custom_widget: ui_custom_widget(&p.attrs),
            });
            env.bind_current(
                &p.name,
                if is_seed {
                    Value::SeedParam(index)
                } else if is_color {
                    Value::ColorParam {
                        index,
                        format: None,
                    }
                } else if let Some(&override_value) = self.overrides.get(&index) {
                    // バリアント低下中: トグル param は上書き値の定数として束縛する
                    // (`if` 条件もこの値で決まる)。
                    Value::Const(ConstValue::Bool(override_value))
                } else {
                    Value::Param(index)
                },
            );
        }

        // 本体を実行し、末尾式の値を捕捉する (自動シンク判定用)。
        for stmt in &decl.body.stmts {
            self.lower_stmt(stmt, &mut env);
        }
        let trailing_value = match &decl.body.trailing {
            Some(e) => Some(self.eval_expr(e, &mut env, None)),
            None => None,
        };
        self.auto_sink_return(trailing_value);

        let outputs_dedup = {
            let mut seen = HashSet::new();
            self.outputs.retain(|o| seen.insert(o.clone()));
            std::mem::take(&mut self.outputs)
        };
        let graph = Graph {
            nodes: std::mem::take(&mut self.nodes),
            params: std::mem::take(&mut self.params),
            outputs: outputs_dedup,
            variants: Vec::new(),
        };
        let graph = cse(&graph, &self.no_cse);
        let (graph, removed) = prune_unreachable(&graph);
        for id in &removed {
            let span = self.origins.get(id).copied().unwrap_or(Span::new(0, 0));
            self.warn(
                "CCP0402",
                span,
                format!("node `{id}` is not reachable from any output node"),
            );
        }
        (graph, std::mem::take(&mut self.diags))
    }

    /// 出力ノード呼び出しが一切無く、戻り値が IMAGE/AUDIO のノード出力
    /// (またはその list / record) なら、要素ごとに Preview ノードを合成して
    /// グラフのシンクにする (`list<Image>` は複数画像の出力になる)。
    /// (型検査 CCP0401 の抑制条件と対になる。VIDEO/TEXT 等は従来どおり明示シンクが必要。)
    fn auto_sink_return(&mut self, value: Option<Value>) {
        if !self.outputs.is_empty() {
            return;
        }
        let mut handles: Vec<(String, u32)> = Vec::new();
        fn collect(value: &Value, out: &mut Vec<(String, u32)>) {
            match value {
                Value::Handle { node, slot } => out.push((node.clone(), *slot)),
                Value::Handles(items) => {
                    for item in items {
                        collect(item, out);
                    }
                }
                Value::Record(fields) => {
                    for (_, v) in fields {
                        collect(v, out);
                    }
                }
                Value::Tuple(items) => {
                    for item in items {
                        collect(item, out);
                    }
                }
                _ => {}
            }
        }
        match &value {
            Some(v) => collect(v, &mut handles),
            None => return,
        }
        if handles.is_empty() {
            return;
        }
        let mut seen: Vec<(String, u32, String)> = Vec::new();
        for (node, slot) in handles {
            let Some(ty) = self.resolved_output_type(&node, slot, 0) else {
                continue;
            };
            let (sink_class, input_name) = match ty.as_str() {
                "IMAGE" => ("PreviewImage", "images"),
                "AUDIO" => ("PreviewAudio", "audio"),
                _ => continue,
            };
            if self.schema.get(sink_class).is_none() {
                continue;
            }
            let key = (node.clone(), slot, sink_class.to_owned());
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            let id = self.next_id(sink_class);
            let mut inputs = std::collections::BTreeMap::new();
            inputs.insert(input_name.to_owned(), InputValue::Link { node, slot });
            self.nodes.push(Node {
                id: id.clone(),
                class: sink_class.to_owned(),
                inputs,
            });
            self.outputs.push(id);
        }
    }

    /// ノード出力スロットの実効型を返す。`COMFY_MATCHTYPE_V3` (スキーマ正規化後は
    /// `*`) の型素通し出力は、連携入力 (`matchtype_outputs`) のリンク先から辿って
    /// 解決する (例: ImageSharpen の出力)。
    fn resolved_output_type(&self, node_id: &str, slot: u32, depth: usize) -> Option<String> {
        if depth > 16 {
            return None;
        }
        let built = self.nodes.iter().find(|n| n.id == node_id)?;
        let ns = self.schema.get(&built.class)?;
        let ty = ns.outputs.get(slot as usize)?.clone();
        if ty != "*" && ty != "COMFY_MATCHTYPE_V3" {
            return Some(ty);
        }
        // 連携入力を優先して辿る (無ければ任意のリンク入力)。
        let linked_names: Vec<String> = ns
            .matchtype_outputs
            .iter()
            .find(|(idx, _)| *idx == slot as usize)
            .map(|(_, names)| names.clone())
            .unwrap_or_default();
        let try_link = |input: &InputValue| -> Option<String> {
            if let InputValue::Link {
                node: src,
                slot: s2,
            } = input
            {
                self.resolved_output_type(src, *s2, depth + 1)
            } else {
                None
            }
        };
        for name in &linked_names {
            if let Some(input) = built.inputs.get(name.as_str()) {
                if let Some(t) = try_link(input) {
                    if t != "*" {
                        return Some(t);
                    }
                }
            }
        }
        for input in built.inputs.values() {
            if let Some(t) = try_link(input) {
                if t != "*" {
                    return Some(t);
                }
            }
        }
        None
    }

    fn next_id(&mut self, class: &str) -> String {
        let mut parts = vec![self.graph_name.clone()];
        parts.extend(self.ctx.iter().cloned());
        let ctx_str = parts.join("/");
        let counter = self
            .counters
            .entry((ctx_str.clone(), class.to_owned()))
            .or_insert(0);
        let id = format!("{ctx_str}/{class}#{counter}");
        *counter += 1;
        id
    }

    /// ブロックを低下し、末尾式の値 (無ければ単位) を返す。
    /// 文としてのブロックでは戻り値を捨てる。末尾式が呼び出しなら
    /// 副作用 (出力ノード登録) のため必ず評価する。
    fn lower_block(&mut self, block: &Block, env: &mut Env) -> Value {
        for stmt in &block.stmts {
            self.lower_stmt(stmt, env);
        }
        match &block.trailing {
            Some(trailing) => self.eval_expr(trailing, env, None),
            None => Value::Unit,
        }
    }

    /// `if` 条件を bool 論理式として解釈し、採る枝を返す。
    ///
    /// 対象は定数 bool と bool グラフ param の論理式 (`!` / `&&` / `||` /
    /// `==` / `!=`、およびそれらへの `let` エイリアス) のみ。param は
    /// 宣言既定値で評価する (既定グラフの決定性) ため、既定値の無い bool
    /// param は診断して `None` を返さず (false, false) を返す。
    /// 対象外の式 (ノード出力・関数呼び出し等) は `None` で呼び出し側の
    /// 通常評価に委ねる。
    fn bool_formula_branch(&mut self, cond: &Expr, env: &Env) -> Option<(bool, bool)> {
        let formula = bool_formula_of(cond, env)?;
        let mut params: Vec<u32> = Vec::new();
        formula.collect_params(&mut params);
        let mut missing: Vec<u32> = Vec::new();
        let value = formula.eval(&mut |index| {
            let found = self
                .params
                .iter()
                .find(|p| p.index == index)
                .and_then(|p| p.default.as_ref())
                .and_then(|d| match d {
                    ConstValue::Bool(b) => Some(*b),
                    _ => None,
                });
            if found.is_none() && !missing.contains(&index) {
                missing.push(index);
            }
            found
        });
        if !missing.is_empty() {
            let names: Vec<String> = missing
                .iter()
                .filter_map(|idx| self.params.iter().find(|p| p.index == *idx))
                .map(|p| format!("`{}`", p.name))
                .collect();
            self.diag(
                "CCP0314",
                cond.span,
                format!(
                    "bool parameter {} used in an `if` condition needs a default value: \
                     compile is deterministic on the declared default, and the generate \
                     toggle switches recipe variants",
                    names.join(", ")
                ),
            );
            return Some((false, false));
        }
        let value = value?;
        if self.generate_variants {
            for idx in params {
                if !self.toggle_params.contains(&idx) {
                    self.toggle_params.push(idx);
                }
            }
        }
        Some((value, !value))
    }

    fn lower_stmt(&mut self, stmt: &Stmt, env: &mut Env) {
        match &stmt.kind {
            StmtKind::Let { name, value, .. } => {
                let v = self.eval_expr(value, env, Some(&stmt.attrs));
                env.bind(name, v);
            }
            StmtKind::Assign {
                name,
                name_span,
                value,
            } => {
                let v = self.eval_expr(value, env, None);
                if !env.assign(name, v) {
                    self.diag(
                        "CCP0107",
                        *name_span,
                        format!(
                            "cannot assign to undefined variable `{name}`; \
                             declare it first with `let mut {name} = ...`"
                        ),
                    );
                }
            }
            StmtKind::Expr(e) => {
                self.eval_expr(e, env, Some(&stmt.attrs));
            }
            StmtKind::For {
                var, iter, body, ..
            } => {
                let iv = self.eval_expr(iter, env, None);
                let items = match iv {
                    Value::Const(ConstValue::List(items)) => items,
                    _ => {
                        self.diag(
                            "CCP0314",
                            iter.span,
                            "for iterator must be a compile-time constant list".to_owned(),
                        );
                        return;
                    }
                };
                let limit = unroll_limit(&stmt.attrs);
                if items.len() > limit {
                    self.diag(
                        "CCP0404",
                        iter.span,
                        format!("unroll limit exceeded ({} > {limit})", items.len()),
                    );
                }
                // 反復ごとに新しいスコープ (本体の束縛は反復をまたがない)
                for (i, item) in items.into_iter().take(limit).enumerate() {
                    // 反復自体も予算に数える (空ループの入れ子による
                    // 仕事量の増幅を防ぐ。超過時は CCP0404 で打ち切る)。
                    if self.over_budget(iter.span) {
                        return;
                    }
                    env.push_scope();
                    self.ctx.push(format!("for[{i}]"));
                    env.bind_current(var, Value::Const(item));
                    self.lower_block(body, env);
                    self.ctx.pop();
                    env.pop_scope();
                }
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                // bool param (既定値つき) の論理式は recipe トグルとして扱う:
                // コンパイル (既定グラフ) の枝は宣言既定値で決定的に決め、
                // param index を記録してバリアント生成に使う。
                let (take_then, take_else) = match self.bool_formula_branch(cond, env) {
                    Some(branch) => branch,
                    None => {
                        let cv = self.eval_expr(cond, env, None);
                        match &cv {
                            Value::Const(ConstValue::Bool(true)) => (true, false),
                            Value::Const(ConstValue::Bool(false)) => (false, true),
                            _ => {
                                self.diag(
                                    "CCP0314",
                                    cond.span,
                                    "if condition must be a compile-time constant".to_owned(),
                                );
                                (false, false)
                            }
                        }
                    }
                };
                // 枝は字句スコープ: 内側の `let` は外側を更新せず外に漏れない
                // (条件に応じた値は `if` 式で受け渡す)。
                if take_then {
                    env.push_scope();
                    self.lower_block(then_block, env);
                    env.pop_scope();
                }
                if take_else {
                    if let Some(eb) = else_block {
                        env.push_scope();
                        self.lower_block(eb, env);
                        env.pop_scope();
                    }
                }
            }
        }
    }

    /// 展開予算の計上と超過判定。超過したら一度だけ CCP0404 を出し、
    /// 以後の評価を即座に打ち切る (指数的インライン展開の停止用)。
    fn over_budget(&mut self, span: Span) -> bool {
        self.expand_work += 1;
        let over = self.expand_work > MAX_EXPAND_WORK || self.nodes.len() > MAX_GRAPH_NODES;
        if over && !self.budget_reported {
            self.budget_reported = true;
            self.diag(
                "CCP0404",
                span,
                format!(
                    "compile-time expansion limit exceeded (eval budget {MAX_EXPAND_WORK}, max graph nodes {MAX_GRAPH_NODES}); split helpers/loops into smaller pieces"
                ),
            );
        }
        over
    }

    fn eval_expr(&mut self, expr: &Expr, env: &mut Env, attrs: Option<&[Attr]>) -> Value {
        if self.over_budget(expr.span) {
            return Value::Unit;
        }
        match &expr.kind {
            ExprKind::Int(v) => Value::Const(ConstValue::Int(*v)),
            ExprKind::Float(v) => Value::Const(ConstValue::Float(*v)),
            ExprKind::Str(s) => Value::Const(ConstValue::Str(s.clone())),
            ExprKind::Bool(b) => Value::Const(ConstValue::Bool(*b)),
            ExprKind::FString(raw) => self.eval_fstring(raw, expr.span, env),
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => {
                // 条件の確定 (定数 / bool トグル param) は文 `if` と共通。
                let taken = match self.bool_formula_branch(cond, env) {
                    Some((take_then, _)) => Some(take_then),
                    None => match self.eval_expr(cond, env, None) {
                        Value::Const(ConstValue::Bool(b)) => Some(b),
                        _ => {
                            self.diag(
                                "CCP0314",
                                cond.span,
                                "if condition must be a compile-time constant".to_owned(),
                            );
                            None
                        }
                    },
                };
                match taken {
                    // 枝は字句スコープ。末尾式が値になる。
                    Some(true) => {
                        env.push_scope();
                        let v = self.lower_block(then_block, env);
                        env.pop_scope();
                        v
                    }
                    Some(false) => {
                        env.push_scope();
                        let v = self.lower_block(else_block, env);
                        env.pop_scope();
                        v
                    }
                    None => Value::Unit,
                }
            }
            ExprKind::Ident(name) => match env.lookup(name) {
                Some(v) => v,
                None if name == "random" => Value::Seed(SeedKind::Random),
                None => {
                    self.diag("CCP0201", expr.span, format!("undefined variable `{name}`"));
                    Value::Unit
                }
            },
            ExprKind::Field {
                base,
                name,
                name_span,
            } => {
                let bv = self.eval_expr(base, env, None);
                match bv {
                    // `.len`: 定数リスト/文字列とリテラル長 (Handles) のみ。
                    Value::Const(ConstValue::List(items)) if name == "len" => {
                        Value::Const(ConstValue::Int(items.len() as i64))
                    }
                    Value::Const(ConstValue::Str(s)) if name == "len" => {
                        Value::Const(ConstValue::Int(s.chars().count() as i64))
                    }
                    Value::Handles(items) if name == "len" => {
                        Value::Const(ConstValue::Int(items.len() as i64))
                    }
                    Value::Param(_) if name == "len" => {
                        self.diag(
                            "CCP0314",
                            *name_span,
                            "`.len` requires a compile-time constant list or string \
                             (a runtime list parameter has no compile-time length)"
                                .to_owned(),
                        );
                        Value::Unit
                    }
                    Value::Tuple(items) => {
                        if name == "len" {
                            return Value::Const(ConstValue::Int(items.len() as i64));
                        }
                        // tuple の位置アクセス `.0` / `.1` (Rust 流)。
                        match name.parse::<usize>() {
                            Ok(pos) if pos < items.len() => items[pos].clone(),
                            _ => {
                                self.diag(
                                    "CCP0313",
                                    *name_span,
                                    format!("tuple has no element `{name}`"),
                                );
                                Value::Unit
                            }
                        }
                    }
                    Value::Record(fields) => {
                        // 数値フィールドは宣言順の位置アクセス。
                        if let Ok(pos) = name.parse::<usize>() {
                            return match fields.get(pos) {
                                Some((_, v)) => v.clone(),
                                None => {
                                    self.diag("CCP0313", *name_span, format!("no field `{name}`"));
                                    Value::Unit
                                }
                            };
                        }
                        match fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                            Some((_, v)) => v.clone(),
                            None => {
                                self.diag("CCP0313", *name_span, format!("no field `{name}`"));
                                Value::Unit
                            }
                        }
                    }
                    _ => {
                        self.diag(
                            "CCP0313",
                            *name_span,
                            format!("value has no field `{name}`"),
                        );
                        Value::Unit
                    }
                }
            }
            ExprKind::List(elems) => {
                let mut values = Vec::new();
                let mut all_const = true;
                for e in elems {
                    match self.eval_expr(e, env, None) {
                        v @ Value::Const(_) => values.push(v),
                        other => {
                            all_const = false;
                            values.push(other);
                        }
                    }
                }
                if all_const {
                    let items: Vec<ConstValue> = values
                        .iter()
                        .filter_map(|v| match v {
                            Value::Const(c) => Some(c.clone()),
                            _ => None,
                        })
                        .collect();
                    Value::Const(ConstValue::List(items))
                } else {
                    // ハンドルを含むリストは autogrow 入力でのみ使える。
                    // 通常の位置では CCP0314 にせず、emit_node_call 側で診断する。
                    Value::Handles(values)
                }
            }
            ExprKind::Record(fields) => {
                // レコードリテラル: フィールドごとに評価して Value::Record にする
                // (ノード複数出力と同じ形。フィールドアクセスは大文字小文字無視)。
                let mut out: Vec<(String, Value)> = Vec::new();
                for (name, name_span, value_expr) in fields {
                    if out.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
                        self.diag(
                            "CCP0206",
                            *name_span,
                            format!("duplicate field `{name}` in record literal"),
                        );
                    }
                    let v = self.eval_expr(value_expr, env, None);
                    out.push((name.clone(), v));
                }
                Value::Record(out)
            }
            ExprKind::Tuple(elems) => {
                let items: Vec<Value> =
                    elems.iter().map(|e| self.eval_expr(e, env, None)).collect();
                Value::Tuple(items)
            }
            ExprKind::Index { base, index } => {
                let bv = self.eval_expr(base, env, None);
                let iv = self.eval_expr(index, env, None);
                let pos = match &iv {
                    Value::Const(ConstValue::Int(i)) => Some(*i),
                    _ => None,
                };
                let Some(i) = pos else {
                    self.diag(
                        "CCP0314",
                        index.span,
                        "list/tuple index must be a constant integer".to_owned(),
                    );
                    return Value::Unit;
                };
                if i < 0 {
                    self.diag(
                        "CCP0313",
                        index.span,
                        format!("list index {i} is out of range"),
                    );
                    return Value::Unit;
                }
                let i = i as usize;
                match bv {
                    Value::Const(ConstValue::List(items)) => match items.get(i) {
                        Some(c) => Value::Const(c.clone()),
                        None => {
                            self.diag(
                                "CCP0313",
                                index.span,
                                format!("list index {i} is out of range (length {})", items.len()),
                            );
                            Value::Unit
                        }
                    },
                    Value::Handles(items) | Value::Tuple(items) => match items.get(i) {
                        Some(v) => v.clone(),
                        None => {
                            self.diag(
                                "CCP0313",
                                index.span,
                                format!("index {i} is out of range (length {})", items.len()),
                            );
                            Value::Unit
                        }
                    },
                    Value::Record(fields) => match fields.get(i) {
                        Some((_, v)) => v.clone(),
                        None => {
                            self.diag(
                                "CCP0313",
                                index.span,
                                format!("index {i} is out of range (length {})", fields.len()),
                            );
                            Value::Unit
                        }
                    },
                    _ => {
                        self.diag(
                            "CCP0313",
                            index.span,
                            "value is not indexable (expected list or tuple)".to_owned(),
                        );
                        Value::Unit
                    }
                }
            }
            ExprKind::Unary { op, expr: inner } => {
                let v = self.eval_expr(inner, env, None);
                match v {
                    Value::Const(c) => match crate::eval_unary_const(*op, &c) {
                        Ok(cv) => Value::Const(cv),
                        Err(e) => {
                            self.diag_const_eval(expr.span, e);
                            Value::Unit
                        }
                    },
                    // 単項 `-` は数値の実行時オペランド可 (math ノード化)。
                    v if *op == UnOp::Neg => {
                        self.emit_math_expr("-a", &[v], expr.span, "unary `-` operator", attrs)
                    }
                    _ => {
                        self.diag(
                            "CCP0314",
                            expr.span,
                            "operand of '!' must be a compile-time constant; runtime \
                             boolean operators are not supported"
                                .to_owned(),
                        );
                        Value::Unit
                    }
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let l = self.eval_expr(lhs, env, None);
                let r = self.eval_expr(rhs, env, None);
                fn list_items_of(v: &Value) -> Option<Vec<Value>> {
                    match v {
                        Value::Const(ConstValue::List(items)) => {
                            Some(items.iter().cloned().map(Value::Const).collect())
                        }
                        Value::Handles(items) => Some(items.clone()),
                        _ => None,
                    }
                }
                let both_lists = matches!(op, BinOp::Add)
                    && list_items_of(&l).is_some()
                    && list_items_of(&r).is_some();
                match (l, r) {
                    (Value::Const(a), Value::Const(b)) => {
                        match crate::eval_binary_const(*op, &a, &b) {
                            Ok(c) => Value::Const(c),
                            Err(e) => {
                                self.diag_const_eval(expr.span, e);
                                Value::Unit
                            }
                        }
                    }
                    // リスト結合 (`acc + [elem]` の累積に使う)。
                    (l, r) if both_lists => {
                        let mut a = list_items_of(&l).expect("list-ish lhs");
                        a.extend(list_items_of(&r).expect("list-ish rhs"));
                        Value::Handles(a)
                    }
                    // 数値四則演算は実行時オペランド可 (math ノード化)。
                    // ただしコンパイル時文脈 (for / if / 範囲 / 補間) の評価は
                    // 従来通り定数必須で、ここには来ない (呼び出し側で CCP0314)。
                    (l, r)
                        if matches!(
                            op,
                            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod
                        ) =>
                    {
                        // 文字列同士の `+` は StringConcatenate へ低下する。
                        if *op == BinOp::Add && self.value_is_string(&l) && self.value_is_string(&r)
                        {
                            self.emit_string_concat(
                                &l,
                                &r,
                                &Value::Const(ConstValue::Str(String::new())),
                                expr.span,
                                attrs,
                            )
                        } else {
                            self.emit_math_expr(
                                arith_expression(*op),
                                &[l, r],
                                expr.span,
                                &format!("`{}` operator", binop_str_of(*op)),
                                attrs,
                            )
                        }
                    }
                    _ => {
                        self.diag(
                            "CCP0314",
                            expr.span,
                            format!(
                                "operands of '{}' must be compile-time constants; this \
                                 operator does not accept runtime values",
                                binop_str_of(*op)
                            ),
                        );
                        Value::Unit
                    }
                }
            }
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let sv = self.eval_expr(start, env, None);
                let ev = self.eval_expr(end, env, None);
                match (sv, ev) {
                    (Value::Const(ConstValue::Int(lo)), Value::Const(ConstValue::Int(hi))) => {
                        let hi_eff = if *inclusive {
                            hi.checked_add(1)
                        } else {
                            Some(hi)
                        };
                        match hi_eff {
                            Some(hi_eff)
                                if hi_eff.checked_sub(lo).is_some_and(|n| {
                                    (0..=DEFAULT_UNROLL_LIMIT as i64).contains(&n)
                                }) =>
                            {
                                Value::Const(ConstValue::List(
                                    (lo..hi_eff).map(ConstValue::Int).collect(),
                                ))
                            }
                            _ => {
                                self.diag(
                                    "CCP0404",
                                    expr.span,
                                    "range expansion exceeds the unroll limit (256)".to_string(),
                                );
                                Value::Const(ConstValue::List(Vec::new()))
                            }
                        }
                    }
                    _ => {
                        self.diag(
                            "CCP0314",
                            expr.span,
                            "range bounds must be compile-time integer constants".to_string(),
                        );
                        Value::Const(ConstValue::List(Vec::new()))
                    }
                }
            }
            ExprKind::Call { callee, args } => self.eval_call(expr, callee, args, env, attrs),
        }
    }

    fn eval_fstring(&mut self, raw: &str, span: Span, env: &mut Env) -> Value {
        let mut out = String::new();
        let mut ok = true;
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            if bytes[i] == b'{' {
                match raw[i + 1..].find('}') {
                    Some(rel) => {
                        let inner = raw[i + 1..i + 1 + rel].trim();
                        match parse_inner_expr(inner) {
                            Some(e) => match self.eval_expr(&e, env, None) {
                                Value::Const(ConstValue::Str(s)) => out.push_str(&s),
                                Value::Const(ConstValue::Int(n)) => out.push_str(&n.to_string()),
                                Value::Const(ConstValue::Float(f)) => out.push_str(&fmt_float(f)),
                                Value::Const(ConstValue::Bool(b)) => {
                                    out.push_str(if b { "true" } else { "false" })
                                }
                                _ => ok = false,
                            },
                            None => ok = false,
                        }
                        i = i + 1 + rel + 1;
                    }
                    None => {
                        ok = false;
                        break;
                    }
                }
            } else {
                let next = raw[i..].find('{').map(|p| i + p).unwrap_or(raw.len());
                out.push_str(&raw[i..next]);
                i = next;
            }
        }
        if !ok {
            self.diag(
                "CCP0314",
                span,
                "f-string interpolation must be a compile-time constant".to_owned(),
            );
            return Value::Const(ConstValue::Str(String::new()));
        }
        Value::Const(ConstValue::Str(out))
    }

    fn eval_call(
        &mut self,
        whole: &Expr,
        callee: &Expr,
        args: &[Arg],
        env: &mut Env,
        attrs: Option<&[Attr]>,
    ) -> Value {
        match &callee.kind {
            ExprKind::Ident(name) if name == "fixed" || name == "increment" => {
                let first = args.first().map(|a| self.eval_expr(&a.value, env, None));
                match first {
                    Some(Value::Const(ConstValue::Int(n))) => {
                        if name == "fixed" {
                            Value::Seed(SeedKind::Fixed(n))
                        } else {
                            Value::Seed(SeedKind::Increment { from: n })
                        }
                    }
                    Some(Value::Param(i)) | Some(Value::SeedParam(i)) => {
                        let _ = i;
                        Value::Seed(SeedKind::Fixed(0))
                    }
                    _ => {
                        self.diag(
                            "CCP0314",
                            whole.span,
                            format!("`{name}` expects a compile-time integer"),
                        );
                        Value::Seed(SeedKind::Fixed(0))
                    }
                }
            }
            ExprKind::Ident(name) => {
                if let Some(decl) = self.decls.get(name).copied() {
                    return self.eval_user_call(decl, args, whole.span, env);
                }
                if self.schema.get(name).is_some() {
                    return self.emit_node_call(name, args, whole.span, env, attrs);
                }
                self.diag(
                    "CCP0202",
                    callee.span,
                    format!("undefined node class or function `{name}`"),
                );
                for a in args {
                    self.eval_expr(&a.value, env, None);
                }
                Value::Unit
            }
            ExprKind::Field {
                base, name: class, ..
            } => {
                // 数値の `.to_float()`: 定数は折り込み、実行時は math ノードの FLOAT スロット。
                if class == "to_float" {
                    let base_val = self.eval_expr(base, env, None);
                    for a in args {
                        self.eval_expr(&a.value, env, None);
                    }
                    return match base_val {
                        Value::Const(ConstValue::Int(n)) => {
                            Value::Const(ConstValue::Float(n as f64))
                        }
                        Value::Const(ConstValue::Float(f)) => Value::Const(ConstValue::Float(f)),
                        v => {
                            let k = self.operand_prim_kind(&v);
                            if matches!(k, Some("int") | Some("float")) {
                                self.emit_math_expr_slot(
                                    "a",
                                    &[v],
                                    whole.span,
                                    "`to_float()`",
                                    attrs,
                                    Some(0),
                                    false,
                                    None,
                                )
                            } else {
                                self.diag(
                                    "CCP0313",
                                    callee.span,
                                    "only numeric values have a `to_float` method".to_owned(),
                                );
                                Value::Unit
                            }
                        }
                    };
                }
                // color 値の `.to_str(fmt = ...)` は出力形式を chanpuru 側で決める
                // 唯一の変換点 (widget 側で自動変換はしない。08 §6)。
                // 数値の `.to_str()` は定数のみ折り込む (下部アーム)。
                if class == "to_str" {
                    let base_val = self.eval_expr(base, env, None);
                    let fmt = self.color_fmt_arg(args, env, whole.span, "to_str", "hex");
                    return match base_val {
                        Value::Const(ConstValue::Str(s)) => {
                            match crate::format_color_value(&s, &fmt) {
                                Some(out) => Value::Const(ConstValue::Str(out)),
                                None => {
                                    self.diag(
                                        "CCP0317",
                                        whole.span,
                                        format!("invalid color value or format `{fmt}`"),
                                    );
                                    Value::Const(ConstValue::Str(String::new()))
                                }
                            }
                        }
                        Value::ColorParam { index, .. } => {
                            self.record_color_format(index, &fmt, whole.span);
                            Value::ColorParam {
                                index,
                                format: Some(fmt),
                            }
                        }
                        Value::Param(index)
                            if self
                                .params
                                .get(index as usize)
                                .is_some_and(|p| p.ty == "color") =>
                        {
                            self.record_color_format(index, &fmt, whole.span);
                            Value::ColorParam {
                                index,
                                format: Some(fmt),
                            }
                        }
                        Value::Const(ConstValue::Int(n)) => {
                            Value::Const(ConstValue::Str(n.to_string()))
                        }
                        Value::Const(ConstValue::Float(f)) => {
                            Value::Const(ConstValue::Str(fmt_float(f)))
                        }
                        _ => {
                            self.diag(
                                "CCP0314",
                                whole.span,
                                "runtime numeric to string conversion is not supported \
                                 (no string conversion node in ComfyUI core); \
                                 use a compile-time constant"
                                    .to_owned(),
                            );
                            Value::Unit
                        }
                    };
                }
                // color 値の `.to_int(fmt = ...)` は整数 (24bit RGB / 32bit) として出力する変換点。
                if class == "to_int" {
                    let base_val = self.eval_expr(base, env, None);
                    let fmt = self.color_fmt_arg(args, env, whole.span, "to_int", "rgb24");
                    let stored = format!("int:{fmt}");
                    return match base_val {
                        Value::Const(ConstValue::Str(s)) => {
                            match crate::format_color_int_value(&s, &fmt) {
                                Some(out) => Value::Const(ConstValue::Int(out)),
                                None => {
                                    self.diag(
                                        "CCP0317",
                                        whole.span,
                                        format!("invalid color value or format `{fmt}`"),
                                    );
                                    Value::Const(ConstValue::Int(0))
                                }
                            }
                        }
                        Value::ColorParam { index, .. } => {
                            self.record_color_format(index, &stored, whole.span);
                            Value::ColorParam {
                                index,
                                format: Some(stored),
                            }
                        }
                        Value::Param(index)
                            if self
                                .params
                                .get(index as usize)
                                .is_some_and(|p| p.ty == "color") =>
                        {
                            self.record_color_format(index, &stored, whole.span);
                            Value::ColorParam {
                                index,
                                format: Some(stored),
                            }
                        }
                        Value::Const(ConstValue::Int(n)) => Value::Const(ConstValue::Int(n)),
                        Value::Const(ConstValue::Float(f)) => {
                            if f.is_finite()
                                && f >= -9223372036854775808.0
                                && f < 9223372036854775808.0
                            {
                                Value::Const(ConstValue::Int(f as i64))
                            } else {
                                self.diag(
                                    "CCP0316",
                                    whole.span,
                                    "float-to-int conversion is out of range".to_owned(),
                                );
                                Value::Const(ConstValue::Int(0))
                            }
                        }
                        Value::Seed(SeedKind::Fixed(n)) => Value::Const(ConstValue::Int(n)),
                        Value::Seed(SeedKind::Increment { from }) => {
                            Value::Const(ConstValue::Int(from))
                        }
                        Value::Seed(SeedKind::Random) => {
                            self.diag(
                                "CCP0314",
                                whole.span,
                                "`random` seed has no compile-time integer for `.to_int()`"
                                    .to_owned(),
                            );
                            Value::Const(ConstValue::Int(0))
                        }
                        v @ Value::SeedParam(_) => self.emit_math_expr_slot(
                            "a",
                            &[v],
                            whole.span,
                            "`seed.to_int()`",
                            attrs,
                            Some(1),
                            true,
                            None,
                        ),
                        v => {
                            let k = self.operand_prim_kind(&v);
                            if matches!(k, Some("int") | Some("float")) {
                                self.emit_math_expr_slot(
                                    "a",
                                    &[v],
                                    whole.span,
                                    "`to_int()`",
                                    attrs,
                                    Some(1),
                                    false,
                                    None,
                                )
                            } else {
                                self.diag(
                                    "CCP0313",
                                    callee.span,
                                    "only color, numeric and seed values have a `to_int` method"
                                        .to_owned(),
                                );
                                Value::Unit
                            }
                        }
                    };
                }
                if let ExprKind::Ident(alias) = &base.kind {
                    if env.lookup(alias).is_none() {
                        if self.aliases.get(alias).map(String::as_str)
                            == Some(crate::MATH_LIBRARY_NAMESPACE)
                            && crate::math_builtin(class).is_some()
                        {
                            return self.eval_math_call(class, args, whole.span, env, attrs);
                        }
                        if self.aliases.get(alias).map(String::as_str)
                            == Some(crate::STRING_LIBRARY_NAMESPACE)
                            && crate::string_builtin(class).is_some()
                        {
                            return self.eval_string_call(class, args, whole.span, env, attrs);
                        }
                        // ユーザー モジュールはファイルベースのコンパイルでのみ
                        // 解決される (単一ファイル低下では CCP0204)。
                        if let Some(path) = self.aliases.get(alias) {
                            if path.as_str() != "comfy" && !path.starts_with("comfy.") {
                                self.diag(
                                    "CCP0204",
                                    callee.span,
                                    format!(
                                        "module `{path}` cannot be loaded in single-file mode: \
                                         compile from files with `comfyc check` / `comfyc compile`"
                                    ),
                                );
                                for a in args {
                                    self.eval_expr(&a.value, env, None);
                                }
                                return Value::Unit;
                            }
                        }
                        return self.emit_node_call(class, args, whole.span, env, attrs);
                    }
                }
                self.diag("CCP0301", callee.span, "value is not callable".to_owned());
                for a in args {
                    self.eval_expr(&a.value, env, None);
                }
                Value::Unit
            }
            _ => {
                self.diag("CCP0301", callee.span, "value is not callable".to_owned());
                for a in args {
                    self.eval_expr(&a.value, env, None);
                }
                Value::Unit
            }
        }
    }

    /// `.to_str(fmt = "...")` / `.to_int(fmt = "...")` の fmt 引数を定数文字列として取り出す。
    /// 省略時は `default`。位置引数・未知の引数名・非定数は CCP0317。
    fn color_fmt_arg(
        &mut self,
        args: &[Arg],
        env: &mut Env,
        span: Span,
        method: &str,
        default: &str,
    ) -> String {
        let mut fmt = default.to_owned();
        for a in args {
            match a.name.as_deref() {
                Some("fmt") => match self.eval_expr(&a.value, env, None) {
                    Value::Const(ConstValue::Str(s)) => fmt = s,
                    _ => self.diag(
                        "CCP0317",
                        a.value.span,
                        format!("`{method}(fmt = ...)` requires a constant string format"),
                    ),
                },
                Some(other) => {
                    self.diag(
                        "CCP0317",
                        a.value.span,
                        format!("`{method}` has no argument `{other}` (only `fmt`)"),
                    );
                }
                None => {
                    self.diag(
                        "CCP0317",
                        a.value.span,
                        format!("`{method}` arguments must be named (`fmt = \"...\"`)"),
                    );
                }
            }
        }
        let _ = span;
        fmt
    }

    /// color param の出力形式を記録する。複数の使用箇所で食い違う場合は CCP0317。
    /// 整数出力は `int:` 接頭辞付き (`int:rgb24` 等) で記録する。
    fn record_color_format(&mut self, index: u32, fmt: &str, span: Span) {
        let valid = if let Some(rest) = fmt.strip_prefix("int:") {
            crate::COLOR_INT_FORMATS.contains(&rest)
        } else {
            crate::COLOR_FORMATS.contains(&fmt)
        };
        if !valid {
            self.diag(
                "CCP0317",
                span,
                format!(
                    "unknown color format `{fmt}` (expected one of {} or int:{})",
                    crate::COLOR_FORMATS.join(", "),
                    crate::COLOR_INT_FORMATS.join(", int:")
                ),
            );
            return;
        }
        let conflict = match self.params.get(index as usize) {
            Some(p) => match &p.format {
                Some(existing) if existing != fmt => Some((p.name.clone(), existing.clone())),
                _ => None,
            },
            None => None,
        };
        if let Some((name, existing)) = conflict {
            self.diag(
                "CCP0317",
                span,
                format!(
                    "color parameter `{name}` used with conflicting formats `{existing}` and `{fmt}`"
                ),
            );
            return;
        }
        if let Some(p) = self.params.get_mut(index as usize) {
            if p.format.is_none() {
                p.format = Some(fmt.to_owned());
            }
        }
    }

    /// `math` 組み込み関数 (`math.add` 等) の評価。
    /// 定数オペランドだけなら折り込み、実行時値を含む場合は
    /// ComfyMathExpression ノードを生成して出力ハンドルを返す。
    fn eval_math_call(
        &mut self,
        name: &str,
        args: &[Arg],
        span: Span,
        env: &mut Env,
        attrs: Option<&[Attr]>,
    ) -> Value {
        let builtin = crate::math_builtin(name).expect("math builtin exists");
        let params: &[&str] = builtin.params;
        // 位置引数は未指定パラメータへ順に割り当てる (型検査と同規則)。
        let mut assigned: HashMap<&str, Value> = HashMap::new();
        for a in args {
            let v = self.eval_expr(&a.value, env, None);
            let target = match &a.name {
                Some(n) => params.iter().find(|p| **p == n.as_str()).copied(),
                None => params.iter().find(|p| !assigned.contains_key(**p)).copied(),
            };
            match target {
                Some(p) => {
                    assigned.entry(p).or_insert(v);
                }
                None => match &a.name {
                    Some(n) => self.diag(
                        "CCP0304",
                        a.value.span,
                        format!("`math.{name}` has no parameter `{n}`"),
                    ),
                    None => self.diag(
                        "CCP0106",
                        a.value.span,
                        format!("too many positional arguments for `math.{name}`"),
                    ),
                },
            }
        }
        let mut operands: Vec<Value> = Vec::new();
        for p in params {
            match assigned.remove(p) {
                Some(v) => operands.push(v),
                None => {
                    self.diag(
                        "CCP0303",
                        span,
                        format!("missing required argument `{p}` for `math.{name}`"),
                    );
                    operands.push(Value::Unit);
                }
            }
        }
        if let Some(attr) = find_attr(attrs, "mute") {
            if self.eval_attr_cond(attr, env) {
                return Value::Unit;
            }
        }
        // 定数同士ならノードを作らず折り込む。
        if operands.iter().all(|v| matches!(v, Value::Const(_))) {
            let values: Vec<ConstValue> = operands
                .iter()
                .filter_map(|v| match v {
                    Value::Const(c) => Some(c.clone()),
                    _ => None,
                })
                .collect();
            return match crate::eval_math_const(&builtin, &values) {
                Ok(v) => Value::Const(v),
                Err(e) => {
                    self.diag_const_eval(span, e);
                    Value::Unit
                }
            };
        }
        // 定数専用関数 (gcd/lcm) は実行時オペランドを低下できない。
        if builtin.kind.const_only() {
            self.diag(
                "CCP0314",
                span,
                format!("`math.{name}` requires constant operands (it has no runtime lowering)"),
            );
            return Value::Unit;
        }
        let what = format!("math library function `math.{name}`");
        // 結果スロットは関数の結果型で決める (sqrt(int) は FLOAT スロット)。
        let float_result = if builtin.kind.result_always_float() {
            Some(true)
        } else if builtin.kind.result_always_int() {
            Some(false)
        } else {
            None
        };
        self.emit_math_expr_slot(
            builtin.expression,
            &operands,
            span,
            &what,
            attrs,
            None,
            false,
            float_result,
        )
    }

    /// `string` 組み込み関数の評価。
    /// 定数オペランドだけなら共有評価器で折り込み、畳めない場合は
    /// 対応する `nodes_string` ノードを生成する。
    /// `format`/`join` の `values` はリストリテラルの要素を個別に評価し、
    /// autogrow 入力 (`values.a` 等) または結合チェーンへ展開する。
    fn eval_string_call(
        &mut self,
        name: &str,
        args: &[Arg],
        span: Span,
        env: &mut Env,
        attrs: Option<&[Attr]>,
    ) -> Value {
        let builtin = crate::string_builtin(name).expect("string builtin exists");
        let params: &[&str] = builtin.params;
        let mut assigned: HashMap<&str, Value> = HashMap::new();
        let mut list_elements: HashMap<&str, Vec<Value>> = HashMap::new();
        for a in args {
            let target = match &a.name {
                Some(n) => params.iter().find(|p| **p == n.as_str()).copied(),
                None => params.iter().find(|p| !assigned.contains_key(**p)).copied(),
            };
            let Some(p) = target else {
                match &a.name {
                    Some(n) => self.diag(
                        "CCP0304",
                        a.value.span,
                        format!("`string.{name}` has no parameter `{n}`"),
                    ),
                    None => self.diag(
                        "CCP0106",
                        a.value.span,
                        format!("too many positional arguments for `string.{name}`"),
                    ),
                }
                continue;
            };
            if assigned.contains_key(p) {
                self.diag(
                    "CCP0305",
                    a.value.span,
                    format!("duplicate argument `{p}` for `string.{name}`"),
                );
                continue;
            }
            // list<str> パラメータは要素を個別に評価する (長さを解決するため)。
            if crate::string_param_is_list(builtin.kind, p) {
                if let ExprKind::List(items) = &a.value.kind {
                    let elems: Vec<Value> = items
                        .iter()
                        .map(|it| self.eval_expr(it, env, None))
                        .collect();
                    let all_const = elems.iter().all(|v| matches!(v, Value::Const(_)));
                    let placeholder = if all_const {
                        Value::Const(ConstValue::List(
                            elems
                                .iter()
                                .filter_map(|v| match v {
                                    Value::Const(c) => Some(c.clone()),
                                    _ => None,
                                })
                                .collect(),
                        ))
                    } else {
                        Value::Unit
                    };
                    list_elements.insert(p, elems);
                    assigned.insert(p, placeholder);
                    continue;
                }
            }
            let v = self.eval_expr(&a.value, env, None);
            assigned.insert(p, v);
        }
        // 既定値で補完する。
        for p in params {
            if !assigned.contains_key(p) {
                match crate::string_param_default(builtin.kind, p) {
                    Some(def) => {
                        assigned.insert(p, Value::Const(def));
                    }
                    None => {
                        self.diag(
                            "CCP0303",
                            span,
                            format!("missing required argument `{p}` for `string.{name}`"),
                        );
                        assigned.insert(p, Value::Unit);
                    }
                }
            }
        }
        if let Some(attr) = find_attr(attrs, "mute") {
            if self.eval_attr_cond(attr, env) {
                return Value::Unit;
            }
        }
        // 定数同士なら折り込む (リスト要素も定数の場合を含む)。
        let mut fold_values: Vec<ConstValue> = Vec::new();
        let mut all_const = true;
        for p in params {
            let cv = if crate::string_param_is_list(builtin.kind, p) {
                match list_elements.get(p) {
                    Some(elems) if elems.iter().all(|v| matches!(v, Value::Const(_))) => {
                        Some(ConstValue::List(
                            elems
                                .iter()
                                .filter_map(|v| match v {
                                    Value::Const(c) => Some(c.clone()),
                                    _ => None,
                                })
                                .collect(),
                        ))
                    }
                    _ => None,
                }
            } else {
                match assigned.get(p) {
                    Some(Value::Const(c)) => Some(c.clone()),
                    _ => None,
                }
            };
            match cv {
                Some(c) => fold_values.push(c),
                None => {
                    all_const = false;
                    break;
                }
            }
        }
        if all_const {
            if let Some(result) = crate::eval_string_const(builtin.kind, &fold_values) {
                return match result {
                    Ok(v) => Value::Const(v),
                    Err(e) => {
                        self.diag_const_eval(span, e);
                        Value::Unit
                    }
                };
            }
        }
        // join は結合チェーンとして低下する (専用ノードは無い)。
        if builtin.kind == crate::StringKind::Join {
            let Some(elems) = list_elements.get("values").cloned() else {
                self.diag(
                    "CCP0314",
                    span,
                    format!(
                        "`string.{name}` argument `values` must be a list literal \
                         (its length must be known at compile time)"
                    ),
                );
                return Value::Unit;
            };
            let delim = assigned
                .get("delimiter")
                .cloned()
                .unwrap_or_else(|| Value::Const(ConstValue::Str(", ".to_owned())));
            let mut iter = elems.into_iter();
            let mut acc = match iter.next() {
                Some(first) => first,
                None => return Value::Const(ConstValue::Str(String::new())),
            };
            for elem in iter {
                acc = self.emit_string_concat(&acc, &elem, &delim, span, attrs);
            }
            return acc;
        }
        // 通常のノード低下。
        let mut inputs: BTreeMap<String, InputValue> = BTreeMap::new();
        for p in params {
            if crate::string_param_is_list(builtin.kind, p) {
                if let Some(elems) = list_elements.get(p) {
                    for (i, ev) in elems.iter().enumerate() {
                        inputs.insert(
                            format!("values.{}", (b'a' + i as u8) as char),
                            input_value_for(ev, None),
                        );
                    }
                }
                continue;
            }
            let node_name = crate::string_node_input_name(builtin.kind, p);
            if let Some(v) = assigned.get(p) {
                inputs.insert(node_name.to_owned(), input_value_for(v, None));
            }
        }
        let what = format!("string library function `string.{name}`");
        self.emit_string_node(builtin.node, inputs, span, &what, attrs)
    }

    /// string ライブラリ関数の低下先ノードを生成する (スキーマに無い場合は CCP0503)。
    fn emit_string_node(
        &mut self,
        class: &str,
        inputs: BTreeMap<String, InputValue>,
        span: Span,
        what: &str,
        attrs: Option<&[Attr]>,
    ) -> Value {
        if self.schema.get(class).is_none() {
            self.diag(
                "CCP0503",
                span,
                format!(
                    "{what} requires the `{class}` node, but it is not in the schema \
                     (re-run `comfyc nodes sync`)"
                ),
            );
            return Value::Unit;
        }
        let id = self.next_id(class);
        self.origins.insert(id.clone(), span);
        if attrs
            .map(|a| a.iter().any(|x| x.name == "no_cse"))
            .unwrap_or(false)
        {
            self.no_cse.insert(id.clone());
        }
        self.nodes.push(Node {
            id: id.clone(),
            class: class.to_owned(),
            inputs,
        });
        Value::Handle { node: id, slot: 0 }
    }

    /// 実行時数値演算を ComfyMathExpression ノードとして生成する
    /// (math ライブラリ関数と演算子の共通経路)。
    /// オペランドは位置順に `values.a` / `values.b` へ入る。
    fn emit_math_expr(
        &mut self,
        expression: &str,
        operands: &[Value],
        span: Span,
        what: &str,
        attrs: Option<&[Attr]>,
    ) -> Value {
        self.emit_math_expr_slot(expression, operands, span, what, attrs, None, false, None)
    }

    /// 結果スロットを明示できる版 (`.to_int()` / `.to_float()` 変換用)。
    /// slot: 0 = FLOAT, 1 = INT。`allow_seed` のとき seed 値を `a` へ渡せる。
    /// `float_result` は関数の結果型が常に float / 常に int の場合の指定
    /// (`sqrt(int)` のようにオペランドから推定できない場合)。
    fn emit_math_expr_slot(
        &mut self,
        expression: &str,
        operands: &[Value],
        span: Span,
        what: &str,
        attrs: Option<&[Attr]>,
        forced_slot: Option<u32>,
        allow_seed: bool,
        float_result: Option<bool>,
    ) -> Value {
        // 実行時計算には ComfyMathExpression が必要 (スキーマに無い場合は診断)。
        if self.schema.get(crate::MATH_EXPRESSION_NODE).is_none() {
            self.diag(
                "CCP0503",
                span,
                format!(
                    "{what} requires the `{}` node, but it is not in the schema \
                     (re-run `comfyc nodes sync`)",
                    crate::MATH_EXPRESSION_NODE
                ),
            );
            return Value::Unit;
        }
        // オペランドのプリミティブ種別と結果の int/float を決める。
        let mut any_float = false;
        for v in operands {
            match self.operand_prim_kind(v) {
                Some("float") => any_float = true,
                Some("int") => {}
                Some("seed") if allow_seed => {}
                Some(other) => {
                    self.diag(
                        "CCP0314",
                        span,
                        format!(
                            "operands of {what} must be numeric (int/float) values, \
                             found a `{other}` value"
                        ),
                    );
                    return Value::Unit;
                }
                None => {
                    self.diag(
                        "CCP0314",
                        span,
                        format!(
                            "cannot determine the operand type of {what} \
                             (only numeric int/float values are supported)"
                        ),
                    );
                    return Value::Unit;
                }
            }
        }
        let id = self.next_id(crate::MATH_EXPRESSION_NODE);
        self.origins.insert(id.clone(), span);
        if attrs
            .map(|a| a.iter().any(|x| x.name == "no_cse"))
            .unwrap_or(false)
        {
            self.no_cse.insert(id.clone());
        }
        let mut inputs: BTreeMap<String, InputValue> = BTreeMap::new();
        inputs.insert(
            "expression".to_owned(),
            InputValue::Const(ConstValue::Str(expression.to_owned())),
        );
        for (i, v) in operands.iter().enumerate() {
            let key = format!("values.{}", (b'a' + i as u8) as char);
            inputs.insert(key, input_value_for(v, None));
        }
        self.nodes.push(Node {
            id: id.clone(),
            class: crate::MATH_EXPRESSION_NODE.to_owned(),
            inputs,
        });
        let slot = forced_slot.unwrap_or(match float_result {
            Some(true) => 0,
            Some(false) => 1,
            None => {
                if any_float {
                    0
                } else {
                    1
                }
            }
        });
        Value::Handle { node: id, slot }
    }

    /// 実行時文字列結合を StringConcatenate ノードとして生成する。
    fn emit_string_concat(
        &mut self,
        l: &Value,
        r: &Value,
        delimiter: &Value,
        span: Span,
        attrs: Option<&[Attr]>,
    ) -> Value {
        if self.schema.get("StringConcatenate").is_none() {
            self.diag(
                "CCP0503",
                span,
                "runtime string concatenation requires the `StringConcatenate` node, \
                 but it is not in the schema (re-run `comfyc nodes sync`)"
                    .to_owned(),
            );
            return Value::Unit;
        }
        let id = self.next_id("StringConcatenate");
        self.origins.insert(id.clone(), span);
        if attrs
            .map(|a| a.iter().any(|x| x.name == "no_cse"))
            .unwrap_or(false)
        {
            self.no_cse.insert(id.clone());
        }
        let mut inputs: BTreeMap<String, InputValue> = BTreeMap::new();
        inputs.insert("string_a".to_owned(), input_value_for(l, None));
        inputs.insert("string_b".to_owned(), input_value_for(r, None));
        inputs.insert("delimiter".to_owned(), input_value_for(delimiter, None));
        self.nodes.push(Node {
            id: id.clone(),
            class: "StringConcatenate".to_owned(),
            inputs,
        });
        Value::Handle { node: id, slot: 0 }
    }

    /// 値が文字列系 (str / color param) かを推定する。
    fn value_is_string(&self, v: &Value) -> bool {
        matches!(self.operand_prim_kind(v), Some("str") | Some("color"))
    }

    /// 値のプリミティブ種別 ("int" / "float" / "str" / "bool" / "seed") を推定する。
    /// 定数・param・ノード出力から判定し、判定できない場合は None。
    fn operand_prim_kind(&self, v: &Value) -> Option<&'static str> {
        match v {
            Value::Const(ConstValue::Float(_)) => Some("float"),
            Value::Const(ConstValue::Int(_)) => Some("int"),
            Value::Const(ConstValue::Str(_)) => Some("str"),
            Value::Const(ConstValue::Bool(_)) => Some("bool"),
            Value::Const(ConstValue::List(_)) => Some("list"),
            Value::Param(i) => {
                let ty = self.params.get(*i as usize)?.ty.as_str();
                if ty.eq_ignore_ascii_case("float") {
                    Some("float")
                } else if ty.eq_ignore_ascii_case("int") {
                    Some("int")
                } else if ty.eq_ignore_ascii_case("str") {
                    Some("str")
                } else if ty.eq_ignore_ascii_case("bool") {
                    Some("bool")
                } else {
                    None
                }
            }
            Value::ColorParam { .. } => Some("color"),
            Value::SeedParam(_) => Some("seed"),
            Value::Seed(_) => Some("int"),
            Value::Handle { node, slot } => {
                let class = self
                    .nodes
                    .iter()
                    .find(|n| &n.id == node)
                    .map(|n| n.class.clone())?;
                let ns = self.schema.get(&class)?;
                match ns.outputs.get(*slot as usize).map(String::as_str) {
                    Some("FLOAT") => Some("float"),
                    Some("INT") => Some("int"),
                    Some("STRING") => Some("str"),
                    Some("BOOLEAN") => Some("bool"),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn eval_user_call(&mut self, decl: &Decl, args: &[Arg], span: Span, env: &mut Env) -> Value {
        if self.depth >= MAX_CALL_DEPTH {
            self.diag(
                "CCP0314",
                span,
                "call depth limit exceeded (recursive graph?)".to_owned(),
            );
            return Value::Unit;
        }
        // 引数を呼び出し側環境で評価する
        let mut bound: HashMap<String, Value> = HashMap::new();
        for (i, a) in args.iter().enumerate() {
            if a.name.is_none() {
                self.diag(
                    "CCP0106",
                    a.value.span,
                    "positional arguments are not allowed; use name = value".to_owned(),
                );
            }
            let v = self.eval_expr(&a.value, env, None);
            let pname = a
                .name
                .clone()
                .or_else(|| decl.params.get(i).map(|p| p.name.clone()));
            if let Some(pname) = pname {
                bound.insert(pname, v);
            }
        }
        self.depth += 1;
        let mut fenv = self.const_env();
        for p in &decl.params {
            let v = match bound.remove(&p.name) {
                Some(v) => v,
                None => match &p.default {
                    Some(e) => self.eval_expr(e, &mut fenv, None),
                    None => Value::Unit,
                },
            };
            fenv.bind_current(&p.name, v);
        }
        let mut result = Value::Unit;
        for stmt in &decl.body.stmts {
            self.lower_stmt(stmt, &mut fenv);
        }
        if let Some(trailing) = &decl.body.trailing {
            result = self.eval_expr(trailing, &mut fenv, None);
        }
        self.depth -= 1;
        result
    }

    fn emit_node_call(
        &mut self,
        class: &str,
        args: &[Arg],
        span: Span,
        env: &mut Env,
        attrs: Option<&[Attr]>,
    ) -> Value {
        for a in args {
            if a.name.is_none() {
                self.diag(
                    "CCP0106",
                    a.value.span,
                    "positional arguments are not allowed; use name = value".to_owned(),
                );
            }
        }
        let Some(node_schema) = self.schema.get(class) else {
            self.diag("CCP0202", span, format!("undefined node class `{class}`"));
            for a in args {
                self.eval_expr(&a.value, env, None);
            }
            return Value::Unit;
        };

        // 引数を先に評価する (bypass は素通し先を必要とするため)
        let evaluated: Vec<(Option<String>, Value)> = args
            .iter()
            .map(|a| (a.name.clone(), self.eval_expr(&a.value, env, None)))
            .collect();

        if let Some(attr) = find_attr(attrs, "bypass") {
            if self.eval_attr_cond(attr, env) {
                return evaluated
                    .iter()
                    .find_map(|(_, v)| match v {
                        Value::Handle { .. } => Some(v.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        self.diag(
                            "CCP0314",
                            span,
                            format!("`{class}` bypass requires a pass-through handle input"),
                        );
                        Value::Unit
                    });
            }
        }
        if let Some(attr) = find_attr(attrs, "mute") {
            if self.eval_attr_cond(attr, env) {
                return Value::Unit;
            }
        }

        let id = self.next_id(class);
        self.origins.insert(id.clone(), span);
        if attrs
            .map(|a| a.iter().any(|x| x.name == "no_cse"))
            .unwrap_or(false)
        {
            self.no_cse.insert(id.clone());
        }

        let mut inputs: BTreeMap<String, InputValue> = BTreeMap::new();
        for (name_opt, value) in &evaluated {
            let Some(name) = name_opt else { continue };
            let spec_opt = node_schema
                .inputs_required
                .iter()
                .chain(node_schema.inputs_optional.iter())
                .find(|s| &s.name == name);
            let spec_kind = spec_opt.map(|s| &s.kind);
            // DYNAMICCOMBO サブ入力 (`size_mode.width` 等): スキーマを辿って種別を
            // 解決する。autogrow サブ入力なら展開し、それ以外はドット名のまま格納
            // (サーバのワイヤ形式も同じ平坦ドットキー)。
            if name.contains('.') {
                if let Some(kind) = dotted_sub_kind(node_schema, name) {
                    if let InputKind::Widget { spec, .. } = &kind {
                        if let Some(tpl) = &spec.autogrow {
                            self.insert_expanded_autogrow(&mut inputs, &id, name, tpl, value, span);
                            continue;
                        }
                    }
                    inputs.insert(name.clone(), input_value_for(value, Some(&kind)));
                    continue;
                }
                // 解決できないドット名は型検査で診断済みのはず。素通しで格納する。
            }
            // autogrow 入力: list<要素> を `prefix0`/`prefix1` … へ展開する。
            if let Some(spec) = spec_opt {
                if let Some(tpl) = spec.autogrow_template() {
                    self.insert_expanded_autogrow(&mut inputs, &id, name, tpl, value, span);
                    continue;
                }
            }
            inputs.insert(name.clone(), input_value_for(value, spec_kind));
        }
        self.nodes.push(Node {
            id: id.clone(),
            class: class.to_owned(),
            inputs,
        });
        if node_schema.output_node && !self.outputs.contains(&id) {
            self.outputs.push(id.clone());
        }

        match node_schema.outputs.len() {
            0 => Value::Unit,
            1 => Value::Handle { node: id, slot: 0 },
            _ => Value::Record(
                node_schema
                    .outputs
                    .iter()
                    .enumerate()
                    .map(|(i, _)| {
                        let fname = node_schema
                            .output_names
                            .get(i)
                            .cloned()
                            .unwrap_or_default()
                            .to_lowercase();
                        (
                            fname,
                            Value::Handle {
                                node: id.clone(),
                                slot: i as u32,
                            },
                        )
                    })
                    .collect(),
            ),
        }
    }

    fn eval_attr_cond(&mut self, attr: &Attr, env: &mut Env) -> bool {
        let cond_arg = attr.args.iter().find(|a| a.name.as_deref() == Some("if"));
        match cond_arg {
            None => true,
            Some(a) => match self.eval_expr(&a.value, env, None) {
                Value::Const(ConstValue::Bool(b)) => b,
                _ => {
                    self.diag(
                        "CCP0314",
                        a.value.span,
                        "attribute condition must be a compile-time constant bool".to_owned(),
                    );
                    false
                }
            },
        }
    }
}

fn input_value_for(value: &Value, spec_kind: Option<&InputKind>) -> InputValue {
    match value {
        Value::Const(v) => {
            // bool-enum 吸収済み widget は文字列へ変換する (01 §3.2.2)
            if let (ConstValue::Bool(b), Some(InputKind::Widget { spec, .. })) = (v, spec_kind) {
                if let Some(map) = &spec.bool_map {
                    return InputValue::Const(ConstValue::Str(if *b {
                        map.on.clone()
                    } else {
                        map.off.clone()
                    }));
                }
            }
            InputValue::Const(v.clone())
        }
        Value::Handle { node, slot } => InputValue::Link {
            node: node.clone(),
            slot: *slot,
        },
        Value::Record(_) | Value::Unit | Value::Handles(_) | Value::Tuple(_) => {
            InputValue::Defaulted
        }
        Value::Param(i) => InputValue::Param {
            index: *i,
            format: None,
        },
        Value::ColorParam { index, format } => InputValue::Param {
            index: *index,
            format: format.clone(),
        },
        Value::SeedParam(i) => InputValue::Param {
            index: *i,
            format: None,
        },
        Value::Seed(SeedKind::Random) => InputValue::Defaulted,
        Value::Seed(SeedKind::Fixed(n)) => InputValue::Const(ConstValue::Int(*n)),
        Value::Seed(SeedKind::Increment { from }) => InputValue::Const(ConstValue::Int(*from)),
    }
}

/// ドット名 (`size_mode.width`、`format.codec.crf` 等) に対応するサブ入力の種別。
/// 親 DYNAMICCOMBO の全選択肢の和集合から辿る (入れ子も再帰解決)。
fn dotted_sub_kind(node_schema: &comfyc_schema::NodeSchema, name: &str) -> Option<InputKind> {
    let (head, rest) = name.split_once('.')?;
    let parent = node_schema
        .inputs_required
        .iter()
        .chain(node_schema.inputs_optional.iter())
        .find(|s| s.name == head)?;
    match &parent.kind {
        InputKind::Widget { spec, .. } => {
            let segs: Vec<&str> = rest.split('.').collect();
            spec.dynamic_sub_kind(&segs).cloned()
        }
        _ => None,
    }
}

/// autogrow の 1 行を表す primitive ノードのクラス (定数値の型から決める)。
fn primitive_class_for_const(value: &ConstValue) -> Option<&'static str> {
    match value {
        ConstValue::Float(_) => Some("PrimitiveFloat"),
        ConstValue::Int(_) => Some("PrimitiveInt"),
        ConstValue::Str(_) => Some("PrimitiveString"),
        ConstValue::Bool(_) => Some("PrimitiveBoolean"),
        ConstValue::List(_) => None,
    }
}

/// autogrow 要素のスキーマ型から primitive ノードのクラスを決める。
/// 既定値を持たない graph param や、値の型と要素型がずれる場合のフォールバック。
fn primitive_class_for_element_ty(ty: &str) -> Option<&'static str> {
    match ty.to_ascii_uppercase().as_str() {
        "FLOAT" => Some("PrimitiveFloat"),
        "INT" => Some("PrimitiveInt"),
        "STRING" | "*" => Some("PrimitiveString"),
        "BOOLEAN" | "BOOL" => Some("PrimitiveBoolean"),
        _ => None,
    }
}

/// autogrow 要素の InputKind (forceInput の場合は Socket 扱い)。
fn autogrow_element_kind(tpl: &comfyc_schema::AutogrowTemplate) -> Option<InputKind> {
    let opts = tpl.element_opts.as_ref();
    let force = opts.is_some_and(|o| {
        o.get("forceInput")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    });
    if force {
        Some(InputKind::Socket {
            ty: tpl.element_ty.clone(),
        })
    } else {
        None
    }
}

fn find_attr<'x>(attrs: Option<&'x [Attr]>, name: &str) -> Option<&'x Attr> {
    attrs?.iter().find(|a| a.name == name)
}

fn unroll_limit(attrs: &[Attr]) -> usize {
    for attr in attrs {
        if attr.name == "limit" {
            if let Some(arg) = attr
                .args
                .iter()
                .find(|a| a.name.as_deref() == Some("unroll"))
            {
                let value = match &arg.value.kind {
                    ExprKind::Int(n) => Some(*n),
                    ExprKind::Unary {
                        op: UnOp::Neg,
                        expr,
                    } => match &expr.kind {
                        ExprKind::Int(n) => n.checked_neg(),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(n) = value {
                    if n >= 0 {
                        // 絶対上限は 256 (型検査の CCP0404 と一致させる)。
                        return (n as usize).min(DEFAULT_UNROLL_LIMIT);
                    }
                }
            }
        }
    }
    DEFAULT_UNROLL_LIMIT
}

/// 演算子の ComfyMathExpression 式文字列 (`a`/`b` は values)。
fn arith_expression(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "a + b",
        BinOp::Sub => "a - b",
        BinOp::Mul => "a * b",
        BinOp::Div => "a / b",
        BinOp::Mod => "a % b",
        _ => "a + b",
    }
}

fn binop_str_of(op: BinOp) -> &'static str {
    match op {
        BinOp::Or => "||",
        BinOp::And => "&&",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
    }
}

fn param_is_seed(ty: &TypeExpr) -> bool {
    matches!(&ty.kind, TypeKind::Name(n) if n.eq_ignore_ascii_case("seed"))
}

/// `@ui(...)` ヒントから recipe descriptor 用の widget 種別名を合成する。
/// ヒントは型ではなく提示情報であり、生成元はここに集約される (仕様 language §7.4)。
/// 不正なヒントは型検査で CCP0317 として診断済みなので、ここでは無視してよい。
fn ui_widget_kind(attrs: &[Attr]) -> Option<String> {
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

/// `@ui(custom, plugin = "<id>", <option> = <定数>, ...)` を
/// [`CustomWidget`] へ合成する (10-custom-widgets.md §6)。
/// 不正なヒント (plugin 欠落・id 形式違反・非定数 option) は型検査で
/// CCP0317 として診断済みなので、ここでは該当部分を無視する。
fn ui_custom_widget(attrs: &[Attr]) -> Option<CustomWidget> {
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

fn param_ty_string(ty: &TypeExpr) -> String {
    match &ty.kind {
        TypeKind::Name(n) => n.clone(),
        // Unchecked<T> は内側の型名で代表する。
        TypeKind::Generic { base, arg } if base == "Unchecked" => param_ty_string(arg),
        TypeKind::Generic { base, .. } => base.clone(),
        TypeKind::Refined { base, .. } => base.clone(),
        TypeKind::Tuple(_) => "tuple".to_owned(),
        TypeKind::Record(_) => "record".to_owned(),
    }
}

/// 宣言型の絞り込み範囲 (`int<64..=2048>` / `float<0.0..1.0>`) を
/// (min, max, max_exclusive) として取り出す。`int` の排他的上限は
/// max-1 へ丸めて包括的にし、排他は float のときだけ残す。
/// 範囲以外の絞り込み (`str<len>=1>`) や範囲なしは (None, None, false)。
fn param_declared_range(ty: &TypeExpr) -> (Option<ConstValue>, Option<ConstValue>, bool) {
    // `Unchecked<T>` は内側の範囲をそのまま使う。
    if let TypeKind::Generic { base, arg } = &ty.kind {
        if base == "Unchecked" {
            return param_declared_range(arg);
        }
    }
    let TypeKind::Refined {
        base,
        refinement:
            Refinement::Range {
                min,
                max,
                inclusive_end,
            },
    } = &ty.kind
    else {
        return (None, None, false);
    };
    let to_const = |n: &Option<NumLit>| match n {
        Some(NumLit::Int(v)) => Some(ConstValue::Int(*v)),
        Some(NumLit::Float(v)) => Some(ConstValue::Float(*v)),
        None => None,
    };
    let is_int = base == "int";
    let mut max = to_const(max);
    let mut max_exclusive = false;
    if !inclusive_end {
        if is_int {
            // int<64..2048> → 2047 を包括的上限にする
            max = match &max {
                Some(ConstValue::Int(n)) => Some(ConstValue::Int(n - 1)),
                Some(ConstValue::Float(f)) => Some(ConstValue::Float(f.ceil() - 1.0)),
                _ => None,
            };
        } else {
            max_exclusive = true;
        }
    }
    (to_const(min), max, max_exclusive)
}

/// 型式1件を要素型の基本名にする (`float` / `list` / `tuple` …)。
fn element_ty_name(ty: &TypeExpr) -> Option<String> {
    match &ty.kind {
        TypeKind::Name(n) => Some(n.to_ascii_lowercase()),
        TypeKind::Generic { base, .. } => Some(base.to_ascii_lowercase()),
        TypeKind::Refined { base, .. } => Some(base.to_ascii_lowercase()),
        TypeKind::Tuple(_) => Some("tuple".to_owned()),
        TypeKind::Record(_) => Some("record".to_owned()),
    }
}

/// `list<T>` の要素型の基本名。list 以外の Generic (`Unchecked<str>` 等) は None。
fn param_element_ty(ty: &TypeExpr) -> Option<String> {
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

fn fmt_float(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

fn parse_inner_expr(inner: &str) -> Option<Expr> {
    let src = format!("fn __comfyc_fstring() {{ {inner} }}");
    let (file, _) = comfyc_syntax::parse_source(&src);
    for item in &file.items {
        if let Item::Decl(d) = item {
            if let Some(t) = &d.body.trailing {
                return Some((**t).clone());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;

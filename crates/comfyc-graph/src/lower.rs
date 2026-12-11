//! AST → グラフ IR の低下 (lowering)。
//!
//! 仕様: `docs/design/01-language.md` §5.2〜§5.7、`02-architecture.md` §5。
//! - 前提: 型検査済み (`comfyc-typeck`)。おかしな入力でも診断を出して続行するが、
//!   正常系では診断ゼロを想定する
//! - `for` / `if` はコンパイル時に展開する。展開上限は既定 256
//!   (`#limit(unroll = N)` アトリビュートで変更可)。超過分は CCP0404
//! - node id はパスベースで決定的: `<graph>/<文脈>/<Class>#<番号>`
//!   (例: `txt2img/for[1]/LatentUpscaleBy#0`)
//! - CSE は別レイヤ (`cse`)。`#[no_cse]` / `@no_cse` のノードは対象外
//! - 到達不能ノードは剪定し CCP0402 を出す
//! - bool-enum 吸収済み widget (`bool_map`) はこの段階で文字列へ変換する
//!   (emit 層がスキーマ非依存でいられるようにする)
//! - `seed` 値: `random` → 入力省略、`fixed(n)` / `increment(from)` → 定数化。
//!   ランタイムでの変化は bundle / アプリ側の責務 (M5)
//! - `@bypass(if = …)` は同型の入力を素通しし、`@mute(if = …)` はノードを消す
//!   (条件はコンパイル時定数のみ評価。非定数は CCP0314)

use std::collections::{BTreeMap, HashMap, HashSet};

use comfyc_schema::{InputKind, SchemaSet};
use comfyc_syntax::ast::*;

use crate::{topological_order, ConstValue, Graph, InputValue, Node, Param};

const DEFAULT_UNROLL_LIMIT: usize = 256;
const MAX_CALL_DEPTH: usize = 64;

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
            let span = file.items.first().map(|i| i.span()).unwrap_or(Span::new(0, 0));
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

    let resolve = |id: &str| -> String {
        rep_of.get(id).cloned().unwrap_or_else(|| id.to_owned())
    };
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
            Node { id: n.id.clone(), class: n.class.clone(), inputs }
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
    }
}

fn structural_key(node: &Node, key_of: &HashMap<&str, String>) -> Option<String> {
    let mut key = node.class.clone();
    for (name, v) in &node.inputs {
        match v {
            InputValue::Const(c) => {
                key.push_str(&format!("\n{name}={c:?}"));
            }
            InputValue::Link { node: target, slot } => {
                let tk = key_of.get(target.as_str())?;
                key.push_str(&format!("\n{name}@{tk}.{slot}"));
            }
            InputValue::Param { .. } | InputValue::Defaulted => return None,
        }
    }
    Some(key)
}

/// 出力ノードから到達できないノードを落とし、落とした id 列を返す。
pub fn prune_unreachable(graph: &Graph) -> (Graph, Vec<String>) {
    let by_id: HashMap<&str, &Node> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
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
        Graph { nodes, params: graph.params.clone(), outputs: graph.outputs.clone() },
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
    Handle { node: String, slot: u32 },
    Record(Vec<(String, Value)>),
    /// list リテラル (autogrow 入力用)。定数だけの場合は Const(List) になる。
    Handles(Vec<Value>),
    /// graph の param (index は Param.index)
    Param(u32),
    /// color param (`widget.color`)。`format` は `.to_str(fmt = ...)` の指定。
    ColorParam { index: u32, format: Option<String> },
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
        Env { scopes: vec![HashMap::new()] }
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

    fn bind(&mut self, name: &str, value: Value) {
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                scope.insert(name.to_owned(), value);
                return;
            }
        }
        self.bind_current(name, value);
    }

    fn bind_current(&mut self, name: &str, value: Value) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_owned(), value);
        }
    }
}

struct Builder<'a> {
    schema: &'a SchemaSet,
    decls: HashMap<String, &'a Decl>,
    /// `use` エイリアス → パス (`comfy.math` 判定用)。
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
            }
        }
        Builder {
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
        }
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

    fn run(&mut self, decl: &Decl) -> (Graph, Vec<Diagnostic>) {
        self.graph_name = decl.name.clone();
        let mut env = Env::new();
        for (i, p) in decl.params.iter().enumerate() {
            let index = i as u32;
            let is_seed = param_is_seed(&p.ty);
            let default_value = match &p.default {
                Some(e) => {
                    let mut empty = Env::new();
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
            let (declared_min, declared_max, max_exclusive) =
                param_declared_range(&p.ty);
            let widget_kind = param_widget_kind(&p.ty);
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
            });
            env.bind_current(
                &p.name,
                if is_seed {
                    Value::SeedParam(index)
                } else if widget_kind.as_deref() == Some("color") {
                    Value::ColorParam { index, format: None }
                } else {
                    Value::Param(index)
                },
            );
        }

        self.lower_block(&decl.body, &mut env);

        let outputs_dedup = {
            let mut seen = HashSet::new();
            self.outputs.retain(|o| seen.insert(o.clone()));
            std::mem::take(&mut self.outputs)
        };
        let graph = Graph {
            nodes: std::mem::take(&mut self.nodes),
            params: std::mem::take(&mut self.params),
            outputs: outputs_dedup,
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

    fn lower_block(&mut self, block: &Block, env: &mut Env) {
        for stmt in &block.stmts {
            self.lower_stmt(stmt, env);
        }
        if let Some(trailing) = &block.trailing {
            // 戻り値は捨てる (グラフの根は出力ノード側で収集済み)。
            // ただし末尾式が呼び出しなら副作用 (出力ノード登録) のため評価する。
            self.eval_expr(trailing, env, None);
        }
    }

    fn lower_stmt(&mut self, stmt: &Stmt, env: &mut Env) {
        match &stmt.kind {
            StmtKind::Let { name, value, .. } => {
                let v = self.eval_expr(value, env, Some(&stmt.attrs));
                env.bind(name, v);
            }
            StmtKind::Expr(e) => {
                self.eval_expr(e, env, Some(&stmt.attrs));
            }
            StmtKind::For { var, iter, body, .. } => {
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
                env.push_scope();
                for (i, item) in items.into_iter().take(limit).enumerate() {
                    self.ctx.push(format!("for[{i}]"));
                    env.bind_current(var, Value::Const(item));
                    self.lower_block(body, env);
                    self.ctx.pop();
                }
                env.pop_scope();
            }
            StmtKind::If { cond, then_block, else_block } => {
                let cv = self.eval_expr(cond, env, None);
                let (take_then, take_else) = match &cv {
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
                };
                if take_then {
                    // 定数条件の枝は定義が外に漏れる (スコープを積まない)
                    self.lower_block(then_block, env);
                }
                if take_else {
                    if let Some(eb) = else_block {
                        self.lower_block(eb, env);
                    }
                }
            }
        }
    }

    fn eval_expr(&mut self, expr: &Expr, env: &mut Env, attrs: Option<&[Attr]>) -> Value {
        match &expr.kind {
            ExprKind::Int(v) => Value::Const(ConstValue::Int(*v)),
            ExprKind::Float(v) => Value::Const(ConstValue::Float(*v)),
            ExprKind::Str(s) => Value::Const(ConstValue::Str(s.clone())),
            ExprKind::Bool(b) => Value::Const(ConstValue::Bool(*b)),
            ExprKind::FString(raw) => self.eval_fstring(raw, expr.span, env),
            ExprKind::Ident(name) => match env.lookup(name) {
                Some(v) => v,
                None if name == "random" => Value::Seed(SeedKind::Random),
                None => {
                    self.diag("CCP0201", expr.span, format!("undefined variable `{name}`"));
                    Value::Unit
                }
            },
            ExprKind::Field { base, name, name_span } => {
                let bv = self.eval_expr(base, env, None);
                match bv {
                    Value::Record(fields) => {
                        match fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                            Some((_, v)) => v.clone(),
                            None => {
                                self.diag(
                                    "CCP0313",
                                    *name_span,
                                    format!("no field `{name}`"),
                                );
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
                    // 数値四則演算は実行時オペランド可 (math ノード化)。
                    // ただしコンパイル時文脈 (for / if / 範囲 / 補間) の評価は
                    // 従来通り定数必須で、ここには来ない (呼び出し側で CCP0314)。
                    (l, r)
                        if matches!(
                            op,
                            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod
                        ) =>
                    {
                        self.emit_math_expr(
                            arith_expression(*op),
                            &[l, r],
                            expr.span,
                            &format!("`{}` operator", binop_str_of(*op)),
                            attrs,
                        )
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
            ExprKind::Range { start, end, inclusive } => {
                let sv = self.eval_expr(start, env, None);
                let ev = self.eval_expr(end, env, None);
                match (sv, ev) {
                    (Value::Const(ConstValue::Int(lo)), Value::Const(ConstValue::Int(hi))) => {
                        let hi_eff = if *inclusive { hi.checked_add(1) } else { Some(hi) };
                        match hi_eff {
                            Some(hi_eff)
                                if hi_eff
                                    .checked_sub(lo)
                                    .is_some_and(|n| (0..=DEFAULT_UNROLL_LIMIT as i64).contains(&n)) =>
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
                                Value::Const(ConstValue::Int(n)) => {
                                    out.push_str(&n.to_string())
                                }
                                Value::Const(ConstValue::Float(f)) => {
                                    out.push_str(&fmt_float(f))
                                }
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
            ExprKind::Field { base, name: class, .. } => {
                // 明示 widget 型の `.get()` は恒等 (透過ラッパーを外すだけ)。
                // 型検査で widget 型の場合だけ通るため、param / 定数なら基部を返す。
                if class == "get" {
                    let bound_ident = matches!(&base.kind, ExprKind::Ident(n) if env.lookup(n).is_some());
                    if bound_ident || !matches!(&base.kind, ExprKind::Ident(_)) {
                        let v = self.eval_expr(base, env, None);
                        if matches!(
                            v,
                            Value::Param(_)
                                | Value::ColorParam { .. }
                                | Value::SeedParam(_)
                                | Value::Const(_)
                        ) {
                            for a in args {
                                self.eval_expr(&a.value, env, None);
                            }
                            return v;
                        }
                    }
                }
                // color 値の `.to_str(fmt = ...)` は出力形式を chanpuru 側で決める
                // 唯一の変換点 (widget 側で自動変換はしない。08 §6)。
                if class == "to_str" {
                    let base_val = self.eval_expr(base, env, None);
                    let fmt = self.color_fmt_arg(args, env, whole.span);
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
                            Value::ColorParam { index, format: Some(fmt) }
                        }
                        Value::Param(index)
                            if self.params.get(index as usize).is_some_and(|p| p.ty == "color") =>
                        {
                            self.record_color_format(index, &fmt, whole.span);
                            Value::ColorParam { index, format: Some(fmt) }
                        }
                        _ => {
                            self.diag(
                                "CCP0313",
                                callee.span,
                                "only color values have a `to_str` method".to_owned(),
                            );
                            Value::Unit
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

    /// `.to_str(fmt = "...")` の fmt 引数を定数文字列として取り出す。
    /// 省略時は "hex"。位置引数・未知の引数名・非定数は CCP0317。
    fn color_fmt_arg(&mut self, args: &[Arg], env: &mut Env, span: Span) -> String {
        let mut fmt = "hex".to_owned();
        for a in args {
            match a.name.as_deref() {
                Some("fmt") => match self.eval_expr(&a.value, env, None) {
                    Value::Const(ConstValue::Str(s)) => fmt = s,
                    _ => self.diag(
                        "CCP0317",
                        a.value.span,
                        "`to_str(fmt = ...)` requires a constant string format".to_owned(),
                    ),
                },
                Some(other) => {
                    self.diag(
                        "CCP0317",
                        a.value.span,
                        format!("`to_str` has no argument `{other}` (only `fmt`)"),
                    );
                }
                None => {
                    self.diag(
                        "CCP0317",
                        a.value.span,
                        "`to_str` arguments must be named (`fmt = \"0x\"`)".to_owned(),
                    );
                }
            }
        }
        let _ = span;
        fmt
    }

    /// color param の出力形式を記録する。複数の使用箇所で食い違う場合は CCP0317。
    fn record_color_format(&mut self, index: u32, fmt: &str, span: Span) {
        if !crate::COLOR_FORMATS.contains(&fmt) {
            self.diag(
                "CCP0317",
                span,
                format!(
                    "unknown color format `{fmt}` (expected one of {})",
                    crate::COLOR_FORMATS.join(", ")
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

    /// `comfy.math` 組み込み関数 (`math.add` 等) の評価。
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
        let params: &[&str] = if builtin.unary { &["a"] } else { &["a", "b"] };
        // 位置引数は未指定パラメータへ順に割り当てる (型検査と同規則)。
        let mut assigned: HashMap<&str, Value> = HashMap::new();
        for a in args {
            let v = self.eval_expr(&a.value, env, None);
            let target = match &a.name {
                Some(n) => params.iter().find(|p| **p == n.as_str()).copied(),
                None => params
                    .iter()
                    .find(|p| !assigned.contains_key(**p))
                    .copied(),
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
        let what = format!("math library function `math.{name}`");
        self.emit_math_expr(builtin.expression, &operands, span, &what, attrs)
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
        if attrs.map(|a| a.iter().any(|x| x.name == "no_cse")).unwrap_or(false) {
            self.no_cse.insert(id.clone());
        }
        let mut inputs: BTreeMap<String, InputValue> = BTreeMap::new();
        inputs.insert(
            "expression".to_owned(),
            InputValue::Const(ConstValue::Str(expression.to_owned())),
        );
        for (i, v) in operands.iter().enumerate() {
            let key = format!("values.{}", if i == 0 { "a" } else { "b" });
            inputs.insert(key, input_value_for(v, None));
        }
        self.nodes.push(Node {
            id: id.clone(),
            class: crate::MATH_EXPRESSION_NODE.to_owned(),
            inputs,
        });
        Value::Handle {
            node: id,
            slot: if any_float { 0 } else { 1 },
        }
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
            self.diag("CCP0314", span, "call depth limit exceeded (recursive graph?)".to_owned());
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
        let mut fenv = Env::new();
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
        if attrs.map(|a| a.iter().any(|x| x.name == "no_cse")).unwrap_or(false) {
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
            // autogrow 入力: list<要素> を `prefix0`/`prefix1` … へ展開する。
            if let Some(spec) = spec_opt {
                if let Some(tpl) = spec.autogrow_template() {
                    match value {
                        Value::Handles(items) => {
                            for (i, item) in items.iter().enumerate() {
                                let key = format!("{}.{}", name, tpl.expanded_name(i));
                                let elem_kind = autogrow_element_kind(tpl);
                                inputs.insert(key, input_value_for(item, elem_kind.as_ref()));
                            }
                            continue;
                        }
                        Value::Const(ConstValue::List(items)) => {
                            for (i, item) in items.iter().enumerate() {
                                let key = format!("{}.{}", name, tpl.expanded_name(i));
                                let elem_kind = autogrow_element_kind(tpl);
                                inputs.insert(
                                    key,
                                    InputValue::Const(item.clone()),
                                );
                                let _ = elem_kind;
                            }
                            continue;
                        }
                        _ => {
                            self.diag(
                                "CCP0314",
                                span,
                                format!(
                                    "autogrow input `{name}` expects a list literal"
                                ),
                            );
                            inputs.insert(name.clone(), InputValue::Defaulted);
                            continue;
                        }
                    }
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
                        (fname, Value::Handle { node: id.clone(), slot: i as u32 })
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
        Value::Record(_) | Value::Unit | Value::Handles(_) => InputValue::Defaulted,
        Value::Param(i) => InputValue::Param { index: *i, format: None },
        Value::ColorParam { index, format } => {
            InputValue::Param { index: *index, format: format.clone() }
        }
        Value::SeedParam(i) => InputValue::Param { index: *i, format: None },
        Value::Seed(SeedKind::Random) => InputValue::Defaulted,
        Value::Seed(SeedKind::Fixed(n)) => InputValue::Const(ConstValue::Int(*n)),
        Value::Seed(SeedKind::Increment { from }) => {
            InputValue::Const(ConstValue::Int(*from))
        }
    }
}

/// autogrow 要素の InputKind (forceInput の場合は Socket 扱い)。
fn autogrow_element_kind(tpl: &comfyc_schema::AutogrowTemplate) -> Option<InputKind> {
    let opts = tpl.element_opts.as_ref();
    let force = opts.is_some_and(|o| {
        o.get("forceInput").and_then(|v| v.as_bool()).unwrap_or(false)
    });
    if force {
        Some(InputKind::Socket { ty: tpl.element_ty.clone() })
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
            if let Some(arg) = attr.args.iter().find(|a| a.name.as_deref() == Some("unroll")) {
                if let ExprKind::Int(n) = arg.value.kind {
                    if n >= 0 {
                        return n as usize;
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

/// 明示 widget 型 (`widget.checkbox<bool>` 等) の種別名。
/// `widget.` 接頭辞の後の部分を小文字化して返す。該当しなければ None。
fn widget_kind_of(name: &str) -> Option<&'static str> {
    let (head, tail) = name.split_once('.')?;
    if !head.eq_ignore_ascii_case("widget") {
        return None;
    }
    match tail.to_ascii_lowercase().as_str() {
        "checkbox" => Some("checkbox"),
        "color" => Some("color"),
        "color_chart" => Some("color_chart"),
        "image" => Some("image"),
        "audio" => Some("audio"),
        "video" => Some("video"),
        "file" => Some("file"),
        "select" => Some("select"),
        "slider" => Some("slider"),
        "number" => Some("number"),
        "text" => Some("text"),
        "list" => Some("list"),
        "image_list" => Some("image_list"),
        "audio_list" => Some("audio_list"),
        "video_list" => Some("video_list"),
        "file_list" => Some("file_list"),
        _ => None,
    }
}

/// 宣言型から明示 widget 種別を取り出す (`widget.checkbox` / `widget.checkbox<bool>` 両対応)。
fn param_widget_kind(ty: &TypeExpr) -> Option<String> {
    match &ty.kind {
        TypeKind::Name(n) => widget_kind_of(n).map(str::to_owned),
        TypeKind::Generic { base, .. } => widget_kind_of(base).map(str::to_owned),
        _ => None,
    }
}

/// 明示 widget 型の省略形 (`widget.checkbox`) に対応する基本型名。
fn widget_default_ty(kind: &str) -> &'static str {
    match kind {
        "checkbox" => "bool",
        "color" => "color",
        "text" => "str",
        "color_chart" | "list" | "image_list" | "audio_list" | "video_list"
        | "file_list" => "list",
        "image" | "audio" | "video" | "file" | "select" => "dynamicenum",
        "slider" | "number" => "float",
        _ => "str",
    }
}

fn param_ty_string(ty: &TypeExpr) -> String {
    match &ty.kind {
        TypeKind::Name(n) => match widget_kind_of(n) {
            Some(kind) => widget_default_ty(kind).to_owned(),
            None => n.clone(),
        },
        // Unchecked<T> / Raw<T> (旧名) は内側の型名で代表する。
        TypeKind::Generic { base, arg }
            if base.eq_ignore_ascii_case("Unchecked") || base.eq_ignore_ascii_case("Raw") =>
        {
            param_ty_string(arg)
        }
        // 明示 widget 型も内側で代表する (list 系は "list" のまま)。
        TypeKind::Generic { base, arg } => match widget_kind_of(base) {
            Some("list") | Some("color_chart") | Some("image_list")
            | Some("audio_list") | Some("video_list") | Some("file_list") => {
                "list".to_owned()
            }
            Some(_) => param_ty_string(arg),
            None => base.clone(),
        },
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
    // `widget.slider<float<0.0..=1.0>>` の内側の絞り込みも対象にする。
    if let TypeKind::Generic { base, arg } = &ty.kind {
        if widget_kind_of(base).is_some() {
            return param_declared_range(arg);
        }
    }
    let TypeKind::Refined { base, refinement: Refinement::Range { min, max, inclusive_end } } =
        &ty.kind
    else {
        return (None, None, false);
    };
    let to_const = |n: &Option<NumLit>| match n {
        Some(NumLit::Int(v)) => Some(ConstValue::Int(*v)),
        Some(NumLit::Float(v)) => Some(ConstValue::Float(*v)),
        None => None,
    };
    let is_int = base.eq_ignore_ascii_case("int");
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
/// 明示 widget 型 (`widget.list<T>` / `widget.color_chart`) も対象にする。
fn param_element_ty(ty: &TypeExpr) -> Option<String> {
    if let TypeKind::Name(n) = &ty.kind {
        return match widget_kind_of(n) {
            Some("color_chart") => Some("str".to_owned()),
            Some("image_list") | Some("audio_list") | Some("video_list")
            | Some("file_list") => Some("dynamicenum".to_owned()),
            _ => None,
        };
    }
    let TypeKind::Generic { base, arg } = &ty.kind else {
        return None;
    };
    match widget_kind_of(base) {
        Some("list") => return element_ty_name(arg),
        Some("color_chart") => return element_ty_name(arg).or_else(|| Some("str".to_owned())),
        Some("image_list") | Some("audio_list") | Some("video_list")
        | Some("file_list") => {
            return element_ty_name(arg).or_else(|| Some("dynamicenum".to_owned()))
        }
        _ => {}
    }
    if !base.eq_ignore_ascii_case("list") {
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
mod tests {
    use super::*;
    use serde_json::json;

    fn test_schema() -> SchemaSet {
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
            "LatentUpscaleBy": {
                "input": { "required": {
                    "samples": ["LATENT", {}],
                    "upscale_method": ["COMBO", {"options": ["nearest-exact", "bilinear"]}],
                    "scale_by": ["FLOAT", {"default": 1.0, "min": 0.01, "max": 8.0, "step": 0.01}]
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
            "ComfyMathExpression": {
                "input": { "required": {
                    "expression": ["STRING", {"default": "a + b"}],
                    "values": ["COMFY_AUTOGROW_V3", {"template": {
                        "input": {"required": {}, "optional": {"value": ["FLOAT,INT,BOOLEAN", {}]}},
                        "names": ["a", "b"], "min": 1
                    }}]
                }},
                "output": ["FLOAT", "INT", "BOOLEAN"],
                "output_name": ["FLOAT", "INT", "BOOL"]
            }
        }))
    }

    fn lower(src: &str) -> (Graph, Vec<Diagnostic>) {
        let (file, parse_diags) = comfyc_syntax::parse_source(src);
        assert!(parse_diags.is_empty(), "source must parse: {parse_diags:?}");
        let (graph, diags) = lower_file(&file, &test_schema(), None);
        (graph.expect("graph must lower"), diags)
    }

    fn node<'a>(graph: &'a Graph, class: &str) -> &'a Node {
        graph
            .nodes
            .iter()
            .find(|n| n.class == class)
            .unwrap_or_else(|| panic!("node {class} must exist"))
    }

    fn nodes_of<'a>(graph: &'a Graph, class: &str) -> Vec<&'a Node> {
        graph.nodes.iter().filter(|n| n.class == class).collect()
    }

    const TXT2IMG: &str = r##"
use comfy.std as n

pub graph txt2img(prompt: str, seed: seed = random) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip)
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip)
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    let latent = n.KSampler(model = ckpt.model, positive = pos, negative = neg, latent_image = latent,
                        seed = seed, steps = 20, cfg = 8.0,
                        sampler_name = "euler", scheduler = "normal", denoise = 1.0)
    for scale in [1.5, 2.0] {
        let up = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = scale)
        n.SaveImage(images = n.VAEDecode(samples = up, vae = ckpt.vae), filename_prefix = f"x{scale}")
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "hires")
    image
}
"##;

    #[test]
    fn lowers_txt2img_shape() {
        let (graph, diags) = lower(TXT2IMG);
        assert!(diags.iter().all(|d| d.severity == Severity::Warning), "{diags:?}");
        assert!(diags.iter().all(|d| d.code == "CCP0402"), "{diags:?}");

        // パスベース id
        for n in &graph.nodes {
            assert!(n.id.starts_with("txt2img/"), "id must be path-based: {}", n.id);
            assert!(n.id.contains('#'), "id must contain unroll index: {}", n.id);
        }

        let sampler = node(&graph, "KSampler");
        // seed param は index 1
        assert_eq!(
            sampler.inputs["seed"],
            InputValue::Param { index: 1, format: None }
        );
        assert_eq!(sampler.inputs["steps"], InputValue::Const(ConstValue::Int(20)));
        match &sampler.inputs["model"] {
            InputValue::Link { node, slot } => {
                assert!(node.contains("CheckpointLoaderSimple"), "{node}");
                assert_eq!(*slot, 0);
            }
            other => panic!("model must be a link, got {other:?}"),
        }

        // 出力ノード: ループ内2つ + 最後1つ
        assert_eq!(graph.outputs.len(), 3);
        // ループ展開で LatentUpscaleBy が2つ、パスに for[i] を含む
        let upscales = nodes_of(&graph, "LatentUpscaleBy");
        assert_eq!(upscales.len(), 2);
        assert!(upscales.iter().any(|n| n.id.contains("for[0]")), "{upscales:?}");
        assert!(upscales.iter().any(|n| n.id.contains("for[1]")), "{upscales:?}");

        // params: prompt(0), seed(1, 既定 random のため None)
        assert_eq!(graph.params.len(), 2);
        assert_eq!(graph.params[0].name, "prompt");
        assert_eq!(graph.params[1].default, None);
    }

    #[test]
    fn refined_param_range_and_list_element_are_kept() {
        let src = r##"
use comfy.std as n
pub graph g(width: int<64..2048> = 512, denoise: float<0.0..1.0> = 0.6, scales: list<float>) -> Image {
    let latent = n.EmptyLatentImage(width = width, height = 512, batch_size = 1)
    let image = n.VAEDecode(samples = latent, vae = scales)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;
        let (graph, _diags) = lower(src);
        let by_name = |name: &str| graph.params.iter().find(|p| p.name == name).expect(name);
        let width = by_name("width");
        assert_eq!(width.ty, "int");
        assert_eq!(width.min, Some(ConstValue::Int(64)));
        // 排他上限 ..2048 は包括的 2047 へ丸める
        assert_eq!(width.max, Some(ConstValue::Int(2047)));
        assert!(!width.max_exclusive);
        let denoise = by_name("denoise");
        assert_eq!(denoise.min, Some(ConstValue::Float(0.0)));
        assert_eq!(denoise.max, Some(ConstValue::Float(1.0)));
        assert!(denoise.max_exclusive, "float の排他上限は排他のまま残す");
        assert_eq!(by_name("scales").element_ty.as_deref(), Some("float"));
        assert_eq!(by_name("scales").min, None);
    }

    #[test]
    fn unchecked_param_ty_string_unwraps_inner_type() {
        // Unchecked<T> / Raw<T> (旧名) は内側の型名で bundle へ記録される。
        let src = r##"
use comfy.std as n
pub graph g(steps: Unchecked<int> = 0, scale: Raw<float> = 1.5) -> Image {
    let latent = n.EmptyLatentImage(width = steps, height = 512, batch_size = 1)
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;
        let (graph, _diags) = lower(src);
        let by_name = |name: &str| graph.params.iter().find(|p| p.name == name).expect(name);
        assert_eq!(by_name("steps").ty, "int");
        assert_eq!(by_name("scale").ty, "float");
    }

    #[test]
    fn cse_merges_identical_calls() {
        let src = r##"
use comfy.std as n
pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let a = n.CLIPTextEncode(text = "x", clip = ckpt.clip)
    let b = n.CLIPTextEncode(text = "x", clip = ckpt.clip)
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    let latent = n.KSampler(model = ckpt.model, positive = a, negative = b, latent_image = latent,
                        seed = 1, steps = 20, cfg = 8.0,
                        sampler_name = "euler", scheduler = "normal", denoise = 1.0)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;
        let (graph, _diags) = lower(src);
        assert_eq!(nodes_of(&graph, "CLIPTextEncode").len(), 1, "CSE must merge");
        let sampler = node(&graph, "KSampler");
        let pos_target = match &sampler.inputs["positive"] {
            InputValue::Link { node, .. } => node.clone(),
            other => panic!("positive link expected, got {other:?}"),
        };
        let neg_target = match &sampler.inputs["negative"] {
            InputValue::Link { node, .. } => node.clone(),
            other => panic!("negative link expected, got {other:?}"),
        };
        assert_eq!(pos_target, neg_target);
    }

    #[test]
    fn no_cse_attr_keeps_duplicates() {
        let src = r##"
use comfy.std as n
pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let a = n.CLIPTextEncode(text = "x", clip = ckpt.clip)
    #[no_cse]
    let b = n.CLIPTextEncode(text = "x", clip = ckpt.clip)
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    let latent = n.KSampler(model = ckpt.model, positive = a, negative = b, latent_image = latent,
                        seed = 1, steps = 20, cfg = 8.0,
                        sampler_name = "euler", scheduler = "normal", denoise = 1.0)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;
        let (graph, _diags) = lower(src);
        assert_eq!(nodes_of(&graph, "CLIPTextEncode").len(), 2, "no_cse must keep both");
    }

    #[test]
    fn unreachable_nodes_are_pruned_with_ccp0402() {
        let src = r##"
use comfy.std as n
pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let extra = n.CLIPTextEncode(text = "unused", clip = ckpt.clip)
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;
        let (graph, diags) = lower(src);
        assert_eq!(nodes_of(&graph, "CLIPTextEncode").len(), 0, "unused node must be pruned");
        assert!(diags.iter().any(|d| d.code == "CCP0402"), "{diags:?}");
    }

    #[test]
    fn bypass_returns_pass_through_handle() {
        let src = r##"
use comfy.std as n
pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    @bypass(if = true)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;
        let (graph, _diags) = lower(src);
        assert_eq!(nodes_of(&graph, "VAEDecode").len(), 0, "bypassed node must not be emitted");
        let save = node(&graph, "SaveImage");
        match &save.inputs["images"] {
            InputValue::Link { node, .. } => {
                assert!(node.contains("EmptyLatentImage"), "bypass must pass samples through: {node}")
            }
            other => panic!("images must be a link, got {other:?}"),
        }
    }

    #[test]
    fn const_arithmetic_folds_in_lowering() {
        let src = r##"
use comfy.std as n

fn doubled(x: int) -> int {
    x * 2
}

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let pos = n.CLIPTextEncode(text = "cat", clip = ckpt.clip)
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip)
    let base = 256
    let latent = n.EmptyLatentImage(width = base * 2 + 512 / 2, height = doubled(x = 512), batch_size = 1 + 1)
    let latent = n.KSampler(model = ckpt.model, positive = pos, negative = neg, latent_image = latent,
                        seed = 42 + 1, steps = 10 * 2, cfg = 7.5 + 0.5,
                        sampler_name = "euler", scheduler = "normal", denoise = 0.5 + 0.25)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = f"w{base * 2}")
    image
}
"##;
        let (graph, diags) = lower(src);
        assert!(diags.is_empty(), "{diags:?}");
        let latent = node(&graph, "EmptyLatentImage");
        assert_eq!(latent.inputs["width"], InputValue::Const(ConstValue::Int(768)));
        assert_eq!(latent.inputs["height"], InputValue::Const(ConstValue::Int(1024)));
        assert_eq!(latent.inputs["batch_size"], InputValue::Const(ConstValue::Int(2)));
        let sampler = node(&graph, "KSampler");
        assert_eq!(sampler.inputs["seed"], InputValue::Const(ConstValue::Int(43)));
        assert_eq!(sampler.inputs["steps"], InputValue::Const(ConstValue::Int(20)));
        assert_eq!(
            sampler.inputs["cfg"],
            InputValue::Const(ConstValue::Float(8.0))
        );
        assert_eq!(
            sampler.inputs["denoise"],
            InputValue::Const(ConstValue::Float(0.75))
        );
        let save = node(&graph, "SaveImage");
        assert_eq!(
            save.inputs["filename_prefix"],
            InputValue::Const(ConstValue::Str("w512".into()))
        );
    }

    #[test]
    fn const_arithmetic_failure_is_ccp0316_in_lowering() {
        let src = r##"
use comfy.std as n
pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let latent = n.EmptyLatentImage(width = 512 / 0, height = 512, batch_size = 1)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;
        let (_graph, diags) = lower(src);
        assert!(
            diags.iter().any(|d| d.code == "CCP0316"),
            "division by zero must be CCP0316, got {diags:?}"
        );
    }

    const MATH_RUNTIME_SRC: &str = r##"
use comfy.std as n
use comfy.math as math
pub graph g(width: int = 512) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let wide = math.add(a = width, b = 768)
    let latent = n.EmptyLatentImage(width = wide, height = 512, batch_size = 1)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;

    #[test]
    fn math_runtime_operands_emit_expression_node() {
        let (graph, diags) = lower(MATH_RUNTIME_SRC);
        assert!(diags.is_empty(), "{diags:?}");
        let math_node = node(&graph, "ComfyMathExpression");
        assert_eq!(
            math_node.inputs["expression"],
            InputValue::Const(ConstValue::Str("a + b".into()))
        );
        assert_eq!(math_node.inputs["values.a"], InputValue::Param { index: 0, format: None });
        assert_eq!(
            math_node.inputs["values.b"],
            InputValue::Const(ConstValue::Int(768))
        );
        // 結果は INT 出力スロット (1) へリンクされる。
        let latent = node(&graph, "EmptyLatentImage");
        match &latent.inputs["width"] {
            InputValue::Link { node, slot } => {
                assert!(node.contains("ComfyMathExpression"), "{node}");
                assert_eq!(*slot, 1);
            }
            other => panic!("width must link to math node INT output, got {other:?}"),
        }
    }

    #[test]
    fn math_positional_arguments_emit_same_node() {
        let src = MATH_RUNTIME_SRC.replace(
            "math.add(a = width, b = 768)",
            "math.add(width, 768)",
        );
        let (graph, diags) = lower(&src);
        assert!(diags.is_empty(), "{diags:?}");
        let math_node = node(&graph, "ComfyMathExpression");
        assert_eq!(math_node.inputs["values.a"], InputValue::Param { index: 0, format: None });
        assert_eq!(
            math_node.inputs["values.b"],
            InputValue::Const(ConstValue::Int(768))
        );
    }

    #[test]
    fn runtime_operator_emits_math_node() {
        // 演算子でも実行時オペランドは ComfyMathExpression へ低下する。
        let src = MATH_RUNTIME_SRC.replace(
            "let wide = math.add(a = width, b = 768)",
            "let wide = width * 2 + 768",
        );
        let (graph, diags) = lower(&src);
        assert!(diags.is_empty(), "{diags:?}");
        let math_nodes = nodes_of(&graph, "ComfyMathExpression");
        assert_eq!(math_nodes.len(), 2, "chained ops must create two nodes: {math_nodes:?}");
        let first = math_nodes
            .iter()
            .find(|n| n.inputs["expression"] == InputValue::Const(ConstValue::Str("a * b".into())))
            .expect("mul node");
        assert_eq!(first.inputs["values.a"], InputValue::Param { index: 0, format: None });
        assert_eq!(first.inputs["values.b"], InputValue::Const(ConstValue::Int(2)));
        // 単項 `-` の実行時演算もノード化される。
        let src_neg = MATH_RUNTIME_SRC.replace(
            "let wide = math.add(a = width, b = 768)",
            "let wide = -width",
        );
        let (graph2, diags2) = lower(&src_neg);
        assert!(diags2.is_empty(), "{diags2:?}");
        let neg_node = node(&graph2, "ComfyMathExpression");
        assert_eq!(
            neg_node.inputs["expression"],
            InputValue::Const(ConstValue::Str("-a".into()))
        );
    }

    #[test]
    fn runtime_compare_in_lowering_is_ccp0314() {
        // 比較演算子は定数専用のまま (const 文脈でなくても CCP0314)。
        let src = MATH_RUNTIME_SRC.replace(
            "let wide = math.add(a = width, b = 768)",
            "let wide = width\n    let flag = width > 0",
        );
        let (_graph, diags) = lower(&src);
        assert!(
            diags.iter().any(|d| d.code == "CCP0314"),
            "runtime compare must be CCP0314, got {diags:?}"
        );
    }

    #[test]
    fn math_const_operands_fold_without_node() {
        let src = MATH_RUNTIME_SRC.replace(
            "let wide = math.add(a = width, b = 768)",
            "let wide = math.mul(a = 256, b = 2)",
        );
        let (graph, diags) = lower(&src);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(nodes_of(&graph, "ComfyMathExpression").len(), 0);
        let latent = node(&graph, "EmptyLatentImage");
        assert_eq!(
            latent.inputs["width"],
            InputValue::Const(ConstValue::Int(512))
        );
    }

    #[test]
    fn math_without_expression_node_in_schema_is_ccp0503() {
        // ComfyMathExpression を含まないスキーマでは実行時 math は CCP0503。
        let schema = comfyc_schema::normalize_object_info(&json!({
            "CheckpointLoaderSimple": {
                "input": { "required": {
                    "ckpt_name": ["COMBO", {"options": ["v1-5-pruned-emaonly.safetensors"]}]
                }},
                "output": ["MODEL", "CLIP", "VAE"],
                "output_name": ["MODEL", "CLIP", "VAE"]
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
            }
        }));
        let (file, parse_diags) = comfyc_syntax::parse_source(MATH_RUNTIME_SRC);
        assert!(parse_diags.is_empty(), "{parse_diags:?}");
        let (_graph, diags) = lower_file(&file, &schema, None);
        assert!(
            diags.iter().any(|d| d.code == "CCP0503"),
            "missing ComfyMathExpression must be CCP0503, got {diags:?}"
        );
    }

    #[test]
    fn explicit_widget_params_record_kind_range_and_get() {
        // 明示 widget 型は Param.widget に種別が記録され、.get() は恒等に低下する。
        let src = TXT2IMG
            .replace(
                "pub graph txt2img(prompt: str, seed: seed = random) -> Image {",
                "pub graph txt2img(prompt: str, seed: seed = random, steps_w: widget.slider<int<1..=50>> = 20, flag: widget.checkbox<bool> = true, pal: widget.color_chart = [\"#ff0000\"], tint: widget.color = \"#ff0000\") -> Image {",
            )
            .replace("steps = 20", "steps = steps_w.get()")
            .replace("text = prompt", "text = tint.get().to_str(fmt = \"0x\")");
        let (graph, _diags) = lower(&src);
        let by_name = |n: &str| {
            graph
                .params
                .iter()
                .find(|p| p.name == n)
                .unwrap_or_else(|| panic!("param {n}"))
        };
        let steps_w = by_name("steps_w");
        assert_eq!(steps_w.widget.as_deref(), Some("slider"));
        assert_eq!(steps_w.ty, "int");
        assert_eq!(steps_w.min, Some(ConstValue::Int(1)));
        assert_eq!(steps_w.max, Some(ConstValue::Int(50)));
        let flag = by_name("flag");
        assert_eq!(flag.widget.as_deref(), Some("checkbox"));
        assert_eq!(flag.ty, "bool");
        let pal = by_name("pal");
        assert_eq!(pal.widget.as_deref(), Some("color_chart"));
        assert_eq!(pal.ty, "list");
        assert_eq!(pal.element_ty.as_deref(), Some("str"));
        // プレーンな型は widget=None のまま (推定フォールバック)。
        assert_eq!(by_name("prompt").widget, None);
        // .get() は通常の Param 入力に低下する。
        let sampler = node(&graph, "KSampler");
        assert_eq!(
            sampler.inputs["steps"],
            InputValue::Param { index: steps_w.index, format: None }
        );
        // color param は型名 "color" + widget 種別で記録され、
        // `.to_str(fmt = "0x")` の形式が Param と使用箇所の両方に残る。
        let tint = by_name("tint");
        assert_eq!(tint.ty, "color");
        assert_eq!(tint.widget.as_deref(), Some("color"));
        assert_eq!(tint.format.as_deref(), Some("0x"));
        let pos = nodes_of(&graph, "CLIPTextEncode")[0];
        assert_eq!(
            pos.inputs["text"],
            InputValue::Param {
                index: tint.index,
                format: Some("0x".to_owned()),
            }
        );
    }
}

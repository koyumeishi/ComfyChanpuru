//! 低下ビルダーの状態とグラフ生成ライフサイクル。

use super::*;

pub(super) struct Builder<'a> {
    pub(super) file: &'a File,
    pub(super) schema: &'a SchemaSet,
    /// 実行時の input values (param 名 → JSON 値)。param 表の既定値を置換する。
    pub(super) values: &'a ParamValues,
    pub(super) decls: HashMap<String, &'a Decl>,
    /// `use` エイリアス → パス (`math` 判定用)。
    pub(super) aliases: HashMap<String, String>,
    pub(super) nodes: Vec<Node>,
    pub(super) params: Vec<Param>,
    pub(super) outputs: Vec<String>,
    pub(super) origins: HashMap<String, Span>,
    pub(super) no_cse: HashSet<String>,
    pub(super) diags: Vec<Diagnostic>,
    pub(super) graph_name: String,
    pub(super) ctx: Vec<String>,
    pub(super) counters: HashMap<(String, String), usize>,
    pub(super) depth: usize,
    /// バリアント生成時のトグル上書き (param index → bool 値)。
    /// 上書き中の param は `if` 条件評価にその値で使われる。
    pub(super) overrides: HashMap<u32, bool>,
    /// true のとき `if` 条件の bool param を発見してバリアントを生成する。
    pub(super) generate_variants: bool,
    /// 発見したトグル param index (発見順、重複なし)。
    pub(super) toggle_params: Vec<u32>,
    /// const context の評価中は true (param 表の既定値を定数として読む)。
    pub(super) const_param_mode: bool,
    /// ファイルスコープの `const` の評価値 (宣言順)。
    pub(super) consts: Vec<(String, Value)>,
    /// コンパイル時展開の総仕事量 (eval_expr 呼び出し回数)。
    pub(super) expand_work: usize,
    /// 予算超過の診断を出したか (一度だけ出す)。
    pub(super) budget_reported: bool,
    /// `@subgraph` 宣言の戻り値露出 (node id, slot) (issue #33)。
    pub(super) return_outputs: Vec<(String, u32)>,
}

impl<'a> Builder<'a> {
    pub(super) fn new(
        file: &'a File,
        schema: &'a SchemaSet,
        values: &'a ParamValues,
    ) -> Self {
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
            values,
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
            const_param_mode: false,
            consts: Vec::new(),
            expand_work: 0,
            budget_reported: false,
            return_outputs: Vec::new(),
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
    pub(super) fn const_env(&self) -> Env {
        let mut env = Env::new();
        for (n, v) in &self.consts {
            env.bind_current(n, v.clone());
        }
        env
    }

    /// 式を const context として評価する (issue #40)。
    /// この間は param 表の既定値 (= 実行値で置換済み) を定数として読む。
    pub(super) fn eval_in_const_context<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.const_param_mode;
        self.const_param_mode = true;
        let out = f(self);
        self.const_param_mode = saved;
        out
    }

    /// 実行中値を const context 用の定数へ解決する (param 表の既定値を参照)。
    pub(super) fn const_of(&self, v: &Value) -> Option<ConstValue> {
        match v {
            Value::Const(c) => Some(c.clone()),
            Value::Param(i) | Value::SeedParam(i) => {
                self.params.get(*i as usize).and_then(|p| p.default.clone())
            }
            Value::ColorParam { index, .. } => {
                self.params.get(*index as usize).and_then(|p| p.default.clone())
            }
            Value::Handles(items) | Value::Tuple(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.const_of(item)?);
                }
                Some(ConstValue::List(out))
            }
            _ => None,
        }
    }

    pub(super) fn as_const_value(&self, v: Value) -> Value {
        self.const_of(&v).map(Value::Const).unwrap_or(v)
    }

    pub(super) fn diag(&mut self, code: &str, span: Span, message: String) {
        self.diags.push(Diagnostic::error(code, span, message));
    }

    /// 定数評価の失敗 (0 除算・オーバーフロー・非有限) は CCP0316、
    /// 型の組み合わせ不一致は CCP0314 として報告する。
    pub(super) fn diag_const_eval(&mut self, span: Span, e: crate::ConstEvalError) {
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

    /// 既定グラフ (宣言既定値で決定的) を低下し、発見した bool トグルについて
    /// 全組み合わせのバリアントグラフを追加する。
    pub(super) fn run(&mut self, decl: &Decl) -> (Graph, Vec<Diagnostic>) {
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
            let mut builder = Builder::new(self.file, self.schema, self.values);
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
            let mut default_const = match &default_value {
                Value::Const(v) => Some(v.clone()),
                Value::Seed(SeedKind::Fixed(n)) => Some(ConstValue::Int(*n)),
                Value::Seed(SeedKind::Increment { from }) => Some(ConstValue::Int(*from)),
                _ => None,
            };
            let (declared_min, declared_max, max_exclusive) = param_declared_range(&p.ty);
            // issue #40: 実行値で param 表の既定値を置き換える (Value::Param の
            // identity は保つため color / autogrow / seed の配管がそのまま動く)。
            if let Some(raw) = self.values.get(&p.name) {
                match const_value_from_json(raw) {
                    Some(cv) => match validate_param_value(
                        &p.ty,
                        &cv,
                        declared_min.as_ref(),
                        declared_max.as_ref(),
                        max_exclusive,
                    ) {
                        Ok(()) => default_const = Some(cv),
                        Err(msg) => self.diag(
                            "CCP0302",
                            p.name_span,
                            format!("invalid value for parameter `{}`: {msg}", p.name),
                        ),
                    },
                    None => self.diag(
                        "CCP0302",
                        p.name_span,
                        format!(
                            "invalid value for parameter `{}`: expected bool, number, string or list",
                            p.name
                        ),
                    ),
                }
            }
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
                step: ui_step(&p.attrs),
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

        let declared_names: HashSet<&str> = decl.params.iter().map(|p| p.name.as_str()).collect();
        for name in self.values.keys() {
            if !declared_names.contains(name.as_str()) {
                self.diag(
                    "CCP0302",
                    decl.name_span,
                    format!("unknown parameter `{name}` in input values"),
                );
            }
        }

        // 本体を実行し、末尾式の値を捕捉する (自動シンク判定用)。
        for stmt in &decl.body.stmts {
            self.lower_stmt(stmt, &mut env);
        }
        let trailing_value = match &decl.body.trailing {
            Some(e) => Some(self.eval_expr(e, &mut env, None)),
            None => None,
        };
        // `@subgraph` 宣言 (issue #33): Run 完結形を要求せず、戻り値のノード出力を
        // グラフの出力として露出する (Preview シンクは合成しない)。
        let is_subgraph = decl.attrs.iter().any(|a| a.name == "subgraph");
        if is_subgraph {
            self.expose_subgraph_return(trailing_value);
        } else {
            self.auto_sink_return(trailing_value);
        }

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
            return_outputs: std::mem::take(&mut self.return_outputs),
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

    /// `@subgraph` 宣言の戻り値露出 (issue #33)。
    ///
    /// 出力ノード呼び出しが無くても Preview シンクを合成せず、戻り値を産む
    /// ノード出力スロットをそのままグラフの出力として登録する。
    /// 登録したノードは到達不能剪定 (CCP0402) から守られ、workflow 出力
    /// (subgraph 化・他 workflow への差し込み) に使える。
    fn expose_subgraph_return(&mut self, value: Option<Value>) {
        if !self.outputs.is_empty() {
            return;
        }
        let mut handles: Vec<(String, u32)> = Vec::new();
        fn collect_handles(value: &Value, out: &mut Vec<(String, u32)>) {
            match value {
                Value::Handle { node, slot } => out.push((node.clone(), *slot)),
                Value::Handles(items) => {
                    for item in items {
                        collect_handles(item, out);
                    }
                }
                Value::Record(fields) => {
                    for (_, v) in fields {
                        collect_handles(v, out);
                    }
                }
                Value::Tuple(items) => {
                    for item in items {
                        collect_handles(item, out);
                    }
                }
                _ => {}
            }
        }
        if let Some(v) = &value {
            collect_handles(v, &mut handles);
        }
        let mut seen: HashSet<(String, u32)> = HashSet::new();
        for (node, slot) in handles {
            if seen.insert((node.clone(), slot)) {
                self.return_outputs.push((node.clone(), slot));
                self.outputs.push(node);
            }
        }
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

    pub(super) fn next_id(&mut self, class: &str) -> String {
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

    /// 展開予算の計上と超過判定。超過したら一度だけ CCP0404 を出し、
    /// 以後の評価を即座に打ち切る (指数的インライン展開の停止用)。
    pub(super) fn over_budget(&mut self, span: Span) -> bool {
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
}

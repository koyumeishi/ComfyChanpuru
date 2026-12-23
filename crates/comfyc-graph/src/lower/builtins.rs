//! math / string ライブラリ呼び出しと実行時ノード生成。

use super::*;

impl Builder<'_> {
    /// `math` 組み込み関数 (`math.add` 等) の評価。
    /// 定数オペランドだけなら折り込み、実行時値を含む場合は
    /// ComfyMathExpression ノードを生成して出力ハンドルを返す。
    pub(super) fn eval_math_call(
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
    pub(super) fn eval_string_call(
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
    pub(super) fn emit_string_node(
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
    pub(super) fn emit_math_expr(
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
    pub(super) fn emit_math_expr_slot(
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
    pub(super) fn emit_string_concat(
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
}

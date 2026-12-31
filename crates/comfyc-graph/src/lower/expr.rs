//! 式の評価 (リテラル・演算子・補間・ユーザー関数呼び出し)。

use super::*;

impl Builder<'_> {
    pub(super) fn eval_expr(
        &mut self,
        expr: &Expr,
        env: &mut Env,
        attrs: Option<&[Attr]>,
    ) -> Value {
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
                    None => match self.eval_in_const_context(|b| b.eval_expr(cond, env, None)) {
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
                // const context では param 表の既定値 (= 実値置換後) を返す。
                Some(v) if self.const_param_mode => self.as_const_value(v),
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
                // 名前付き enum のバリアント参照 `EnumName.Variant` (issue #49):
                // バリアント名の文字列定数として評価する。同名変数が束縛されていればそちらを優先。
                if let ExprKind::Ident(base_name) = &base.kind {
                    if env.lookup(base_name).is_none() {
                        if let Some(variants) = self.enums.get(base_name) {
                            if variants.iter().any(|v| v == name) {
                                return Value::Const(ConstValue::Str(name.clone()));
                            }
                        }
                    }
                }
                let bv = if name == "len" {
                    self.eval_in_const_context(|b| b.eval_expr(base, env, None))
                } else {
                    self.eval_expr(base, env, None)
                };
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
                let iv = self.eval_in_const_context(|b| b.eval_expr(index, env, None));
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
                let v = if *op == UnOp::Not {
                    self.eval_in_const_context(|b| b.eval_expr(inner, env, None))
                } else {
                    self.eval_expr(inner, env, None)
                };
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
                // 定数専用演算子はオペランドを const context で評価する。
                let const_only = matches!(
                    op,
                    BinOp::And
                        | BinOp::Or
                        | BinOp::Eq
                        | BinOp::Ne
                        | BinOp::Lt
                        | BinOp::Le
                        | BinOp::Gt
                        | BinOp::Ge
                );
                let (l, r) = if const_only {
                    self.eval_in_const_context(|b| {
                        let l = b.eval_expr(lhs, env, None);
                        let r = b.eval_expr(rhs, env, None);
                        (l, r)
                    })
                } else {
                    (
                        self.eval_expr(lhs, env, None),
                        self.eval_expr(rhs, env, None),
                    )
                };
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
                let (sv, ev) = self.eval_in_const_context(|b| {
                    let sv = b.eval_expr(start, env, None);
                    let ev = b.eval_expr(end, env, None);
                    (sv, ev)
                });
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
                            Some(e) => match self
                                .eval_in_const_context(|b| b.eval_expr(&e, env, None))
                            {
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

    pub(super) fn eval_user_call(
        &mut self,
        decl: &Decl,
        args: &[Arg],
        span: Span,
        env: &mut Env,
    ) -> Value {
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
}

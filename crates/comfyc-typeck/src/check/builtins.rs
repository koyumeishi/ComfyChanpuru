//! math / string ライブラリ呼び出しの検査。

use super::*;

impl<'a> Checker<'a> {
    /// `math` 名前空間の組み込み関数 (`math.add` 等) の型検査。
    ///
    /// 引数は数値プリミティブのみ。全引数が定数なら共有評価器で折り込み、
    /// 実行時値を含む場合は結果型だけを決める (実ノード生成は低下層)。
    pub(super) fn check_math_call(
        &mut self,
        name: &str,
        args: &[Arg],
        call_span: Span,
        env: &mut Env,
    ) -> Typed {
        let Some(builtin) = math_builtin(name) else {
            for a in args {
                self.check_expr(&a.value, env);
            }
            let available: Vec<&str> = MATH_BUILTINS.iter().map(|b| b.name).collect();
            self.diag(
                "CCP0202",
                call_span,
                format!(
                    "`{MATH_LIBRARY_NAMESPACE}` has no function `{name}` (available: {})",
                    available.join(", ")
                ),
            );
            return Typed::unknown();
        };
        let expected_params: &[&str] = builtin.params;
        let mut seen: HashSet<String> = HashSet::new();
        let mut operands: HashMap<String, (Typed, Span)> = HashMap::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            // math 関数は位置引数を許す: 未指定のパラメータへ順に割り当てる。
            let an_owned: String = match &arg.name {
                Some(n) => n.clone(),
                None => match expected_params.iter().find(|p| !seen.contains(**p)) {
                    Some(p) => (*p).to_owned(),
                    None => {
                        self.diag(
                            "CCP0106",
                            arg.value.span,
                            format!("too many positional arguments for `math.{name}`"),
                        );
                        continue;
                    }
                },
            };
            let an: &String = &an_owned;
            let name_span = arg.name_span.unwrap_or(arg.value.span);
            if !seen.insert(an.clone()) {
                self.diag("CCP0305", name_span, format!("duplicate argument `{an}`"));
                continue;
            }
            if expected_params.contains(&an.as_str()) {
                operands.insert(an.clone(), (typed, arg.value.span));
            } else {
                self.diag(
                    "CCP0304",
                    name_span,
                    format!(
                        "`math.{name}` has no parameter `{an}`{}",
                        suggestion_suffix(an, expected_params)
                    ),
                );
            }
        }
        for p in expected_params {
            if !seen.contains(*p) {
                self.diag(
                    "CCP0303",
                    call_span,
                    format!("missing required argument `{p}` for `math.{name}`"),
                );
            }
        }
        // オペランド型の検査と戻り値型の決定。
        let mut all_numeric = true;
        let mut any_float = false;
        let mut any_unknown = false;
        for p in expected_params {
            let Some((typed, span)) = operands.get(*p) else {
                all_numeric = false;
                continue;
            };
            let ut = typed.ty.unraw().clone();
            if ut.is_unknown() {
                any_unknown = true;
                continue;
            }
            if !is_num_ty(&ut) {
                self.diag(
                    "CCP0301",
                    *span,
                    format!(
                        "operands of `math.{name}` must be numeric, found `{}`",
                        typed.ty
                    ),
                );
                all_numeric = false;
                continue;
            }
            if is_float_ty(&ut) {
                any_float = true;
            }
            if builtin.kind.int_only_operands() && is_float_ty(&ut) {
                self.diag(
                    "CCP0308",
                    *span,
                    format!("`math.{name}` operands must be int, found `{}`", typed.ty),
                );
                all_numeric = false;
            }
        }
        if any_unknown || !all_numeric {
            return Typed::unknown();
        }
        let result_ty = if builtin.kind.result_is_float(any_float) {
            Ty::Float
        } else {
            Ty::Int
        };
        // 定数同士なら折り込む (失敗は CCP0316)。
        let konst_values: Option<Vec<ConstValue>> = expected_params
            .iter()
            .map(|p| operands.get(*p).and_then(|(t, _)| t.konst.clone()))
            .collect();
        if konst_values.is_none() && builtin.kind.const_only() {
            self.diag(
                "CCP0314",
                call_span,
                format!("`math.{name}` requires constant operands (it has no runtime lowering)"),
            );
            return Typed::new(result_ty);
        }
        if let Some(values) = konst_values {
            return match eval_math_const(&builtin, &values) {
                Ok(v) => Typed::constant(result_ty, v),
                Err(
                    e @ (ConstEvalError::DivisionByZero
                    | ConstEvalError::Overflow
                    | ConstEvalError::NonFiniteResult
                    | ConstEvalError::ResultTooLarge),
                ) => {
                    self.diag(
                        "CCP0316",
                        call_span,
                        format!("constant arithmetic failed: {}", e.reason()),
                    );
                    Typed::new(result_ty)
                }
                Err(ConstEvalError::UnsupportedOperands) => Typed::new(result_ty),
            };
        }
        Typed::new(result_ty)
    }

    /// `string` 名前空間の組み込み関数 (`string.trim` 等) の型検査。
    ///
    /// 引数型は定義表 (`STRING_BUILTINS`) から決める。全引数が定数なら
    /// 共有評価器で折り込み、折り込めないもの (正規表現系・書式指定付き
    /// format 等) は実行時ノードへ低下させる前提で結果型だけを決める。
    /// `format`/`join` の `values` は長さがコンパイル時に決まる必要があるため
    /// リストリテラルを要求する (CCP0314)。
    pub(super) fn check_string_call(
        &mut self,
        name: &str,
        args: &[Arg],
        call_span: Span,
        env: &mut Env,
    ) -> Typed {
        let Some(builtin) = string_builtin(name) else {
            for a in args {
                self.check_expr(&a.value, env);
            }
            let available: Vec<&str> = STRING_BUILTINS.iter().map(|b| b.name).collect();
            self.diag(
                "CCP0202",
                call_span,
                format!(
                    "`{STRING_LIBRARY_NAMESPACE}` has no function `{name}` (available: {})",
                    available.join(", ")
                ),
            );
            return Typed::unknown();
        };
        let expected_params: &[&str] = builtin.params;
        let mut seen: HashSet<String> = HashSet::new();
        // (型付き値, 値の span, リストリテラルか)
        let mut operands: HashMap<String, (Typed, Span, bool)> = HashMap::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            // 組み込み関数は位置引数を許す: 未指定のパラメータへ順に割り当てる。
            let an_owned: String = match &arg.name {
                Some(n) => n.clone(),
                None => match expected_params.iter().find(|p| !seen.contains(**p)) {
                    Some(p) => (*p).to_owned(),
                    None => {
                        self.diag(
                            "CCP0106",
                            arg.value.span,
                            format!("too many positional arguments for `string.{name}`"),
                        );
                        continue;
                    }
                },
            };
            let an: &String = &an_owned;
            let name_span = arg.name_span.unwrap_or(arg.value.span);
            if !seen.insert(an.clone()) {
                self.diag("CCP0305", name_span, format!("duplicate argument `{an}`"));
                continue;
            }
            if expected_params.contains(&an.as_str()) {
                let is_list_lit = matches!(arg.value.kind, ExprKind::List(_));
                operands.insert(an.clone(), (typed, arg.value.span, is_list_lit));
            } else {
                self.diag(
                    "CCP0304",
                    name_span,
                    format!(
                        "`string.{name}` has no parameter `{an}`{}",
                        suggestion_suffix(an, expected_params)
                    ),
                );
            }
        }
        // 既定値で補完し、必須引数の欠落を診断する。
        for p in expected_params {
            if !seen.contains(*p) {
                match string_param_default(builtin.kind, p) {
                    Some(def) => {
                        let ty = match &def {
                            ConstValue::Int(_) => Ty::Int,
                            ConstValue::Float(_) => Ty::Float,
                            ConstValue::Str(_) => Ty::Str,
                            ConstValue::Bool(_) => Ty::Bool,
                            ConstValue::List(_) => Ty::List(Box::new(Ty::Str)),
                        };
                        operands
                            .insert((*p).to_owned(), (Typed::constant(ty, def), call_span, true));
                    }
                    None => {
                        self.diag(
                            "CCP0303",
                            call_span,
                            format!("missing required argument `{p}` for `string.{name}`"),
                        );
                    }
                }
            }
        }
        // パラメータごとの型検査。
        let mut all_typed = true;
        let mut any_unknown = false;
        for p in expected_params {
            let Some((typed, span, is_list_lit)) = operands.get(*p) else {
                all_typed = false;
                continue;
            };
            let ut = typed.ty.unraw().clone();
            if ut.is_unknown() {
                any_unknown = true;
                continue;
            }
            let span = *span;
            if string_param_is_list(builtin.kind, p) {
                if !is_list_lit {
                    self.diag(
                        "CCP0314",
                        span,
                        format!(
                            "`string.{name}` argument `{p}` must be a list literal \
                             (its length must be known at compile time)"
                        ),
                    );
                    all_typed = false;
                    continue;
                }
                let elem_ok = match &ut {
                    Ty::List(e) => is_str_ty(e.unraw()),
                    _ => false,
                };
                if !elem_ok {
                    self.diag(
                        "CCP0301",
                        span,
                        format!(
                            "`string.{name}` argument `{p}` must be list<str>, found `{}`",
                            typed.ty
                        ),
                    );
                    all_typed = false;
                }
                continue;
            }
            let int_param = matches!(
                (builtin.kind, *p),
                (comfyc_graph::StringKind::Substring, "start" | "end")
                    | (comfyc_graph::StringKind::RegexExtract, "group_index")
                    | (comfyc_graph::StringKind::RegexReplace, "count")
            );
            let bool_param = *p == "case_sensitive"
                || *p == "case_insensitive"
                || *p == "multiline"
                || *p == "dotall";
            let ok = if int_param {
                is_int_ty(&ut)
            } else if bool_param {
                matches!(ut, Ty::Bool)
            } else {
                is_str_ty(&ut)
            };
            if !ok {
                self.diag(
                    "CCP0301",
                    span,
                    format!(
                        "`string.{name}` argument `{p}` has wrong type: `{}`",
                        typed.ty
                    ),
                );
                all_typed = false;
                continue;
            }
            // mode は定数なら語彙を検証する。
            if *p == "mode" {
                if let (Some(opts), Some(ConstValue::Str(v))) =
                    (string_mode_options(builtin.kind), &typed.konst)
                {
                    if !opts.contains(&v.as_str()) {
                        self.diag(
                            "CCP0306",
                            span,
                            format!(
                                "`string.{name}` mode `{v}` is not one of: {}",
                                opts.join(", ")
                            ),
                        );
                        all_typed = false;
                    }
                }
            }
        }
        let ret_ty = match builtin.ret {
            StringRet::Str => Ty::Str,
            StringRet::Int => Ty::Int,
            StringRet::Bool => Ty::Bool,
        };
        if any_unknown || !all_typed {
            return Typed::unknown();
        }
        // 定数同士なら折り込む (失敗は CCP0316)。
        let konst_values: Option<Vec<ConstValue>> = expected_params
            .iter()
            .map(|p| operands.get(*p).and_then(|(t, _, _)| t.konst.clone()))
            .collect();
        if let Some(values) = konst_values {
            return match eval_string_const(builtin.kind, &values) {
                Some(Ok(v)) => Typed::constant(ret_ty, v),
                Some(Err(
                    e @ (ConstEvalError::DivisionByZero
                    | ConstEvalError::Overflow
                    | ConstEvalError::NonFiniteResult),
                )) => {
                    self.diag(
                        "CCP0316",
                        call_span,
                        format!("constant evaluation failed: {}", e.reason()),
                    );
                    Typed::new(ret_ty)
                }
                _ => Typed::new(ret_ty),
            };
        }
        Typed::new(ret_ty)
    }
}

//! 式・単項/二項演算・f-string の型検査と定数畳み込み。

use super::*;

impl<'a> Checker<'a> {
    // ---- 式 ----

    pub(super) fn check_expr(&mut self, expr: &Expr, env: &mut Env) -> Typed {
        match &expr.kind {
            ExprKind::Int(v) => Typed::constant(Ty::Int, ConstValue::Int(*v)),
            ExprKind::Float(v) => {
                if !v.is_finite() {
                    self.diag(
                        "CCP0316",
                        expr.span,
                        "floating-point literal is not finite".to_owned(),
                    );
                }
                Typed::constant(Ty::Float, ConstValue::Float(*v))
            }
            ExprKind::Str(s) => Typed::constant(Ty::Str, ConstValue::Str(s.clone())),
            ExprKind::Bool(b) => Typed::constant(Ty::Bool, ConstValue::Bool(*b)),
            ExprKind::FString(raw) => self.check_fstring(raw, expr.span, env),
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => {
                // 枝は字句スコープ。末尾式が値になる (無い枝は単位型)。
                let class = self.check_if_cond(cond, env);
                let saved_outputs = self.output_count;
                env.push_scope();
                let then_ret = self.check_block(then_block, env);
                let dead = env.pop_scope();
                self.warn_unused_bindings(dead);
                if matches!(class, IfCond::Const(false)) {
                    self.output_count = saved_outputs;
                }
                let then_typed = then_ret
                    .map(|(t, _)| t)
                    .unwrap_or_else(|| Typed::new(Ty::Unit));
                let saved_outputs = self.output_count;
                env.push_scope();
                let else_ret = self.check_block(else_block, env);
                let dead = env.pop_scope();
                self.warn_unused_bindings(dead);
                if matches!(class, IfCond::Const(true)) {
                    self.output_count = saved_outputs;
                }
                let else_typed = else_ret
                    .map(|(t, _)| t)
                    .unwrap_or_else(|| Typed::new(Ty::Unit));
                match class {
                    // 定数条件は採られる枝だけが実在する (型も定数もそちら)。
                    IfCond::Const(true) => then_typed,
                    IfCond::Const(false) => else_typed,
                    // トグル・実行時条件は両枝が実在し得るため型を統一する。
                    _ => {
                        let ty = self.unify_tys(
                            &then_typed.ty,
                            &else_typed.ty,
                            expr.span,
                            "if expression branches must have the same type (each branch must end with a value expression)",
                        );
                        Typed::new(ty)
                    }
                }
            }
            ExprKind::Ident(name) => {
                if let Some(b) = env.lookup_binding(name) {
                    let mut t = b.typed.clone();
                    // issue #40: const context 内では全型の graph param を
                    // 宣言既定値の定数として評価する (compile-per-run の決定性)。
                    if self.const_param_mode
                        && self.in_graph()
                        && b.what == "graph parameter"
                        && t.konst.is_none()
                    {
                        if let Some(k) = self.param_defaults.get(name) {
                            t.konst = Some(k.clone());
                        }
                    }
                    return t;
                }
                if name == "random" {
                    return Typed::new(Ty::Seed);
                }
                let visible = env.names();
                let cands: Vec<&str> = visible.iter().map(String::as_str).collect();
                self.diag(
                    "CCP0201",
                    expr.span,
                    format!(
                        "undefined variable `{name}`{}",
                        suggestion_suffix(name, &cands)
                    ),
                );
                Typed::unknown()
            }
            ExprKind::Field {
                base,
                name,
                name_span,
            } => {
                // 名前付き enum のバリアント参照 `EnumName.Variant` (issue #49)。
                // 同名の変数が束縛されていればそちらが優先する。
                if let ExprKind::Ident(base_name) = &base.kind {
                    if let Some(variants) = self.enum_types.get(base_name).cloned() {
                        if env.peek(base_name).is_none() {
                            if variants.iter().any(|v| v == name) {
                                return Typed::constant(
                                    Ty::Enum {
                                        options: variants
                                            .iter()
                                            .map(|v| SchemaConst::Str(v.clone()))
                                            .collect(),
                                    },
                                    ConstValue::Str(name.clone()),
                                );
                            }
                            self.diag(
                                "CCP0306",
                                *name_span,
                                format!(
                                    "`{base_name}` has no variant `{name}` (available: {})",
                                    variants.join(", ")
                                ),
                            );
                            return Typed::unknown();
                        }
                    }
                }
                let bt = if name == "len" {
                    self.check_in_const_context(|c| c.check_expr(base, env))
                } else {
                    self.check_expr(base, env)
                };
                match bt.ty.unraw().clone() {
                    Ty::Tuple(elems) => {
                        if name == "len" {
                            return Typed::constant(Ty::Int, ConstValue::Int(elems.len() as i64));
                        }
                        // tuple の位置アクセス `.0` / `.1` (Rust 流)。
                        match name.parse::<usize>() {
                            Ok(pos) if pos < elems.len() => Typed::new(elems[pos].clone()),
                            _ => {
                                self.diag(
                                    "CCP0313",
                                    *name_span,
                                    format!(
                                        "tuple has no element `{name}` (length {})",
                                        elems.len()
                                    ),
                                );
                                Typed::unknown()
                            }
                        }
                    }
                    Ty::Record(fields) => {
                        // 数値フィールドは宣言順の位置アクセス (`.0` = 先頭フィールド)。
                        if let Ok(pos) = name.parse::<usize>() {
                            return match fields.get(pos) {
                                Some((_, fty)) => Typed::new(fty.clone()),
                                None => {
                                    self.diag(
                                        "CCP0313",
                                        *name_span,
                                        format!(
                                            "record has no field `{name}` ({} fields)",
                                            fields.len()
                                        ),
                                    );
                                    Typed::unknown()
                                }
                            };
                        }
                        match fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                            Some((_, fty)) => Typed::new(fty.clone()),
                            None => {
                                let available: Vec<&str> =
                                    fields.iter().map(|(n, _)| n.as_str()).collect();
                                self.diag(
                                    "CCP0313",
                                    *name_span,
                                    format!(
                                        "`{}` has no field `{name}`{} (available: {})",
                                        bt.ty,
                                        suggestion_suffix(name, &available),
                                        available.join(", ")
                                    ),
                                );
                                Typed::unknown()
                            }
                        }
                    }
                    Ty::List(_) if name == "len" => {
                        // リスト長: 定数リストとリテラル (要素は実行時値でも長さは確定) のみ。
                        let konst_len = match &bt.konst {
                            Some(ConstValue::List(items)) => Some(items.len()),
                            _ => match &base.kind {
                                ExprKind::List(elems) => Some(elems.len()),
                                _ => None,
                            },
                        };
                        match konst_len {
                            Some(n) => Typed::constant(Ty::Int, ConstValue::Int(n as i64)),
                            None => {
                                self.diag(
                                    "CCP0314",
                                    *name_span,
                                    "`.len` requires a compile-time constant list or string \
                                     (a runtime list parameter has no compile-time length)"
                                        .to_owned(),
                                );
                                Typed::new(Ty::Int)
                            }
                        }
                    }
                    Ty::Str | Ty::RefinedStr { .. } if name == "len" => match &bt.konst {
                        Some(ConstValue::Str(s)) => {
                            Typed::constant(Ty::Int, ConstValue::Int(s.chars().count() as i64))
                        }
                        _ => {
                            self.diag(
                                "CCP0314",
                                *name_span,
                                "`.len` requires a compile-time constant list or string \
                                     (a runtime value has no compile-time length)"
                                    .to_owned(),
                            );
                            Typed::new(Ty::Int)
                        }
                    },
                    Ty::Unknown => Typed::unknown(),
                    Ty::Unit => {
                        self.diag(
                            "CCP0311",
                            expr.span,
                            "cannot read a field of a node with no outputs".to_owned(),
                        );
                        Typed::unknown()
                    }
                    other => {
                        self.diag(
                            "CCP0313",
                            *name_span,
                            format!("`{other}` has no field `{name}`"),
                        );
                        Typed::unknown()
                    }
                }
            }
            ExprKind::List(elems) => {
                let mut tys = Vec::new();
                let mut konst_items = Vec::new();
                let mut all_const = true;
                for e in elems {
                    let t = self.check_expr(e, env);
                    match t.konst {
                        Some(k) => konst_items.push(k),
                        None => all_const = false,
                    }
                    tys.push(t.ty);
                }
                // 要素型は先頭の既知要素から決める。数値混在は float へ昇格し、
                // それ以外の異種要素は CCP0301 にする。
                let mut elem_ty = Ty::Unknown;
                for (idx, t) in tys.iter().enumerate() {
                    if t.is_unknown() {
                        continue;
                    }
                    if elem_ty.is_unknown() {
                        elem_ty = t.clone();
                        continue;
                    }
                    let cur = elem_ty.unraw().clone();
                    let u = t.unraw().clone();
                    if cur == u {
                        continue;
                    }
                    if is_num_ty(&cur) && is_num_ty(&u) {
                        if matches!(cur, Ty::Int) && is_float_ty(&u) {
                            elem_ty = Ty::Float;
                        }
                        continue;
                    }
                    if self.assignable_quiet(&cur, &u) || self.assignable_quiet(&u, &cur) {
                        continue;
                    }
                    self.diag(
                        "CCP0301",
                        elems[idx].span,
                        format!(
                            "list element has a different type than the first element (`{cur}` vs `{u}`)"
                        ),
                    );
                }
                Typed {
                    ty: Ty::List(Box::new(elem_ty)),
                    konst: if all_const {
                        Some(ConstValue::List(konst_items))
                    } else {
                        None
                    },
                }
            }
            ExprKind::Record(fields) => {
                // レコードリテラル: フィールド名順に型を集めて Ty::Record にする。
                let mut seen: HashSet<String> = HashSet::new();
                let mut tys: Vec<(String, Ty)> = Vec::new();
                for (name, name_span, value) in fields {
                    // 大文字小文字無視で重複を見る (フィールド参照と同じ規則)。
                    if !seen.insert(name.to_ascii_lowercase()) {
                        self.diag(
                            "CCP0206",
                            *name_span,
                            format!("duplicate field `{name}` in record literal"),
                        );
                    }
                    let t = self.check_expr(value, env);
                    tys.push((name.clone(), t.ty));
                }
                Typed::new(Ty::Record(tys))
            }
            ExprKind::Tuple(elems) => {
                let tys: Vec<Ty> = elems.iter().map(|e| self.check_expr(e, env).ty).collect();
                Typed::new(Ty::Tuple(tys))
            }
            ExprKind::Index { base, index } => {
                let bt = self.check_expr(base, env);
                let it = self.check_in_const_context(|c| c.check_expr(index, env));
                let idx_const = match &it.konst {
                    Some(ConstValue::Int(i)) => Some(*i),
                    _ => None,
                };
                if idx_const.is_none() && !matches!(it.ty.unraw(), Ty::Unknown) {
                    self.diag(
                        "CCP0314",
                        index.span,
                        "list/tuple index must be a constant integer".to_owned(),
                    );
                    return Typed::unknown();
                }
                match bt.ty.unraw().clone() {
                    Ty::List(inner) => {
                        if let Some(i) = idx_const {
                            if i < 0 {
                                self.diag(
                                    "CCP0313",
                                    index.span,
                                    format!("list index {i} is out of range"),
                                );
                                return Typed::unknown();
                            }
                            if let Some(ConstValue::List(items)) = &bt.konst {
                                if (i as usize) >= items.len() {
                                    self.diag(
                                        "CCP0313",
                                        index.span,
                                        format!(
                                            "list index {i} is out of range (length {})",
                                            items.len()
                                        ),
                                    );
                                    return Typed::unknown();
                                }
                                return Typed::constant(
                                    (*inner).clone(),
                                    items[i as usize].clone(),
                                );
                            }
                        }
                        Typed::new(*inner)
                    }
                    Ty::Tuple(elems) => match idx_const {
                        Some(i) if i >= 0 && (i as usize) < elems.len() => {
                            Typed::new(elems[i as usize].clone())
                        }
                        Some(i) => {
                            self.diag(
                                "CCP0313",
                                index.span,
                                format!("tuple index {i} is out of range (length {})", elems.len()),
                            );
                            Typed::unknown()
                        }
                        None => Typed::unknown(),
                    },
                    Ty::Unknown => Typed::unknown(),
                    other => {
                        self.diag(
                            "CCP0313",
                            index.span,
                            format!("`{other}` is not indexable (expected list or tuple)"),
                        );
                        Typed::unknown()
                    }
                }
            }
            ExprKind::Unary { op, expr: inner } => {
                let t = if *op == UnOp::Not {
                    self.check_in_const_context(|c| c.check_expr(inner, env))
                } else {
                    self.check_expr(inner, env)
                };
                self.check_unary(*op, t, expr.span)
            }
            ExprKind::Binary { op, lhs, rhs } => {
                // 比較・論理は定数専用演算子なので、オペランドを const context
                // として検査する (param 既定値の評価を含む)。四則演算は外側が
                // const context のときだけ伝播し、実行時コンテキストでは
                // math ノード低下を保つ。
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
                    self.check_in_const_context(|c| {
                        let l = c.check_expr(lhs, env);
                        let r = c.check_expr(rhs, env);
                        (l, r)
                    })
                } else {
                    (self.check_expr(lhs, env), self.check_expr(rhs, env))
                };
                self.check_binary(*op, l, r, expr.span)
            }
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let (s, e) = self.check_in_const_context(|c| {
                    let s = c.check_expr(start, env);
                    let e = c.check_expr(end, env);
                    (s, e)
                });
                match (&s.konst, &e.konst) {
                    (Some(ConstValue::Int(lo)), Some(ConstValue::Int(hi))) => {
                        let hi_eff = if *inclusive {
                            hi.checked_add(1)
                        } else {
                            Some(*hi)
                        };
                        // 逆範囲 (`5..2` 等) は展開上限超過ではなく開始>終了として報告する。
                        if hi_eff.is_some_and(|he| *lo > he || (*inclusive && *lo == he)) {
                            self.diag(
                                "CCP0316",
                                expr.span,
                                format!("reversed range: start `{lo}` is greater than end `{hi}`"),
                            );
                            return Typed {
                                ty: Ty::List(Box::new(Ty::Int)),
                                konst: None,
                            };
                        }
                        match hi_eff {
                            Some(hi_eff)
                                if hi_eff
                                    .checked_sub(*lo)
                                    .is_some_and(|n| (0..=UNROLL_LIMIT as i64).contains(&n)) =>
                            {
                                let items: Vec<ConstValue> =
                                    (*lo..hi_eff).map(ConstValue::Int).collect();
                                Typed {
                                    ty: Ty::List(Box::new(Ty::Int)),
                                    konst: Some(ConstValue::List(items)),
                                }
                            }
                            _ => {
                                self.diag(
                                    "CCP0404",
                                    expr.span,
                                    "range expansion exceeds the unroll limit (256)".to_string(),
                                );
                                Typed {
                                    ty: Ty::List(Box::new(Ty::Int)),
                                    konst: None,
                                }
                            }
                        }
                    }
                    _ => {
                        if s.konst.is_none() || e.konst.is_none() {
                            if self.in_graph() {
                                self.diag(
                                    "CCP0314",
                                    expr.span,
                                    "range bounds must be compile-time constants".to_string(),
                                );
                            }
                        } else {
                            self.diag(
                                "CCP0301",
                                expr.span,
                                "range bounds must be integers".to_string(),
                            );
                        }
                        Typed {
                            ty: Ty::List(Box::new(Ty::Int)),
                            konst: None,
                        }
                    }
                }
            }
            ExprKind::Call { callee, args } => self.check_call(expr, callee, args, env),
        }
    }

    pub(super) fn check_unary(&mut self, op: UnOp, t: Typed, span: Span) -> Typed {
        // 単項 `-` は数値の実行時オペランド可 (math ノードへ低下)。
        // `!` はコンパイル時定数のみ。
        if op == UnOp::Not && t.konst.is_none() && !t.ty.is_unknown() && self.in_graph() {
            self.diag(
                "CCP0314",
                span,
                "operand of '!' must be a compile-time constant; runtime boolean \
                 operators are not supported"
                    .to_owned(),
            );
        }
        let ty = t.ty.unraw().clone();
        match op {
            UnOp::Neg => {
                let result_ty = match &ty {
                    Ty::Int | Ty::RefinedInt { .. } => negated_refined_int(&ty),
                    Ty::Float | Ty::RefinedFloat { .. } => negated_refined_float(&ty),
                    Ty::Unknown => Ty::Unknown,
                    _ => {
                        self.diag(
                            "CCP0301",
                            span,
                            format!("cannot apply unary '-' to `{}`", t.ty),
                        );
                        return Typed::unknown();
                    }
                };
                let konst = match &t.konst {
                    Some(c) => match eval_unary_const(op, c) {
                        Ok(v) => Some(v),
                        Err(
                            e @ (ConstEvalError::Overflow
                            | ConstEvalError::NonFiniteResult
                            | ConstEvalError::ResultTooLarge),
                        ) => {
                            self.diag(
                                "CCP0316",
                                span,
                                format!("constant arithmetic failed: {}", e.reason()),
                            );
                            None
                        }
                        Err(ConstEvalError::UnsupportedOperands)
                        | Err(ConstEvalError::DivisionByZero) => None,
                    },
                    None => None,
                };
                Typed {
                    ty: result_ty,
                    konst,
                }
            }
            UnOp::Not => match &ty {
                Ty::Bool => Typed {
                    ty: Ty::Bool,
                    konst: match &t.konst {
                        Some(c) => eval_unary_const(op, c).ok(),
                        None => None,
                    },
                },
                Ty::Unknown => Typed::unknown(),
                _ => {
                    self.diag("CCP0301", span, format!("cannot apply '!' to `{}`", t.ty));
                    Typed::unknown()
                }
            },
        }
    }

    /// 定数専用演算子 (比較・論理・文字列結合) の実行時オペランド診断 (CCP0314)。
    /// 数値四則演算 (`+ - * / %`) は実行時オペランド可のため呼ばない。
    /// `fn` 本体内では呼び出し側まで判定を遅らせる (`in_graph` 参照)。
    pub(super) fn diag_const_only_op(&mut self, op: BinOp, span: Span) {
        if self.in_graph() {
            self.diag(
                "CCP0314",
                span,
                format!(
                    "operands of '{}' must be compile-time constants; this operator \
                     does not accept runtime values (params and node outputs) — only \
                     numeric arithmetic (+ - * / %) lowers to a math node for \
                     runtime values",
                    binop_str(op)
                ),
            );
        }
    }

    pub(super) fn check_binary(&mut self, op: BinOp, l: Typed, r: Typed, span: Span) -> Typed {
        let lt = l.ty.unraw().clone();
        let rt = r.ty.unraw().clone();
        match op {
            BinOp::And | BinOp::Or => {
                let ok = |t: &Ty| matches!(t, Ty::Bool | Ty::Unknown);
                if !(ok(&lt) && ok(&rt)) {
                    self.diag(
                        "CCP0301",
                        span,
                        format!(
                            "operands of '{}' must be bool, found `{}` and `{}`",
                            binop_str(op),
                            l.ty,
                            r.ty
                        ),
                    );
                } else if l.konst.is_none() || r.konst.is_none() {
                    self.diag_const_only_op(op, span);
                }
                let konst = match (&l.konst, &r.konst) {
                    (Some(a), Some(b)) => eval_binary_const(op, a, b).ok(),
                    _ => None,
                };
                Typed {
                    ty: Ty::Bool,
                    konst,
                }
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                // オペランドの比較可能性: 順序比較は数値同士か文字列同士、
                // 等価比較は同じ族 (数値/文字列/真理値) か同一ソケット型に限る。
                let fam = |t: &Ty| -> u8 {
                    match t {
                        Ty::Int | Ty::Float | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. } => 1,
                        Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. } => 2,
                        Ty::Bool => 3,
                        _ => 4,
                    }
                };
                let known = !lt.is_unknown() && !rt.is_unknown();
                let comparable = if !known {
                    true
                } else if matches!(op, BinOp::Eq | BinOp::Ne) {
                    fam(&lt) == fam(&rt) && (fam(&lt) < 4 || lt == rt)
                } else {
                    (fam(&lt) == 1 && fam(&rt) == 1) || (fam(&lt) == 2 && fam(&rt) == 2)
                };
                if !comparable {
                    self.diag(
                        "CCP0301",
                        span,
                        format!(
                            "operands of '{}' are not comparable: `{}` and `{}`",
                            binop_str(op),
                            l.ty,
                            r.ty
                        ),
                    );
                }
                if l.konst.is_none() || r.konst.is_none() {
                    self.diag_const_only_op(op, span);
                }
                let konst = match (&l.konst, &r.konst) {
                    (Some(a), Some(b)) => eval_binary_const(op, a, b).ok(),
                    _ => None,
                };
                Typed {
                    ty: Ty::Bool,
                    konst,
                }
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                if lt.is_unknown() || rt.is_unknown() {
                    return Typed::unknown();
                }
                if matches!(op, BinOp::Add) {
                    if let (Ty::List(le), Ty::List(re)) = (&lt, &rt) {
                        // リスト結合 (`acc + [elem]` の累積に使う)。
                        let elem =
                            self.unify_tys(le, re, span, "list concatenation element types differ");
                        let konst = match (&l.konst, &r.konst) {
                            (Some(a), Some(b)) => eval_binary_const(op, a, b).ok(),
                            _ => None,
                        };
                        return Typed {
                            ty: Ty::List(Box::new(elem)),
                            konst,
                        };
                    }
                }
                if matches!(op, BinOp::Add) && is_str_ty(&lt) && is_str_ty(&rt) {
                    // 文字列結合: 定数同士は折り込み、実行時値同士は
                    // StringConcatenate ノードへ低下する (数値演算と同じ扱い)。
                    let konst = match (&l.konst, &r.konst) {
                        (Some(a), Some(b)) => eval_binary_const(op, a, b).ok(),
                        _ => None,
                    };
                    return Typed { ty: Ty::Str, konst };
                }
                if is_num_ty(&lt) && is_num_ty(&rt) {
                    // 数値四則演算は実行時オペランド可 (低下時に math ノード化)。
                    // ただし定数 0 での除算・剰余は実行時でも常に失敗するので診断する。
                    if matches!(op, BinOp::Div | BinOp::Mod)
                        && matches!(
                            r.konst,
                            Some(ConstValue::Int(0)) | Some(ConstValue::Float(0.0))
                        )
                    {
                        self.diag(
                            "CCP0316",
                            span,
                            "constant arithmetic failed: division by zero in constant arithmetic"
                                .to_owned(),
                        );
                    }
                    let result_ty = if is_float_ty(&lt) || is_float_ty(&rt) {
                        Ty::Float
                    } else {
                        Ty::Int
                    };
                    let konst = match (&l.konst, &r.konst) {
                        (Some(a), Some(b)) => match eval_binary_const(op, a, b) {
                            Ok(v) => Some(v),
                            Err(
                                e @ (ConstEvalError::DivisionByZero
                                | ConstEvalError::Overflow
                                | ConstEvalError::NonFiniteResult
                                | ConstEvalError::ResultTooLarge),
                            ) => {
                                self.diag(
                                    "CCP0316",
                                    span,
                                    format!("constant arithmetic failed: {}", e.reason()),
                                );
                                None
                            }
                            Err(ConstEvalError::UnsupportedOperands) => None,
                        },
                        _ => None,
                    };
                    return Typed {
                        ty: result_ty,
                        konst,
                    };
                }
                self.diag(
                    "CCP0301",
                    span,
                    format!(
                        "operands of '{}' must be numeric, found `{}` and `{}`",
                        binop_str(op),
                        l.ty,
                        r.ty
                    ),
                );
                Typed::unknown()
            }
        }
    }

    pub(super) fn check_fstring(&mut self, raw: &str, span: Span, env: &mut Env) -> Typed {
        let mut out = String::new();
        let mut all_const = true;
        let mut nonconst_diag_done = false;
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            if bytes[i] == b'{' {
                match raw[i + 1..].find('}') {
                    Some(rel) => {
                        let inner = raw[i + 1..i + 1 + rel].trim();
                        match parse_inner_expr(inner) {
                            Some(e) => {
                                let t = self.check_in_const_context(|c| c.check_expr(&e, env));
                                match &t.konst {
                                    Some(ConstValue::Str(s)) => out.push_str(s),
                                    Some(ConstValue::Int(n)) => out.push_str(&n.to_string()),
                                    Some(ConstValue::Float(f)) => {
                                        out.push_str(&fmt_const_float(*f))
                                    }
                                    Some(ConstValue::Bool(b)) => {
                                        out.push_str(if *b { "true" } else { "false" })
                                    }
                                    _ => {
                                        all_const = false;
                                        if !nonconst_diag_done && self.in_graph() {
                                            nonconst_diag_done = true;
                                            self.diag(
                                                "CCP0314",
                                                span,
                                                "f-string interpolation must be a compile-time constant"
                                                    .to_owned(),
                                            );
                                        }
                                    }
                                }
                            }
                            None => {
                                self.diag(
                                    "CCP0101",
                                    span,
                                    format!("invalid interpolation `{{{inner}}}` in f-string"),
                                );
                                all_const = false;
                            }
                        }
                        i = i + 1 + rel + 1;
                    }
                    None => {
                        self.diag(
                            "CCP0101",
                            span,
                            "unterminated interpolation in f-string".to_owned(),
                        );
                        all_const = false;
                        break;
                    }
                }
            } else {
                let next = raw[i..].find('{').map(|p| i + p).unwrap_or(raw.len());
                out.push_str(&raw[i..next]);
                i = next;
            }
        }
        // リテラル波括弧のプレースホルダ (parser の `\u{7b}` / `\u{7d}` 退避) を戻す。
        let out = out.replace('\u{E000}', "{").replace('\u{E001}', "}");
        Typed {
            ty: Ty::Str,
            konst: if all_const {
                Some(ConstValue::Str(out))
            } else {
                None
            },
        }
    }
}

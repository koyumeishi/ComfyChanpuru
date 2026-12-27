//! ブロック・文・if 条件・型統合の検査。

use super::*;

impl<'a> Checker<'a> {
    pub(super) fn check_block(&mut self, block: &Block, env: &mut Env) -> Option<(Typed, Span)> {
        for stmt in &block.stmts {
            self.check_stmt(stmt, env);
        }
        match &block.trailing {
            Some(e) => {
                let typed = self.check_expr(e, env);
                Some((typed, e.span))
            }
            None => None,
        }
    }

    /// `if` 条件の分類 (文・式共通)。
    pub(super) fn check_if_cond(&mut self, cond: &Expr, env: &mut Env) -> IfCond {
        // bool トグル param の論理式 (仕様 §5.2) は、条件検査中に
        // 二項/単項演算子が出す定数要求 (CCP0314) を取り消す。
        // 判定は式の形で先に行い、条件側の診断だけを巻き戻す。
        let mut pre_missing: Vec<String> = Vec::new();
        let is_toggle_pre = self.in_graph() && self.toggle_formula(cond, env, &mut pre_missing);
        let diag_mark = self.diags.len();
        let ct = self.check_in_const_context(|c| c.check_expr(cond, env));
        if is_toggle_pre {
            self.diags.truncate(diag_mark);
        }
        if !matches!(ct.ty.unraw(), Ty::Bool | Ty::Unknown) {
            self.diag(
                "CCP0301",
                cond.span,
                format!("if condition must be bool, found `{}`", ct.ty),
            );
        }
        match &ct.konst {
            Some(ConstValue::Bool(b)) => IfCond::Const(*b),
            _ => {
                if ct.konst.is_none() && self.in_graph() {
                    // 既定値つき bool param の論理式は recipe トグルとして
                    // 許可する (コンパイルは既定値で決定的、generate で切替)。
                    let mut missing: Vec<String> = Vec::new();
                    let is_toggle = self.toggle_formula(cond, env, &mut missing);
                    if is_toggle && !missing.is_empty() {
                        self.diag(
                            "CCP0314",
                            cond.span,
                            format!(
                                "bool parameter {} used in an `if` condition needs a \
                                 default value: compile is deterministic on the declared \
                                 default, and the generate toggle switches recipe variants",
                                missing
                                    .iter()
                                    .map(|n| format!("`{n}`"))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        );
                    } else if !is_toggle {
                        self.diag(
                            "CCP0314",
                            cond.span,
                            "if condition must be a compile-time constant".to_owned(),
                        );
                    }
                    if is_toggle {
                        return IfCond::Toggle;
                    }
                }
                IfCond::Runtime
            }
        }
    }

    /// 2 つの型を統一する (`if` 式の両枝・リスト結合の要素など)。
    /// 数値は昇格し、`any` は他方に寄せ、それ以外は CCP0301 (`what` は文脈の説明)。
    pub(super) fn unify_tys(&mut self, a: &Ty, b: &Ty, span: Span, what: &str) -> Ty {
        if a == b {
            return a.clone();
        }
        let (a, b) = (a.unraw().clone(), b.unraw().clone());
        if a == b {
            return a;
        }
        if a.is_unknown() || b.is_unknown() {
            return Ty::Unknown;
        }
        if matches!(a, Ty::Any) {
            return b;
        }
        if matches!(b, Ty::Any) {
            return a;
        }
        let num_float = |t: &Ty| match t {
            Ty::Int | Ty::RefinedInt { .. } => Some(false),
            Ty::Float | Ty::RefinedFloat { .. } => Some(true),
            _ => None,
        };
        if let (Some(af), Some(bf)) = (num_float(&a), num_float(&b)) {
            return if af || bf { Ty::Float } else { Ty::Int };
        }
        if matches!(
            (&a, &b),
            (Ty::Enum { .. }, Ty::Str) | (Ty::Str, Ty::Enum { .. })
        ) {
            return Ty::Str;
        }
        self.diag("CCP0301", span, format!("{what}: `{a}` and `{b}`"));
        a
    }

    pub(super) fn check_stmt(&mut self, stmt: &Stmt, env: &mut Env) {
        self.check_attrs(&stmt.attrs, "stmt");
        if stmt.attrs.iter().any(|a| a.name == "limit")
            && !matches!(stmt.kind, StmtKind::For { .. })
        {
            self.diag(
                "CCP0209",
                stmt.span,
                "`@limit` is only allowed on `for` statements".to_owned(),
            );
        }
        // `@bypass` / `@mute` はノード呼び出しの文 (let 束縛の呼び出しを含む) にのみ付く。
        if stmt
            .attrs
            .iter()
            .any(|a| matches!(a.name.as_str(), "bypass" | "mute"))
        {
            let is_node_call = match &stmt.kind {
                StmtKind::Expr(e) => matches!(e.kind, ExprKind::Call { .. }),
                StmtKind::Let { value, .. } => matches!(value.kind, ExprKind::Call { .. }),
                _ => false,
            };
            if !is_node_call {
                self.diag(
                    "CCP0209",
                    stmt.span,
                    "`@bypass` / `@mute` are only allowed on node call statements".to_owned(),
                );
            }
        }
        // `@allow` on stmt: この文 (入れ子を含む) の診断だけを抑制する。
        // 属性自体の検証 (上の check_attrs / 配置検証) は抑制対象にしない。
        self.allow_stack.push(Self::allow_codes(&stmt.attrs));
        match &stmt.kind {
            StmtKind::Let {
                name,
                name_span,
                ty,
                value,
                mutable,
            } => {
                let typed = self.check_expr(value, env);
                if matches!(typed.ty.unraw(), Ty::Unit) {
                    self.diag(
                        "CCP0311",
                        value.span,
                        format!("cannot bind the unit value of `{name}` (node has no outputs)"),
                    );
                }
                if let Some(t) = ty {
                    self.validate_type_expr(t);
                }
                let declared = ty.as_ref().map(ty_from_type_expr);
                if let Some(dt) = &declared {
                    self.check_assignable(
                        dt,
                        &typed,
                        value.span,
                        "CCP0301",
                        &format!("binding `{name}`"),
                    );
                }
                let eff_ty = declared.unwrap_or_else(|| typed.ty.clone());
                // 旧束縛の未使用警告は再束縛時点では出さない (同一ブロックの
                // 逐次パイプラインでは中間の値が未使用になり得るため、判定は
                // スコープ終了時 (pop / finish) の最終状態で行う)。
                let _replaced = env.bind(
                    name,
                    Typed {
                        ty: eff_ty,
                        konst: typed.konst.clone(),
                    },
                    *name_span,
                    "variable",
                    true,
                    *mutable,
                );
                self.track_toggle_alias(name, value, &typed);
                self.track_color_alias(name, value);
            }
            StmtKind::Assign {
                name,
                name_span,
                value,
            } => {
                // 右辺を先に評価する (旧い値を参照できる)。
                let typed = self.check_expr(value, env);
                match env.peek(name) {
                    None => {
                        self.diag(
                            "CCP0107",
                            *name_span,
                            format!(
                                "cannot assign to undefined variable `{name}`; \
                                 declare it first with `let mut {name} = ...`"
                            ),
                        );
                    }
                    Some((_, false)) => {
                        self.diag(
                            "CCP0107",
                            *name_span,
                            format!(
                                "cannot assign to `{name}`: binding is not mutable \
                                 (declare it with `let mut {name} = ...` to allow assignment)"
                            ),
                        );
                    }
                    Some((binding_ty, true)) => {
                        if matches!(typed.ty.unraw(), Ty::Unit) {
                            self.diag(
                                "CCP0311",
                                value.span,
                                format!(
                                    "cannot assign the unit value to `{name}` (node has no outputs)"
                                ),
                            );
                        }
                        self.check_assignable(
                            &binding_ty,
                            &typed,
                            value.span,
                            "CCP0301",
                            &format!("assignment to `{name}`"),
                        );
                        env.assign(
                            name,
                            Typed {
                                ty: binding_ty,
                                konst: typed.konst.clone(),
                            },
                        );
                    }
                }
                self.track_toggle_alias(name, value, &typed);
                self.track_color_alias(name, value);
            }
            StmtKind::Expr(e) => {
                self.check_expr(e, env);
            }
            StmtKind::For {
                var,
                var_span,
                iter,
                body,
            } => {
                let limit = self.for_limit(&stmt.attrs);
                let iter_typed = self.check_in_const_context(|c| c.check_expr(iter, env));
                match &iter_typed.konst {
                    Some(ConstValue::List(items)) => {
                        if items.len() > limit {
                            self.diag(
                                "CCP0404",
                                iter.span,
                                format!("unroll limit exceeded ({} > {limit})", items.len()),
                            );
                        }
                        // 反復ごとに新しいスコープ (本体の `let` は反復をまたがない)
                        for item in items.iter().take(limit) {
                            env.push_scope();
                            env.bind_current(
                                var,
                                Typed {
                                    ty: const_ty(item),
                                    konst: Some(item.clone()),
                                },
                                *var_span,
                                "variable",
                                false,
                                false,
                            );
                            self.check_block(body, env);
                            let dead = env.pop_scope();
                            self.warn_unused_bindings(dead);
                        }
                    }
                    _ => {
                        if self.in_graph() {
                            self.diag(
                                "CCP0314",
                                iter.span,
                                "for iterator must be a compile-time constant list".to_owned(),
                            );
                        }
                        env.push_scope();
                        env.bind_current(
                            var,
                            Typed::unknown(),
                            *var_span,
                            "variable",
                            false,
                            false,
                        );
                        self.check_block(body, env);
                        let dead = env.pop_scope();
                        self.warn_unused_bindings(dead);
                    }
                }
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                // 枝は字句スコープ: 内側の `let` は外側を更新せず外に漏れない
                // (条件に応じた値は `if` 式で受け渡す。仕様 language §4)。
                let class = self.check_if_cond(cond, env);
                {
                    let saved_outputs = self.output_count;
                    env.push_scope();
                    self.check_block(then_block, env);
                    let dead = env.pop_scope();
                    self.warn_unused_bindings(dead);
                    // 定数条件で採られない枝の出力ノードは根として数えない (仕様 §10)。
                    if matches!(class, IfCond::Const(false)) {
                        self.output_count = saved_outputs;
                    }
                }
                if let Some(eb) = else_block {
                    let saved_outputs = self.output_count;
                    env.push_scope();
                    self.check_block(eb, env);
                    let dead = env.pop_scope();
                    self.warn_unused_bindings(dead);
                    if matches!(class, IfCond::Const(true)) {
                        self.output_count = saved_outputs;
                    }
                }
            }
        }
        self.allow_stack.pop();
    }
}

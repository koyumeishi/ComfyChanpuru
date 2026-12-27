//! 文・ブロックの低下と `if` 条件の分岐決定。

use super::*;

impl Builder<'_> {
    /// ブロックを低下し、末尾式の値 (無ければ単位) を返す。
    /// 文としてのブロックでは戻り値を捨てる。末尾式が呼び出しなら
    /// 副作用 (出力ノード登録) のため必ず評価する。
    pub(super) fn lower_block(&mut self, block: &Block, env: &mut Env) -> Value {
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
    pub(super) fn bool_formula_branch(&mut self, cond: &Expr, env: &Env) -> Option<(bool, bool)> {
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

    pub(super) fn lower_stmt(&mut self, stmt: &Stmt, env: &mut Env) {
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
                let iv = self.eval_in_const_context(|b| b.eval_expr(iter, env, None));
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
                        let cv = self.eval_in_const_context(|b| b.eval_expr(cond, env, None));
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
}

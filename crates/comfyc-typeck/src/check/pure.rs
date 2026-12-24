//! fn 呼び出しの定数伝播のための純粋式抽象評価。

use super::*;

impl<'a> Checker<'a> {
    pub(super) fn eval_block_pure(
        &self,
        block: &Block,
        env: &mut HashMap<String, PureEval>,
        depth: usize,
    ) -> PureEval {
        for stmt in &block.stmts {
            match &stmt.kind {
                StmtKind::Let { name, value, .. } => {
                    let outcome = self.eval_pure(value, env, depth);
                    match outcome {
                        PureEval::Failed(_) | PureEval::Blocked => return outcome,
                        other => {
                            env.insert(name.clone(), other);
                        }
                    }
                }
                StmtKind::Assign { name, value, .. } => {
                    let outcome = self.eval_pure(value, env, depth);
                    match outcome {
                        PureEval::Failed(_) | PureEval::Blocked => return outcome,
                        other => {
                            env.insert(name.clone(), other);
                        }
                    }
                }
                StmtKind::Expr(e) => {
                    let outcome = self.eval_pure(e, env, depth);
                    if matches!(outcome, PureEval::Failed(_) | PureEval::Blocked) {
                        return outcome;
                    }
                }
                StmtKind::For {
                    var, iter, body, ..
                } => {
                    let iter_outcome = self.eval_pure(iter, env, depth);
                    match iter_outcome {
                        PureEval::Failed(_) | PureEval::Blocked => return iter_outcome,
                        PureEval::Runtime => return PureEval::Blocked,
                        PureEval::Value(ConstValue::List(items)) => {
                            if items.len() > UNROLL_LIMIT {
                                return PureEval::Runtime;
                            }
                            // 反復ごとに新しい環境 (本体の `let` は反復間・外へ
                            // 漏れない)。`let mut` への代入だけは外側へ伝播する。
                            let assigned = {
                                let mut s = HashSet::new();
                                assigned_names_block(body, &mut s);
                                s
                            };
                            let mut saved_env = env.clone();
                            for item in items {
                                let mut iter_env = saved_env.clone();
                                iter_env.insert(var.clone(), PureEval::Value(item));
                                let outcome = self.eval_block_pure(body, &mut iter_env, depth);
                                if matches!(outcome, PureEval::Failed(_) | PureEval::Blocked) {
                                    return outcome;
                                }
                                commit_assigned(&iter_env, &assigned, &mut saved_env);
                            }
                            *env = saved_env;
                        }
                        PureEval::Value(_) => return PureEval::Runtime,
                    }
                }
                StmtKind::If {
                    cond,
                    then_block,
                    else_block,
                } => match self.eval_pure(cond, env, depth) {
                    PureEval::Failed(e) => return PureEval::Failed(e),
                    PureEval::Blocked => return PureEval::Blocked,
                    PureEval::Runtime => return PureEval::Blocked,
                    // 枝は字句スコープ: コピーした環境で評価する (枝の `let` は
                    // 持ち出さない)。`let mut` への代入だけは外側へ伝播する。
                    PureEval::Value(ConstValue::Bool(true)) => {
                        let mut branch_env = env.clone();
                        let outcome = self.eval_block_pure(then_block, &mut branch_env, depth);
                        if matches!(outcome, PureEval::Failed(_) | PureEval::Blocked) {
                            return outcome;
                        }
                        let assigned = {
                            let mut s = HashSet::new();
                            assigned_names_block(then_block, &mut s);
                            s
                        };
                        commit_assigned(&branch_env, &assigned, env);
                    }
                    PureEval::Value(ConstValue::Bool(false)) => {
                        if let Some(b) = else_block {
                            let mut branch_env = env.clone();
                            let outcome = self.eval_block_pure(b, &mut branch_env, depth);
                            if matches!(outcome, PureEval::Failed(_) | PureEval::Blocked) {
                                return outcome;
                            }
                            let assigned = {
                                let mut s = HashSet::new();
                                assigned_names_block(b, &mut s);
                                s
                            };
                            commit_assigned(&branch_env, &assigned, env);
                        }
                    }
                    PureEval::Value(_) => return PureEval::Runtime,
                },
            }
        }
        match &block.trailing {
            Some(e) => self.eval_pure(e, env, depth),
            None => PureEval::Runtime,
        }
    }

    /// 純粋式 (副作用のない式) を抽象評価する。
    ///
    /// - `Value`: コンパイル時に確定する値まで評価できた
    /// - `Blocked`: 定数を要求する演算子に実行時の値が当たった
    /// - `Failed`: 定数評価そのものが失敗した (0 除算・オーバーフロー等)
    /// - `Runtime`: 定数でも失敗でもない (ノード出力など実行時の値)
    pub(super) fn eval_pure(
        &self,
        expr: &Expr,
        env: &HashMap<String, PureEval>,
        depth: usize,
    ) -> PureEval {
        match &expr.kind {
            ExprKind::Int(v) => PureEval::Value(ConstValue::Int(*v)),
            ExprKind::Float(v) => {
                if v.is_finite() {
                    PureEval::Value(ConstValue::Float(*v))
                } else {
                    PureEval::Failed(ConstEvalError::NonFiniteResult)
                }
            }
            ExprKind::Str(s) => PureEval::Value(ConstValue::Str(s.clone())),
            ExprKind::Bool(b) => PureEval::Value(ConstValue::Bool(*b)),
            ExprKind::Ident(name) => env.get(name).cloned().unwrap_or(PureEval::Runtime),
            ExprKind::List(elems) => {
                let mut items = Vec::new();
                let mut runtime = false;
                for e in elems {
                    match self.eval_pure(e, env, depth) {
                        PureEval::Value(v) => items.push(v),
                        PureEval::Runtime => runtime = true,
                        other => return other,
                    }
                }
                if runtime {
                    PureEval::Runtime
                } else {
                    PureEval::Value(ConstValue::List(items))
                }
            }
            ExprKind::Record(fields) => {
                // レコードは ConstValue に表現が無いため、フィールドが全て定数でも
                // ランタイム値として扱う (Blocked / Failed は伝播させる)。
                for (_, _, value) in fields {
                    match self.eval_pure(value, env, depth) {
                        PureEval::Value(_) | PureEval::Runtime => {}
                        other => return other,
                    }
                }
                PureEval::Runtime
            }
            ExprKind::Tuple(elems) => {
                // タプルも ConstValue に表現が無いため Record と同じ扱い。
                for e in elems {
                    match self.eval_pure(e, env, depth) {
                        PureEval::Value(_) | PureEval::Runtime => {}
                        other => return other,
                    }
                }
                PureEval::Runtime
            }
            ExprKind::Index { base, index } => {
                let b = self.eval_pure(base, env, depth);
                let i = self.eval_pure(index, env, depth);
                match (b, i) {
                    (
                        PureEval::Value(ConstValue::List(items)),
                        PureEval::Value(ConstValue::Int(n)),
                    ) => {
                        if n >= 0 {
                            match items.get(n as usize) {
                                Some(v) => PureEval::Value(v.clone()),
                                None => PureEval::Runtime,
                            }
                        } else {
                            PureEval::Runtime
                        }
                    }
                    (PureEval::Failed(e), _) => PureEval::Failed(e),
                    (_, PureEval::Failed(e)) => PureEval::Failed(e),
                    (PureEval::Blocked, _) | (_, PureEval::Blocked) => PureEval::Blocked,
                    _ => PureEval::Runtime,
                }
            }
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let lo = self.eval_pure(start, env, depth);
                let hi = self.eval_pure(end, env, depth);
                match (lo, hi) {
                    (PureEval::Failed(e), _) => PureEval::Failed(e),
                    (_, PureEval::Failed(e)) => PureEval::Failed(e),
                    (PureEval::Blocked, _) | (_, PureEval::Blocked) => PureEval::Blocked,
                    (PureEval::Runtime, _) | (_, PureEval::Runtime) => PureEval::Blocked,
                    (
                        PureEval::Value(ConstValue::Int(lo)),
                        PureEval::Value(ConstValue::Int(hi)),
                    ) => {
                        let hi_eff = if *inclusive {
                            hi.checked_add(1)
                        } else {
                            Some(hi)
                        };
                        match hi_eff {
                            Some(hi_eff)
                                if hi_eff
                                    .checked_sub(lo)
                                    .is_some_and(|n| (0..=UNROLL_LIMIT as i64).contains(&n)) =>
                            {
                                PureEval::Value(ConstValue::List(
                                    (lo..hi_eff).map(ConstValue::Int).collect(),
                                ))
                            }
                            _ => PureEval::Runtime,
                        }
                    }
                    _ => PureEval::Runtime,
                }
            }
            ExprKind::Unary { op, expr: inner } => {
                match self.eval_pure(inner, env, depth) {
                    PureEval::Value(v) => match eval_unary_const(*op, &v) {
                        Ok(cv) => PureEval::Value(cv),
                        Err(ConstEvalError::UnsupportedOperands) => PureEval::Runtime,
                        Err(e) => PureEval::Failed(e),
                    },
                    // `-` は実行時可、 `!` は定数専用。
                    PureEval::Runtime => match op {
                        UnOp::Neg => PureEval::Runtime,
                        UnOp::Not => PureEval::Blocked,
                    },
                    other => other,
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let l = self.eval_pure(lhs, env, depth);
                let r = self.eval_pure(rhs, env, depth);
                match (l, r) {
                    (PureEval::Value(a), PureEval::Value(b)) => {
                        match eval_binary_const(*op, &a, &b) {
                            Ok(v) => PureEval::Value(v),
                            Err(ConstEvalError::UnsupportedOperands) => PureEval::Runtime,
                            Err(e) => PureEval::Failed(e),
                        }
                    }
                    (PureEval::Failed(e), _) => PureEval::Failed(e),
                    (_, PureEval::Failed(e)) => PureEval::Failed(e),
                    (PureEval::Blocked, _) | (_, PureEval::Blocked) => PureEval::Blocked,
                    // 文字列/真理値/リストの定数を含む演算は実行時化できない
                    // (文字列結合などの定数専用演算を fn テンプレート越しに
                    // 検出するため。数値定数 + 実行時値は Runtime のまま)。
                    // 文字列結合 (`+`) の実行時オペランドは StringConcatenate へ低下する。
                    (PureEval::Value(ConstValue::Str(_)), PureEval::Runtime)
                    | (PureEval::Runtime, PureEval::Value(ConstValue::Str(_)))
                        if *op == BinOp::Add =>
                    {
                        PureEval::Runtime
                    }
                    (PureEval::Value(ConstValue::Str(_)), _)
                    | (_, PureEval::Value(ConstValue::Str(_)))
                    | (PureEval::Value(ConstValue::Bool(_)), _)
                    | (_, PureEval::Value(ConstValue::Bool(_)))
                    | (PureEval::Value(ConstValue::List(_)), _)
                    | (_, PureEval::Value(ConstValue::List(_))) => PureEval::Blocked,
                    // 数値四則演算は実行時オペランド可。比較・論理は定数専用。
                    _ => match op {
                        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                            PureEval::Runtime
                        }
                        _ => PureEval::Blocked,
                    },
                }
            }
            ExprKind::FString(raw) => self.eval_fstring_pure(raw, env, depth),
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => match self.eval_pure(cond, env, depth) {
                PureEval::Failed(e) => PureEval::Failed(e),
                PureEval::Blocked => PureEval::Blocked,
                PureEval::Runtime => PureEval::Runtime,
                PureEval::Value(ConstValue::Bool(b)) => {
                    let block = if b { then_block } else { else_block };
                    let mut branch_env = env.clone();
                    self.eval_block_pure(block, &mut branch_env, depth)
                }
                PureEval::Value(_) => PureEval::Runtime,
            },
            ExprKind::Field { base, name, .. } => match self.eval_pure(base, env, depth) {
                PureEval::Value(ConstValue::List(items)) if name == "len" => {
                    PureEval::Value(ConstValue::Int(items.len() as i64))
                }
                PureEval::Value(ConstValue::Str(s)) if name == "len" => {
                    PureEval::Value(ConstValue::Int(s.chars().count() as i64))
                }
                PureEval::Failed(e) => PureEval::Failed(e),
                PureEval::Blocked => PureEval::Blocked,
                _ => PureEval::Runtime,
            },
            ExprKind::Call { callee, args } => {
                // ユーザー定義 fn なら本体を評価する。それ以外 (ノード呼び出し等) は
                // 実行時の値だが、引数側の Blocked/Failed は伝播させる。
                if let ExprKind::Ident(fname) = &callee.kind {
                    if self.decls.contains_key(fname) && depth < 32 {
                        return self.eval_pure_user_call(fname, args, env, depth);
                    }
                }
                // math ライブラリ関数: 定数オペランドなら折り込み、実行時値なら Runtime。
                if let ExprKind::Field {
                    base, name: fname, ..
                } = &callee.kind
                {
                    // 色値の `.to_str(fmt = ...)` / `.to_int(fmt = ...)` と
                    // 数値の `.to_int()` / `.to_float()` / `.to_str()` は定数なら折り込む。
                    if fname == "to_str" || fname == "to_int" || fname == "to_float" {
                        let is_int = fname == "to_int";
                        return match self.eval_pure(base, env, depth) {
                            PureEval::Value(ConstValue::Int(n)) => {
                                if fname == "to_str" {
                                    PureEval::Value(ConstValue::Str(n.to_string()))
                                } else if fname == "to_float" {
                                    PureEval::Value(ConstValue::Float(n as f64))
                                } else {
                                    PureEval::Value(ConstValue::Int(n))
                                }
                            }
                            PureEval::Value(ConstValue::Float(f)) => {
                                if fname == "to_str" {
                                    PureEval::Value(ConstValue::Str(fmt_const_float(f)))
                                } else if is_int {
                                    if f.is_finite()
                                        && f >= -9223372036854775808.0
                                        && f < 9223372036854775808.0
                                    {
                                        PureEval::Value(ConstValue::Int(f as i64))
                                    } else if f.is_finite() {
                                        PureEval::Failed(ConstEvalError::Overflow)
                                    } else {
                                        PureEval::Failed(ConstEvalError::NonFiniteResult)
                                    }
                                } else {
                                    PureEval::Value(ConstValue::Float(f))
                                }
                            }
                            PureEval::Value(ConstValue::Str(_s)) if fname == "to_float" => {
                                PureEval::Blocked
                            }
                            PureEval::Value(ConstValue::Str(s)) => {
                                let fmt = args
                                    .iter()
                                    .find(|a| a.name.as_deref() == Some("fmt"))
                                    .and_then(|a| match self.eval_pure(&a.value, env, depth) {
                                        PureEval::Value(ConstValue::Str(f)) => Some(f),
                                        _ => None,
                                    })
                                    .unwrap_or_else(|| {
                                        if is_int {
                                            "rgb24".to_owned()
                                        } else {
                                            "hex".to_owned()
                                        }
                                    });
                                if is_int {
                                    match format_color_int_value(&s, &fmt) {
                                        Some(out) => PureEval::Value(ConstValue::Int(out)),
                                        None => PureEval::Blocked,
                                    }
                                } else {
                                    match format_color_value(&s, &fmt) {
                                        Some(out) => PureEval::Value(ConstValue::Str(out)),
                                        None => PureEval::Blocked,
                                    }
                                }
                            }
                            other => other,
                        };
                    }
                    if let ExprKind::Ident(alias) = &base.kind {
                        if self.aliases.get(alias).map(String::as_str)
                            == Some(MATH_LIBRARY_NAMESPACE)
                        {
                            if let Some(builtin) = math_builtin(fname) {
                                let params: &[&str] = builtin.params;
                                // 位置引数は未指定パラメータへ順に割り当てる (型検査と同規則)。
                                let mut assigned: HashMap<&str, PureEval> = HashMap::new();
                                for a in args {
                                    let target = match &a.name {
                                        Some(n) => {
                                            params.iter().find(|p| **p == n.as_str()).copied()
                                        }
                                        None => params
                                            .iter()
                                            .find(|p| !assigned.contains_key(**p))
                                            .copied(),
                                    };
                                    let Some(p) = target else { continue };
                                    if assigned.contains_key(p) {
                                        continue;
                                    }
                                    let outcome = self.eval_pure(&a.value, env, depth);
                                    match outcome {
                                        PureEval::Failed(_) | PureEval::Blocked => return outcome,
                                        other => {
                                            assigned.insert(p, other);
                                        }
                                    }
                                }
                                let mut values = Vec::new();
                                let mut runtime = false;
                                for p in params {
                                    match assigned.get(p) {
                                        Some(PureEval::Value(v)) => values.push(v.clone()),
                                        _ => runtime = true,
                                    }
                                }
                                if runtime {
                                    return PureEval::Runtime;
                                }
                                return match eval_math_const(&builtin, &values) {
                                    Ok(v) => PureEval::Value(v),
                                    Err(ConstEvalError::UnsupportedOperands) => PureEval::Runtime,
                                    Err(e) => PureEval::Failed(e),
                                };
                            }
                        }
                        if self.aliases.get(alias).map(String::as_str)
                            == Some(STRING_LIBRARY_NAMESPACE)
                        {
                            if let Some(builtin) = string_builtin(fname) {
                                let params: &[&str] = builtin.params;
                                let mut assigned: HashMap<&str, PureEval> = HashMap::new();
                                for a in args {
                                    let target = match &a.name {
                                        Some(n) => {
                                            params.iter().find(|p| **p == n.as_str()).copied()
                                        }
                                        None => params
                                            .iter()
                                            .find(|p| !assigned.contains_key(**p))
                                            .copied(),
                                    };
                                    let Some(p) = target else { continue };
                                    if assigned.contains_key(p) {
                                        continue;
                                    }
                                    let outcome = self.eval_pure(&a.value, env, depth);
                                    match outcome {
                                        PureEval::Failed(_) | PureEval::Blocked => return outcome,
                                        other => {
                                            assigned.insert(p, other);
                                        }
                                    }
                                }
                                let mut values = Vec::new();
                                let mut runtime = false;
                                for p in params {
                                    match assigned.get(p) {
                                        Some(PureEval::Value(v)) => values.push(v.clone()),
                                        _ => match string_param_default(builtin.kind, p) {
                                            Some(def) => values.push(def),
                                            None => runtime = true,
                                        },
                                    }
                                }
                                if runtime {
                                    return PureEval::Runtime;
                                }
                                return match eval_string_const(builtin.kind, &values) {
                                    Some(Ok(v)) => PureEval::Value(v),
                                    Some(Err(ConstEvalError::UnsupportedOperands)) => {
                                        PureEval::Runtime
                                    }
                                    Some(Err(e)) => PureEval::Failed(e),
                                    None => PureEval::Runtime,
                                };
                            }
                        }
                    }
                }
                let mut blocked = false;
                for a in args {
                    match self.eval_pure(&a.value, env, depth) {
                        PureEval::Failed(e) => return PureEval::Failed(e),
                        PureEval::Blocked => blocked = true,
                        _ => {}
                    }
                }
                if blocked {
                    PureEval::Blocked
                } else {
                    PureEval::Runtime
                }
            }
        }
    }

    pub(super) fn eval_pure_user_call(
        &self,
        name: &str,
        args: &[Arg],
        env: &HashMap<String, PureEval>,
        depth: usize,
    ) -> PureEval {
        let Some(decl) = self.decls.get(name) else {
            return PureEval::Runtime;
        };
        let mut callee_env: HashMap<String, PureEval> = HashMap::new();
        for (n, t) in &self.consts {
            if let Some(v) = &t.konst {
                callee_env.insert(n.clone(), PureEval::Value(v.clone()));
            }
        }
        for p in &decl.params {
            let found = args
                .iter()
                .find(|a| a.name.as_deref() == Some(p.name.as_str()));
            let outcome = match found {
                Some(a) => self.eval_pure(&a.value, env, depth),
                None => match &p.default {
                    Some(def) => self.eval_pure(def, &callee_env, depth),
                    None => PureEval::Runtime,
                },
            };
            match outcome {
                PureEval::Failed(_) | PureEval::Blocked => return outcome,
                other => {
                    callee_env.insert(p.name.clone(), other);
                }
            }
        }
        self.eval_block_pure(&decl.body, &mut callee_env, depth + 1)
    }

    pub(super) fn eval_fstring_pure(
        &self,
        raw: &str,
        env: &HashMap<String, PureEval>,
        depth: usize,
    ) -> PureEval {
        let mut out = String::new();
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            if bytes[i] == b'{' {
                match raw[i + 1..].find('}') {
                    Some(rel) => {
                        let inner = raw[i + 1..i + 1 + rel].trim();
                        match parse_inner_expr(inner) {
                            Some(e) => match self.eval_pure(&e, env, depth) {
                                PureEval::Value(ConstValue::Str(s)) => out.push_str(&s),
                                PureEval::Value(ConstValue::Int(n)) => out.push_str(&n.to_string()),
                                PureEval::Value(ConstValue::Float(f)) => {
                                    out.push_str(&fmt_const_float(f))
                                }
                                PureEval::Value(ConstValue::Bool(b)) => {
                                    out.push_str(if b { "true" } else { "false" })
                                }
                                PureEval::Value(_) => return PureEval::Runtime,
                                PureEval::Runtime => return PureEval::Blocked,
                                other => return other,
                            },
                            None => return PureEval::Runtime,
                        }
                        i = i + 1 + rel + 1;
                    }
                    None => return PureEval::Runtime,
                }
            } else {
                let next = raw[i..].find('{').map(|p| i + p).unwrap_or(raw.len());
                out.push_str(&raw[i..next]);
                i = next;
            }
        }
        PureEval::Value(ConstValue::Str(out))
    }
}

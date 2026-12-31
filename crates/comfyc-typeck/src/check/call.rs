//! 呼び出し全般・型変換呼び出し・ユーザー宣言呼び出し。

use super::*;

impl<'a> Checker<'a> {
    // ---- 呼び出し ----

    pub(super) fn check_call(
        &mut self,
        whole: &Expr,
        callee: &Expr,
        args: &[Arg],
        env: &mut Env,
    ) -> Typed {
        match &callee.kind {
            ExprKind::Ident(name) if name == "fixed" || name == "increment" => {
                // 組込み seed 構築子: 引数はちょうど 1 個のコンパイル時整数 (仕様 §5.4)。
                if args.len() != 1 {
                    self.diag(
                        "CCP0314",
                        whole.span,
                        format!("`{name}(...)` requires exactly one argument"),
                    );
                }
                for a in args {
                    let t = self.check_expr(&a.value, env);
                    if a.name.is_some() {
                        self.diag(
                            "CCP0106",
                            a.value.span,
                            format!("`{name}` takes a positional argument (e.g. `{name}(42)`)"),
                        );
                    }
                    if !matches!(t.konst, Some(ConstValue::Int(_))) {
                        self.diag(
                            "CCP0314",
                            a.value.span,
                            format!("`{name}(...)` requires a compile-time integer"),
                        );
                    }
                }
                Typed::new(Ty::Seed)
            }
            ExprKind::Ident(name) if name == "include_str" => {
                // プロジェクトローダ (`comfyc-project`) がファイル読み込み時に
                // 文字列リテラルへ置き換えるため、単一ファイル解析では解決できない。
                self.diag(
                    "CCP0204",
                    whole.span,
                    "`include_str(...)` cannot be resolved in single-file mode: open the `.chanpuru` file as part of a project (on disk) so the included file can be read"
                        .to_owned(),
                );
                for a in args {
                    self.check_expr(&a.value, env);
                }
                Typed::constant(Ty::Str, ConstValue::Str(String::new()))
            }
            ExprKind::Ident(name) => {
                // 再帰閉路は宣言単位で CCP0208 を出す (check_file の閉路検出)。
                if self.sigs.contains_key(name) {
                    return self.check_user_call(name, args, whole.span, env);
                }
                if self.schema.get(name).is_some() {
                    // ノード呼び出しは `alias.Class` 修飾形のみ (仕様 §6.1)。
                    self.diag(
                        "CCP0203",
                        callee.span,
                        format!(
                            "node class `{name}` must be qualified (e.g. `n.{name}` with a `use` alias)"
                        ),
                    );
                    return self.check_node_call(name, args, whole.span, env);
                }
                if env.lookup(name).is_some() {
                    self.diag("CCP0301", callee.span, format!("`{name}` is not callable"));
                } else {
                    let mut cands: Vec<&str> =
                        self.schema.nodes.keys().map(String::as_str).collect();
                    cands.extend(self.sigs.keys().map(String::as_str));
                    self.diag(
                        "CCP0202",
                        callee.span,
                        format!(
                            "undefined node class or function `{name}`{}",
                            suggestion_suffix(name, &cands)
                        ),
                    );
                }
                for a in args {
                    self.check_expr(&a.value, env);
                }
                Typed::unknown()
            }
            ExprKind::Field {
                base, name: class, ..
            } => {
                // `comfy.nodes.<Class>(...)` の完全修飾呼び出し (issue #12)。
                // `use comfy.nodes as n;` のエイリアス経由だけでなく、組み込み
                // 名前空間の完全パスからもノードクラスを参照できるようにする。
                if let Some(class) = builtin_node_class_of(callee) {
                    return self.check_node_call(class, args, whole.span, env);
                }
                // 色値の `.to_str(fmt = ...)` / `.to_int(fmt = ...)` は出力形式を
                // chanpuru 側で決める唯一の変換点。形式名は定数文字列でなければならない。
                // 数値・seed には引数なしの `.to_int()` / `.to_float()` / `.to_str()`
                // 変換メソッドもある (check_conversion_call 参照)。
                if class == "to_str" || class == "to_int" || class == "to_float" {
                    let is_int = class == "to_int";
                    let bt = self.check_expr(base, env);
                    let is_color = matches!(bt.ty.unraw(), Ty::Color);
                    if !is_color {
                        let recv = bt.ty.unraw().clone();
                        let convertible = matches!(
                            recv,
                            Ty::Int
                                | Ty::RefinedInt { .. }
                                | Ty::Float
                                | Ty::RefinedFloat { .. }
                                | Ty::Seed
                        );
                        if convertible {
                            return self.check_conversion_call(class, args, &bt, base.span, env);
                        }
                        self.diag(
                            "CCP0313",
                            callee.span,
                            format!("`{}` has no method `{class}`", bt.ty),
                        );
                        for a in args {
                            self.check_expr(&a.value, env);
                        }
                        return Typed::unknown();
                    }
                    if class == "to_float" {
                        self.diag(
                            "CCP0313",
                            callee.span,
                            format!("`{}` has no method `to_float`", bt.ty),
                        );
                        for a in args {
                            self.check_expr(&a.value, env);
                        }
                        return Typed::unknown();
                    }
                    let mut fmt: &str = if is_int { "rgb24" } else { "hex" };
                    let mut fmt_ok = true;
                    let mut seen_fmt = false;
                    for a in args {
                        match a.name.as_deref() {
                            Some("fmt") => {
                                if seen_fmt {
                                    self.diag(
                                        "CCP0305",
                                        a.value.span,
                                        "duplicate argument `fmt`".to_owned(),
                                    );
                                    continue;
                                }
                                seen_fmt = true;
                                let at = self.check_expr(&a.value, env);
                                let valid = match &at.konst {
                                    Some(ConstValue::Str(s)) => {
                                        if is_int {
                                            COLOR_INT_FORMATS.contains(&s.as_str())
                                        } else {
                                            COLOR_FORMATS.contains(&s.as_str())
                                        }
                                    }
                                    _ => false,
                                };
                                match (&at.konst, valid) {
                                    (Some(ConstValue::Str(s)), true) => {
                                        fmt = match s.as_str() {
                                            "hex" => "hex",
                                            "hex_alpha" => "hex_alpha",
                                            "0x" => "0x",
                                            "0x_alpha" => "0x_alpha",
                                            "rgb" => "rgb",
                                            "rgba" => "rgba",
                                            "hsv" => "hsv",
                                            "hsva" => "hsva",
                                            "rgb24" => "rgb24",
                                            "rgba32" => "rgba32",
                                            _ => "argb32",
                                        };
                                    }
                                    _ => {
                                        fmt_ok = false;
                                        self.diag(
                                            "CCP0317",
                                            a.value.span,
                                            format!(
                                                "color format must be a constant one of {}",
                                                if is_int {
                                                    COLOR_INT_FORMATS.join(", ")
                                                } else {
                                                    COLOR_FORMATS.join(", ")
                                                }
                                            ),
                                        )
                                    }
                                }
                            }
                            Some(other) => {
                                fmt_ok = false;
                                self.diag(
                                    "CCP0317",
                                    a.value.span,
                                    format!("`{class}` has no argument `{other}` (only `fmt`)"),
                                )
                            }
                            None => {
                                fmt_ok = false;
                                self.diag(
                                    "CCP0106",
                                    a.value.span,
                                    format!("`{class}` arguments must be named (`fmt = \"...\"`)"),
                                )
                            }
                        }
                    }
                    // color param の形式記録と競合検査 (低下層 CCP0317 と一致させ、
                    // `check` 時点で落とせるようにする)。
                    if fmt_ok {
                        if let ExprKind::Ident(bname) = &base.kind {
                            let root = self.color_aliases.get(bname).cloned().or_else(|| {
                                self.color_params.contains(bname).then(|| bname.clone())
                            });
                            if let Some(root) = root {
                                let stored = if is_int {
                                    format!("int:{fmt}")
                                } else {
                                    fmt.to_owned()
                                };
                                match self.color_formats.get(&root) {
                                    Some(existing) if *existing != stored => {
                                        let existing = existing.clone();
                                        self.diag(
                                            "CCP0317",
                                            whole.span,
                                            format!(
                                                "color parameter `{root}` used with conflicting formats `{existing}` and `{stored}`"
                                            ),
                                        )
                                    }
                                    Some(_) => {}
                                    None => {
                                        self.color_formats.insert(root, stored);
                                    }
                                }
                            }
                        }
                    }
                    let konst = match &bt.konst {
                        Some(ConstValue::Str(s)) => {
                            if is_int {
                                format_color_int_value(s, fmt).map(ConstValue::Int)
                            } else {
                                format_color_value(s, fmt).map(ConstValue::Str)
                            }
                        }
                        _ => None,
                    };
                    return Typed {
                        ty: if is_int { Ty::Int } else { Ty::Str },
                        konst,
                    };
                }
                // `.get()` は存在しない (恒等ラッパーは v2 で廃止。値はそのまま使う)。
                if class == "get" {
                    let bt = self.check_expr(base, env);
                    for a in args {
                        self.check_expr(&a.value, env);
                    }
                    self.diag(
                        "CCP0313",
                        callee.span,
                        format!("`{}` has no method `get`", bt.ty),
                    );
                    return Typed::unknown();
                }
                if let ExprKind::Ident(alias) = &base.kind {
                    if env.lookup(alias).is_some() {
                        self.check_expr(callee, env);
                        self.diag("CCP0301", callee.span, "value is not callable".to_owned());
                        for a in args {
                            self.check_expr(&a.value, env);
                        }
                        return Typed::unknown();
                    }
                    if !self.aliases.contains_key(alias) {
                        let cands: Vec<&str> = self.aliases.keys().map(String::as_str).collect();
                        self.diag(
                            "CCP0203",
                            base.span,
                            format!(
                                "undefined namespace `{alias}`{} (add a `use` declaration)",
                                suggestion_suffix(alias, &cands)
                            ),
                        );
                    }
                    if self.aliases.get(alias).map(String::as_str) == Some(MATH_LIBRARY_NAMESPACE) {
                        return self.check_math_call(class, args, whole.span, env);
                    }
                    if self.aliases.get(alias).map(String::as_str) == Some(STRING_LIBRARY_NAMESPACE)
                    {
                        return self.check_string_call(class, args, whole.span, env);
                    }
                    // `comfy.*` でない名前空間はユーザー モジュール。単一ファイル
                    // モード (LSP / Web の単一バッファ) では読み込めないため、
                    // ファイルベースのコンパイルを案内する (仕様 §11)。
                    // CLI の複数ファイルコンパイルではモジュール解決時に
                    // 書き換え済みのため、この分岐には来ない。
                    if let Some(path) = self.aliases.get(alias) {
                        if path.as_str() != "comfy" && !path.starts_with("comfy.") {
                            self.diag(
                                "CCP0204",
                                callee.span,
                                format!(
                                    "module `{path}` cannot be loaded in single-file mode: \
                                     compile from files with `comfyc check` / `comfyc compile` \
                                     (multi-file projects are loaded from disk)"
                                ),
                            );
                            for a in args {
                                self.check_expr(&a.value, env);
                            }
                            return Typed::unknown();
                        }
                    }
                    return self.check_node_call(class, args, whole.span, env);
                }
                self.check_expr(callee, env);
                self.diag("CCP0301", callee.span, "value is not callable".to_owned());
                for a in args {
                    self.check_expr(&a.value, env);
                }
                Typed::unknown()
            }
            _ => {
                self.check_expr(callee, env);
                self.diag("CCP0301", callee.span, "value is not callable".to_owned());
                for a in args {
                    self.check_expr(&a.value, env);
                }
                Typed::unknown()
            }
        }
    }

    /// 数値・seed の変換メソッド (`.to_int()` / `.to_float()` / `.to_str()`)。
    /// 定数は折り込む。実行時の int↔float 変換は ComfyMathExpression の
    /// 結果スロット選択として低下する。実行時数値→文字列の変換ノードは
    /// コアに無いため、定数でない `.to_str()` は CCP0314 にする。
    pub(super) fn check_conversion_call(
        &mut self,
        class: &str,
        args: &[Arg],
        bt: &Typed,
        base_span: Span,
        env: &mut Env,
    ) -> Typed {
        for a in args {
            self.check_expr(&a.value, env);
            self.diag(
                "CCP0106",
                a.value.span,
                format!("`{class}` is a zero-argument conversion method"),
            );
        }
        let recv = bt.ty.unraw().clone();
        let is_int_recv = matches!(recv, Ty::Int | Ty::RefinedInt { .. });
        let is_float_recv = matches!(recv, Ty::Float | Ty::RefinedFloat { .. });
        let is_seed_recv = matches!(recv, Ty::Seed);
        match class {
            "to_int" => {
                if is_int_recv {
                    return Typed {
                        ty: Ty::Int,
                        konst: bt.konst.clone(),
                    };
                }
                if is_float_recv {
                    return match &bt.konst {
                        Some(ConstValue::Float(f)) => {
                            if f.is_finite()
                                && *f >= -9223372036854775808.0
                                && *f < 9223372036854775808.0
                            {
                                Typed::constant(Ty::Int, ConstValue::Int(*f as i64))
                            } else {
                                self.diag(
                                    "CCP0316",
                                    base_span,
                                    "float-to-int conversion is out of range".to_owned(),
                                );
                                Typed::new(Ty::Int)
                            }
                        }
                        _ => Typed::new(Ty::Int),
                    };
                }
                // seed -> int (fixed/increment は低下時に定数化される)。
                debug_assert!(is_seed_recv);
                Typed::new(Ty::Int)
            }
            "to_float" => {
                if is_float_recv {
                    return Typed {
                        ty: Ty::Float,
                        konst: bt.konst.clone(),
                    };
                }
                debug_assert!(is_int_recv);
                match &bt.konst {
                    Some(ConstValue::Int(n)) => {
                        Typed::constant(Ty::Float, ConstValue::Float(*n as f64))
                    }
                    _ => Typed::new(Ty::Float),
                }
            }
            _ => {
                // to_str
                debug_assert!(is_int_recv || is_float_recv || is_seed_recv);
                match &bt.konst {
                    Some(ConstValue::Int(n)) => {
                        Typed::constant(Ty::Str, ConstValue::Str(n.to_string()))
                    }
                    Some(ConstValue::Float(f)) => {
                        Typed::constant(Ty::Str, ConstValue::Str(fmt_const_float(*f)))
                    }
                    _ => {
                        self.diag(
                            "CCP0314",
                            base_span,
                            format!(
                                "runtime `{recv}` to string conversion is not supported \
                                 (no string conversion node in ComfyUI core); \
                                 use a compile-time constant"
                            ),
                        );
                        Typed::new(Ty::Str)
                    }
                }
            }
        }
    }

    pub(super) fn check_user_call(
        &mut self,
        name: &str,
        args: &[Arg],
        call_span: Span,
        env: &mut Env,
    ) -> Typed {
        // 呼び出し先が本体で出力ノードを呼ぶなら、呼び出し側の根として数える (仕様 §10)。
        if self.decl_has_output.get(name).copied().unwrap_or(false) {
            self.output_count += 1;
        }
        let sig = self.sigs.get(name).expect("sig exists").clone();
        let param_map: HashMap<&str, (&Ty, bool)> = sig
            .params
            .iter()
            .map(|(n, t, d)| (n.as_str(), (t, *d)))
            .collect();
        let mut seen: HashSet<String> = HashSet::new();
        let mut has_positional = false;
        let mut arg_typed: HashMap<String, Typed> = HashMap::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            let Some(an) = &arg.name else {
                has_positional = true;
                self.diag_positional(arg.value.span);
                continue;
            };
            arg_typed.entry(an.clone()).or_insert_with(|| typed.clone());
            let name_span = arg.name_span.unwrap_or(arg.value.span);
            if !seen.insert(an.clone()) {
                self.diag("CCP0305", name_span, format!("duplicate argument `{an}`"));
                continue;
            }
            match param_map.get(an.as_str()) {
                Some((pty, _)) => self.check_assignable(
                    pty,
                    &typed,
                    arg.value.span,
                    "CCP0302",
                    &format!("argument `{an}` of `{name}`"),
                ),
                None => {
                    let cands: Vec<&str> = param_map.keys().copied().collect();
                    self.diag(
                        "CCP0304",
                        name_span,
                        format!(
                            "`{name}` has no parameter `{an}`{}",
                            suggestion_suffix(an, &cands)
                        ),
                    )
                }
            }
        }
        // 位置引数がある呼び出しでは必須欠落を重ねない (CCP0106 が原因)。
        for (pname, _, has_default) in &sig.params {
            if !has_default && !has_positional && !seen.contains(pname) {
                self.diag(
                    "CCP0303",
                    call_span,
                    format!("missing required argument `{pname}` for `{name}`"),
                );
            }
        }
        // 定数伝播: 本体が純粋な定数式なら、引数の定数性から結果の定数を求める。
        // 定数を要求する位置で実行時にしか決まらない値に当たったら CCP0314、
        // 定数評価そのものが失敗したら CCP0316 を呼び出し側に出す。
        // (ノード呼び出しを含む本体は Runtime となり、従来通り型のみ返す。)
        match self.eval_user_call_const(name, &arg_typed, 0) {
            PureEval::Value(v) => {
                let ty = if sig.ret.is_unknown() {
                    const_ty(&v)
                } else {
                    sig.ret.clone()
                };
                return Typed::constant(ty, v);
            }
            PureEval::Blocked => {
                // fn テンプレート検査中 (引数が抽象パラメータ) は確定診断しない。
                // 具体的な graph からの呼び出しで初めて CCP0314 になる
                // (低下層の診断と一致させる)。
                if self.in_graph() {
                    self.diag(
                        "CCP0314",
                        call_span,
                        format!(
                            "call to `{name}` requires compile-time constant arguments: a \
                             parameter is used in a compile-time-only expression (arithmetic, \
                             range, f-string, or branch) in `{name}`; pass a literal or \
                             let-bound constant, or use a ComfyUI math node (e.g. \
                             `n.ComfyMathExpression`) for runtime values"
                        ),
                    );
                }
            }
            PureEval::Failed(e) => {
                self.diag(
                    "CCP0316",
                    call_span,
                    format!(
                        "constant evaluation in call to `{name}` failed: {}",
                        e.reason()
                    ),
                );
            }
            PureEval::Runtime => {}
        }
        Typed::new(sig.ret)
    }

    /// `fn` 呼び出しの定数評価: 引数の定数性を本体に代入して純粋式として評価する。
    pub(super) fn eval_user_call_const(
        &self,
        name: &str,
        arg_typed: &HashMap<String, Typed>,
        depth: usize,
    ) -> PureEval {
        let Some(decl) = self.decls.get(name) else {
            return PureEval::Runtime;
        };
        let mut env: HashMap<String, PureEval> = HashMap::new();
        // ファイルスコープの `const` は本体から参照できる (パラメータで上書きされる)。
        for (n, t) in &self.consts {
            if let Some(v) = &t.konst {
                env.insert(n.clone(), PureEval::Value(v.clone()));
            }
        }
        for p in &decl.params {
            let outcome = match arg_typed.get(&p.name) {
                Some(t) => match &t.konst {
                    Some(v) => PureEval::Value(v.clone()),
                    None => PureEval::Runtime,
                },
                None => match &p.default {
                    Some(def) => self.eval_pure(def, &env, depth),
                    None => PureEval::Runtime,
                },
            };
            env.insert(p.name.clone(), outcome);
        }
        self.eval_block_pure(&decl.body, &mut env, depth)
    }
}

//! 宣言・属性・型式の検査。

use super::*;

impl<'a> Checker<'a> {
    // ---- 宣言 ----

    /// 現在検査中の宣言が `graph` なら true。
    ///
    /// `fn` 本体はテンプレートとして検査するため、パラメータへの定数要件
    /// (CCP0314) は宣言時点では出さない。具体的な定数性は呼び出し側で
    /// インライン展開時に決まる (呼び出し側の伝播は `check_user_call` 参照)。
    pub(super) fn in_graph(&self) -> bool {
        self.current_kind == DeclKind::Graph
    }

    pub(super) fn check_decl(&mut self, d: &Decl) {
        self.current_decl = d.name.clone();
        self.current_kind = d.kind;
        self.output_count = 0;
        self.param_defaults.clear();
        self.const_param_mode = false;
        self.bool_toggle_defaults.clear();
        self.bool_toggle_missing.clear();
        self.toggle_aliases.clear();
        self.toggle_aliases_missing.clear();
        self.color_params.clear();
        self.color_formats.clear();
        self.color_aliases.clear();
        self.check_attrs(&d.attrs, "decl");
        // `@allow` on decl: 宣言本体全体に抑制を効かせる。
        self.allow_stack.clear();
        self.allow_stack.push(Self::allow_codes(&d.attrs));
        let mut env = Env::new();
        // ファイルスコープの `const` を基底に束縛する (同名のパラメータで
        // シャドーイングできる)。未使用警告は出さない。
        for (n, t) in &self.consts {
            env.bind_current(n, t.clone(), d.name_span, "constant", false, false);
        }
        let mut seen_params: HashSet<String> = HashSet::new();

        for p in &d.params {
            self.check_attrs(&p.attrs, "param");
            self.validate_type_expr(&p.ty);
            let ty = self.resolve_ty(&p.ty);
            if d.kind == DeclKind::Graph && ty_contains_forbidden_param_ty(&ty) {
                self.diag(
                    "CCP0315",
                    p.name_span,
                    format!("parameter `{}` cannot have socket type `{ty}`", p.name),
                );
            }
            self.validate_ui_hint(p, &ty);
            if !seen_params.insert(p.name.clone()) {
                self.diag(
                    "CCP0206",
                    p.name_span,
                    format!("duplicate parameter `{}`", p.name),
                );
            }
            // 既定値式はこのパラメータ自身を参照できない (先行パラメータのみ)。
            let mut default_konst: Option<ConstValue> = None;
            if let Some(def) = &p.default {
                let typed = self.check_expr(def, &mut env);
                default_konst = typed.konst.clone();
                self.check_assignable(
                    &ty,
                    &typed,
                    def.span,
                    "CCP0302",
                    &format!("default value of parameter `{}`", p.name),
                );
                self.validate_ui_default(p, &ty, &typed);
            }
            // bool param は `if` 条件の const context 判定用に記録する (graph のみ)。
            if d.kind == DeclKind::Graph && matches!(ty.unraw(), Ty::Bool) {
                match &default_konst {
                    Some(ConstValue::Bool(b)) => {
                        self.bool_toggle_defaults.insert(p.name.clone(), *b);
                    }
                    _ => {
                        self.bool_toggle_missing.insert(p.name.clone());
                    }
                }
            }
            // color param は出力形式の競合検査用に記録する (graph のみ)。
            if d.kind == DeclKind::Graph && matches!(ty.unraw(), Ty::Color) {
                self.color_params.insert(p.name.clone());
            }
            // issue #40: compile-per-run では全型の graph param が const context
            // (if / for / 定数演算 / f-string / .len) で既定値として評価できる。
            // 既定値は const context でのみ参照し、実行時コンテキストでは
            // `konst: None` のままにして math ノード低下等を壊さない。
            if d.kind == DeclKind::Graph {
                if let Some(k) = &default_konst {
                    self.param_defaults.insert(p.name.clone(), k.clone());
                } else {
                    self.param_defaults.remove(&p.name);
                }
            }
            env.bind_current(
                &p.name,
                Typed::new(ty.clone()),
                p.name_span,
                if d.kind == DeclKind::Graph {
                    "graph parameter"
                } else {
                    "parameter"
                },
                true,
                false,
            );
        }

        let trailing = self.check_block(&d.body, &mut env);
        // 宣言スコープに残った束縛の未使用警告 (CCP0403)。
        let remaining = env.finish();
        self.warn_unused_bindings(remaining);

        if d.kind == DeclKind::Graph && self.output_count == 0 {
            // 戻り値が IMAGE/AUDIO (またはその list) でシンク用 Preview ノードが
            // スキーマにある場合は、低下時に自動でシンクを合成するため診断しない
            // (SaveImage の冗長呼び出しを不要にする)。
            fn sinkable_ty(ty: &Ty, schema: &SchemaSet) -> bool {
                match ty.unraw() {
                    Ty::Socket(name) if name == "IMAGE" => schema.get("PreviewImage").is_some(),
                    Ty::Socket(name) if name == "AUDIO" => schema.get("PreviewAudio").is_some(),
                    Ty::List(inner) => sinkable_ty(inner, schema),
                    Ty::Tuple(elems) => elems.iter().any(|t| sinkable_ty(t, schema)),
                    Ty::Record(fields) => fields.iter().any(|(_, t)| sinkable_ty(t, schema)),
                    _ => false,
                }
            }
            /// 戻り値がノード出力 (ソケット型) を含むか (`@subgraph` の露出判定用)。
            fn socketish_ty(ty: &Ty) -> bool {
                match ty.unraw() {
                    Ty::Socket(_) => true,
                    Ty::List(inner) => socketish_ty(inner),
                    Ty::Tuple(elems) => elems.iter().any(socketish_ty),
                    Ty::Record(fields) => fields.iter().any(|(_, t)| socketish_ty(t)),
                    _ => false,
                }
            }
            let auto_sink = match &trailing {
                Some((typed, _)) => sinkable_ty(&typed.ty, self.schema),
                None => false,
            };
            // `@subgraph` 宣言 (issue #33): Run 完結形を要求せず、戻り値が
            // ノード出力 (ソケット型) なら workflow の出力として露出するため
            // 診断しない。定数のみの戻り値では露出するものが無いため対象外。
            let subgraph = d.attrs.iter().any(|a| a.name == "subgraph");
            let exposes_return =
                subgraph && matches!(&trailing, Some((typed, _)) if socketish_ty(&typed.ty));
            if !auto_sink && !exposes_return {
                self.diag(
                    "CCP0401",
                    d.name_span,
                    format!(
                        "graph `{}` has no output node call (e.g. SaveImage) — call a sink node, \
                         return an IMAGE/AUDIO value (auto-previewed), or mark it `@subgraph` to \
                         expose the return value as a workflow output",
                        d.name
                    ),
                );
            }
        }

        if let Some(rt) = &d.ret_ty {
            self.validate_type_expr(rt);
            let expected = self.resolve_ty(rt);
            match &trailing {
                Some((typed, span)) => {
                    self.check_assignable(&expected, typed, *span, "CCP0310", "return value")
                }
                None => self.diag(
                    "CCP0310",
                    d.name_span,
                    "missing trailing expression for the declared return type".to_owned(),
                ),
            }
        }
        self.allow_stack.pop();
    }

    /// 属性の対象位置検証 (仕様 language §8 のレジストリ)。未知・誤配置は CCP0209。
    pub(super) fn check_attrs(&mut self, attrs: &[Attr], target: &str) {
        for a in attrs {
            let ok = match target {
                // `@subgraph` は graph 宣言のみ (fn / const は CCP0209)。
                "decl" => match a.name.as_str() {
                    "allow" => true,
                    "subgraph" => self.current_kind == DeclKind::Graph,
                    _ => false,
                },
                "const" => a.name == "allow",
                "enum" => a.name == "allow",
                "stmt" => {
                    matches!(
                        a.name.as_str(),
                        "bypass" | "mute" | "no_cse" | "limit" | "allow"
                    )
                }
                "param" => a.name == "ui",
                _ => false,
            };
            if !ok {
                self.diag(
                    "CCP0209",
                    a.name_span,
                    format!("unknown or misplaced attribute `@{}` on {target}", a.name),
                );
                continue;
            }
            self.check_attr_args(a);
        }
    }

    /// 属性の引数検証 (`@ui` は CCP0317 側で検証するため対象外)。
    pub(super) fn check_attr_args(&mut self, a: &Attr) {
        match a.name.as_str() {
            "bypass" | "mute" => {
                let ok = a.args.len() == 1 && matches!(&a.args[0].name, Some(n) if n == "if");
                if !ok {
                    self.diag(
                        "CCP0209",
                        a.name_span,
                        format!("`@{}` requires exactly one argument `if = ...`", a.name),
                    );
                }
            }
            "no_cse" => {
                if !a.args.is_empty() {
                    self.diag(
                        "CCP0209",
                        a.name_span,
                        "`@no_cse` takes no arguments".to_owned(),
                    );
                }
            }
            "subgraph" => {
                if !a.args.is_empty() {
                    self.diag(
                        "CCP0209",
                        a.name_span,
                        "`@subgraph` takes no arguments".to_owned(),
                    );
                }
            }
            "limit" => {
                let ok = a.args.len() == 1
                    && matches!(&a.args[0].name, Some(n) if n == "unroll")
                    && int_literal_value(&a.args[0].value).is_some_and(|n| n >= 0);
                if !ok {
                    self.diag(
                        "CCP0209",
                        a.name_span,
                        "`@limit` requires one non-negative integer argument `unroll = N`"
                            .to_owned(),
                    );
                }
            }
            "allow" => {
                // `@allow(CCP0508, CCP0601)` 形式: 位置引数の診断コードのみ。
                let ok = !a.args.is_empty()
                    && a.args.iter().all(|arg| {
                        arg.name.is_none()
                            && match &arg.value.kind {
                                ExprKind::Ident(s) => is_diag_code(s),
                                ExprKind::Str(s) => is_diag_code(s),
                                _ => false,
                            }
                    });
                if !ok {
                    self.diag(
                        "CCP0209",
                        a.name_span,
                        "`@allow` requires one or more diagnostic codes (e.g. `@allow(CCP0508)`)"
                            .to_owned(),
                    );
                }
            }
            _ => {}
        }
    }

    /// `@allow` が列挙する診断コード一覧 (形式検証は check_attr_args 側)。
    pub(super) fn allow_codes(attrs: &[Attr]) -> Vec<String> {
        let mut codes = Vec::new();
        for a in attrs {
            if a.name != "allow" {
                continue;
            }
            for arg in &a.args {
                let code = match &arg.value.kind {
                    ExprKind::Ident(s) => Some(s.clone()),
                    ExprKind::Str(s) => Some(s.clone()),
                    _ => None,
                };
                if let Some(c) = code {
                    if is_diag_code(&c) {
                        codes.push(c);
                    }
                }
            }
        }
        codes
    }

    /// `for` 文の展開上限 (`@limit(unroll = N)`、上限は 256 に丸める)。
    pub(super) fn for_limit(&self, attrs: &[Attr]) -> usize {
        for a in attrs {
            if a.name == "limit" {
                if let Some(arg) = a.args.iter().find(|x| x.name.as_deref() == Some("unroll")) {
                    if let Some(n) = int_literal_value(&arg.value) {
                        if n >= 0 {
                            return (n as usize).min(UNROLL_LIMIT);
                        }
                    }
                }
            }
        }
        UNROLL_LIMIT
    }
}

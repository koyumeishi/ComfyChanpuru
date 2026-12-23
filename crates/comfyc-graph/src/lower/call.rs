//! 呼び出し式の評価 (組み込みメソッド・ライブラリ・ノード) と色変換。

use super::*;

/// `comfy.nodes.<Class>` の完全修飾 callee から `<Class>` を取り出す (issue #12)。
fn builtin_node_class_of(callee: &Expr) -> Option<&str> {
    let ExprKind::Field {
        base, name: class, ..
    } = &callee.kind
    else {
        return None;
    };
    let ExprKind::Field {
        base: root,
        name: segment,
        ..
    } = &base.kind
    else {
        return None;
    };
    let ExprKind::Ident(root_name) = &root.kind else {
        return None;
    };
    (root_name == "comfy" && segment == "nodes").then_some(class.as_str())
}

impl Builder<'_> {
    pub(super) fn eval_call(
        &mut self,
        whole: &Expr,
        callee: &Expr,
        args: &[Arg],
        env: &mut Env,
        attrs: Option<&[Attr]>,
    ) -> Value {
        match &callee.kind {
            ExprKind::Ident(name) if name == "fixed" || name == "increment" => {
                let first = args.first().map(|a| self.eval_expr(&a.value, env, None));
                match first {
                    Some(Value::Const(ConstValue::Int(n))) => {
                        if name == "fixed" {
                            Value::Seed(SeedKind::Fixed(n))
                        } else {
                            Value::Seed(SeedKind::Increment { from: n })
                        }
                    }
                    Some(Value::Param(i)) | Some(Value::SeedParam(i)) => {
                        let _ = i;
                        Value::Seed(SeedKind::Fixed(0))
                    }
                    _ => {
                        self.diag(
                            "CCP0314",
                            whole.span,
                            format!("`{name}` expects a compile-time integer"),
                        );
                        Value::Seed(SeedKind::Fixed(0))
                    }
                }
            }
            ExprKind::Ident(name) => {
                if let Some(decl) = self.decls.get(name).copied() {
                    return self.eval_user_call(decl, args, whole.span, env);
                }
                if self.schema.get(name).is_some() {
                    return self.emit_node_call(name, args, whole.span, env, attrs);
                }
                self.diag(
                    "CCP0202",
                    callee.span,
                    format!("undefined node class or function `{name}`"),
                );
                for a in args {
                    self.eval_expr(&a.value, env, None);
                }
                Value::Unit
            }
            ExprKind::Field {
                base, name: class, ..
            } => {
                // `comfy.nodes.<Class>(...)` の完全修飾呼び出し (issue #12)。
                // typeck と同じく、エイリアスなしで組み込み名前空間の完全パスを使えるようにする。
                if let Some(class) = builtin_node_class_of(callee) {
                    return self.emit_node_call(class, args, whole.span, env, attrs);
                }
                // 数値の `.to_float()`: 定数は折り込み、実行時は math ノードの FLOAT スロット。
                if class == "to_float" {
                    let base_val = self.eval_expr(base, env, None);
                    for a in args {
                        self.eval_expr(&a.value, env, None);
                    }
                    return match base_val {
                        Value::Const(ConstValue::Int(n)) => {
                            Value::Const(ConstValue::Float(n as f64))
                        }
                        Value::Const(ConstValue::Float(f)) => Value::Const(ConstValue::Float(f)),
                        v => {
                            let k = self.operand_prim_kind(&v);
                            if matches!(k, Some("int") | Some("float")) {
                                self.emit_math_expr_slot(
                                    "a",
                                    &[v],
                                    whole.span,
                                    "`to_float()`",
                                    attrs,
                                    Some(0),
                                    false,
                                    None,
                                )
                            } else {
                                self.diag(
                                    "CCP0313",
                                    callee.span,
                                    "only numeric values have a `to_float` method".to_owned(),
                                );
                                Value::Unit
                            }
                        }
                    };
                }
                // color 値の `.to_str(fmt = ...)` は出力形式を chanpuru 側で決める
                // 唯一の変換点 (widget 側で自動変換はしない。08 §6)。
                // 数値の `.to_str()` は定数のみ折り込む (下部アーム)。
                if class == "to_str" {
                    let base_val = self.eval_expr(base, env, None);
                    let fmt = self.color_fmt_arg(args, env, whole.span, "to_str", "hex");
                    return match base_val {
                        Value::Const(ConstValue::Str(s)) => {
                            match crate::format_color_value(&s, &fmt) {
                                Some(out) => Value::Const(ConstValue::Str(out)),
                                None => {
                                    self.diag(
                                        "CCP0317",
                                        whole.span,
                                        format!("invalid color value or format `{fmt}`"),
                                    );
                                    Value::Const(ConstValue::Str(String::new()))
                                }
                            }
                        }
                        Value::ColorParam { index, .. } => {
                            self.record_color_format(index, &fmt, whole.span);
                            Value::ColorParam {
                                index,
                                format: Some(fmt),
                            }
                        }
                        Value::Param(index)
                            if self
                                .params
                                .get(index as usize)
                                .is_some_and(|p| p.ty == "color") =>
                        {
                            self.record_color_format(index, &fmt, whole.span);
                            Value::ColorParam {
                                index,
                                format: Some(fmt),
                            }
                        }
                        Value::Const(ConstValue::Int(n)) => {
                            Value::Const(ConstValue::Str(n.to_string()))
                        }
                        Value::Const(ConstValue::Float(f)) => {
                            Value::Const(ConstValue::Str(fmt_float(f)))
                        }
                        _ => {
                            self.diag(
                                "CCP0314",
                                whole.span,
                                "runtime numeric to string conversion is not supported \
                                 (no string conversion node in ComfyUI core); \
                                 use a compile-time constant"
                                    .to_owned(),
                            );
                            Value::Unit
                        }
                    };
                }
                // color 値の `.to_int(fmt = ...)` は整数 (24bit RGB / 32bit) として出力する変換点。
                if class == "to_int" {
                    let base_val = self.eval_expr(base, env, None);
                    let fmt = self.color_fmt_arg(args, env, whole.span, "to_int", "rgb24");
                    let stored = format!("int:{fmt}");
                    return match base_val {
                        Value::Const(ConstValue::Str(s)) => {
                            match crate::format_color_int_value(&s, &fmt) {
                                Some(out) => Value::Const(ConstValue::Int(out)),
                                None => {
                                    self.diag(
                                        "CCP0317",
                                        whole.span,
                                        format!("invalid color value or format `{fmt}`"),
                                    );
                                    Value::Const(ConstValue::Int(0))
                                }
                            }
                        }
                        Value::ColorParam { index, .. } => {
                            self.record_color_format(index, &stored, whole.span);
                            Value::ColorParam {
                                index,
                                format: Some(stored),
                            }
                        }
                        Value::Param(index)
                            if self
                                .params
                                .get(index as usize)
                                .is_some_and(|p| p.ty == "color") =>
                        {
                            self.record_color_format(index, &stored, whole.span);
                            Value::ColorParam {
                                index,
                                format: Some(stored),
                            }
                        }
                        Value::Const(ConstValue::Int(n)) => Value::Const(ConstValue::Int(n)),
                        Value::Const(ConstValue::Float(f)) => {
                            if f.is_finite()
                                && f >= -9223372036854775808.0
                                && f < 9223372036854775808.0
                            {
                                Value::Const(ConstValue::Int(f as i64))
                            } else {
                                self.diag(
                                    "CCP0316",
                                    whole.span,
                                    "float-to-int conversion is out of range".to_owned(),
                                );
                                Value::Const(ConstValue::Int(0))
                            }
                        }
                        Value::Seed(SeedKind::Fixed(n)) => Value::Const(ConstValue::Int(n)),
                        Value::Seed(SeedKind::Increment { from }) => {
                            Value::Const(ConstValue::Int(from))
                        }
                        Value::Seed(SeedKind::Random) => {
                            self.diag(
                                "CCP0314",
                                whole.span,
                                "`random` seed has no compile-time integer for `.to_int()`"
                                    .to_owned(),
                            );
                            Value::Const(ConstValue::Int(0))
                        }
                        v @ Value::SeedParam(_) => self.emit_math_expr_slot(
                            "a",
                            &[v],
                            whole.span,
                            "`seed.to_int()`",
                            attrs,
                            Some(1),
                            true,
                            None,
                        ),
                        v => {
                            let k = self.operand_prim_kind(&v);
                            if matches!(k, Some("int") | Some("float")) {
                                self.emit_math_expr_slot(
                                    "a",
                                    &[v],
                                    whole.span,
                                    "`to_int()`",
                                    attrs,
                                    Some(1),
                                    false,
                                    None,
                                )
                            } else {
                                self.diag(
                                    "CCP0313",
                                    callee.span,
                                    "only color, numeric and seed values have a `to_int` method"
                                        .to_owned(),
                                );
                                Value::Unit
                            }
                        }
                    };
                }
                if let ExprKind::Ident(alias) = &base.kind {
                    if env.lookup(alias).is_none() {
                        if self.aliases.get(alias).map(String::as_str)
                            == Some(crate::MATH_LIBRARY_NAMESPACE)
                            && crate::math_builtin(class).is_some()
                        {
                            return self.eval_math_call(class, args, whole.span, env, attrs);
                        }
                        if self.aliases.get(alias).map(String::as_str)
                            == Some(crate::STRING_LIBRARY_NAMESPACE)
                            && crate::string_builtin(class).is_some()
                        {
                            return self.eval_string_call(class, args, whole.span, env, attrs);
                        }
                        // ユーザー モジュールはファイルベースのコンパイルでのみ
                        // 解決される (単一ファイル低下では CCP0204)。
                        if let Some(path) = self.aliases.get(alias) {
                            if path.as_str() != "comfy" && !path.starts_with("comfy.") {
                                self.diag(
                                    "CCP0204",
                                    callee.span,
                                    format!(
                                        "module `{path}` cannot be loaded in single-file mode: \
                                         compile from files with `comfyc check` / `comfyc compile`"
                                    ),
                                );
                                for a in args {
                                    self.eval_expr(&a.value, env, None);
                                }
                                return Value::Unit;
                            }
                        }
                        return self.emit_node_call(class, args, whole.span, env, attrs);
                    }
                }
                self.diag("CCP0301", callee.span, "value is not callable".to_owned());
                for a in args {
                    self.eval_expr(&a.value, env, None);
                }
                Value::Unit
            }
            _ => {
                self.diag("CCP0301", callee.span, "value is not callable".to_owned());
                for a in args {
                    self.eval_expr(&a.value, env, None);
                }
                Value::Unit
            }
        }
    }

    /// `.to_str(fmt = "...")` / `.to_int(fmt = "...")` の fmt 引数を定数文字列として取り出す。
    /// 省略時は `default`。位置引数・未知の引数名・非定数は CCP0317。
    fn color_fmt_arg(
        &mut self,
        args: &[Arg],
        env: &mut Env,
        span: Span,
        method: &str,
        default: &str,
    ) -> String {
        let mut fmt = default.to_owned();
        for a in args {
            match a.name.as_deref() {
                Some("fmt") => match self.eval_expr(&a.value, env, None) {
                    Value::Const(ConstValue::Str(s)) => fmt = s,
                    _ => self.diag(
                        "CCP0317",
                        a.value.span,
                        format!("`{method}(fmt = ...)` requires a constant string format"),
                    ),
                },
                Some(other) => {
                    self.diag(
                        "CCP0317",
                        a.value.span,
                        format!("`{method}` has no argument `{other}` (only `fmt`)"),
                    );
                }
                None => {
                    self.diag(
                        "CCP0317",
                        a.value.span,
                        format!("`{method}` arguments must be named (`fmt = \"...\"`)"),
                    );
                }
            }
        }
        let _ = span;
        fmt
    }

    /// color param の出力形式を記録する。複数の使用箇所で食い違う場合は CCP0317。
    /// 整数出力は `int:` 接頭辞付き (`int:rgb24` 等) で記録する。
    fn record_color_format(&mut self, index: u32, fmt: &str, span: Span) {
        let valid = if let Some(rest) = fmt.strip_prefix("int:") {
            crate::COLOR_INT_FORMATS.contains(&rest)
        } else {
            crate::COLOR_FORMATS.contains(&fmt)
        };
        if !valid {
            self.diag(
                "CCP0317",
                span,
                format!(
                    "unknown color format `{fmt}` (expected one of {} or int:{})",
                    crate::COLOR_FORMATS.join(", "),
                    crate::COLOR_INT_FORMATS.join(", int:")
                ),
            );
            return;
        }
        let conflict = match self.params.get(index as usize) {
            Some(p) => match &p.format {
                Some(existing) if existing != fmt => Some((p.name.clone(), existing.clone())),
                _ => None,
            },
            None => None,
        };
        if let Some((name, existing)) = conflict {
            self.diag(
                "CCP0317",
                span,
                format!(
                    "color parameter `{name}` used with conflicting formats `{existing}` and `{fmt}`"
                ),
            );
            return;
        }
        if let Some(p) = self.params.get_mut(index as usize) {
            if p.format.is_none() {
                p.format = Some(fmt.to_owned());
            }
        }
    }
}

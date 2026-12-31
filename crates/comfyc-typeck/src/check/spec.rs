//! スキーマの入力仕様 (ソケット / widget) との照合。

use super::*;

impl<'a> Checker<'a> {
    pub(super) fn check_arg_against_spec(
        &mut self,
        class: &str,
        spec: &InputSpec,
        typed: &Typed,
        span: Span,
        expandable: bool,
    ) {
        match &spec.kind {
            InputKind::Socket { ty } => self.check_socket(class, &spec.name, ty, typed, span),
            InputKind::Widget { ty, spec: wspec } => {
                self.check_widget(class, &spec.name, ty, wspec, typed, span, expandable)
            }
            InputKind::Hidden => {}
        }
    }

    pub(super) fn check_socket(
        &mut self,
        class: &str,
        input_name: &str,
        expected_raw: &str,
        typed: &Typed,
        span: Span,
    ) {
        let expected = socket_ty(expected_raw);
        let actual = typed.ty.unraw().clone();
        if actual.is_unknown() || expected.is_unknown() {
            return;
        }
        if matches!(expected, Ty::Any) {
            // MATCHTYPE テンプレート由来の `*` (ComfySwitchNode 等) は
            // 設計上あらゆる型を受けるため警告しない。
            let is_matchtype_any = self.schema.get(class).is_some_and(|ns| {
                ns.matchtype_outputs
                    .iter()
                    .any(|(_, names)| names.iter().any(|n| n == input_name))
            });
            if !is_matchtype_any {
                self.warn(
                    "CCP0601",
                    span,
                    format!("connecting to `*` input `{input_name}` of `{class}` (runtime failure possible)"),
                );
            }
            return;
        }
        // forceInput のプリミティブソケット (INT/FLOAT/STRING/BOOLEAN):
        // 実行時のプリミティブ値なら受け付ける。リテラル定数は従来通り警告。
        if matches!(expected, Ty::Int | Ty::Float | Ty::Str | Ty::Bool) {
            let ok = match (&expected, &actual) {
                (Ty::Int, Ty::Int | Ty::RefinedInt { .. } | Ty::Seed) => true,
                (
                    Ty::Float,
                    Ty::Int | Ty::Float | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. },
                ) => true,
                (Ty::Str, Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. } | Ty::RemoteStr) => {
                    true
                }
                (Ty::Bool, Ty::Bool) => true,
                _ => false,
            };
            if ok && typed.konst.is_none() {
                return;
            }
            if ok {
                self.warn(
                    "CCP0606",
                    span,
                    format!(
                        "cannot pass a literal to socket-only input `{input_name}` of `{class}` (api format cannot express this)"
                    ),
                );
                return;
            }
            self.diag(
                "CCP0302",
                span,
                format!(
                    "type mismatch for `{class}.{input_name}`: expected `{expected}`, found `{}`",
                    typed.ty
                ),
            );
            return;
        }
        let exp_name = match &expected {
            Ty::Socket(s) => Some(s.clone()),
            _ => None,
        };
        match &actual {
            Ty::Socket(s) if exp_name.as_deref() == Some(s.as_str()) => {}
            // multi-type ソケット (`IMAGE,MASK` 等) への単一型の接続。
            Ty::Socket(s)
                if exp_name.as_ref().is_some_and(|e| {
                    e.contains(',')
                        && e.split(',')
                            .map(str::trim)
                            .any(|p| p.eq_ignore_ascii_case(s))
                }) => {}
            Ty::Any => {
                self.warn(
                    "CCP0601",
                    span,
                    format!("connecting `any` to `{class}.{input_name}`"),
                );
            }
            _ => {
                if let Some(k) = &typed.konst {
                    if matches!(
                        k,
                        ConstValue::Int(_)
                            | ConstValue::Float(_)
                            | ConstValue::Str(_)
                            | ConstValue::Bool(_)
                    ) {
                        self.warn(
                            "CCP0606",
                            span,
                            format!(
                                "cannot pass a literal to socket-only input `{input_name}` of `{class}` (api format cannot express this)"
                            ),
                        );
                        return;
                    }
                }
                self.diag(
                    "CCP0302",
                    span,
                    format!(
                        "type mismatch for `{class}.{input_name}`: expected `{expected}`, found `{}`",
                        typed.ty
                    ),
                );
            }
        }
    }

    pub(super) fn check_widget(
        &mut self,
        class: &str,
        input_name: &str,
        expected: &SchemaTypeRef,
        wspec: &WidgetSpec,
        typed: &Typed,
        span: Span,
        expandable: bool,
    ) {
        let raw = typed.ty.is_raw_like();
        let actual = typed.ty.unraw().clone();
        if actual.is_unknown() {
            return;
        }
        let ctx = format!("`{class}.{input_name}`");

        // `COMFY_AUTOGROW_V3`: list<要素型> として検査する。
        // 定数リストなら長さ (min..=max) と各要素の型を検査する。
        if let Some(tpl) = &wspec.autogrow {
            let expected_elem = socket_ty(&tpl.element_ty);
            // 要素型の適合: PRIM 型の場合の射影。ソケット型は Ty::Socket。
            let elem_matches = |elem_ty: &Ty| -> bool {
                let e = elem_ty.unraw();
                if e == &expected_elem {
                    return true;
                }
                // FLOAT の autogrow は int 定数も許容する (0.5 は float、0 は int)
                if expected_elem == Ty::Float {
                    return matches!(
                        e,
                        Ty::Float | Ty::Int | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. }
                    );
                }
                if expected_elem == Ty::Int {
                    return matches!(e, Ty::Int | Ty::RefinedInt { .. });
                }
                if expected_elem == Ty::Bool {
                    return matches!(e, Ty::Bool);
                }
                if expected_elem == Ty::Str {
                    return matches!(
                        e,
                        Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. } | Ty::Color
                    );
                }
                if matches!(&expected_elem, Ty::Socket(s) if s == "COLOR") && matches!(e, Ty::Color)
                {
                    return true;
                }
                // マルチ型要素 (`"FLOAT,INT,BOOLEAN"` 等) は各プリミティブ型で受ける。
                if let Ty::Socket(s) = &expected_elem {
                    if s.contains(',') {
                        return s.split(',').any(|p| {
                            let pt = socket_ty(p.trim());
                            match (&pt, e) {
                                (
                                    Ty::Float,
                                    Ty::Int
                                    | Ty::Float
                                    | Ty::RefinedInt { .. }
                                    | Ty::RefinedFloat { .. },
                                ) => true,
                                (Ty::Int, Ty::Int | Ty::RefinedInt { .. }) => true,
                                (Ty::Bool, Ty::Bool) => true,
                                (Ty::Str, Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. }) => {
                                    true
                                }
                                _ => pt == *e,
                            }
                        });
                    }
                }
                self.assignable_quiet(&expected_elem, e)
            };
            match (&actual, &typed.konst) {
                (Ty::List(elem_ty), Some(ConstValue::List(items))) => {
                    let len = items.len() as u32;
                    let elem_ok = elem_matches(elem_ty);
                    if !(tpl.min..=tpl.max).contains(&len) {
                        self.diag(
                            "CCP0307",
                            span,
                            format!(
                                "{ctx}: autogrow list length {len} is out of range {}..={}",
                                tpl.min, tpl.max
                            ),
                        );
                    }
                    if !elem_ok {
                        self.diag(
                            "CCP0302",
                            span,
                            format!("{ctx}: expects list<{expected_elem}>, found list<{elem_ty}>"),
                        );
                    }
                }
                (Ty::List(elem_ty), None) => {
                    if !elem_matches(elem_ty) {
                        self.diag(
                            "CCP0302",
                            span,
                            format!("{ctx}: expects list<{expected_elem}>, found list<{elem_ty}>"),
                        );
                    }
                    // 展開できない実行時リストは低下層でも落ちるため、
                    // `check` 時点で同じ CCP0314 を出して一致させる。
                    if !expandable {
                        self.diag(
                            "CCP0314",
                            span,
                            format!(
                                "{ctx}: autogrow input expects a list literal or a compile-time constant list; a runtime list value (e.g. a list parameter) cannot be expanded because its length is unknown at compile time"
                            ),
                        );
                    }
                }
                _ => {
                    self.diag(
                        "CCP0302",
                        span,
                        format!("{ctx}: expects list<{expected_elem}>, found `{actual}`"),
                    );
                }
            }
            return;
        }
        match expected {
            SchemaTypeRef::Int => {
                if matches!(actual, Ty::Seed) {
                    return;
                }
                let (smin, smax) = int_bounds(wspec);
                match (&actual, &typed.konst) {
                    (_, Some(ConstValue::Int(v))) => {
                        if !raw && out_of_range_i64(*v, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!(
                                    "{ctx}: value `{v}` is out of range {}",
                                    fmt_range_i64(smin, smax)
                                ),
                            );
                        }
                    }
                    (_, Some(ConstValue::Float(_))) => {
                        self.diag(
                            "CCP0308",
                            span,
                            format!("{ctx} expects an integer, found a float literal"),
                        );
                    }
                    (Ty::Int, _) => {}
                    (Ty::RefinedInt { min, max }, _) => {
                        if !raw && !i64_subset(*min, *max, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!(
                                    "{ctx}: integer range is not within {}",
                                    fmt_range_i64(smin, smax)
                                ),
                            );
                        }
                    }
                    (Ty::Float | Ty::RefinedFloat { .. }, _) => {
                        self.diag(
                            "CCP0308",
                            span,
                            format!("{ctx} expects an integer, found `{actual}`"),
                        );
                    }
                    _ => self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected an integer, found `{actual}`"),
                    ),
                }
            }
            SchemaTypeRef::Float => {
                let (smin, smax) = float_bounds(wspec);
                match (&actual, &typed.konst) {
                    (_, Some(ConstValue::Float(v))) => {
                        if !raw && out_of_range_f64(*v, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!(
                                    "{ctx}: value `{v}` is out of range {}",
                                    fmt_range_f64(smin, smax, false)
                                ),
                            );
                        }
                    }
                    (_, Some(ConstValue::Int(v))) => {
                        if !raw && out_of_range_f64(*v as f64, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!(
                                    "{ctx}: value `{v}` is out of range {}",
                                    fmt_range_f64(smin, smax, false)
                                ),
                            );
                        }
                    }
                    (Ty::Float, _) => {}
                    (Ty::RefinedFloat { min, max, .. }, _) => {
                        if !raw && !f64_subset(*min, *max, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!(
                                    "{ctx}: float range is not within {}",
                                    fmt_range_f64(smin, smax, false)
                                ),
                            );
                        }
                    }
                    (Ty::Int, _) => {}
                    (Ty::RefinedInt { min, max }, _) => {
                        let amin = min.map(|v| v as f64);
                        let amax = max.map(|v| v as f64);
                        if !raw && !f64_subset(amin, amax, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!(
                                    "{ctx}: integer range is not within {}",
                                    fmt_range_f64(smin, smax, false)
                                ),
                            );
                        }
                    }
                    _ => self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected a float, found `{actual}`"),
                    ),
                }
            }
            SchemaTypeRef::Str => {
                let ok = matches!(actual, Ty::Str | Ty::RefinedStr { .. });
                if !ok {
                    self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected a string, found `{actual}`"),
                    );
                }
            }
            SchemaTypeRef::RemoteCombo => {
                self.warn(
                    "CCP0505",
                    span,
                    format!("{ctx} is a dynamic (remote) combo; its value is not checked"),
                );
                let ok = matches!(actual, Ty::Str | Ty::RefinedStr { .. });
                if !ok {
                    self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected a string, found `{actual}`"),
                    );
                }
            }
            SchemaTypeRef::Bool => {
                if !matches!(actual, Ty::Bool) {
                    self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected a bool, found `{actual}`"),
                    );
                }
            }
            SchemaTypeRef::Enum { options } => {
                // 候補が空の COMBO はサーバ側で動的に決まる (CustomCombo の
                // choice、ファイル一覧が空のローダ等) ため値検査をスキップする。
                if options.is_empty() {
                    let ok = matches!(actual, Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. });
                    if !ok {
                        self.diag(
                            "CCP0302",
                            span,
                            format!("type mismatch for {ctx}: expected a string, found `{actual}`"),
                        );
                    }
                    return;
                }
                if let Some(ConstValue::Str(s)) = &typed.konst {
                    if !raw
                        && !options
                            .iter()
                            .any(|o| schema_const_to_graph(o) == ConstValue::Str(s.clone()))
                    {
                        self.diag(
                            "CCP0306",
                            span,
                            format!(
                                "{ctx} has no variant `{s}`{}",
                                enum_variant_suffix(s, options)
                            ),
                        );
                    }
                    return;
                }
                match &actual {
                    // 名前付き enum 型 (issue #49) は候補の部分集合なら接続できる。
                    Ty::Enum { options: ao }
                        if ao.iter().all(|o| {
                            options
                                .iter()
                                .any(|w| schema_const_to_graph(o) == schema_const_to_graph(w))
                        }) => {}
                    Ty::Enum { options: ao } if same_options(ao, options) => {}
                    Ty::Str | Ty::RefinedStr { .. } => {
                        if !raw {
                            self.diag(
                                "CCP0302",
                                span,
                                format!("{ctx} expects an enum value, found a plain string (use DynamicEnum for a graph argument, or Unchecked<str> to bypass)"),
                            );
                        }
                    }
                    _ => self.diag(
                        "CCP0302",
                        span,
                        format!(
                            "type mismatch for {ctx}: expected an enum value, found `{actual}`"
                        ),
                    ),
                }
            }
            SchemaTypeRef::Any => {}
        }
    }
}

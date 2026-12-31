//! @ui ヒント・既定値・トグル/color エイリアスの検査。

use super::*;

impl<'a> Checker<'a> {
    /// 名前付き enum 型を解決する型変換 (issue #49)。
    pub(super) fn resolve_ty(&self, te: &TypeExpr) -> Ty {
        crate::ty_from_type_expr_with_enums(te, &self.enum_types)
    }

    /// 型注釈の検証 (未知の型コンストラクタ・基底との組み合わせ違いは CCP0318)。
    pub(super) fn validate_type_expr(&mut self, te: &TypeExpr) {
        match &te.kind {
            TypeKind::Name(name) => {
                if matches!(name.as_str(), "list" | "Unchecked") {
                    self.diag(
                        "CCP0318",
                        te.span,
                        format!("type constructor `{name}` requires a type argument"),
                    );
                }
            }
            TypeKind::Generic { base, arg } => {
                if !matches!(base.as_str(), "list" | "Unchecked") {
                    self.diag(
                        "CCP0318",
                        te.span,
                        format!("unknown type constructor `{base}`"),
                    );
                }
                self.validate_type_expr(arg);
            }
            TypeKind::Tuple(items) => {
                for it in items {
                    self.validate_type_expr(it);
                }
            }
            TypeKind::Record(fields) => {
                let mut seen: HashSet<&str> = HashSet::new();
                for (n, nspan, fty) in fields {
                    if !seen.insert(n.as_str()) {
                        self.diag(
                            "CCP0206",
                            *nspan,
                            format!("duplicate field `{n}` in record type"),
                        );
                    }
                    self.validate_type_expr(fty);
                }
            }
        }
    }

    /// `@ui(...)` ヒントと宣言型の組み合わせ検証 (CCP0317、仕様 language §7.4)。
    pub(super) fn validate_ui_hint(&mut self, p: &Param, ty: &Ty) {
        let ui_attrs: Vec<&Attr> = p.attrs.iter().filter(|a| a.name == "ui").collect();
        if ui_attrs.len() > 1 {
            self.diag(
                "CCP0317",
                ui_attrs[1].name_span,
                format!("duplicate `@ui` on parameter `{}`", p.name),
            );
            return;
        }
        let Some(attr) = ui_attrs.first().copied() else {
            return;
        };
        if self.current_kind != DeclKind::Graph {
            self.diag(
                "CCP0317",
                attr.name_span,
                "`@ui` is only allowed on graph parameters".to_owned(),
            );
            return;
        }
        // 1 番目の引数は位置付きの種別名でなければならない。
        let (kind, media, step, range, named) = self.ui_kind_and_media(p, attr);
        let Some(kind) = kind else { return };
        // `@ui(custom, plugin = "<id>", ...)` (10-custom-widgets.md §6):
        // 宣言型への制限は無く (graph パラメータに宣言できる型なら可)、
        // 検証するのは plugin id と option の定数性だけである。
        if kind == "custom" {
            match named.iter().find(|(n, _)| n == "plugin") {
                Some((_, v)) => {
                    let ok = matches!(&v.kind, ExprKind::Str(s) if valid_widget_plugin_id(s));
                    if !ok {
                        self.diag(
                            "CCP0317",
                            v.span,
                            "`@ui(custom)` plugin must be a string id matching `[a-z0-9][a-z0-9_-]{0,63}` (e.g. `plugin = \"xy-curve\"`)"
                                .to_owned(),
                        );
                    }
                }
                None => self.diag(
                    "CCP0317",
                    attr.name_span,
                    "`@ui(custom)` requires `plugin = \"<id>\"` (a generate-page widget plugin, see docs/en/agent/design/10-custom-widgets.md)"
                        .to_owned(),
                ),
            }
            for (name, value) in &named {
                if name != "plugin" && !Self::ui_option_is_literal(value) {
                    self.diag(
                        "CCP0317",
                        value.span,
                        format!(
                            "`@ui(custom)` option `{name}` must be a constant literal (string / number / bool / list / record), found a non-constant expression"
                        ),
                    );
                }
            }
            return;
        }
        // `Unchecked` は剥がすが `DynamicEnum` は区別を保つ (`unraw()` は Str へ潰す)。
        let mut inner_buf = ty.clone();
        while matches!(inner_buf, Ty::Raw(_)) {
            inner_buf = inner_buf.unraw().clone();
        }
        let inner = &inner_buf;
        let expected = match kind.as_str() {
            "checkbox" | "toggle" => "bool",
            "slider" => "int or float with `range = min..=max`",
            "number" => "int or float",
            "text" | "textarea" | "commentable_textarea" => "str",
            "color" => "color",
            "color_chart" => "list<color>",
            "select" | "radio" => "DynamicEnum or enum type",
            "tags" => "list<str> or list<DynamicEnum>",
            "file" => "DynamicEnum or str",
            "file_list" => "list<DynamicEnum> or list<str>",
            other => {
                self.diag(
                    "CCP0317",
                    attr.name_span,
                    format!("unknown ui kind `{other}`"),
                );
                return;
            }
        };
        let ok = match kind.as_str() {
            "checkbox" | "toggle" => matches!(inner, Ty::Bool),
            "slider" | "number" => matches!(inner, Ty::Int | Ty::Float),
            "text" | "textarea" | "commentable_textarea" => {
                matches!(inner, Ty::Str)
            }
            "color" => matches!(inner, Ty::Color),
            "color_chart" => {
                matches!(inner, Ty::List(e) if matches!(e.unraw(), Ty::Color))
            }
            "select" | "radio" => matches!(inner, Ty::DynamicEnum | Ty::Enum { .. }),
            "tags" => matches!(
                inner,
                Ty::List(e)
                    if matches!(e.unraw(), Ty::Str | Ty::DynamicEnum)
            ),
            "file" => matches!(inner, Ty::DynamicEnum | Ty::Str),
            "file_list" => matches!(
                inner,
                Ty::List(e) if matches!(e.unraw(), Ty::DynamicEnum | Ty::Str)
            ),
            _ => false,
        };
        // `media` は file / file_list のときだけ意味を持つ。
        if media.is_some() && !matches!(kind.as_str(), "file" | "file_list") {
            self.diag(
                "CCP0317",
                attr.name_span,
                format!("`media` is only allowed with `@ui(file)` / `@ui(file_list)`, not `@ui({kind})`"),
            );
            return;
        }
        // `step` は int / float のときだけ意味を持つ (issue #38)。
        if step.is_some() && !matches!(inner, Ty::Int | Ty::Float) {
            self.diag(
                "CCP0317",
                attr.name_span,
                format!("`step` is only allowed on int/float parameters, not `@ui({kind})`"),
            );
            return;
        }
        // `range` は int / float のときにだけ意味を持つ (issue #60)。
        if range.is_some() && !matches!(inner, Ty::Int | Ty::Float) {
            self.diag(
                "CCP0317",
                attr.name_span,
                format!("`range` is only allowed on int/float parameters, not `@ui({kind})`"),
            );
            return;
        }
        // `@ui(slider)` は両端付きの range を要求する (旧絞り込み型の代替)。
        if kind == "slider" && range.is_none() && ok {
            self.diag(
                "CCP0317",
                attr.name_span,
                format!(
                    "`@ui(slider)` on parameter `{}` requires `range = min..=max` (e.g. `@ui(slider, range = 1..=100)`)",
                    p.name
                ),
            );
            return;
        }
        if !ok {
            self.diag(
                "CCP0317",
                attr.name_span,
                format!("`@ui({kind})` requires {expected}, found `{ty}`"),
            );
        }
    }

    /// `@ui` の種別名と `media` 値、名前付き引数を取り出す (不正な形は CCP0317 を出す)。
    ///
    /// 名前付き引数の扱いは種別で変わる: `custom` ではすべて plugin への
    /// option として返し (検証は呼び出し側)、それ以外は `media` のみを受け付ける。
    pub(super) fn ui_kind_and_media(
        &mut self,
        p: &Param,
        attr: &Attr,
    ) -> (
        Option<String>,
        Option<String>,
        Option<f64>,
        Option<(f64, f64, bool)>,
        Vec<(String, Expr)>,
    ) {
        let mut kind: Option<String> = None;
        for (i, a) in attr.args.iter().enumerate() {
            if a.name.is_some() {
                continue;
            }
            if i != 0 {
                self.diag(
                    "CCP0317",
                    a.value.span,
                    format!(
                        "`@ui` on parameter `{}` has an unexpected positional argument",
                        p.name
                    ),
                );
                continue;
            }
            match &a.value.kind {
                ExprKind::Ident(n) => kind = Some(n.clone()),
                _ => self.diag(
                    "CCP0317",
                    a.value.span,
                    "`@ui` kind must be a name (e.g. `@ui(slider)`)".to_owned(),
                ),
            }
        }
        let is_custom = kind.as_deref() == Some("custom");
        let mut media: Option<String> = None;
        let mut step: Option<f64> = None;
        let mut range: Option<(f64, f64, bool)> = None;
        let mut named: Vec<(String, Expr)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for a in &attr.args {
            let Some(name) = a.name.as_deref() else {
                continue;
            };
            if !seen.insert(name.to_owned()) {
                self.diag(
                    "CCP0317",
                    a.value.span,
                    format!("duplicate `@ui` argument `{name}`"),
                );
                continue;
            }
            if is_custom {
                named.push((name.to_owned(), a.value.clone()));
                continue;
            }
            match name {
                "media" => match &a.value.kind {
                    ExprKind::Str(s)
                        if matches!(s.as_str(), "image" | "audio" | "video" | "file") =>
                    {
                        media = Some(s.clone());
                    }
                    _ => self.diag(
                        "CCP0317",
                        a.value.span,
                        "`media` must be one of \"image\", \"audio\", \"video\", \"file\""
                            .to_owned(),
                    ),
                },
                "step" => match &a.value.kind {
                    ExprKind::Int(n) if *n > 0 => step = Some(*n as f64),
                    ExprKind::Float(f) if f.is_finite() && *f > 0.0 => step = Some(*f),
                    _ => self.diag(
                        "CCP0317",
                        a.value.span,
                        "`step` must be a positive integer or float literal (e.g. `step = 0.1`)"
                            .to_owned(),
                    ),
                },
                "range" => match Self::parse_ui_range_value(&a.value) {
                    Some(r) => range = Some(r),
                    None => self.diag(
                        "CCP0317",
                        a.value.span,
                        "`range` must be a numeric range literal (e.g. `range = 1..=100`)"
                            .to_owned(),
                    ),
                },
                other => self.diag(
                    "CCP0317",
                    a.value.span,
                    format!("`@ui` has no argument `{other}` (only `media` / `step` / `range`)"),
                ),
            }
        }
        if kind.is_none() && attr.args.is_empty() {
            self.diag(
                "CCP0317",
                attr.name_span,
                "`@ui` requires a kind (e.g. `@ui(slider)`)".to_owned(),
            );
        }
        (kind, media, step, range, named)
    }

    /// `@ui(range = <数値リテラル>..<数値リテラル>)` の境界を取り出す。
    /// 書けない形 (変数・式・片側のみ相当) は None。戻り値は (min, max, inclusive_end)。
    pub(super) fn parse_ui_range_value(expr: &Expr) -> Option<(f64, f64, bool)> {
        fn bound(e: &Expr) -> Option<f64> {
            match &e.kind {
                ExprKind::Int(n) => Some(*n as f64),
                ExprKind::Float(f) if f.is_finite() => Some(*f),
                ExprKind::Unary {
                    op: UnOp::Neg,
                    expr: inner,
                } => bound(inner).map(|v| -v),
                _ => None,
            }
        }
        match &expr.kind {
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => Some((bound(start)?, bound(end)?, *inclusive)),
            _ => None,
        }
    }

    /// `@ui(custom)` の option として書ける定数リテラルか
    /// (comfyc-graph の `ui_option_value` への変換範囲と揃える)。
    pub(super) fn ui_option_is_literal(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Int(_) | ExprKind::Str(_) | ExprKind::Bool(_) => true,
            ExprKind::Float(v) => v.is_finite(),
            ExprKind::Ident(n) => n == "true" || n == "false",
            ExprKind::List(items) => items.iter().all(Self::ui_option_is_literal),
            ExprKind::Record(fields) => {
                let mut seen: HashSet<&str> = HashSet::new();
                fields.iter().all(|(name, _, value)| {
                    seen.insert(name.as_str()) && Self::ui_option_is_literal(value)
                })
            }
            ExprKind::Unary {
                op: UnOp::Neg,
                expr: inner,
            } => matches!(&inner.kind, ExprKind::Int(_) | ExprKind::Float(_)),
            _ => false,
        }
    }

    /// `@ui` ヒントに対する既定値の検証 (メディア拡張子)。
    /// 色の既定値は `check_assignable` が代入位置共通で検証する (CCP0317)。
    pub(super) fn validate_ui_default(&mut self, p: &Param, _ty: &Ty, typed: &Typed) {
        let Some(konst) = &typed.konst else { return };
        let span = p.default.as_ref().map(|d| d.span).unwrap_or(p.ty.span);
        // ファイル系ヒントの拡張子。
        let ui = p.attrs.iter().find(|a| a.name == "ui");
        let Some(ui) = ui else { return };
        // `@ui(range = ...)` に対する既定値の値域検査 (issue #60)。
        if let Some(arg) = ui.args.iter().find(|a| a.name.as_deref() == Some("range")) {
            if let Some((min, max, inclusive)) = Self::parse_ui_range_value(&arg.value) {
                let v = match konst {
                    ConstValue::Int(n) => Some(*n as f64),
                    ConstValue::Float(f) => Some(*f),
                    _ => None,
                };
                if let Some(v) = v {
                    let out = v < min || if inclusive { v > max } else { v >= max };
                    if out {
                        self.diag(
                            "CCP0307",
                            span,
                            format!(
                                "default of parameter `{}` is out of `@ui` range {}..={}",
                                p.name, min, max
                            ),
                        );
                        return;
                    }
                }
            }
        }
        let mut media = "file";
        let mut kind = "";
        for a in &ui.args {
            match a.name.as_deref() {
                None => {
                    if let ExprKind::Ident(n) = &a.value.kind {
                        kind = match n.as_str() {
                            "file" => "file",
                            "file_list" => "file_list",
                            _ => "",
                        };
                    }
                }
                Some("media") => {
                    if let ExprKind::Str(s) = &a.value.kind {
                        media = match s.as_str() {
                            "image" => "image",
                            "audio" => "audio",
                            "video" => "video",
                            _ => "file",
                        };
                    }
                }
                _ => {}
            }
        }
        if kind.is_empty() {
            return;
        }
        let check_file = |s: &str, this: &mut Checker| {
            if !s.is_empty() && !media_ext_matches(media, s) {
                this.diag(
                    "CCP0317",
                    span,
                    format!(
                        "default of `@ui({kind})` parameter `{}` is not a {media} file: `{s}`",
                        p.name
                    ),
                );
            }
        };
        match (kind, konst) {
            ("file", ConstValue::Str(s)) => check_file(s, self),
            ("file_list", ConstValue::List(items)) => {
                for item in items {
                    if let ConstValue::Str(s) = item {
                        check_file(s, self);
                    }
                }
            }
            _ => {}
        }
    }

    /// `let` 束縛が bool param へのエイリアスかどうかを追跡する。
    /// エイリアスは param そのものの写し (`let on = flag`) のみ。複合式の
    /// 束縛は実行時 bool 演算として別途診断される (lowering と同じ制限)。
    pub(super) fn track_toggle_alias(&mut self, name: &str, value: &Expr, typed: &Typed) {
        self.toggle_aliases.remove(name);
        self.toggle_aliases_missing.remove(name);
        if let ExprKind::Ident(src) = &value.kind {
            if src != name {
                if let Some(param) = self.toggle_aliases.get(src).cloned() {
                    self.toggle_aliases.insert(name.to_owned(), param);
                    return;
                }
                if self.bool_toggle_defaults.contains_key(src) {
                    self.toggle_aliases.insert(name.to_owned(), src.clone());
                    return;
                }
                if self.toggle_aliases_missing.contains(src)
                    || self.bool_toggle_missing.contains(src)
                {
                    self.toggle_aliases_missing.insert(name.to_owned());
                    return;
                }
            }
            return;
        }
        // param 名への再束縛で定数でなくなった場合はトグル扱いを外す
        // (定数への再束縛は環境の konst が優先されるためそのままよい)。
        if typed.konst.is_none() {
            self.bool_toggle_defaults.remove(name);
            self.bool_toggle_missing.remove(name);
        }
    }

    /// `let` 束縛が color param へのエイリアスかどうかを追跡する
    /// (`.to_str` / `.to_int` の形式競合を型検査で検出するため)。
    pub(super) fn track_color_alias(&mut self, name: &str, value: &Expr) {
        self.color_aliases.remove(name);
        if let ExprKind::Ident(src) = &value.kind {
            if src != name {
                if let Some(root) = self.color_aliases.get(src).cloned() {
                    self.color_aliases.insert(name.to_owned(), root);
                    return;
                }
                if self.color_params.contains(src) {
                    self.color_aliases.insert(name.to_owned(), src.clone());
                }
            }
            return;
        }
        // param 名への再束縛 (エイリアスでない) では元の color param ではなくなる。
        self.color_params.remove(name);
    }

    /// `if` 条件が bool param の論理式かどうかを判定する。
    /// 戻り値は (論理式か, 既定値の無い param 名一覧)。
    pub(super) fn toggle_formula(
        &self,
        expr: &Expr,
        env: &mut Env,
        missing: &mut Vec<String>,
    ) -> bool {
        match &expr.kind {
            ExprKind::Bool(_) => true,
            ExprKind::Ident(name) => {
                let Some(typed) = env.lookup(name) else {
                    return false;
                };
                if matches!(typed.konst, Some(ConstValue::Bool(_))) {
                    return true;
                }
                if typed.konst.is_some() {
                    return false;
                }
                if self.toggle_aliases.contains_key(name)
                    || self.bool_toggle_defaults.contains_key(name)
                {
                    return true;
                }
                if self.toggle_aliases_missing.contains(name)
                    || self.bool_toggle_missing.contains(name)
                {
                    if !missing.contains(name) {
                        missing.push(name.clone());
                    }
                    return true;
                }
                false
            }
            ExprKind::Unary {
                op: UnOp::Not,
                expr: inner,
            } => self.toggle_formula(inner, env, missing),
            ExprKind::Binary { op, lhs, rhs }
                if matches!(op, BinOp::And | BinOp::Or | BinOp::Eq | BinOp::Ne) =>
            {
                let l = self.toggle_formula(lhs, env, missing);
                let r = self.toggle_formula(rhs, env, missing);
                l && r
            }
            _ => false,
        }
    }
}

//! ノード呼び出しと DYNAMICCOMBO / DYNAMICGROUP 親入力の検査。

use super::*;

impl<'a> Checker<'a> {
    pub(super) fn check_node_call(
        &mut self,
        class: &str,
        args: &[Arg],
        call_span: Span,
        env: &mut Env,
    ) -> Typed {
        let Some(node) = self.schema.get(class) else {
            let cands: Vec<&str> = self.schema.nodes.keys().map(String::as_str).collect();
            self.diag(
                "CCP0202",
                call_span,
                format!(
                    "undefined node class `{class}`{}",
                    suggestion_suffix(class, &cands)
                ),
            );
            for a in args {
                self.check_expr(&a.value, env);
            }
            return Typed::unknown();
        };
        if node.deprecated {
            self.warn(
                "CCP0504",
                call_span,
                format!("node class `{class}` is deprecated"),
            );
        }
        if node.output_node {
            self.output_count += 1;
        }

        let spec_map: HashMap<&str, &InputSpec> = node
            .inputs_required
            .iter()
            .chain(node.inputs_optional.iter())
            .map(|s| (s.name.as_str(), s))
            .collect();

        let mut seen: HashSet<String> = HashSet::new();
        let mut has_positional = false;
        // MATCHTYPE 出力の型追随用に、名前付き引数の型を記録する。
        let mut arg_tys: HashMap<String, Ty> = HashMap::new();
        // DYNAMICCOMBO 親引数とドット付きサブ入力は、キー値が揃ってから
        // 条件付きで検査するため後段に回す。
        let mut dyn_parents: Vec<(String, Span, Typed)> = Vec::new();
        let mut dyn_subs: Vec<DynSubArg> = Vec::new();
        let mut dyn_group_subs: Vec<DynSubArg> = Vec::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            let Some(an) = &arg.name else {
                has_positional = true;
                self.diag_positional(arg.value.span);
                continue;
            };
            let name_span = arg.name_span.unwrap_or(arg.value.span);
            if !seen.insert(an.clone()) {
                self.diag("CCP0305", name_span, format!("duplicate argument `{an}`"));
                continue;
            }
            arg_tys.insert(an.clone(), typed.ty.clone());
            let expandable = autogrow_expandable(&arg.value, &typed);
            match spec_map.get(an.as_str()) {
                Some(spec) => {
                    let spec = *spec;
                    if matches!(&spec.kind, InputKind::Widget { spec: w, .. } if w.dynamic_group.is_some())
                    {
                        // DYNAMICGROUP は単一値では書けない (`<group>.<index>.<field>` 形式)。
                        self.diag(
                            "CCP0511",
                            name_span,
                            format!(
                                "`{class}.{an}` is a dynamic group; write its rows as `{an}.0.<field> = ...` instead of a single value"
                            ),
                        );
                    } else {
                        self.check_arg_against_spec(
                            class,
                            spec,
                            &typed,
                            arg.value.span,
                            expandable,
                        );
                        if matches!(&spec.kind, InputKind::Widget { spec: w, .. } if w.dynamic_choices.is_some())
                        {
                            dyn_parents.push((an.clone(), name_span, typed.clone()));
                        }
                    }
                }
                None => {
                    // ドット付きサブ入力 (`size_mode.width`): 親が DYNAMICCOMBO の場合と、
                    // DYNAMICGROUP の行フィールド (`loras.0.strength`) の場合のみ受理する。
                    let mut handled = false;
                    if let Some((head, rest)) = an.split_once('.') {
                        if let Some(parent) = spec_map.get(head) {
                            let is_dyn = matches!(&parent.kind, InputKind::Widget { spec: w, .. } if w.dynamic_choices.is_some());
                            let is_group = matches!(&parent.kind, InputKind::Widget { spec: w, .. } if w.dynamic_group.is_some());
                            if is_dyn || is_group {
                                let sub = DynSubArg {
                                    parent: head.to_owned(),
                                    rest: rest.to_owned(),
                                    full: an.clone(),
                                    typed: typed.clone(),
                                    name_span,
                                    value_span: arg.value.span,
                                    expandable,
                                };
                                if is_group {
                                    dyn_group_subs.push(sub);
                                } else {
                                    dyn_subs.push(sub);
                                }
                                handled = true;
                            }
                        }
                    }
                    if !handled {
                        let cands: Vec<&str> = spec_map.keys().copied().collect();
                        self.diag(
                            "CCP0304",
                            name_span,
                            format!(
                                "`{class}` has no input `{an}`{}",
                                suggestion_suffix(an, &cands)
                            ),
                        )
                    }
                }
            }
        }

        for (pname, pspan, ptyped) in &dyn_parents {
            let pspec = spec_map[pname.as_str()];
            let subs: Vec<&DynSubArg> = dyn_subs.iter().filter(|s| &s.parent == pname).collect();
            self.check_dynamiccombo_parent(class, pspec, pname, *pspan, ptyped, &subs);
        }

        {
            let mut group_parents: Vec<&str> = Vec::new();
            for s in &dyn_group_subs {
                if !group_parents.contains(&s.parent.as_str()) {
                    group_parents.push(s.parent.as_str());
                }
            }
            for pname in group_parents {
                let pspec = spec_map[pname];
                let subs: Vec<&DynSubArg> = dyn_group_subs
                    .iter()
                    .filter(|s| s.parent == pname)
                    .collect();
                self.check_dynamicgroup_parent(class, pspec, pname, call_span, &subs);
            }
        }

        for req in &node.inputs_required {
            // 位置引数がある呼び出しでは必須欠落を重ねない (CCP0106 が原因)。
            if !seen.contains(&req.name) && !has_positional {
                // autogrow は min が 0 のとき未指定でもよい (GLSLShader の floats 等)
                let autogrow_empty_ok = matches!(
                    &req.kind,
                    InputKind::Widget { spec, .. } if spec.autogrow.as_ref().is_some_and(|t| t.min == 0)
                );
                let has_default =
                    matches!(&req.kind, InputKind::Widget { spec, .. } if spec.default.is_some());
                // socketless ウィジェットで表現できない既定 (CURVE 等) は
                // サーバ側既定に委ねるため必須扱いにしない。
                let socketless_unrepresentable = matches!(
                    &req.kind,
                    InputKind::Widget { spec, .. } if spec.socketless && spec.default.is_none()
                );
                // DYNAMICGROUP: 行が1つでも書かれていれば充足とし (行数・必須フィールドは
                // 専用検査で見る)、min=0 なら行なしでもよい。
                let group_ok = match &req.kind {
                    InputKind::Widget { spec, .. } => match &spec.dynamic_group {
                        Some(tpl) => {
                            tpl.min == 0 || dyn_group_subs.iter().any(|s| s.parent == req.name)
                        }
                        None => false,
                    },
                    _ => false,
                };
                if !has_default && !autogrow_empty_ok && !socketless_unrepresentable && !group_ok {
                    self.diag(
                        "CCP0303",
                        call_span,
                        format!("`{class}` is missing required input `{}`", req.name),
                    );
                }
            }
        }

        // COMFY_MATCHTYPE_V3 出力は連携入力の接続型に従う。
        // 複数入力が連携する場合は接続型が一意なときだけ追随し、曖昧なら any。
        let out_ty = |idx: usize, raw: &str| -> Ty {
            if let Some((_, input_names)) = node.matchtype_outputs.iter().find(|(i, _)| *i == idx) {
                let mut found: Option<Ty> = None;
                for input_name in input_names {
                    if let Some(t) = arg_tys.get(input_name) {
                        let t = t.unraw().clone();
                        if t.is_unknown() || matches!(t, Ty::Any) {
                            continue;
                        }
                        match &found {
                            None => found = Some(t),
                            Some(prev) if *prev == t => {}
                            Some(_) => return Ty::Any,
                        }
                    }
                }
                return found.unwrap_or(Ty::Any);
            }
            socket_ty(raw)
        };
        match node.outputs.len() {
            0 => Typed::new(Ty::Unit),
            1 => Typed::new(out_ty(0, &node.outputs[0])),
            _ => Typed::new(Ty::Record(
                node.output_names
                    .iter()
                    .zip(node.outputs.iter())
                    .enumerate()
                    .map(|(i, (n, t))| (n.to_lowercase(), out_ty(i, t)))
                    .collect(),
            )),
        }
    }

    /// DYNAMICCOMBO 親引数に対するサブ入力の条件付き検査。
    ///
    /// キーが定数なら選択中の選択肢について必須・型・範囲を検査し、
    /// 既定値の無い必須サブ入力の欠落を CCP0508 にする (サーバは欠落を弾く)。
    /// `@allow(CCP0508)` で意図的に握り潰して compile を通すことができる。
    /// キーが非定数なら型は和集合で検査し、検証不能である旨を CCP0509 警告にする。
    pub(super) fn check_dynamiccombo_parent(
        &mut self,
        class: &str,
        parent_spec: &InputSpec,
        parent_name: &str,
        parent_span: Span,
        parent_typed: &Typed,
        subs: &[&DynSubArg],
    ) {
        let wspec = match &parent_spec.kind {
            InputKind::Widget { spec, .. } => spec,
            _ => return,
        };
        let Some(choices) = &wspec.dynamic_choices else {
            return;
        };
        let provided: HashMap<&str, &DynSubArg> =
            subs.iter().map(|s| (s.rest.as_str(), *s)).collect();
        match &parent_typed.konst {
            Some(ConstValue::Str(key)) => {
                let Some(choice) = wspec.dynamic_choice(key) else {
                    return; // 候補外キーは CCP0306 済み
                };
                let mut consumed: HashSet<String> = HashSet::new();
                self.dyn_check_level(
                    class,
                    parent_name,
                    "",
                    choices,
                    choice,
                    &provided,
                    &mut consumed,
                    parent_span,
                );
            }
            _ => {
                if !subs.is_empty() {
                    self.warn(
                        "CCP0509",
                        parent_span,
                        format!(
                            "sub-inputs of `{class}.{parent_name}` cannot be checked because the variant key is not a constant"
                        ),
                    );
                }
                for s in subs {
                    self.dyn_union_check_entry(class, s, "", choices);
                }
            }
        }
    }

    /// DYNAMICGROUP の行フィールド (`<group>.<index>.<field>`) の検査。
    ///
    /// 形式不正・未知フィールドは CCP0304、行数範囲外・必須フィールド欠落は CCP0511。
    /// 必須フィールドは既定値があれば省略可能 (emit で補完される。サーバは
    /// 既定値を注入しないため、既定値なしの必須フィールドは明示が必要)。
    pub(super) fn check_dynamicgroup_parent(
        &mut self,
        class: &str,
        parent_spec: &InputSpec,
        parent_name: &str,
        call_span: Span,
        subs: &[&DynSubArg],
    ) {
        let tpl = match &parent_spec.kind {
            InputKind::Widget { spec, .. } => match &spec.dynamic_group {
                Some(t) => t,
                None => return,
            },
            _ => return,
        };
        let mut rows: std::collections::BTreeMap<u32, Vec<&DynSubArg>> =
            std::collections::BTreeMap::new();
        for s in subs {
            let mut segs = s.rest.splitn(2, '.');
            let idx_s = segs.next().unwrap_or("");
            let field_name = segs.next();
            let index_ok = !idx_s.is_empty()
                && idx_s.chars().all(|c| c.is_ascii_digit())
                && !(idx_s.len() > 1 && idx_s.starts_with('0'));
            let resolved = (|| -> Option<(u32, &comfyc_schema::DynamicComboSubInput)> {
                if !index_ok {
                    return None;
                }
                let idx: u32 = idx_s.parse().ok()?;
                let fname = field_name?;
                if fname.contains('.') {
                    return None;
                }
                let field = tpl.fields.iter().find(|f| f.name == fname)?;
                Some((idx, field))
            })();
            let Some((idx, field)) = resolved else {
                self.diag(
                    "CCP0304",
                    s.name_span,
                    format!("`{class}` has no input `{}`", s.full),
                );
                continue;
            };
            if idx >= tpl.max {
                self.diag(
                    "CCP0511",
                    s.name_span,
                    format!(
                        "`{}`: dynamic group index {idx} exceeds the maximum of {} row(s)",
                        s.full, tpl.max
                    ),
                );
                continue;
            }
            let tmp = InputSpec {
                name: s.full.clone(),
                kind: field.kind.clone(),
            };
            self.check_arg_against_spec(class, &tmp, &s.typed, s.value_span, s.expandable);
            rows.entry(idx).or_default().push(s);
        }
        if (rows.len() as u32) < tpl.min {
            self.diag(
                "CCP0511",
                call_span,
                format!(
                    "`{class}.{parent_name}` dynamic group needs at least {} row(s), got {}",
                    tpl.min,
                    rows.len()
                ),
            );
        }
        for (idx, entries) in &rows {
            for f in &tpl.fields {
                if f.required
                    && !dyn_kind_has_default(&f.kind)
                    && !dyn_kind_socketless_skip(&f.kind)
                    && !entries
                        .iter()
                        .any(|e| e.rest.rsplit('.').next() == Some(f.name.as_str()))
                {
                    self.diag(
                        "CCP0511",
                        call_span,
                        format!(
                            "`{class}.{parent_name}.{idx}.{}`: required field of dynamic group row {idx} is missing (or suppress with `@allow(CCP0511)`)",
                            f.name
                        ),
                    );
                }
            }
        }
    }

    /// 選択中の選択肢 1 段分の検査 (入れ子 DYNAMICCOMBO へ再帰する)。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn dyn_check_level(
        &mut self,
        class: &str,
        parent_name: &str,
        prefix_rest: &str,
        level_choices: &[DynamicComboChoice],
        choice: &DynamicComboChoice,
        provided: &HashMap<&str, &DynSubArg>,
        consumed: &mut HashSet<String>,
        missing_span: Span,
    ) {
        let join = |seg: &str| -> String {
            if prefix_rest.is_empty() {
                seg.to_owned()
            } else {
                format!("{prefix_rest}.{seg}")
            }
        };
        for sub in &choice.inputs {
            let sub_rest = join(&sub.name);
            let nested_choices = match &sub.kind {
                InputKind::Widget { spec, .. } => spec.dynamic_choices.as_ref(),
                _ => None,
            };
            match provided.get(sub_rest.as_str()).copied() {
                Some(entry) => {
                    consumed.insert(sub_rest.clone());
                    let tmp = InputSpec {
                        name: entry.full.clone(),
                        kind: sub.kind.clone(),
                    };
                    self.check_arg_against_spec(
                        class,
                        &tmp,
                        &entry.typed,
                        entry.value_span,
                        entry.expandable,
                    );
                    if let Some(nested) = nested_choices {
                        match &entry.typed.konst {
                            Some(ConstValue::Str(k2)) => {
                                let nested_spec = match &sub.kind {
                                    InputKind::Widget { spec, .. } => Some(spec),
                                    _ => None,
                                };
                                match nested_spec.and_then(|w| w.dynamic_choice(k2)) {
                                    Some(nc) => self.dyn_check_level(
                                        class,
                                        parent_name,
                                        &sub_rest,
                                        nested,
                                        nc,
                                        provided,
                                        consumed,
                                        entry.name_span,
                                    ),
                                    None => {
                                        // 不正キー (CCP0306 済み): 深部は黙って消費する。
                                        let deep_prefix = format!("{sub_rest}.");
                                        for r in provided.keys() {
                                            if r.starts_with(&deep_prefix) {
                                                consumed.insert((*r).to_owned());
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {
                                let deep_prefix = format!("{sub_rest}.");
                                let deeper: Vec<&DynSubArg> = provided
                                    .values()
                                    .filter(|s| s.rest.starts_with(&deep_prefix))
                                    .copied()
                                    .collect();
                                if !deeper.is_empty() {
                                    self.warn(
                                        "CCP0509",
                                        entry.name_span,
                                        format!(
                                            "sub-inputs under `{class}.{}` cannot be checked because the variant key is not a constant",
                                            entry.full
                                        ),
                                    );
                                    for d in deeper {
                                        consumed.insert(d.rest.clone());
                                        self.dyn_union_check_entry(class, d, &sub_rest, nested);
                                    }
                                }
                            }
                        }
                    }
                }
                None => {
                    if sub.required
                        && !dyn_kind_has_default(&sub.kind)
                        && !dyn_kind_socketless_skip(&sub.kind)
                    {
                        // 入れ子 DYNAMICCOMBO 自体に既定キーがある場合は
                        // その選択肢の必須サブ入力を検査する (emit が既定キーを補う)。
                        let mut handled = false;
                        if let (Some(nested), InputKind::Widget { spec: w, .. }) =
                            (nested_choices, &sub.kind)
                        {
                            if let Some(SchemaConst::Str(dflt_key)) = &w.default {
                                if let Some(nc) = w.dynamic_choice(dflt_key) {
                                    self.dyn_check_level(
                                        class,
                                        parent_name,
                                        &sub_rest,
                                        nested,
                                        nc,
                                        provided,
                                        consumed,
                                        missing_span,
                                    );
                                    handled = true;
                                }
                            }
                        }
                        if !handled {
                            let full_missing = format!("{parent_name}.{sub_rest}");
                            self.diag(
                                "CCP0508",
                                missing_span,
                                format!(
                                    "`{class}.{full_missing}`: required sub-input of variant `{}` is missing (write `{full_missing} = ...`, or suppress with `@allow(CCP0508)`)",
                                    choice.key
                                ),
                            );
                        }
                    }
                }
            }
        }
        // 未消費の残エントリ (このレベル配下): 存在しないサブ入力か、選択中ではない
        // 選択肢のサブ入力かを区別して診断する。
        for (rest, entry) in provided.iter() {
            if consumed.contains(*rest) {
                continue;
            }
            let rel = if prefix_rest.is_empty() {
                *rest
            } else {
                match rest
                    .strip_prefix(prefix_rest)
                    .and_then(|r| r.strip_prefix('.'))
                {
                    Some(r) => r,
                    None => continue,
                }
            };
            let first = rel.split('.').next().unwrap_or("");
            if choice.inputs.iter().any(|s| s.name == first) {
                self.diag(
                    "CCP0304",
                    entry.name_span,
                    format!("`{class}` has no input `{}`", entry.full),
                );
            } else if level_choices
                .iter()
                .any(|c| c.inputs.iter().any(|s| s.name == first))
            {
                self.diag(
                    "CCP0510",
                    entry.name_span,
                    format!(
                        "`{class}.{}` is not an input of variant `{}`",
                        entry.full, choice.key
                    ),
                );
            } else {
                self.diag(
                    "CCP0304",
                    entry.name_span,
                    format!("`{class}` has no input `{}`", entry.full),
                );
            }
            consumed.insert((*rest).to_owned());
        }
    }

    /// 和集合モードで 1 エントリを検査する (キーが非定数のレベル用)。
    /// `base_rest` 配下の相対パスを `choices` の和集合で辿る。
    pub(super) fn dyn_union_check_entry(
        &mut self,
        class: &str,
        entry: &DynSubArg,
        base_rest: &str,
        choices: &[DynamicComboChoice],
    ) {
        let rel = if base_rest.is_empty() {
            entry.rest.as_str()
        } else {
            match entry
                .rest
                .strip_prefix(base_rest)
                .and_then(|r| r.strip_prefix('.'))
            {
                Some(r) => r,
                None => return,
            }
        };
        let segs: Vec<&str> = rel.split('.').collect();
        let mut cur_choices = choices;
        for (i, seg) in segs.iter().enumerate() {
            let sub = cur_choices
                .iter()
                .flat_map(|c| c.inputs.iter())
                .find(|s| s.name == *seg);
            let Some(sub) = sub else {
                self.diag(
                    "CCP0304",
                    entry.name_span,
                    format!("`{class}` has no input `{}`", entry.full),
                );
                return;
            };
            if i + 1 == segs.len() {
                let tmp = InputSpec {
                    name: entry.full.clone(),
                    kind: sub.kind.clone(),
                };
                self.check_arg_against_spec(
                    class,
                    &tmp,
                    &entry.typed,
                    entry.value_span,
                    entry.expandable,
                );
                return;
            }
            match &sub.kind {
                InputKind::Widget { spec, .. } => match &spec.dynamic_choices {
                    Some(nested) => cur_choices = nested,
                    None => {
                        self.diag(
                            "CCP0304",
                            entry.name_span,
                            format!("`{class}` has no input `{}`", entry.full),
                        );
                        return;
                    }
                },
                _ => {
                    self.diag(
                        "CCP0304",
                        entry.name_span,
                        format!("`{class}` has no input `{}`", entry.full),
                    );
                    return;
                }
            }
        }
    }
}

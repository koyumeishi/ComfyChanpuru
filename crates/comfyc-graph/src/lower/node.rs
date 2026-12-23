//! ノード呼び出しの低下と属性条件・ドット名サブ入力の解決。

use super::*;

impl Builder<'_> {
    pub(super) fn emit_node_call(
        &mut self,
        class: &str,
        args: &[Arg],
        span: Span,
        env: &mut Env,
        attrs: Option<&[Attr]>,
    ) -> Value {
        for a in args {
            if a.name.is_none() {
                self.diag(
                    "CCP0106",
                    a.value.span,
                    "positional arguments are not allowed; use name = value".to_owned(),
                );
            }
        }
        let Some(node_schema) = self.schema.get(class) else {
            self.diag("CCP0202", span, format!("undefined node class `{class}`"));
            for a in args {
                self.eval_expr(&a.value, env, None);
            }
            return Value::Unit;
        };

        // 引数を先に評価する (bypass は素通し先を必要とするため)
        let evaluated: Vec<(Option<String>, Value)> = args
            .iter()
            .map(|a| (a.name.clone(), self.eval_expr(&a.value, env, None)))
            .collect();

        if let Some(attr) = find_attr(attrs, "bypass") {
            if self.eval_attr_cond(attr, env) {
                return evaluated
                    .iter()
                    .find_map(|(_, v)| match v {
                        Value::Handle { .. } => Some(v.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        self.diag(
                            "CCP0314",
                            span,
                            format!("`{class}` bypass requires a pass-through handle input"),
                        );
                        Value::Unit
                    });
            }
        }
        if let Some(attr) = find_attr(attrs, "mute") {
            if self.eval_attr_cond(attr, env) {
                return Value::Unit;
            }
        }

        let id = self.next_id(class);
        self.origins.insert(id.clone(), span);
        if attrs
            .map(|a| a.iter().any(|x| x.name == "no_cse"))
            .unwrap_or(false)
        {
            self.no_cse.insert(id.clone());
        }

        let mut inputs: BTreeMap<String, InputValue> = BTreeMap::new();
        for (name_opt, value) in &evaluated {
            let Some(name) = name_opt else { continue };
            let spec_opt = node_schema
                .inputs_required
                .iter()
                .chain(node_schema.inputs_optional.iter())
                .find(|s| &s.name == name);
            let spec_kind = spec_opt.map(|s| &s.kind);
            // DYNAMICCOMBO サブ入力 (`size_mode.width` 等): スキーマを辿って種別を
            // 解決する。autogrow サブ入力なら展開し、それ以外はドット名のまま格納
            // (サーバのワイヤ形式も同じ平坦ドットキー)。
            if name.contains('.') {
                if let Some(kind) = dotted_sub_kind(node_schema, name) {
                    if let InputKind::Widget { spec, .. } = &kind {
                        if let Some(tpl) = &spec.autogrow {
                            self.insert_expanded_autogrow(&mut inputs, &id, name, tpl, value, span);
                            continue;
                        }
                    }
                    inputs.insert(name.clone(), input_value_for(value, Some(&kind)));
                    continue;
                }
                // 解決できないドット名は型検査で診断済みのはず。素通しで格納する。
            }
            // autogrow 入力: list<要素> を `prefix0`/`prefix1` … へ展開する。
            if let Some(spec) = spec_opt {
                if let Some(tpl) = spec.autogrow_template() {
                    self.insert_expanded_autogrow(&mut inputs, &id, name, tpl, value, span);
                    continue;
                }
            }
            inputs.insert(name.clone(), input_value_for(value, spec_kind));
        }
        self.nodes.push(Node {
            id: id.clone(),
            class: class.to_owned(),
            inputs,
        });
        if node_schema.output_node && !self.outputs.contains(&id) {
            self.outputs.push(id.clone());
        }

        match node_schema.outputs.len() {
            0 => Value::Unit,
            1 => Value::Handle { node: id, slot: 0 },
            _ => Value::Record(
                node_schema
                    .outputs
                    .iter()
                    .enumerate()
                    .map(|(i, _)| {
                        let fname = node_schema
                            .output_names
                            .get(i)
                            .cloned()
                            .unwrap_or_default()
                            .to_lowercase();
                        (
                            fname,
                            Value::Handle {
                                node: id.clone(),
                                slot: i as u32,
                            },
                        )
                    })
                    .collect(),
            ),
        }
    }

    pub(super) fn eval_attr_cond(&mut self, attr: &Attr, env: &mut Env) -> bool {
        let cond_arg = attr.args.iter().find(|a| a.name.as_deref() == Some("if"));
        match cond_arg {
            None => true,
            Some(a) => match self.eval_expr(&a.value, env, None) {
                Value::Const(ConstValue::Bool(b)) => b,
                _ => {
                    self.diag(
                        "CCP0314",
                        a.value.span,
                        "attribute condition must be a compile-time constant bool".to_owned(),
                    );
                    false
                }
            },
        }
    }
}

/// ドット名 (`size_mode.width`、`format.codec.crf` 等) に対応するサブ入力の種別。
/// 親 DYNAMICCOMBO の全選択肢の和集合から辿る (入れ子も再帰解決)。
fn dotted_sub_kind(node_schema: &comfyc_schema::NodeSchema, name: &str) -> Option<InputKind> {
    let (head, rest) = name.split_once('.')?;
    let parent = node_schema
        .inputs_required
        .iter()
        .chain(node_schema.inputs_optional.iter())
        .find(|s| s.name == head)?;
    match &parent.kind {
        InputKind::Widget { spec, .. } => {
            let segs: Vec<&str> = rest.split('.').collect();
            spec.dynamic_sub_kind(&segs).cloned()
        }
        _ => None,
    }
}

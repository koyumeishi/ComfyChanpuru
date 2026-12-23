//! autogrow 入力を展開行 (`prefix0` / `prefix1` …) へ展開する処理。

use super::*;

impl Builder<'_> {
    /// autogrow の list 値を `full_name.expanded0` … の展開名で格納する。
    /// トップレベル autogrow と、DYNAMICCOMBO サブ入力の autogrow で共用する。
    pub(super) fn insert_expanded_autogrow(
        &mut self,
        inputs: &mut BTreeMap<String, InputValue>,
        owner_id: &str,
        full_name: &str,
        tpl: &comfyc_schema::AutogrowTemplate,
        value: &Value,
        span: Span,
    ) {
        match value {
            Value::Handles(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.insert_autogrow_row(inputs, owner_id, full_name, tpl, i, item);
                }
            }
            Value::Const(ConstValue::List(items)) => {
                for (i, item) in items.iter().enumerate() {
                    self.insert_autogrow_row(
                        inputs,
                        owner_id,
                        full_name,
                        tpl,
                        i,
                        &Value::Const(item.clone()),
                    );
                }
            }
            _ => {
                self.diag(
                    "CCP0314",
                    span,
                    format!(
                        "autogrow input `{full_name}` expects a list literal or a compile-time constant list (a runtime list value cannot be expanded)"
                    ),
                );
                inputs.insert(full_name.to_owned(), InputValue::Defaulted);
            }
        }
    }

    fn insert_autogrow_row(
        &mut self,
        inputs: &mut BTreeMap<String, InputValue>,
        owner_id: &str,
        full_name: &str,
        tpl: &comfyc_schema::AutogrowTemplate,
        row: usize,
        item: &Value,
    ) {
        let key = format!("{}.{}", full_name, tpl.expanded_name(row));
        match item {
            // 定数行は primitive ノードを介してリンクする (workflow.json で行を
            // リンクとして表現でき、実機の GLSLShader ワークフローと同じ形になる)。
            Value::Const(c) => {
                if let Some(class) = primitive_class_for_const(c) {
                    let node_id = self.push_primitive_node(
                        owner_id,
                        full_name,
                        row,
                        class,
                        InputValue::Const(c.clone()),
                    );
                    inputs.insert(
                        key,
                        InputValue::Link {
                            node: node_id,
                            slot: 0,
                        },
                    );
                } else {
                    inputs.insert(key, InputValue::Const(c.clone()));
                }
            }
            // graph param は値を持たないので、param への参照を value に持つ
            // primitive ノードを経由させる。これにより workflow では行がリンクになり、
            // prompt/recipe では primitive ノードの value が param として差し替え可能になる。
            Value::Param(index) => self.insert_autogrow_param_row(
                inputs,
                key,
                owner_id,
                full_name,
                row,
                tpl,
                *index,
                InputValue::Param {
                    index: *index,
                    format: None,
                },
            ),
            Value::ColorParam { index, format } => self.insert_autogrow_param_row(
                inputs,
                key,
                owner_id,
                full_name,
                row,
                tpl,
                *index,
                InputValue::Param {
                    index: *index,
                    format: format.clone(),
                },
            ),
            Value::SeedParam(index) => self.insert_autogrow_param_row(
                inputs,
                key,
                owner_id,
                full_name,
                row,
                tpl,
                *index,
                InputValue::Param {
                    index: *index,
                    format: None,
                },
            ),
            _ => {
                let elem_kind = autogrow_element_kind(tpl);
                inputs.insert(key, input_value_for(item, elem_kind.as_ref()));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_autogrow_param_row(
        &mut self,
        inputs: &mut BTreeMap<String, InputValue>,
        key: String,
        owner_id: &str,
        full_name: &str,
        row: usize,
        tpl: &comfyc_schema::AutogrowTemplate,
        index: u32,
        param_input: InputValue,
    ) {
        let default = self
            .params
            .iter()
            .find(|p| p.index == index)
            .and_then(|p| p.default.as_ref());
        let class = default
            .and_then(primitive_class_for_const)
            .or_else(|| primitive_class_for_element_ty(&tpl.element_ty));
        match class {
            Some(class) => {
                let node_id =
                    self.push_primitive_node(owner_id, full_name, row, class, param_input);
                inputs.insert(
                    key,
                    InputValue::Link {
                        node: node_id,
                        slot: 0,
                    },
                );
            }
            None => {
                inputs.insert(key, param_input);
            }
        }
    }

    fn push_primitive_node(
        &mut self,
        owner_id: &str,
        full_name: &str,
        row: usize,
        class: &str,
        value: InputValue,
    ) -> String {
        let node_id = format!("{owner_id}-{full_name}-{row}-primitive");
        let mut node_inputs = BTreeMap::new();
        node_inputs.insert("value".to_string(), value);
        self.nodes.push(Node {
            id: node_id.clone(),
            class: class.to_string(),
            inputs: node_inputs,
        });
        node_id
    }
}

/// autogrow の 1 行を表す primitive ノードのクラス (定数値の型から決める)。
fn primitive_class_for_const(value: &ConstValue) -> Option<&'static str> {
    match value {
        ConstValue::Float(_) => Some("PrimitiveFloat"),
        ConstValue::Int(_) => Some("PrimitiveInt"),
        ConstValue::Str(_) => Some("PrimitiveString"),
        ConstValue::Bool(_) => Some("PrimitiveBoolean"),
        ConstValue::List(_) => None,
    }
}

/// autogrow 要素のスキーマ型から primitive ノードのクラスを決める。
/// 既定値を持たない graph param や、値の型と要素型がずれる場合のフォールバック。
fn primitive_class_for_element_ty(ty: &str) -> Option<&'static str> {
    match ty.to_ascii_uppercase().as_str() {
        "FLOAT" => Some("PrimitiveFloat"),
        "INT" => Some("PrimitiveInt"),
        "STRING" | "*" => Some("PrimitiveString"),
        "BOOLEAN" | "BOOL" => Some("PrimitiveBoolean"),
        _ => None,
    }
}

/// autogrow 要素の InputKind (forceInput の場合は Socket 扱い)。
fn autogrow_element_kind(tpl: &comfyc_schema::AutogrowTemplate) -> Option<InputKind> {
    let opts = tpl.element_opts.as_ref();
    let force = opts.is_some_and(|o| {
        o.get("forceInput")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    });
    if force {
        Some(InputKind::Socket {
            ty: tpl.element_ty.clone(),
        })
    } else {
        None
    }
}

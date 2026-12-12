//! ComfyUI `/object_info` の正規化 (M0)。
//!
//! 仕様: `docs/design/02-architecture.md` §4.2、`docs/research/object-info-schema.md` §7。
//! v3 API ノードもサーバ側で v1 形に変換されて返るため、本クレートは v1 形だけを読む。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// ウィジェット定数値 (スキーマ側表現)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ConstValue {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    List(Vec<ConstValue>),
}

/// widget 入力の値の型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TypeRef {
    Int,
    Float,
    Str,
    Bool,
    /// COMBO の選択肢 (正準語彙への束ねは型検査層で行う)。
    Enum {
        options: Vec<ConstValue>,
    },
    /// `{"remote": {...}}` 形式 COMBO。候補はサーバ実行時に解決されるため不明。
    RemoteCombo,
    /// `"*"` ワイルドカード。
    Any,
}

/// 数値 widget の範囲情報。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub min: Option<ConstValue>,
    pub max: Option<ConstValue>,
    pub step: Option<ConstValue>,
    pub round: Option<f64>,
}

/// bool-enum 吸収時の逆写像 (01 §3.2.2)。
/// 例: options `["enable", "disable"]` → ソースでは `bool`、emit 時に "enable"/"disable" へ。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoolMap {
    pub on: String,
    pub off: String,
}

/// `COMFY_AUTOGROW_V3` のテンプレート (GLSLShader の `images` 等)。
/// 言語では `list<要素型>` として表し、emit 時に `prefix0`/`prefix1` …
/// という展開名へ変換する (03 §4.2 の動的入力)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutogrowTemplate {
    pub prefix: String,
    /// `names` 形式の展開名一覧 (例: ComfyMathExpression の `values.a`/`values.b`)。
    /// `prefix` 形式の場合は空で、展開名は `prefix + インデックス` になる。
    #[serde(default)]
    pub names: Vec<String>,
    pub min: u32,
    pub max: u32,
    pub element_ty: String,
    pub element_opts: Option<Value>,
}

impl AutogrowTemplate {
    /// i 番目の展開サフィックス (`image0` / `a` 等)。
    pub fn expanded_name(&self, i: usize) -> String {
        match self.names.get(i) {
            Some(n) => n.clone(),
            None => format!("{}{i}", self.prefix),
        }
    }
}

/// `COMFY_DYNAMICCOMBO_V3` の選択肢 (GLSLShader の `size_mode` 等)。
/// 言語では `key` の Enum 値として表し、選択肢ごとのサブ入力はドット名
/// (`size_mode.width` 等) で書く。サブ入力の完全な仕様を再帰的に保持する
/// (型・必須区分・既定値・入れ子の AUTOGROW/DYNAMICCOMBO を含む)。
/// サーバ側のワイヤ形式も同じドット平坦キーである
/// (`docs/research/dynamiccombo-v3.md` §1-5)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicComboChoice {
    pub key: String,
    #[serde(default)]
    pub inputs: Vec<DynamicComboSubInput>,
}

/// DYNAMICCOMBO 選択肢のサブ入力 1 件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicComboSubInput {
    pub name: String,
    pub required: bool,
    pub kind: InputKind,
}

/// `COMFY_DYNAMICGROUP_V3` のテンプレート (LoadLoraModel の `loras` 等)。
/// 言語では `<group>.<index>.<field>` というドット付き引数名で書き、
/// サーバのワイヤ形式も同じ形である。フィールドはウィジェットのみ
/// (forceInput・入れ子不可) で、行ごとに required/optional が決まる。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicGroupTemplate {
    pub min: u32,
    pub max: u32,
    pub fields: Vec<DynamicComboSubInput>,
}

impl WidgetSpec {
    /// 選択肢キーに対応する選択肢 (DYNAMICCOMBO の場合)。
    pub fn dynamic_choice(&self, key: &str) -> Option<&DynamicComboChoice> {
        self.dynamic_choices
            .as_ref()
            .and_then(|cs| cs.iter().find(|c| c.key == key))
    }

    /// ドットパス (`["codec", "encoding", "crf"]` 等) に対応するサブ入力の種別。
    /// 全選択肢の和集合から探す (キーが定数でない場合の型解決用)。
    /// 途中に DYNAMICCOMBO のサブ入力がある場合は再帰する。
    pub fn dynamic_sub_kind(&self, path: &[&str]) -> Option<&InputKind> {
        let choices = self.dynamic_choices.as_ref()?;
        find_sub_in_choices(choices, path)
    }
}

fn find_sub_in_choices<'a>(
    choices: &'a [DynamicComboChoice],
    path: &[&str],
) -> Option<&'a InputKind> {
    let (head, rest) = path.split_first()?;
    let sub = choices
        .iter()
        .flat_map(|c| c.inputs.iter())
        .find(|s| s.name == *head)?;
    if rest.is_empty() {
        return Some(&sub.kind);
    }
    match &sub.kind {
        InputKind::Widget { spec, .. } => {
            let nested = spec.dynamic_choices.as_ref()?;
            find_sub_in_choices(nested, rest)
        }
        _ => None,
    }
}

/// widget の付随仕様。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WidgetSpec {
    pub default: Option<ConstValue>,
    pub range: Option<Range>,
    pub options: Option<Vec<ConstValue>>,
    pub multiline: bool,
    pub upload: bool,
    /// 動的 combo (サーバ起動時に解決されるファイル一覧など)。
    pub dynamic: bool,
    /// `{"remote": {...}}` COMBO。
    pub remote: bool,
    pub control_after_generate: bool,
    /// `socketless: true` のウィジェット (CURVE/COLOR 等の JS エディタ入力)。
    /// ソケット接続はできず、表現できない既定オブジェクトは省略される。
    pub socketless: bool,
    pub tooltip: Option<String>,
    pub bool_map: Option<BoolMap>,
    /// `COMFY_AUTOGROW_V3` テンプレート (あれば)。入力は list として扱う。
    pub autogrow: Option<AutogrowTemplate>,
    /// `COMFY_DYNAMICCOMBO_V3` の選択肢 (あれば)。言語では Enum として扱う。
    pub dynamic_choices: Option<Vec<DynamicComboChoice>>,
    /// `COMFY_DYNAMICGROUP_V3` テンプレート (あれば)。`<group>.<index>.<field>` で書く。
    #[serde(default)]
    pub dynamic_group: Option<DynamicGroupTemplate>,
}

impl WidgetSpec {
    fn from_opts(opts: Option<&Value>) -> Self {
        let mut spec = WidgetSpec::default();
        let Some(opts) = opts else { return spec };
        spec.default = opts.get("default").and_then(const_from_value);
        spec.multiline = flag(opts, "multiline");
        spec.upload = flag(opts, "image_upload");
        spec.dynamic = flag(opts, "dynamic");
        spec.socketless = flag(opts, "socketless");
        spec.control_after_generate = flag(opts, "control_after_generate");
        spec.tooltip = opts
            .get("tooltip")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let min = opts.get("min").and_then(const_from_value);
        let max = opts.get("max").and_then(const_from_value);
        let step = opts.get("step").and_then(const_from_value);
        let round = opts.get("round").and_then(Value::as_f64);
        if min.is_some() || max.is_some() || step.is_some() || round.is_some() {
            spec.range = Some(Range {
                min,
                max,
                step,
                round,
            });
        }
        spec
    }
}

/// 正規化済み入力の種類。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InputKind {
    /// ソケット接続専用。`ty` は生の型名 (`"MODEL"`, `"*"`、multi-type 文字列など)。
    /// TODO(M1): multi-type `"FLOAT,INT"` の分割と forceInput 時のプリミティブ型付け。
    Socket {
        ty: String,
    },
    Widget {
        ty: TypeRef,
        spec: WidgetSpec,
    },
    /// 言語からは設定不可 (サーバが注入)。通常はグループ側で名前だけ保持する。
    Hidden,
}

/// 1 入力の正規化結果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputSpec {
    pub name: String,
    pub kind: InputKind,
}

impl InputSpec {
    /// ソケット型が IMAGE (単一または multi-type に IMAGE を含む) か。
    pub fn ty_is_image(&self) -> bool {
        if let InputKind::Socket { ty } = &self.kind {
            ty.split(',')
                .any(|t| t.trim().eq_ignore_ascii_case("IMAGE"))
        } else {
            false
        }
    }

    /// `COMFY_AUTOGROW_V3` の要素型名 (例: `"IMAGE"`, `"FLOAT"`)。
    pub fn autogrow_element_ty(&self) -> Option<&str> {
        if let InputKind::Widget { spec, .. } = &self.kind {
            spec.autogrow.as_ref().map(|t| t.element_ty.as_str())
        } else {
            None
        }
    }

    /// `COMFY_AUTOGROW_V3` のテンプレート (あれば)。
    pub fn autogrow_template(&self) -> Option<&AutogrowTemplate> {
        if let InputKind::Widget { spec, .. } = &self.kind {
            spec.autogrow.as_ref()
        } else {
            None
        }
    }
}

/// 1 ノードクラスのスキーマ。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeSchema {
    pub class: String,
    pub display_name: String,
    pub description: String,
    pub category: String,
    pub inputs_required: Vec<InputSpec>,
    pub inputs_optional: Vec<InputSpec>,
    /// hidden 入力名 (自動注入のため言語からは設定不可)。
    pub inputs_hidden: Vec<String>,
    /// widget 出力順の権威ソース (`input_order` をフラット化したもの)。
    pub input_order: Vec<String>,
    pub outputs: Vec<String>,
    pub output_names: Vec<String>,
    pub output_node: bool,
    pub deprecated: bool,
    /// 提供元モジュール (`python_module`、例: `comfy_extras.nodes_images`、
    /// `custom_nodes.impact_pack`)。無いエントリは空。
    #[serde(default)]
    pub python_module: String,
    /// COMFY_MATCHTYPE_V3 出力の型追随: (出力インデックス, 連携する入力名一覧)。
    /// 出力型は接続された入力の型に従う (例: ImageBlur は IMAGE/MASK をそのまま返す)。
    /// 同一 template_id を複数入力が共有するノード (ComfySwitchNode 等) では
    /// 全入力名を保持し、接続型が一意な場合のみ追随させる。
    #[serde(default)]
    pub matchtype_outputs: Vec<(usize, Vec<String>)>,
}

/// 正規化済みスキーマ一式 (キー = クラス名)。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SchemaSet {
    pub nodes: BTreeMap<String, NodeSchema>,
}

impl SchemaSet {
    pub fn get(&self, class: &str) -> Option<&NodeSchema> {
        self.nodes.get(class)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// スキーマ全体の fingerprint (`sha256:<hex>`)。
    ///
    /// 02 §4.1 の定義 `sha256(sorted(class_name + input 構造))` に対応する。
    /// `BTreeMap` の順序と serde の決定的シリアライズにより、
    /// 同一スキーマからは常に同一値が得られ、bundle の `schema_fingerprint`
    /// やサーバ同期時の差分検出に使う (02 §4.4)。
    pub fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let bytes = serde_json::to_vec(self).expect("SchemaSet serialization is infallible");
        let digest = Sha256::digest(&bytes);
        let mut out = String::with_capacity(7 + digest.len() * 2);
        out.push_str("sha256:");
        for b in digest.iter() {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }
}

/// [`SchemaSet::fingerprint`] の自由関数版。
pub fn fingerprint(set: &SchemaSet) -> String {
    set.fingerprint()
}

/// `/object_info` レスポンス全体 (Value) を正規化する。
///
/// 壊れたエントリ (型が想定と違うもの) はスキップする — サーバ側 `node_info` も
/// 例外ノードをログのみでスキップする仕様に合わせる。
pub fn normalize_object_info(root: &Value) -> SchemaSet {
    let mut set = SchemaSet::default();
    let Some(map) = root.as_object() else {
        return set;
    };
    for (class, entry) in map {
        if let Some(node) = normalize_node(class, entry) {
            set.nodes.insert(class.clone(), node);
        }
    }
    set
}

fn normalize_node(class: &str, entry: &Value) -> Option<NodeSchema> {
    let input = entry.get("input")?;
    let mut node = NodeSchema {
        class: class.to_owned(),
        display_name: entry
            .get("display_name")
            .and_then(Value::as_str)
            .unwrap_or(class)
            .to_owned(),
        description: entry
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        category: entry
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("sd")
            .to_owned(),
        python_module: entry
            .get("python_module")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        output_node: flag(entry, "output_node"),
        deprecated: flag(entry, "deprecated"),
        ..Default::default()
    };

    if let Some(groups) = input.as_object() {
        for (group, specs) in groups {
            let Some(specs) = specs.as_object() else {
                continue;
            };
            match group.as_str() {
                "required" | "optional" => {
                    let list = normalize_group(specs);
                    if group == "required" {
                        node.inputs_required = list;
                    } else {
                        node.inputs_optional = list;
                    }
                }
                "hidden" => {
                    node.inputs_hidden = specs.keys().cloned().collect();
                }
                _ => {}
            }
        }
    }

    // input_order は {グループ: [名前列]} 形式。JSON 順にフラット化する。
    if let Some(order) = entry.get("input_order").and_then(Value::as_object) {
        for names in order.values() {
            if let Some(names) = names.as_array() {
                for name in names.iter().filter_map(Value::as_str) {
                    node.input_order.push(name.to_owned());
                }
            }
        }
    }
    if node.input_order.is_empty() {
        node.input_order = node
            .inputs_required
            .iter()
            .chain(node.inputs_optional.iter())
            .map(|i| i.name.clone())
            .collect();
    }

    // COMFY_MATCHTYPE_V3 出力は output_matchtypes で入力型に従うため、
    // 静的にはワイルドカードとして扱う (接続は警告付きで通る)。
    node.outputs = str_array(entry.get("output"))
        .into_iter()
        .map(|t| {
            if t == "COMFY_MATCHTYPE_V3" {
                "*".to_owned()
            } else {
                t
            }
        })
        .collect();
    node.output_names = str_array(entry.get("output_name"));
    if node.output_names.is_empty() {
        node.output_names = node.outputs.clone();
    }

    // COMFY_MATCHTYPE_V3 のテンプレート連携を記録する:
    // template_id → 入力名 の対応を作り、output_matchtypes の位置と結ぶ。
    {
        let mut template_id_to_input: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        if let Some(groups) = input.as_object() {
            for group in ["required", "optional"] {
                if let Some(specs) = groups.get(group).and_then(Value::as_object) {
                    for (name, spec) in specs {
                        let is_matchtype = spec
                            .as_array()
                            .and_then(|a| a.first())
                            .and_then(Value::as_str)
                            .is_some_and(|t| t == "COMFY_MATCHTYPE_V3");
                        if is_matchtype {
                            if let Some(tid) = spec
                                .as_array()
                                .and_then(|a| a.get(1))
                                .and_then(|o| o.pointer("/template/template_id"))
                                .and_then(Value::as_str)
                            {
                                template_id_to_input
                                    .entry(tid.to_owned())
                                    .or_default()
                                    .push(name.clone());
                            }
                        }
                    }
                }
            }
        }
        if let Some(mts) = entry.get("output_matchtypes").and_then(Value::as_array) {
            for (idx, tid) in mts.iter().enumerate() {
                if let Some(tid) = tid.as_str() {
                    if let Some(input_names) = template_id_to_input.get(tid) {
                        node.matchtype_outputs
                            .push((idx, input_names.clone()));
                    }
                }
            }
        }
    }
    Some(node)
}

fn normalize_group(specs: &serde_json::Map<String, Value>) -> Vec<InputSpec> {
    specs
        .iter()
        .map(|(name, spec)| InputSpec {
            name: name.clone(),
            kind: normalize_spec(spec),
        })
        .collect()
}

fn str_array(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn const_from_value(v: &Value) -> Option<ConstValue> {
    match v {
        Value::Bool(b) => Some(ConstValue::Bool(*b)),
        Value::Number(n) => n
            .as_i64()
            .map(ConstValue::Int)
            .or_else(|| n.as_f64().map(ConstValue::Float)),
        Value::String(s) => Some(ConstValue::Str(s.clone())),
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(const_from_value(item)?);
            }
            Some(ConstValue::List(out))
        }
        _ => None,
    }
}

/// 1 入力仕様 (`("TYPE", {opts})` / 裸リスト / 裸文字列) を正規化する。
fn normalize_spec(spec: &Value) -> InputKind {
    // 旧形式 combo: [["a", "b", ...]] または [["a", ...], {opts}] (LoadImage.image 等)
    if let Some(arr) = spec.as_array() {
        if let Some(first) = arr.first() {
            if let Some(options) = first.as_array() {
                let options: Vec<ConstValue> =
                    options.iter().filter_map(const_from_value).collect();
                let inherited = arr.get(1).map(|o| WidgetSpec::from_opts(Some(o)));
                return enum_or_bool_widget(options, inherited);
            }
        }
        // [type, opts?] 形式
        let ty = arr.first().and_then(Value::as_str).unwrap_or("");
        let opts = arr.get(1);
        return normalize_typed(ty, opts);
    }
    // 裸文字列: "MODEL" など
    if let Some(ty) = spec.as_str() {
        return normalize_typed(ty, None);
    }
    InputKind::Socket { ty: "*".to_owned() }
}

fn normalize_typed(ty: &str, opts: Option<&Value>) -> InputKind {
    // `COMFY_AUTOGROW_V3` / `COMFY_DYNAMICCOMBO_V3` (v3 の動的入力)。
    // 旧 API 変換後もこの型名で残る (GLSLShader 等)。
    // AUTOGROW は言語の `list<要素型>` として扱い、emit 時に
    // `prefix0`/`prefix1` … の展開名へ変換する。
    if ty == "COMFY_AUTOGROW_V3" {
        let mut spec = spec_with(opts);
        spec.autogrow = opts.and_then(parse_autogrow_template);
        // 要素型はテンプレート側。widget としては list なので Any を置く
        // (型検査は check_widget の autogrow 分岐で行う)。
        return InputKind::Widget {
            ty: TypeRef::Any,
            spec,
        };
    }
    if ty.starts_with("COMFY_DYNAMICCOMBO_") {
        // V3/V4 等の世代差は型名 prefix で吸収する (options の shape が同じ前提)。
        // キーは bool ペア (on/off 等) に一致しても bool 吸収しない:
        // 選択肢ごとのサブ入力という判別情報が失われるため (実フィクスチャに
        // 34件の該当がある)。キーは常に文字列の Enum として検証する。
        let mut spec = spec_with(opts);
        let choices = opts
            .and_then(|o| o.get("options"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        let key = c.get("key")?.as_str()?.to_owned();
                        let mut inputs = Vec::new();
                        for (required, group) in [(true, "required"), (false, "optional")] {
                            if let Some(obj) = c
                                .get("inputs")
                                .and_then(|i| i.get(group))
                                .and_then(Value::as_object)
                            {
                                for (name, sub_spec) in obj {
                                    inputs.push(DynamicComboSubInput {
                                        name: name.clone(),
                                        required,
                                        kind: normalize_spec(sub_spec),
                                    });
                                }
                            }
                        }
                        Some(DynamicComboChoice { key, inputs })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let options: Vec<ConstValue> = choices
            .iter()
            .map(|c| ConstValue::Str(c.key.clone()))
            .collect();
        spec.options = Some(options.clone());
        spec.dynamic_choices = Some(choices);
        return InputKind::Widget {
            ty: TypeRef::Enum { options },
            spec,
        };
    }

    if ty.starts_with("COMFY_DYNAMICGROUP_") {
        // 行テンプレート (LoadLoraModel.loras 等)。フィールド仕様を保持し、
        // 言語では `<group>.<index>.<field>` のドット付き引数名で書く。
        let mut spec = spec_with(opts);
        let mut fields = Vec::new();
        for (required, group) in [(true, "required"), (false, "optional")] {
            if let Some(obj) = opts
                .and_then(|o| o.get("template"))
                .and_then(|t| t.get(group))
                .and_then(Value::as_object)
            {
                for (name, sub_spec) in obj {
                    fields.push(DynamicComboSubInput {
                        name: name.clone(),
                        required,
                        kind: normalize_spec(sub_spec),
                    });
                }
            }
        }
        let min = opts
            .and_then(|o| o.get("min"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let max = opts
            .and_then(|o| o.get("max"))
            .and_then(Value::as_u64)
            .unwrap_or(20) as u32;
        spec.dynamic_group = Some(DynamicGroupTemplate { min, max, fields });
        return InputKind::Widget {
            ty: TypeRef::Any,
            spec,
        };
    }

    if ty == "COMFY_MATCHTYPE_V3" {
        // テンプレート型 (例: ResizeImageMaskNode.input は IMAGE|MASK)。
        // 許容型リストをそのままソケット型として保持する。
        let allowed = opts
            .and_then(|o| o.pointer("/template/allowed_types"))
            .and_then(Value::as_str)
            .unwrap_or("*")
            .to_owned();
        return InputKind::Socket { ty: allowed };
    }

    // socketless: JS エディタ専用ウィジェット (CURVE/COLOR 等)。
    // ソケットではなくウィジェットとして扱う。プリミティブ型は通常通り写像し、
    // それ以外は Any (値は型検査しない。省略時はサーバ既定が使われる)。
    if opts.is_some_and(|o| flag(o, "socketless")) {
        let spec = spec_with(opts);
        let ty_ref = match ty {
            "INT" => TypeRef::Int,
            "FLOAT" => TypeRef::Float,
            "STRING" | "COLOR" => TypeRef::Str,
            "BOOLEAN" => TypeRef::Bool,
            "COMBO" => {
                let options = opts
                    .and_then(|o| o.get("options"))
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(const_from_value).collect())
                    .unwrap_or_default();
                return enum_or_bool_widget(options, Some(spec));
            }
            _ => TypeRef::Any,
        };
        return InputKind::Widget { ty: ty_ref, spec };
    }

    // forceInput: widget だがソケット接続可能。Socket として扱う (02 §4.2)。
    if opts.is_some_and(|o| flag(o, "forceInput")) {
        return InputKind::Socket { ty: ty.to_owned() };
    }

    let widget = |ty_ref: TypeRef| InputKind::Widget {
        ty: ty_ref,
        spec: spec_with(opts),
    };

    match ty {
        "INT" => widget(TypeRef::Int),
        "FLOAT" => widget(TypeRef::Float),
        "STRING" => widget(TypeRef::Str),
        "BOOLEAN" => widget(TypeRef::Bool),
        "COMBO" => {
            let mut spec = spec_with(opts);
            if opts.is_some_and(|o| o.get("remote").is_some()) {
                spec.remote = true;
                spec.dynamic = true;
                return InputKind::Widget {
                    ty: TypeRef::RemoteCombo,
                    spec,
                };
            }
            if let Some(options) = opts
                .and_then(|o| o.get("options"))
                .and_then(Value::as_array)
            {
                let options: Vec<ConstValue> =
                    options.iter().filter_map(const_from_value).collect();
                spec.options = Some(options.clone());
                return enum_or_bool_widget(options, Some(spec));
            }
            widget(TypeRef::Enum {
                options: Vec::new(),
            })
        }
        "*" => InputKind::Socket { ty: "*".to_owned() },
        // プリミティブ名以外 (MODEL/CLIP/…、multi-type "FLOAT,INT" を含む) はソケット。
        _ => InputKind::Socket { ty: ty.to_owned() },
    }
}

fn spec_with(opts: Option<&Value>) -> WidgetSpec {
    WidgetSpec::from_opts(opts)
}

/// `COMFY_AUTOGROW_V3` の `template` オブジェクトを解析する。
fn parse_autogrow_template(opts: &Value) -> Option<AutogrowTemplate> {
    let tpl = opts.get("template")?;
    // 展開名の形式は2種: `prefix` (image0, image1...) と `names` 明示列挙 (a, b, c...)。
    let prefix = tpl
        .get("prefix")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let names: Vec<String> = tpl
        .get("names")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if prefix.is_empty() && names.is_empty() {
        return None;
    }
    let min = tpl.get("min").and_then(Value::as_u64).unwrap_or(0) as u32;
    let max = tpl
        .get("max")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or_else(|| {
            if names.is_empty() {
                u32::MAX
            } else {
                names.len() as u32
            }
        });
    // 要素型は required / optional のどちらかにある (例: ComfyMathExpression は optional)。
    let (element_ty, element_opts) = {
        let section = |key: &str| {
            tpl.get("input")
                .and_then(|i| i.get(key))
                .and_then(Value::as_object)
                .and_then(|m| m.values().next().cloned())
        };
        let mut found = (String::new(), None);
        if let Some(spec) = section("required").or_else(|| section("optional")) {
            if let Some(arr) = spec.as_array() {
                found.0 = arr.first().and_then(Value::as_str).unwrap_or("").to_owned();
                found.1 = arr.get(1).cloned();
            } else if let Some(s) = spec.as_str() {
                found.0 = s.to_owned();
            }
        }
        found
    };
    Some(AutogrowTemplate {
        prefix,
        names,
        min,
        max,
        element_ty,
        element_opts,
    })
}

/// combo 選択肢を列挙型として widget 化する。bool-enum は `bool` へ吸収する (01 §3.2.2)。
fn enum_or_bool_widget(options: Vec<ConstValue>, inherited: Option<WidgetSpec>) -> InputKind {
    let mut spec = inherited.unwrap_or_default();
    if let Some(bool_map) = absorb_bool_enum(&options) {
        spec.bool_map = bool_map;
        spec.options = None;
        return InputKind::Widget {
            ty: TypeRef::Bool,
            spec,
        };
    }
    if spec.options.is_none() {
        spec.options = Some(options.clone());
    }
    InputKind::Widget {
        ty: TypeRef::Enum { options },
        spec,
    }
}

/// 2 値の combo が bool 的ペアなら逆写像を返す。
/// `Some(None)` = bool 値そのもの ([true, false])、`Some(Some(map))` = 文字列ペア。
fn absorb_bool_enum(options: &[ConstValue]) -> Option<Option<BoolMap>> {
    if options.len() != 2 {
        return None;
    }
    match (&options[0], &options[1]) {
        (ConstValue::Bool(_), ConstValue::Bool(_)) => Some(None),
        (ConstValue::Str(a), ConstValue::Str(b)) => {
            const PAIRS: [(&str, &str); 5] = [
                ("enable", "disable"),
                ("enabled", "disabled"),
                ("on", "off"),
                ("true", "false"),
                ("yes", "no"),
            ];
            for (on, off) in PAIRS {
                if a.eq_ignore_ascii_case(on) && b.eq_ignore_ascii_case(off) {
                    return Some(Some(BoolMap {
                        on: a.clone(),
                        off: b.clone(),
                    }));
                }
                if a.eq_ignore_ascii_case(off) && b.eq_ignore_ascii_case(on) {
                    return Some(Some(BoolMap {
                        on: b.clone(),
                        off: a.clone(),
                    }));
                }
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        json!({
            "KSampler": {
                "input": {
                    "required": {
                        "model": ["MODEL", {}],
                        "seed": ["INT", {"default": 0, "min": 0, "max": 18446744073709551615u64, "control_after_generate": true}],
                        "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
                        "cfg": ["FLOAT", {"default": 8.0, "min": 0.0, "max": 100.0, "step": 0.1}],
                        "sampler_name": [["euler", "heun", "dpmpp_2m"]],
                        "scheduler": ["COMBO", {"options": ["normal", "karras"]}],
                        "denoise": ["FLOAT", {"default": 1.0, "min": 0.0, "max": 1.0, "step": 0.01}],
                        "positive": ["CONDITIONING", {}]
                    },
                    "optional": {
                        "latent_image": ["LATENT", {}],
                        "enable_preview": [["enable", "disable"]]
                    },
                    "hidden": {
                        "unique_id": ["STRING", {}],
                        "prompt": ["STRING", {}]
                    }
                },
                "input_order": {
                    "required": ["model", "seed", "steps", "cfg", "sampler_name", "scheduler", "denoise", "positive"],
                    "optional": ["latent_image", "enable_preview"]
                },
                "output": ["LATENT"],
                "output_name": ["LATENT"],
                "name": "KSampler",
                "display_name": "KSampler",
                "category": "sampling"
            },
            "LoadImageOutput": {
                "input": {
                    "required": {
                        "image": ["COMBO", {"remote": {"route": "/internal/files/output"}}]
                    }
                },
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            }
        })
    }

    fn input<'a>(set: &'a SchemaSet, class: &str, name: &str) -> &'a InputSpec {
        let node = set.get(class).expect("node must exist");
        node.inputs_required
            .iter()
            .chain(node.inputs_optional.iter())
            .find(|i| i.name == name)
            .unwrap_or_else(|| panic!("input {name} must exist"))
    }

    #[test]
    fn normalizes_int_range_and_control_after_generate() {
        let set = normalize_object_info(&fixture());
        match &input(&set, "KSampler", "seed").kind {
            InputKind::Widget {
                ty: TypeRef::Int,
                spec,
            } => {
                assert!(spec.control_after_generate);
                assert_eq!(spec.default, Some(ConstValue::Int(0)));
                let range = spec.range.as_ref().expect("range");
                assert_eq!(range.min, Some(ConstValue::Int(0)));
            }
            other => panic!("seed should be INT widget, got {other:?}"),
        }
    }

    #[test]
    fn normalizes_old_and_new_combo_forms() {
        let set = normalize_object_info(&fixture());
        let old = &input(&set, "KSampler", "sampler_name").kind;
        let new = &input(&set, "KSampler", "scheduler").kind;
        for kind in [old, new] {
            assert!(
                matches!(
                    kind,
                    InputKind::Widget {
                        ty: TypeRef::Enum { .. },
                        ..
                    }
                ),
                "combo must normalize to Enum, got {kind:?}"
            );
        }
    }

    #[test]
    fn absorbs_bool_enum_combo() {
        let set = normalize_object_info(&fixture());
        match &input(&set, "KSampler", "enable_preview").kind {
            InputKind::Widget {
                ty: TypeRef::Bool,
                spec,
            } => {
                let map = spec.bool_map.as_ref().expect("bool_map");
                assert_eq!(map.on, "enable");
                assert_eq!(map.off, "disable");
            }
            other => panic!("enable/disable combo should absorb to bool, got {other:?}"),
        }
    }

    #[test]
    fn remote_combo_becomes_remote_type() {
        let set = normalize_object_info(&fixture());
        match &input(&set, "LoadImageOutput", "image").kind {
            InputKind::Widget {
                ty: TypeRef::RemoteCombo,
                spec,
            } => {
                assert!(spec.remote && spec.dynamic);
            }
            other => panic!("remote COMBO expected, got {other:?}"),
        }
    }

    #[test]
    fn socket_and_hidden_inputs_are_classified() {
        let set = normalize_object_info(&fixture());
        assert_eq!(
            input(&set, "KSampler", "model").kind,
            InputKind::Socket {
                ty: "MODEL".to_owned()
            }
        );
        let node = set.get("KSampler").expect("KSampler");
        assert!(node.inputs_hidden.contains(&"unique_id".to_owned()));
        assert_eq!(node.input_order[0], "model");
        assert_eq!(node.outputs, vec!["LATENT".to_owned()]);
    }

    #[test]
    fn fingerprint_is_stable_and_sensitive() {
        let base = normalize_object_info(&fixture());
        let again = normalize_object_info(&fixture());
        let fp = base.fingerprint();
        assert!(fp.starts_with("sha256:"));
        assert_eq!(fp.len(), 7 + 64);
        assert_eq!(fp, again.fingerprint());
        assert_eq!(fp, fingerprint(&base));

        let mut changed = base.clone();
        let node = changed.nodes.get_mut("KSampler").expect("KSampler");
        for input in &mut node.inputs_required {
            if input.name == "steps" {
                if let InputKind::Widget { spec, .. } = &mut input.kind {
                    spec.default = Some(ConstValue::Int(30));
                }
            }
        }
        assert_ne!(fp, changed.fingerprint());
    }

    #[test]
    fn normalizes_autogrow_dynamiccombo_and_socketless() {
        let set = normalize_object_info(&json!({
            "GLSLShader": {
                "input": { "required": {
                    "fragment_shader": ["STRING", {"default": "void main(){}"}],
                    "size_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                        {"key": "from_input", "inputs": {"required": {}}},
                        {"key": "custom", "inputs": {"required": {"width": ["INT", {"default": 512}]}}}
                    ]}],
                    "images": ["COMFY_AUTOGROW_V3", {"template": {
                        "input": {"required": {"image": ["IMAGE", {}]}},
                        "prefix": "image", "min": 1, "max": 5
                    }}],
                    "floats": ["COMFY_AUTOGROW_V3", {"template": {
                        "input": {"required": {"float": ["FLOAT", {"default": 0.0, "forceInput": true}]}},
                        "prefix": "u_float", "min": 0, "max": 20
                    }}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE0"]
            },
            "CurveEditor": {
                "input": { "required": {
                    "curve": ["CURVE", {"default": {"points": [[0.0, 0.0], [1.0, 1.0]]}, "socketless": true}]
                }},
                "output": ["CURVE"],
                "output_name": ["curve"]
            }
        }));

        let glsl = set.get("GLSLShader").expect("GLSLShader");
        let images = input(&set, "GLSLShader", "images");
        let tpl = images.autogrow_template().expect("images autogrow");
        assert_eq!(tpl.prefix, "image");
        assert_eq!(tpl.min, 1);
        assert_eq!(tpl.max, 5);
        assert_eq!(tpl.element_ty, "IMAGE");
        assert!(
            images.ty_is_image() == false,
            "base autogrow itself is a list widget"
        );

        let floats = input(&set, "GLSLShader", "floats");
        let ftpl = floats.autogrow_template().expect("floats autogrow");
        assert_eq!(ftpl.element_ty, "FLOAT");
        assert_eq!(ftpl.min, 0);
        assert_eq!(ftpl.expanded_name(2), "u_float2");

        // `names` 形式 (ComfyMathExpression): prefix は無く展開名は列挙から取る。
        let set2 = normalize_object_info(&json!({
            "ComfyMathExpression": {
                "input": { "required": {
                    "expression": ["STRING", {"default": "a + b"}],
                    "values": ["COMFY_AUTOGROW_V3", {"template": {
                        "input": {"required": {}, "optional": {"value": ["FLOAT,INT,BOOLEAN", {}]}},
                        "names": ["a", "b", "c"], "min": 1
                    }}]
                }},
                "output": ["FLOAT", "INT", "BOOLEAN"],
                "output_name": ["FLOAT", "INT", "BOOL"]
            }
        }));
        let values = input(&set2, "ComfyMathExpression", "values");
        let vtpl = values.autogrow_template().expect("values autogrow");
        assert_eq!(vtpl.names, vec!["a", "b", "c"]);
        assert_eq!(vtpl.expanded_name(0), "a");
        assert_eq!(vtpl.expanded_name(2), "c");
        assert_eq!(vtpl.max, 3);
        assert_eq!(vtpl.element_ty, "FLOAT,INT,BOOLEAN");

        match &input(&set, "GLSLShader", "size_mode").kind {
            InputKind::Widget {
                ty: TypeRef::Enum { options },
                spec,
            } => {
                assert!(spec.dynamic_choices.is_some());
                assert_eq!(options.len(), 2);
                // サブ入力の完全な仕様 (型・必須区分・既定値) が保持されること。
                let custom = spec.dynamic_choice("custom").expect("custom choice");
                assert_eq!(custom.inputs.len(), 1);
                let width = &custom.inputs[0];
                assert_eq!(width.name, "width");
                assert!(width.required);
                match &width.kind {
                    InputKind::Widget {
                        ty: TypeRef::Int,
                        spec: w,
                    } => {
                        assert_eq!(w.default, Some(ConstValue::Int(512)));
                    }
                    other => panic!("width must be INT widget, got {other:?}"),
                }
                let from_input = spec
                    .dynamic_choice("from_input")
                    .expect("from_input choice");
                assert!(from_input.inputs.is_empty());
                // ドットパスの和集合解決。
                assert!(matches!(
                    spec.dynamic_sub_kind(&["width"]),
                    Some(InputKind::Widget {
                        ty: TypeRef::Int,
                        ..
                    })
                ));
            }
            other => panic!("size_mode must be a dynamiccombo Enum widget, got {other:?}"),
        }

        match &input(&set, "CurveEditor", "curve").kind {
            InputKind::Widget {
                ty: TypeRef::Any,
                spec,
            } => {
                assert!(spec.socketless, "CURVE must be socketless widget");
            }
            other => panic!("CurveEditor.curve must be socketless Any widget, got {other:?}"),
        }
        let _ = glsl;
    }

    /// DYNAMICCOMBO のキーが bool ペアでも bool 吸収されず、入れ子サブ入力と
    /// 世代違いの型名 (V4) も同じ形で保持されること。
    #[test]
    fn dynamiccombo_bool_pair_keys_not_absorbed_and_nested() {
        let set = normalize_object_info(&json!({
            "TextGen": {
                "input": { "required": {
                    "sampling_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                        {"key": "on", "inputs": {"required": {"temperature": ["FLOAT", {"default": 0.7}]}}},
                        {"key": "off", "inputs": {"required": {}}}
                    ]}],
                    "format": ["COMFY_DYNAMICCOMBO_V4", {"options": [
                        {"key": "mp4", "inputs": {"required": {"codec": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                            {"key": "h264", "inputs": {"required": {"crf": ["INT", {"default": 18}]}, "optional": {"preset": ["STRING", {}]}}}
                        ]}]}}}
                    ]}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            }
        }));
        match &input(&set, "TextGen", "sampling_mode").kind {
            InputKind::Widget {
                ty: TypeRef::Enum { options },
                spec,
            } => {
                assert_eq!(options.len(), 2);
                assert!(
                    spec.bool_map.is_none(),
                    "dynamiccombo keys must not absorb to bool"
                );
            }
            other => panic!("sampling_mode must stay Enum, got {other:?}"),
        }
        let format_spec = match &input(&set, "TextGen", "format").kind {
            InputKind::Widget { spec, .. } => spec,
            other => panic!("format must be widget, got {other:?}"),
        };
        // 入れ子: format.codec.encoding 相当のドットパス解決 (codec の選択肢 h264 の子)。
        assert!(matches!(
            format_spec.dynamic_sub_kind(&["codec"]),
            Some(InputKind::Widget { spec, .. }) if spec.dynamic_choices.is_some()
        ));
        assert!(matches!(
            format_spec.dynamic_sub_kind(&["codec", "crf"]),
            Some(InputKind::Widget {
                ty: TypeRef::Int,
                ..
            })
        ));
        assert!(matches!(
            format_spec.dynamic_sub_kind(&["codec", "preset"]),
            Some(InputKind::Widget {
                ty: TypeRef::Str,
                ..
            })
        ));
        let codec_choice = format_spec
            .dynamic_sub_kind(&["codec"])
            .expect("codec kind");
        match codec_choice {
            InputKind::Widget { spec, .. } => {
                let h264 = spec.dynamic_choice("h264").expect("h264 choice");
                assert!(h264.inputs[0].required, "crf is required");
                assert!(!h264.inputs[1].required, "preset is optional");
            }
            other => panic!("codec must be widget, got {other:?}"),
        }
    }

    /// COMFY_MATCHTYPE_V3 の出力が output_matchtypes で入力に連携されること。
    #[test]
    fn matchtype_output_linkage_is_recorded() {
        let set = normalize_object_info(&json!({
            "ImageBlur": {
                "input": { "required": {
                    "image": ["COMFY_MATCHTYPE_V3", {"template": {"template_id": "input_type", "allowed_types": "IMAGE,MASK"}}]
                }},
                "output": ["COMFY_MATCHTYPE_V3"],
                "output_name": ["blurred"],
                "output_matchtypes": ["input_type"]
            }
        }));
        let node = set.get("ImageBlur").expect("ImageBlur");
        assert_eq!(node.outputs, vec!["*"]);
        assert_eq!(
            node.matchtype_outputs,
            vec![(0, vec!["image".to_owned()])]
        );
        match &node.inputs_required[0].kind {
            InputKind::Socket { ty } => assert_eq!(ty, "IMAGE,MASK"),
            other => panic!("matchtype input must stay multi-type socket, got {other:?}"),
        }
    }

    /// COMFY_DYNAMICGROUP_V3 のテンプレートが保持されること。
    #[test]
    fn dynamicgroup_template_is_retained() {
        let set = normalize_object_info(&json!({
            "LoadLoraModel": {
                "input": { "required": {
                    "model": ["MODEL", {}],
                    "loras": ["COMFY_DYNAMICGROUP_V3", {"template": {"required": {
                        "lora_name": ["COMBO", {"options": []}],
                        "strength": ["FLOAT", {"default": 1.0, "min": -100.0, "max": 100.0}],
                        "enabled": ["BOOLEAN", {"default": true}]
                    }}, "min": 1, "max": 20}]
                }},
                "output": ["MODEL"],
                "output_name": ["MODEL"]
            }
        }));
        match &input(&set, "LoadLoraModel", "loras").kind {
            InputKind::Widget { ty: TypeRef::Any, spec } => {
                let tpl = spec.dynamic_group.as_ref().expect("dynamic_group template");
                assert_eq!(tpl.min, 1);
                assert_eq!(tpl.max, 20);
                assert_eq!(tpl.fields.len(), 3);
                let strength = tpl
                    .fields
                    .iter()
                    .find(|f| f.name == "strength")
                    .expect("strength field");
                assert!(strength.required);
                match &strength.kind {
                    InputKind::Widget { ty: TypeRef::Float, spec: w } => {
                        assert_eq!(w.default, Some(ConstValue::Float(1.0)));
                    }
                    other => panic!("strength must be FLOAT widget, got {other:?}"),
                }
            }
            other => panic!("loras must be Any widget with dynamic_group, got {other:?}"),
        }
    }

    /// 実機の `object_info` (docs/research/fixtures) で正規化が壊れないこと。
    /// フィクスチャは `comfyc nodes sync` で再生成できる。
    #[test]
    fn normalizes_real_object_info_fixture() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/research/fixtures/object_info.json"
        );
        let text = std::fs::read_to_string(path)
            .expect("real object_info fixture must exist (run: comfyc nodes sync)");
        let v: Value = serde_json::from_str(&text).expect("fixture must be valid JSON");
        let set = normalize_object_info(&v);
        assert!(
            set.len() > 1000,
            "expected >1000 classes, got {}",
            set.len()
        );

        // KSampler.seed: control_after_generate が保持される
        let ks = set.get("KSampler").expect("KSampler");
        let seed = ks
            .inputs_required
            .iter()
            .find(|i| i.name == "seed")
            .expect("seed input");
        match &seed.kind {
            InputKind::Widget {
                ty: TypeRef::Int,
                spec,
            } => {
                assert!(
                    spec.control_after_generate,
                    "seed must keep control_after_generate"
                );
            }
            other => panic!("KSampler.seed must be an INT widget, got {other:?}"),
        }

        // LoadImage.image: [[files...], {image_upload: true}] の第2要素が保持される
        let li = set.get("LoadImage").expect("LoadImage");
        let image = li
            .inputs_required
            .iter()
            .find(|i| i.name == "image")
            .expect("image input");
        match &image.kind {
            InputKind::Widget {
                ty: TypeRef::Enum { options },
                spec,
            } => {
                assert!(spec.upload, "LoadImage.image must keep image_upload");
                assert!(
                    options
                        .iter()
                        .any(|o| matches!(o, ConstValue::Str(s) if s == "example.png")),
                    "LoadImage options must contain example.png"
                );
            }
            other => panic!("LoadImage.image must be an enum widget, got {other:?}"),
        }
    }
}

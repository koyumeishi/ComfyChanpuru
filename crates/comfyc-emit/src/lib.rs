//! グラフ IR → ComfyUI API 形式 prompt JSON (M0)。
//!
//! 仕様: `docs/en/agent/design/03-json-format.md` §2 (master ソースで検証済み)。
//! - id は文字列キー、エッジは `[<id>, <slot>]`
//! - リテラルの list 値は `{"__value__": [...]}` で包む (素の配列はリンクを意味するため)
//! - `Defaulted` 入力は出力しない (サーバ側デフォルトが使われる)
//! - Param 入力は宣言済み既定値があればそれを、無ければ省略する
//!   (recipe.json での差し替えは M5。M0 では既定値省略を許容する)
//! - hidden 入力は IR に存在しない前提 (正規化時に除外済み) ため自動的に出ない
//! - コンパイル前ソース (`.chanpuru`) の同梱は workflow.json (フロントエンド専用
//!   `Note` ノード + `extra`) と recipe.json (`source` フィールド) のみ。
//!   prompt.json には **入れない** (未知クラスはサーバ検証で落ちるため)。
//!   詳細は `docs/en/agent/design/03-json-format.md` §3.3/§4。

// サブモジュール (prompt/workflow/recipe) が glob 経由で使うため残す。
#[allow(unused_imports)]
use std::collections::{HashMap, HashSet};

use comfyc_graph::{
    format_color_value, topological_order, ConstValue, CycleError, Graph, InputValue, Param,
};
use comfyc_schema::{
    ConstValue as SchemaConst, InputKind, InputSpec, NodeSchema, SchemaSet, TypeRef, WidgetSpec,
};
#[allow(unused_imports)]
use serde_json::{json, Map, Value};

/// emit 失敗。
#[derive(Debug)]
pub enum EmitError {
    Cycle(CycleError),
    /// グラフ中のノードクラスがスキーマに無い (UI 形式変換時に検査)。
    UnknownClass(String),
    /// グラフ中の入力名がスキーマに無い (hidden を含む)。
    UnknownInput {
        node: String,
        input: String,
    },
}

impl std::fmt::Display for EmitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EmitError::Cycle(e) => write!(f, "{e}"),
            EmitError::UnknownClass(c) => write!(f, "unknown node class: {c}"),
            EmitError::UnknownInput { node, input } => {
                write!(f, "node {node} has no input {input} in schema")
            }
        }
    }
}

impl std::error::Error for EmitError {}

impl From<CycleError> for EmitError {
    fn from(e: CycleError) -> Self {
        EmitError::Cycle(e)
    }
}

/// 同梱ソース形式の識別子。workflow の `extra.comfyc.source` / `Note` ノードの
/// `properties.comfyc_source`、recipe の `source` で共通に使う。
pub const SOURCE_FORMAT: &str = "comfyc-source/1";

/// recipe の `comfyc_version` 値 (同梱メタにも同じ版表記を載せる)。
///
/// これは生成物 (recipe / workflow) の**フォーマット版**であり、バイナリの
/// リリース版 (workspace package version、例: `0.1.0-beta.2`) とは独立。
/// フォーマット互換性が変わるときにだけ上げること (版表記だけ変えても
/// 消費者には意味が無いため、リリースのたびに追随させない)。
pub const COMFYC_VERSION: &str = "0.1.0";

/// 複数ファイルプロジェクトの依存モジュール1件分の同梱情報。
/// `path` はエントリからの相対パス (`/` 区切り)。復元時に同じ配置で書き戻す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbeddedModule<'a> {
    pub path: &'a str,
    pub text: &'a str,
}

/// コンパイル前ソース (`.chanpuru` 全文) の同梱情報。
///
/// `filename` はベース名だけが埋め込まれる (絶対パスを共有ファイルに漏らさない)。
/// 空白のみの `text` は同梱しない扱いにする (呼び出し側で `Option` に落とす)。
/// 複数ファイルプロジェクトでは `modules` に依存モジュールの全文を載せる
/// (`text` はエントリファイルの全文として互換に保つ)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEmbed<'a> {
    /// `.chanpuru` の全文 (エントリファイル)。
    pub text: &'a str,
    /// 元ファイル名 (パスを含んでもよい。埋め込み時はベース名に落とす)。
    pub filename: &'a str,
    /// コンパイル対象の graph 宣言名。
    pub graph: &'a str,
    /// 依存モジュール (空なら単一ファイルプロジェクト)。
    pub modules: &'a [EmbeddedModule<'a>],
}

impl<'a> SourceEmbed<'a> {
    /// 同梱オブジェクト (`comfyc-source/1`) を組み立てる。
    pub fn to_json(&self, schema_fingerprint: &str) -> Value {
        let mut obj = json!({
            "format": SOURCE_FORMAT,
            "filename": source_basename(self.filename),
            "graph": self.graph,
            "comfyc_version": COMFYC_VERSION,
            "schema_fingerprint": schema_fingerprint,
            "source_sha256": source_sha256(self.text),
            "source_bytes": self.text.len(),
            "text": self.text,
        });
        if !self.modules.is_empty() {
            obj["modules"] = json!(self
                .modules
                .iter()
                .map(|m| json!({
                    "path": m.path,
                    "text": m.text,
                    "source_sha256": source_sha256(m.text),
                }))
                .collect::<Vec<_>>());
        }
        obj
    }

    fn is_active(&self) -> bool {
        !self.text.trim().is_empty()
    }
}

/// 同梱用にファイル名をベース名へ落とす (パス区切りは `/` と `\` の両方)。
/// 空・ベース名なしのときは既定名を返す。
pub(crate) fn source_basename(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if base.is_empty() {
        "workflow.chanpuru".to_owned()
    } else {
        base.to_owned()
    }
}

/// ソーステキストの sha256 (`sha256:<hex>`)。schema fingerprint と同じ表記。
pub fn source_sha256(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(7 + digest.len() * 2);
    out.push_str("sha256:");
    for b in digest.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// workflow.json / recipe.json から同梱ソース (`comfyc-source/1` オブジェクト) を取り出す。
///
/// 優先順位: recipe の `source` → workflow の `extra.comfyc.source` →
/// `properties.comfyc_source` を持つ `Note`/`MarkdownNote` ノードのウィジェット値 →
/// `pub graph` を含む `Note`/`MarkdownNote` がちょうど1件だけある場合のウィジェット値
/// (GUI 経由で保存され `extra` が落ちたファイルからの復旧口)。
/// 戻り値は `text` を必ず含む正規化済みオブジェクト。見つからなければ `None`。
pub fn extract_embedded_source(root: &Value) -> Option<Value> {
    let is_embed = |v: &Value| {
        v.get("format").and_then(Value::as_str) == Some(SOURCE_FORMAT)
            && v.get("text").and_then(Value::as_str).is_some()
    };
    if let Some(src) = root.get("source").filter(|s| is_embed(s)) {
        return Some(src.clone());
    }
    if let Some(src) = root.pointer("/extra/comfyc/source").filter(|s| is_embed(s)) {
        return Some(src.clone());
    }
    let nodes = root.get("nodes")?.as_array()?;
    let note_text = |node: &Value| -> Option<String> {
        if !matches!(
            node.get("type").and_then(Value::as_str),
            Some("Note" | "MarkdownNote")
        ) {
            return None;
        }
        node.get("widgets_values")?
            .as_array()?
            .first()?
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .map(str::to_owned)
    };
    for node in nodes {
        if let Some(text) = note_text(node) {
            if let Some(meta) = node.pointer("/properties/comfyc_source") {
                let mut out = meta.clone();
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("text".to_owned(), Value::String(text));
                }
                return Some(out);
            }
        }
    }
    let mut chanpuru_notes: Vec<String> = nodes
        .iter()
        .filter_map(note_text)
        .filter(|t| t.contains("pub graph"))
        .collect();
    if chanpuru_notes.len() == 1 {
        let text = chanpuru_notes.pop().expect("len checked above");
        return Some(json!({ "format": SOURCE_FORMAT, "text": text }));
    }
    None
}

mod prompt;
mod recipe;
mod workflow;

pub use prompt::{to_prompt_json, to_prompt_json_with_schema};
pub use recipe::{
    graph_doc_comment, to_descriptor, to_descriptor_with_source, to_recipe_json,
    to_recipe_json_with_source,
};
pub use workflow::{to_workflow_json, to_workflow_json_with_source};

pub(crate) fn number_json(v: f64, as_int: bool) -> Value {
    if as_int && v.fract() == 0.0 && v.abs() <= 9.0e15 {
        return json!(v as i64);
    }
    serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
}

pub(crate) fn output_kind(outputs: &[String]) -> String {
    for ty in outputs {
        match ty.as_str() {
            "IMAGE" => return "image".to_owned(),
            "MASK" => return "mask".to_owned(),
            "AUDIO" => return "audio".to_owned(),
            "VIDEO" => return "video".to_owned(),
            "LATENT" => return "latent".to_owned(),
            "TEXT" | "STRING" => return "text".to_owned(),
            "INT" => return "int".to_owned(),
            "FLOAT" => return "float".to_owned(),
            "BOOLEAN" | "BOOL" => return "bool".to_owned(),
            "MODEL" => return "model".to_owned(),
            "CLIP" => return "clip".to_owned(),
            "VAE" => return "vae".to_owned(),
            "CONDITIONING" => return "conditioning".to_owned(),
            "CONTROL_NET" => return "controlnet".to_owned(),
            _ => {}
        }
    }
    "value".to_owned()
}

/// recipe の出力種別。出力型から決めるが、SaveImage のような出力型なしの
/// 出力ノードは入力ソケットから推定する。
pub(crate) fn node_output_kind(ns: &NodeSchema) -> String {
    let kind = output_kind(&ns.outputs);
    if kind != "value" || !ns.output_node {
        return kind;
    }
    for spec in ns.inputs_required.iter().chain(ns.inputs_optional.iter()) {
        if let InputKind::Socket { ty } = &spec.kind {
            match ty.as_str() {
                "IMAGE" => return "image".to_owned(),
                "MASK" => return "mask".to_owned(),
                "AUDIO" => return "audio".to_owned(),
                "VIDEO" => return "video".to_owned(),
                "LATENT" => return "latent".to_owned(),
                "STRING" | "TEXT" => return "text".to_owned(),
                _ => {}
            }
        }
    }
    kind
}

/// グラフ定数を widgets_values 用 JSON に変換する (bool_map 変換を含む)。
pub(crate) fn graph_const_to_widget(v: &ConstValue, spec: &WidgetSpec) -> Value {
    match v {
        ConstValue::Bool(b) => bool_to_widget(*b, spec),
        ConstValue::List(items) => {
            Value::Array(items.iter().map(|i| graph_const_plain(i)).collect())
        }
        _ => graph_const_plain(v),
    }
}

pub(crate) fn graph_const_plain(v: &ConstValue) -> Value {
    match v {
        ConstValue::Int(n) => json!(n),
        ConstValue::Float(f) => json!(f),
        ConstValue::Str(s) => json!(s),
        ConstValue::Bool(b) => json!(b),
        ConstValue::List(items) => Value::Array(items.iter().map(graph_const_plain).collect()),
    }
}

pub(crate) fn schema_const_plain(v: &SchemaConst) -> Value {
    match v {
        SchemaConst::Int(n) => json!(n),
        SchemaConst::Float(f) => json!(f),
        SchemaConst::Str(s) => json!(s),
        SchemaConst::Bool(b) => json!(b),
        SchemaConst::List(items) => Value::Array(items.iter().map(schema_const_plain).collect()),
    }
}

pub(crate) fn bool_to_widget(b: bool, spec: &WidgetSpec) -> Value {
    match &spec.bool_map {
        Some(map) => json!(if b { &map.on } else { &map.off }),
        None => json!(b),
    }
}

pub(crate) fn schema_default_or_zero(ty: &TypeRef, spec: &WidgetSpec) -> Value {
    if let Some(default) = &spec.default {
        return match default {
            SchemaConst::Bool(b) => bool_to_widget(*b, spec),
            other => schema_const_plain(other),
        };
    }
    match ty {
        TypeRef::Int => json!(0),
        TypeRef::Float => json!(0.0),
        TypeRef::Str | TypeRef::RemoteCombo => json!(""),
        TypeRef::Bool => bool_to_widget(false, spec),
        TypeRef::Enum { options } => options
            .first()
            .map(schema_const_plain)
            .unwrap_or(Value::Null),
        TypeRef::Any => Value::Null,
    }
}

/// prompt 用の定数変換。bool-enum widget (`bool_map`) への bool は
/// on/off 文字列へ変換する (定数リテラルは lowering でも変換されるが、
/// param 既定値はこちらで変換しないとサーバの combo 検証で落ちる)。
pub(crate) fn const_for_prompt(v: &ConstValue, bool_map: Option<&comfyc_schema::BoolMap>) -> Value {
    if let (ConstValue::Bool(b), Some(map)) = (v, bool_map) {
        return json!(if *b { &map.on } else { &map.off });
    }
    const_to_json(v)
}

pub(crate) fn const_to_json(v: &ConstValue) -> Value {
    match v {
        ConstValue::Int(n) => json!(n),
        ConstValue::Float(f) => json!(f),
        ConstValue::Str(s) => json!(s),
        ConstValue::Bool(b) => json!(b),
        // リテラル list はリンクと区別するため {"__value__": [...]} で包む。
        // 内側の要素は素の値 (list of list の内側も配列だが、サーバの
        // validate は最上位しかアンラップしない)。
        ConstValue::List(items) => {
            json!({ "__value__": items.iter().map(const_to_json).collect::<Vec<_>>() })
        }
    }
}

#[cfg(test)]
mod tests;

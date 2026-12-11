//! 型検査 + 定数評価 (M1)。
//!
//! 仕様: `docs/design/01-language.md` §3 (型システム) / §5.1〜§5.4、
//! 診断コードは `docs/design/04-diagnostics.md`。
//!
//! 設計上の注意 (ロードマップ M1 の「山場」): 型検査と定数評価 (コンパイル時
//! 展開) は相互再帰する。本クレートは単一パスで両者を同時に行う —
//! すべての式について「型」と「定数値 (あれば)」をペアで伝播させる。
//! `for` の定数リストは要素ごとに本体を検査することで、ループ変数の
//! 定数値まで伝播する (上限を超えたら CCP0404)。

pub mod check;

pub use check::check_file;

use std::fmt;

use comfyc_graph::ConstValue;
use comfyc_schema::ConstValue as SchemaConst;
use comfyc_syntax::ast::{NumLit, Refinement, TypeExpr, TypeKind};
use serde::{Deserialize, Serialize};

/// 型検査層の型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Ty {
    /// エラー回復用。診断を出さずあらゆるコードと両立する。
    Unknown,
    /// 出力を持たないノードの結果。
    Unit,
    /// `"*"` ワイルドカード (any)。
    Any,
    /// ソケット型名 (大文字正規化済み。例: `IMAGE`)。
    Socket(String),
    Int,
    Float,
    Str,
    Bool,
    /// seed 専用型 (`random` / `fixed(n)` / `increment(from)`)。
    Seed,
    RefinedInt { min: Option<i64>, max: Option<i64> },
    RefinedFloat { min: Option<f64>, max: Option<f64> },
    RefinedStr { min_len: Option<usize>, max_len: Option<usize> },
    /// COMBO の候補集合。
    Enum { options: Vec<SchemaConst> },
    /// remote COMBO の widget 型 (値は検査しない)。
    RemoteStr,
    List(Box<Ty>),
    Tuple(Vec<Ty>),
    Record(Vec<(String, Ty)>),
    /// `Unchecked[T]` エスケープハッチ (列挙値・範囲などの値検査を放棄する)。
    /// 旧名 `Raw[T]` も別名として受理する。
    Raw(Box<Ty>),
    /// `DynamicEnum` 型 (graph 引数として enum widget へ接続するための型)。
    /// 候補集合はコンパイル時に閉じず、値検査をしない点は `Unchecked<str>` と同じだが、
    /// 用途は「サーバ依存の候補 (ファイル・モデル・sampler 等) を持つ列挙接続」に限る。
    DynamicEnum,
    /// 明示 widget 型 (`widget.checkbox<bool>` 等、08-generate-widgets.md §6)。
    /// generate のコントロール種別を宣言から決定的に決めるための透過ラッパーで、
    /// 型互換性は `inner` と同一 (`unraw()` で外れる)。値としてはそのまま使え、
    /// `.get()` も恒等として受理する。
    Widget { kind: WidgetKind, inner: Box<Ty> },
    /// 色値 (`widget.color` の内側)。文字列への変換は `.to_str(fmt = ...)` で
    /// 明示的に行う (widget 側で形式を推定・自動変換はしない)。
    Color,
}

/// 明示 widget 型の種別 (`widget.` の後の部分)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WidgetKind {
    Checkbox,
    Color,
    ColorChart,
    Image,
    Audio,
    Video,
    File,
    Select,
    Slider,
    Number,
    Text,
    List,
    ImageList,
    AudioList,
    VideoList,
    FileList,
}

impl WidgetKind {
    /// bundle descriptor の `widget` 名 (`checkbox` / `color` / …)。
    pub fn as_str(&self) -> &'static str {
        match self {
            WidgetKind::Checkbox => "checkbox",
            WidgetKind::Color => "color",
            WidgetKind::ColorChart => "color_chart",
            WidgetKind::Image => "image",
            WidgetKind::Audio => "audio",
            WidgetKind::Video => "video",
            WidgetKind::File => "file",
            WidgetKind::Select => "select",
            WidgetKind::Slider => "slider",
            WidgetKind::Number => "number",
            WidgetKind::Text => "text",
            WidgetKind::List => "list",
            WidgetKind::ImageList => "image_list",
            WidgetKind::AudioList => "audio_list",
            WidgetKind::VideoList => "video_list",
            WidgetKind::FileList => "file_list",
        }
    }

    /// 型引数の省略形 (`widget.checkbox`) での内側の型。
    pub fn default_inner(&self) -> Ty {
        match self {
            WidgetKind::Checkbox => Ty::Bool,
            WidgetKind::Color => Ty::Color,
            WidgetKind::Text => Ty::Str,
            WidgetKind::ColorChart => Ty::List(Box::new(Ty::Str)),
            WidgetKind::Image
            | WidgetKind::Audio
            | WidgetKind::Video
            | WidgetKind::File
            | WidgetKind::Select => Ty::DynamicEnum,
            WidgetKind::List => Ty::List(Box::new(Ty::Unknown)),
            WidgetKind::ImageList
            | WidgetKind::AudioList
            | WidgetKind::VideoList
            | WidgetKind::FileList => Ty::List(Box::new(Ty::DynamicEnum)),
            WidgetKind::Slider | WidgetKind::Number => Ty::Float,
        }
    }
}

/// `widget.checkbox` のようなドット区切り型名から種別を取り出す。
/// 接頭辞・種別名は大文字小文字を区別しない。
pub fn widget_kind_of(name: &str) -> Option<WidgetKind> {
    let mut parts = name.splitn(2, '.');
    let head = parts.next()?;
    let tail = parts.next()?;
    if !head.eq_ignore_ascii_case("widget") {
        return None;
    }
    match tail.to_ascii_lowercase().as_str() {
        "checkbox" => Some(WidgetKind::Checkbox),
        "color" => Some(WidgetKind::Color),
        "color_chart" => Some(WidgetKind::ColorChart),
        "image" => Some(WidgetKind::Image),
        "audio" => Some(WidgetKind::Audio),
        "video" => Some(WidgetKind::Video),
        "file" => Some(WidgetKind::File),
        "select" => Some(WidgetKind::Select),
        "slider" => Some(WidgetKind::Slider),
        "number" => Some(WidgetKind::Number),
        "text" => Some(WidgetKind::Text),
        "list" => Some(WidgetKind::List),
        "image_list" => Some(WidgetKind::ImageList),
        "audio_list" => Some(WidgetKind::AudioList),
        "video_list" => Some(WidgetKind::VideoList),
        "file_list" => Some(WidgetKind::FileList),
        _ => None,
    }
}

impl Ty {
    /// `Unchecked` (旧名 `Raw`) と明示 widget 型を外した内側。
    /// `DynamicEnum` は `str` として扱う。
    pub fn unraw(&self) -> &Ty {
        match self {
            Ty::Raw(inner) => inner,
            Ty::Widget { inner, .. } => inner.unraw(),
            Ty::DynamicEnum => &Ty::Str,
            other => other,
        }
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Ty::Unknown)
    }

    /// 値検査を放棄する型 (`Unchecked` / `DynamicEnum`、widget ラッパー越し含む) か。
    pub fn is_raw_like(&self) -> bool {
        match self {
            Ty::Raw(_) | Ty::DynamicEnum => true,
            Ty::Widget { inner, .. } => inner.is_raw_like(),
            _ => false,
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::Unknown => write!(f, "?"),
            Ty::Unit => write!(f, "()"),
            Ty::Any => write!(f, "any"),
            Ty::Socket(s) => write!(f, "{s}"),
            Ty::Int => write!(f, "int"),
            Ty::Float => write!(f, "float"),
            Ty::Str => write!(f, "str"),
            Ty::Bool => write!(f, "bool"),
            Ty::Seed => write!(f, "seed"),
            Ty::RefinedInt { min, max } => {
                write!(f, "int<{}..={}>", fmt_i64(min), fmt_i64(max))
            }
            Ty::RefinedFloat { min, max } => {
                write!(f, "float<{}..={}>", fmt_f64(min), fmt_f64(max))
            }
            Ty::RefinedStr { min_len, max_len } => {
                write!(f, "str<len in {}..={}>", fmt_usize(min_len), fmt_usize(max_len))
            }
            Ty::Enum { options } => {
                let shown: Vec<String> = options
                    .iter()
                    .take(4)
                    .map(|o| match o {
                        SchemaConst::Str(s) => format!("\"{s}\""),
                        other => format!("{other:?}"),
                    })
                    .collect();
                if options.len() > 4 {
                    write!(f, "enum{{{} | ...}}", shown.join(" | "))
                } else {
                    write!(f, "enum{{{}}}", shown.join(" | "))
                }
            }
            Ty::RemoteStr => write!(f, "str (remote combo)"),
            Ty::List(inner) => write!(f, "list<{inner}>"),
            Ty::Tuple(items) => {
                let parts: Vec<String> = items.iter().map(|t| t.to_string()).collect();
                write!(f, "({})", parts.join(", "))
            }
            Ty::Record(fields) => {
                let parts: Vec<String> =
                    fields.iter().map(|(n, t)| format!("{n}: {t}")).collect();
                write!(f, "{{{}}}", parts.join(", "))
            }
            Ty::Raw(inner) => write!(f, "Unchecked<{inner}>"),
            Ty::DynamicEnum => write!(f, "DynamicEnum"),
            Ty::Widget { kind, inner } => write!(f, "widget.{}<{inner}>", kind.as_str()),
            Ty::Color => write!(f, "color"),
        }
    }
}

fn fmt_i64(v: &Option<i64>) -> String {
    v.map(|x| x.to_string()).unwrap_or_default()
}

fn fmt_f64(v: &Option<f64>) -> String {
    v.map(|x| format!("{x}")).unwrap_or_default()
}

fn fmt_usize(v: &Option<usize>) -> String {
    v.map(|x| x.to_string()).unwrap_or_default()
}

/// [`TypeExpr`] を型検査層の型に変換する。
///
/// ソケット型名は正規化のため大文字化する (例: 戻り値注釈の `Image` → `IMAGE`)。
/// プリミティブ名 (`int`/`float`/`str`/`bool`/`seed`) は小文字比較で判定する。
pub fn ty_from_type_expr(te: &TypeExpr) -> Ty {
    match &te.kind {
        TypeKind::Name(name) => match widget_kind_of(name) {
            Some(kind) => Ty::Widget { kind, inner: Box::new(kind.default_inner()) },
            None => name_ty(name),
        },
        TypeKind::Generic { base, arg } => {
            let inner = ty_from_type_expr(arg);
            if let Some(kind) = widget_kind_of(base) {
                // list 系は引数が要素型で、内側は list 型になる。
                // widget.color<color> の引数は色値型として扱う (`color` は単独では
                // ソケット型 COLOR を指すため、ここだけの解釈にする)。
                let inner = match kind {
                    WidgetKind::List
                    | WidgetKind::ColorChart
                    | WidgetKind::ImageList
                    | WidgetKind::AudioList
                    | WidgetKind::VideoList
                    | WidgetKind::FileList => Ty::List(Box::new(inner)),
                    WidgetKind::Color => match &arg.kind {
                        TypeKind::Name(n) if n.eq_ignore_ascii_case("color") => Ty::Color,
                        _ => inner,
                    },
                    _ => inner,
                };
                return Ty::Widget { kind, inner: Box::new(inner) };
            }
            match base.as_str() {
                "list" => Ty::List(Box::new(inner)),
                // Unchecked<T> が正規名。Raw<T> は旧名の別名として受理する。
                "Unchecked" | "Raw" => Ty::Raw(Box::new(inner)),
                // DynamicEnum<str> のような綴りも受理する (引数は無視する)。
                "DynamicEnum" => Ty::DynamicEnum,
                _ => Ty::Unknown,
            }
        }
        TypeKind::Refined { base, refinement } => refined_ty(base, refinement),
        TypeKind::Tuple(items) => {
            Ty::Tuple(items.iter().map(ty_from_type_expr).collect())
        }
        TypeKind::Record(fields) => Ty::Record(
            fields
                .iter()
                .map(|(n, _, t)| (n.clone(), ty_from_type_expr(t)))
                .collect(),
        ),
    }
}

fn name_ty(name: &str) -> Ty {
    match name.to_ascii_lowercase().as_str() {
        "int" => Ty::Int,
        "float" => Ty::Float,
        "str" => Ty::Str,
        "bool" => Ty::Bool,
        "seed" => Ty::Seed,
        "dynamicenum" => Ty::DynamicEnum,
        "any" => Ty::Any,
        _ => Ty::Socket(name.to_uppercase()),
    }
}

fn refined_ty(base: &str, refinement: &Refinement) -> Ty {
    match (base.to_ascii_lowercase().as_str(), refinement) {
        ("int", Refinement::Range { min, max, .. }) => Ty::RefinedInt {
            min: min.as_ref().and_then(numlit_i64),
            max: max.as_ref().and_then(numlit_i64),
        },
        ("float", Refinement::Range { min, max, .. }) => Ty::RefinedFloat {
            min: min.as_ref().and_then(numlit_f64),
            max: max.as_ref().and_then(numlit_f64),
        },
        ("str", Refinement::LenCmp { op, value }) => {
            let n = numlit_i64(value).map(|v| v.max(0) as usize);
            match op {
                comfyc_syntax::ast::CmpOp::Ge | comfyc_syntax::ast::CmpOp::Gt => Ty::RefinedStr {
                    min_len: n,
                    max_len: None,
                },
                comfyc_syntax::ast::CmpOp::Le | comfyc_syntax::ast::CmpOp::Lt => Ty::RefinedStr {
                    min_len: None,
                    max_len: n,
                },
                _ => Ty::Str,
            }
        }
        ("int", _) => Ty::Int,
        ("float", _) => Ty::Float,
        ("str", _) => Ty::Str,
        _ => Ty::Unknown,
    }
}

pub fn numlit_i64(n: &NumLit) -> Option<i64> {
    match n {
        NumLit::Int(v) => Some(*v),
        NumLit::Float(v) => Some(*v as i64),
    }
}

pub fn numlit_f64(n: &NumLit) -> Option<f64> {
    match n {
        NumLit::Int(v) => Some(*v as f64),
        NumLit::Float(v) => Some(*v),
    }
}

/// 定数値からその型を得る (ループ変数の型付けなどに使う)。
pub fn const_ty(v: &ConstValue) -> Ty {
    match v {
        ConstValue::Int(_) => Ty::Int,
        ConstValue::Float(_) => Ty::Float,
        ConstValue::Str(_) => Ty::Str,
        ConstValue::Bool(_) => Ty::Bool,
        ConstValue::List(items) => {
            Ty::List(Box::new(items.first().map(const_ty).unwrap_or(Ty::Unknown)))
        }
    }
}

/// スキーマ側定数をグラフ側定数へ変換する。
pub fn schema_const_to_graph(v: &SchemaConst) -> ConstValue {
    match v {
        SchemaConst::Int(n) => ConstValue::Int(*n),
        SchemaConst::Float(f) => ConstValue::Float(*f),
        SchemaConst::Str(s) => ConstValue::Str(s.clone()),
        SchemaConst::Bool(b) => ConstValue::Bool(*b),
        SchemaConst::List(items) => {
            ConstValue::List(items.iter().map(schema_const_to_graph).collect())
        }
    }
}

/// f-string 補間の数値の文字列表現 (2.0 → "2.0", 1.5 → "1.5")。
pub fn fmt_const_float(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

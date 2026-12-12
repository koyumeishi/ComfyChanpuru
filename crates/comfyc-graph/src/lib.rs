//! グラフ IR (M0)。仕様: `docs/design/02-architecture.md` §5。
//!
//! 言語処理 (パース・型検査) を経ず、手書きでも組み立てられる純粋なデータモデル。
//! `comfyc-emit` がこれを API 形式 JSON に変換する。

pub mod lower;

use std::collections::{BTreeMap, HashMap};

use comfyc_syntax::ast::{BinOp, UnOp};
use serde::{Deserialize, Serialize};

/// グラフ内で一意な決定的 id (パスベース、01 §5.7)。API JSON では文字列キー。
pub type NodeId = String;
/// ノードクラス名 ("KSampler" 等)。
pub type ClassRef = String;
/// 入力名。
pub type InputName = String;

/// 定数値 (コンパイル時に確定する widget 値)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ConstValue {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    List(Vec<ConstValue>),
}

/// コンパイル時定数の評価に失敗した理由 (診断 CCP0316 の根拠)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConstEvalError {
    /// 0 での除算 / 剰余。
    DivisionByZero,
    /// 整数演算のオーバーフロー (checked_* が None)。
    Overflow,
    /// 浮動小数点の結果が非有限 (inf / NaN)。
    NonFiniteResult,
    /// 演算子と被演算子の型の組み合わせが未対応。
    UnsupportedOperands,
}

impl ConstEvalError {
    /// 診断文面用の理由文字列。
    pub fn reason(&self) -> &'static str {
        match self {
            ConstEvalError::DivisionByZero => "division by zero in constant arithmetic",
            ConstEvalError::Overflow => "integer overflow in constant arithmetic",
            ConstEvalError::NonFiniteResult => "non-finite float result in constant arithmetic",
            ConstEvalError::UnsupportedOperands => {
                "unsupported operand types in constant arithmetic"
            }
        }
    }
}

/// コンパイル時定数同士の二項演算 (型検査層と低下層で共有する単一の意味論)。
///
/// - `int op int` は整数演算 (`/` は 0 方向 trunc、`%` は除数の符号に合わせた
///   剰余 (Python の `%` と同じ floor-mod)。`%` を Python 意味論に寄せるのは、
///   実行時 lowering 先である ComfyMathExpression と定数折り込みで
///   意味を一致させるため (Rust の `rem_euclid` は常に非負で異なる)。
/// - 片側でも `float` があれば `float` に昇格して計算する。
/// - `str + str` は連結。それ以外の文字列演算は未対応。
/// - 比較・論理演算子も定数同士なら `Bool` に折り込む。
pub fn eval_binary_const(
    op: BinOp,
    l: &ConstValue,
    r: &ConstValue,
) -> Result<ConstValue, ConstEvalError> {
    match op {
        BinOp::And => match (l, r) {
            (ConstValue::Bool(a), ConstValue::Bool(b)) => Ok(ConstValue::Bool(*a && *b)),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        BinOp::Or => match (l, r) {
            (ConstValue::Bool(a), ConstValue::Bool(b)) => Ok(ConstValue::Bool(*a || *b)),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
            let ord = compare_consts(l, r).ok_or(ConstEvalError::UnsupportedOperands)?;
            let v = match op {
                BinOp::Eq => ord == std::cmp::Ordering::Equal,
                BinOp::Ne => ord != std::cmp::Ordering::Equal,
                BinOp::Lt => ord == std::cmp::Ordering::Less,
                BinOp::Le => ord != std::cmp::Ordering::Greater,
                BinOp::Gt => ord == std::cmp::Ordering::Greater,
                _ => ord != std::cmp::Ordering::Less,
            };
            Ok(ConstValue::Bool(v))
        }
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => match (l, r) {
            (ConstValue::Str(a), ConstValue::Str(b)) if matches!(op, BinOp::Add) => {
                Ok(ConstValue::Str(format!("{a}{b}")))
            }
            (ConstValue::Int(a), ConstValue::Int(b)) => {
                let v = match op {
                    BinOp::Add => a.checked_add(*b),
                    BinOp::Sub => a.checked_sub(*b),
                    BinOp::Mul => a.checked_mul(*b),
                    BinOp::Div => {
                        if *b == 0 {
                            return Err(ConstEvalError::DivisionByZero);
                        }
                        a.checked_div(*b)
                    }
                    _ => {
                        if *b == 0 {
                            return Err(ConstEvalError::DivisionByZero);
                        }
                        int_py_rem(*a, *b)
                    }
                };
                v.map(ConstValue::Int).ok_or(ConstEvalError::Overflow)
            }
            _ => {
                let a = const_f64(l).ok_or(ConstEvalError::UnsupportedOperands)?;
                let b = const_f64(r).ok_or(ConstEvalError::UnsupportedOperands)?;
                let v = match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div => {
                        if b == 0.0 {
                            return Err(ConstEvalError::DivisionByZero);
                        }
                        a / b
                    }
                    _ => {
                        if b == 0.0 {
                            return Err(ConstEvalError::DivisionByZero);
                        }
                        float_py_rem(a, b)
                    }
                };
                if v.is_finite() {
                    Ok(ConstValue::Float(v))
                } else {
                    Err(ConstEvalError::NonFiniteResult)
                }
            }
        },
    }
}

/// コンパイル時定数への単項演算 (`-x` / `!x`)。`-i64::MIN` はオーバーフロー。
pub fn eval_unary_const(op: UnOp, v: &ConstValue) -> Result<ConstValue, ConstEvalError> {
    match op {
        UnOp::Neg => match v {
            ConstValue::Int(n) => n
                .checked_neg()
                .map(ConstValue::Int)
                .ok_or(ConstEvalError::Overflow),
            ConstValue::Float(f) if f.is_finite() => Ok(ConstValue::Float(-f)),
            ConstValue::Float(_) => Err(ConstEvalError::NonFiniteResult),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        UnOp::Not => match v {
            ConstValue::Bool(b) => Ok(ConstValue::Bool(!b)),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
    }
}

/// 基本 math ライブラリ (`use comfy.math as math` の名前空間) が解決される
/// 正準パス。エイリアス名ではなく宣言パスで判定する。
pub const MATH_LIBRARY_NAMESPACE: &str = "comfy.math";

/// 実行時 lowering 先の ComfyUI ノード (コア `comfy_extras.nodes_math`)。
pub const MATH_EXPRESSION_NODE: &str = "ComfyMathExpression";

/// math ライブラリの組み込み関数1件の定義。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MathBuiltin {
    /// 関数名 (`add` 等)。
    pub name: &'static str,
    /// ComfyMathExpression の `expression` 入力に渡す式 (`a`/`b` は values)。
    pub expression: &'static str,
    /// 定数折り込みに使う演算子。単項のときは None。
    pub op: Option<BinOp>,
    /// 単項関数 (`neg`) かどうか。
    pub unary: bool,
}

/// math ライブラリの組み込み関数一覧。
pub const MATH_BUILTINS: &[MathBuiltin] = &[
    MathBuiltin {
        name: "add",
        expression: "a + b",
        op: Some(BinOp::Add),
        unary: false,
    },
    MathBuiltin {
        name: "sub",
        expression: "a - b",
        op: Some(BinOp::Sub),
        unary: false,
    },
    MathBuiltin {
        name: "mul",
        expression: "a * b",
        op: Some(BinOp::Mul),
        unary: false,
    },
    MathBuiltin {
        name: "div",
        expression: "a / b",
        op: Some(BinOp::Div),
        unary: false,
    },
    MathBuiltin {
        name: "mod",
        expression: "a % b",
        op: Some(BinOp::Mod),
        unary: false,
    },
    MathBuiltin {
        name: "neg",
        expression: "-a",
        op: None,
        unary: true,
    },
];

/// 名前から math 組み込み関数の定義を引く。
pub fn math_builtin(name: &str) -> Option<MathBuiltin> {
    MATH_BUILTINS.iter().copied().find(|b| b.name == name)
}

/// math 組み込み関数の定数折り込み評価。
/// オペランド数は定義に一致すること (不一致は UnsupportedOperands)。
pub fn eval_math_const(
    builtin: &MathBuiltin,
    operands: &[ConstValue],
) -> Result<ConstValue, ConstEvalError> {
    if builtin.unary {
        match operands {
            [a] => eval_unary_const(UnOp::Neg, a),
            _ => Err(ConstEvalError::UnsupportedOperands),
        }
    } else {
        match (builtin.op, operands) {
            (Some(op), [a, b]) => eval_binary_const(op, a, b),
            _ => Err(ConstEvalError::UnsupportedOperands),
        }
    }
}

/// 定数同士の順序比較に使う大小関係 (`int` と `float` は混合可)。
pub fn compare_consts(l: &ConstValue, r: &ConstValue) -> Option<std::cmp::Ordering> {
    match (l, r) {
        (ConstValue::Int(a), ConstValue::Int(b)) => Some(a.cmp(b)),
        (ConstValue::Str(a), ConstValue::Str(b)) => Some(a.cmp(b)),
        (ConstValue::Bool(a), ConstValue::Bool(b)) => Some(a.cmp(b)),
        (ConstValue::Float(a), ConstValue::Float(b)) => a.partial_cmp(b),
        _ => {
            let a = const_f64(l)?;
            let b = const_f64(r)?;
            a.partial_cmp(&b)
        }
    }
}

/// Python の `%` と同じ剰余 (結果の符号は除数): Rust の `%` (符号は被除数) を補正する。
fn int_py_rem(a: i64, b: i64) -> Option<i64> {
    let r = a.checked_rem(b)?;
    if r != 0 && ((r < 0) != (b < 0)) {
        r.checked_add(b)
    } else {
        Some(r)
    }
}

/// `f64` 版の Python `%` (上記参照)。
fn float_py_rem(a: f64, b: f64) -> f64 {
    let r = a % b;
    if r != 0.0 && ((r < 0.0) != (b < 0.0)) {
        r + b
    } else {
        r
    }
}

fn const_f64(v: &ConstValue) -> Option<f64> {
    match v {
        ConstValue::Int(n) => Some(*n as f64),
        ConstValue::Float(f) => Some(*f),
        _ => None,
    }
}

/// 色文字列を (r, g, b, a) の各 0..=255 に分解する。
/// 対応形式: `#rgb` / `#rrggbb` / `#rrggbbaa`、`0xrrggbb` / `0xrrggbbaa`、
/// `rgb(r, g, b)` / `rgba(r, g, b, a)` (成分は 0..255 の整数か 0..1 の小数)。
/// alpha 指定が無ければ 255。
pub fn parse_color_str(s: &str) -> Option<(u8, u8, u8, u8)> {
    let v = s.trim();
    let hex_part = v.strip_prefix('#').or_else(|| v.strip_prefix("0x"));
    if let Some(hex) = hex_part {
        let h = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).ok();
        return match hex.len() {
            3 => Some((h(0, 1)? * 17, h(1, 1)? * 17, h(2, 1)? * 17, 255)),
            6 => Some((h(0, 2)?, h(2, 2)?, h(4, 2)?, 255)),
            8 => Some((h(0, 2)?, h(2, 2)?, h(4, 2)?, h(6, 2)?)),
            _ => None,
        };
    }
    let inner = v
        .strip_prefix("rgba(")
        .or_else(|| v.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let mut nums = Vec::with_capacity(4);
    for part in &parts {
        nums.push(part.parse::<f64>().ok()?);
    }
    let conv = |x: f64| -> Option<u8> {
        if x.is_finite() && x >= 0.0 && x <= 255.0 {
            Some(x.round() as u8)
        } else {
            None
        }
    };
    let r = conv(nums[0])?;
    let g = conv(nums[1])?;
    let b = conv(nums[2])?;
    let a = if nums.len() == 4 {
        let av = nums[3];
        if av.is_finite() && av >= 0.0 && av <= 1.0 {
            (av * 255.0).round() as u8
        } else {
            conv(av)?
        }
    } else {
        255
    };
    Some((r, g, b, a))
}

/// `format_color_value` が受理する形式名。
pub const COLOR_FORMATS: &[&str] = &[
    "hex",
    "hex_alpha",
    "0x",
    "0x_alpha",
    "rgb",
    "rgba",
    "hsv",
    "hsva",
];

/// 色を整数として出力する形式名 (`.to_int(fmt = ...)` 用)。
/// - `rgb24`: `0xRRGGBB` (24bit、alpha は落とす)
/// - `rgba32`: `0xRRGGBBAA` (32bit)
/// - `argb32`: `0xAARRGGBB` (32bit)
pub const COLOR_INT_FORMATS: &[&str] = &["rgb24", "rgba32", "argb32"];

/// 色文字列を整数形式へ変換する (`.to_int(fmt = ...)` の実体、prompt への埋め込み用)。
/// 形式名に `int:` 接頭辞が付いた形 (`int:rgba32`) も受理する (descriptor の format 表記)。
pub fn format_color_int_value(s: &str, fmt: &str) -> Option<i64> {
    let (r, g, b, a) = parse_color_str(s)?;
    let (r, g, b, a) = (r as i64, g as i64, b as i64, a as i64);
    match fmt.strip_prefix("int:").unwrap_or(fmt) {
        "rgb24" => Some((r << 16) | (g << 8) | b),
        "rgba32" => Some((r << 24) | (g << 16) | (b << 8) | a),
        "argb32" => Some((a << 24) | (r << 16) | (g << 8) | b),
        _ => None,
    }
}

/// 色文字列を指定形式で書き直す (`.to_str(fmt = ...)` の実体)。
/// 入力は正規化済みの hex 文字列でなくてもよく、`parse_color_str` が読める
/// 形式なら変換できる。未知の形式名は None。
pub fn format_color_value(s: &str, fmt: &str) -> Option<String> {
    let (r, g, b, a) = parse_color_str(s)?;
    let h2 = |x: u8| format!("{x:02x}");
    match fmt {
        "hex" => Some(format!("#{}{}{}", h2(r), h2(g), h2(b))),
        "hex_alpha" => Some(format!("#{}{}{}{}", h2(r), h2(g), h2(b), h2(a))),
        "0x" => Some(format!("0x{}{}{}", h2(r), h2(g), h2(b))),
        "0x_alpha" => Some(format!("0x{}{}{}{}", h2(r), h2(g), h2(b), h2(a))),
        "rgb" => Some(format!("rgb({r}, {g}, {b})")),
        "rgba" => Some(format!("rgba({r}, {g}, {b}, {})", fmt_alpha(a))),
        "hsv" | "hsva" => {
            let (h, sv, v) = rgb_to_hsv(r, g, b);
            if fmt == "hsv" {
                Some(format!("hsv({h}, {sv}%, {v}%)"))
            } else {
                Some(format!("hsva({h}, {sv}%, {v}%, {})", fmt_alpha(a)))
            }
        }
        _ => None,
    }
}

/// alpha の 0..255 → 0..1 表記 (末尾の不要な 0 を落とす)。
fn fmt_alpha(a: u8) -> String {
    if a == 255 {
        return "1".to_owned();
    }
    if a == 0 {
        return "0".to_owned();
    }
    let mut s = format!("{:.3}", a as f64 / 255.0);
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let mut h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d) % 6.0
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;
    if h < 0.0 {
        h += 360.0;
    }
    let round = |x: f64| (x * 10.0).round() / 10.0;
    (
        round(h),
        round(if max == 0.0 { 0.0 } else { d / max * 100.0 }),
        round(max * 100.0),
    )
}

/// 入力値の種類。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InputValue {
    /// JSON にインラインされる定数。
    Const(ConstValue),
    /// 別ノードの出力へのリンク (slot は出力インデックス)。
    Link { node: NodeId, slot: u32 },
    /// アプリ側パラメータの穴 (recipe.json で差し替えられる)。
    /// `format` は color param の `.to_str(fmt = ...)` による出力形式指定
    /// (emit / apply_params が正規化済み hex から変換する)。通常は None。
    Param {
        index: u32,
        #[serde(default)]
        format: Option<String>,
    },
    /// 省略 (JSON に出さない。サーバ側デフォルトが使われる)。
    Defaulted,
}

/// グラフ中の 1 ノード。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub class: ClassRef,
    pub inputs: BTreeMap<InputName, InputValue>,
}

impl Node {
    pub fn new(id: impl Into<NodeId>, class: impl Into<ClassRef>) -> Self {
        Node {
            id: id.into(),
            class: class.into(),
            inputs: BTreeMap::new(),
        }
    }

    pub fn with_input(mut self, name: impl Into<InputName>, value: InputValue) -> Self {
        self.inputs.insert(name.into(), value);
        self
    }
}

/// アプリ用パラメータ (param の宣言)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub index: u32,
    pub name: String,
    /// 型の文字列表現 (基本名。`int<64..=2048>` の絞り込みは下記 min/max へ)。
    pub ty: String,
    /// prompt.json への暫定値。None の場合は入力自体を出力しない
    /// (recipe 化時に json_path で解決するため、M0 では未使用を許容)。
    pub default: Option<ConstValue>,
    /// 宣言型の絞り込み範囲の下限 (`int<64..=2048>` の 64)。recipe の
    /// slider 範囲として widget 側の範囲と交差させて使う。
    #[serde(default)]
    pub min: Option<ConstValue>,
    /// 宣言型の絞り込み範囲の上限。`int` の排他的上限 (`..<2048>`) は
    /// 取り込み時に max-1 へ丸めるため、排他なのは float のみ。
    #[serde(default)]
    pub max: Option<ConstValue>,
    /// float の上限が排他的 (`float<0.0..1.0>`) か。UI の検証に使う。
    #[serde(default)]
    pub max_exclusive: bool,
    /// `list<T>` の要素型の基本名 (`list<float>` → `"float"`)。list 型以外は None。
    #[serde(default)]
    pub element_ty: Option<String>,
    /// `@ui(...)` ヒントから合成されたコントロール種別
    /// (`@ui(checkbox)` → `Some("checkbox")`、仕様 docs/spec/language.md §7.4)。
    /// ヒントが無い場合は None (種別は宣言型からの既定写像で決まる)。
    #[serde(default)]
    pub widget: Option<String>,
    /// color param の出力形式 (`.to_str(fmt = ...)` の指定。未指定は hex)。
    /// 複数の使用箇所で指定が食い違う場合は lowering が診断を出す。
    #[serde(default)]
    pub format: Option<String>,
}

/// bool パラメータの `if` 条件で切り替わるバリアントグラフ (recipe toggle)。
///
/// コンパイル結果 (prompt / workflow / recipe の既定グラフ) は常に宣言の
/// 既定値で決定的に1つだけ生成し、他の分岐はバリアントとしてここに残す。
/// recipe 化時に各バリアントも prompt 形式へ変換され、生成アプリが
/// トグル値に応じて選んでパラメータをパッチする。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphVariant {
    /// トグル条件: (param index, そのバリアントでの bool 値) の全組み合わせ。
    pub when: Vec<(u32, bool)>,
    /// この組み合わせで低下したグラフ (`variants` は空)。
    pub graph: Box<Graph>,
}

/// グラフ全体。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub params: Vec<Param>,
    /// 出力ノード id (暗黙ルート収集の結果)。
    pub outputs: Vec<NodeId>,
    /// bool param の `if` 条件に対するバリアント (既定グラフ以外)。
    /// 空 = バリアントなし (従来形式)。
    #[serde(default)]
    pub variants: Vec<GraphVariant>,
}

impl Graph {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn param_default(&self, index: u32) -> Option<&ConstValue> {
        self.params
            .iter()
            .find(|p| p.index == index)
            .and_then(|p| p.default.as_ref())
    }
}

/// サイクル検出エラー。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleError {
    pub node: NodeId,
}

impl std::fmt::Display for CycleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "dependency cycle involving node {:?}", self.node)
    }
}

impl std::error::Error for CycleError {}

#[derive(Clone, Copy, PartialEq)]
enum Visit {
    Temporary,
    Permanent,
}

/// トポロジカル順 (DFS ポストオーダー、02 §5.1)。
/// リンク先が入力先より前に来る順序でノードのインデックス列を返す。
/// 参照先が存在しないリンクは辺として無視する (検証は emit 前自己検査の責務)。
pub fn topological_order(graph: &Graph) -> Result<Vec<usize>, CycleError> {
    let index_of: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut state: HashMap<usize, Visit> = HashMap::new();
    let mut order = Vec::with_capacity(graph.nodes.len());
    for start in 0..graph.nodes.len() {
        visit(start, graph, &index_of, &mut state, &mut order)?;
    }
    Ok(order)
}

fn visit(
    idx: usize,
    graph: &Graph,
    index_of: &HashMap<&str, usize>,
    state: &mut HashMap<usize, Visit>,
    order: &mut Vec<usize>,
) -> Result<(), CycleError> {
    match state.get(&idx) {
        Some(Visit::Permanent) => return Ok(()),
        Some(Visit::Temporary) => {
            return Err(CycleError {
                node: graph.nodes[idx].id.clone(),
            });
        }
        None => {}
    }
    state.insert(idx, Visit::Temporary);
    for value in graph.nodes[idx].inputs.values() {
        if let InputValue::Link { node, .. } = value {
            if let Some(&dep) = index_of.get(node.as_str()) {
                visit(dep, graph, index_of, state, order)?;
            }
        }
    }
    state.insert(idx, Visit::Permanent);
    order.push(idx);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topological_order_puts_dependencies_first() {
        let graph = Graph {
            nodes: vec![
                Node::new("pos", "CLIPTextEncode").with_input(
                    "clip",
                    InputValue::Link {
                        node: "ckpt".into(),
                        slot: 1,
                    },
                ),
                Node::new("ckpt", "CheckpointLoaderSimple"),
            ],
            params: Vec::new(),
            outputs: vec!["pos".into()],
            variants: Vec::new(),
        };
        let order = topological_order(&graph).expect("acyclic");
        assert_eq!(order, vec![1, 0]);
    }

    #[test]
    fn const_arith_int_semantics() {
        use comfyc_syntax::ast::BinOp;
        let i = ConstValue::Int;
        // 除算は 0 方向 trunc、剰余は Python と同じ floor-mod (除数の符号)。
        assert_eq!(
            eval_binary_const(BinOp::Div, &i(7), &i(2)),
            Ok(ConstValue::Int(3))
        );
        assert_eq!(
            eval_binary_const(BinOp::Div, &i(-7), &i(2)),
            Ok(ConstValue::Int(-3))
        );
        // `%` は Python と同じ floor-mod (除数の符号): -7 % 2 == 1、7 % -2 == -1。
        assert_eq!(
            eval_binary_const(BinOp::Mod, &i(-7), &i(2)),
            Ok(ConstValue::Int(1))
        );
        assert_eq!(
            eval_binary_const(BinOp::Mod, &i(7), &i(-2)),
            Ok(ConstValue::Int(-1))
        );
        assert_eq!(
            eval_binary_const(BinOp::Mul, &i(512), &i(2)),
            Ok(ConstValue::Int(1024))
        );
        assert_eq!(
            eval_binary_const(BinOp::Div, &i(1), &i(0)),
            Err(ConstEvalError::DivisionByZero)
        );
        assert_eq!(
            eval_binary_const(BinOp::Mod, &i(1), &i(0)),
            Err(ConstEvalError::DivisionByZero)
        );
        assert_eq!(
            eval_binary_const(BinOp::Mul, &i(i64::MAX), &i(2)),
            Err(ConstEvalError::Overflow)
        );
        assert_eq!(
            eval_binary_const(BinOp::Div, &i(i64::MIN), &i(-1)),
            Err(ConstEvalError::Overflow)
        );
    }

    #[test]
    fn const_arith_float_and_mixed() {
        use comfyc_syntax::ast::BinOp;
        let i = ConstValue::Int;
        let f = ConstValue::Float;
        // 片側 float なら float に昇格。
        assert_eq!(
            eval_binary_const(BinOp::Add, &i(1), &f(0.5)),
            Ok(ConstValue::Float(1.5))
        );
        assert_eq!(
            eval_binary_const(BinOp::Div, &f(7.0), &i(2)),
            Ok(ConstValue::Float(3.5))
        );
        assert_eq!(
            eval_binary_const(BinOp::Div, &i(1), &f(0.0)),
            Err(ConstEvalError::DivisionByZero)
        );
        assert_eq!(
            eval_binary_const(BinOp::Mul, &f(1e308), &f(10.0)),
            Err(ConstEvalError::NonFiniteResult)
        );
        // float の `%` も Python と同じ floor-mod (除数の符号)。
        assert_eq!(
            eval_binary_const(BinOp::Mod, &f(-7.0), &f(2.0)),
            Ok(ConstValue::Float(1.0))
        );
        // 文字列連結は Add のみ。
        assert_eq!(
            eval_binary_const(
                BinOp::Add,
                &ConstValue::Str("a".into()),
                &ConstValue::Str("b".into())
            ),
            Ok(ConstValue::Str("ab".into()))
        );
        assert_eq!(
            eval_binary_const(
                BinOp::Sub,
                &ConstValue::Str("a".into()),
                &ConstValue::Str("b".into())
            ),
            Err(ConstEvalError::UnsupportedOperands)
        );
    }

    #[test]
    fn math_builtin_const_eval() {
        let i = ConstValue::Int;
        let f = ConstValue::Float;
        let add = math_builtin("add").expect("add");
        assert_eq!(add.expression, "a + b");
        assert_eq!(
            eval_math_const(&add, &[i(512), i(2)]),
            Ok(ConstValue::Int(514))
        );
        let div = math_builtin("div").expect("div");
        assert_eq!(eval_math_const(&div, &[i(7), i(2)]), Ok(ConstValue::Int(3)));
        assert_eq!(
            eval_math_const(&div, &[f(7.0), i(2)]),
            Ok(ConstValue::Float(3.5))
        );
        let neg = math_builtin("neg").expect("neg");
        assert!(neg.unary);
        assert_eq!(eval_math_const(&neg, &[i(5)]), Ok(ConstValue::Int(-5)));
        assert_eq!(
            eval_math_const(&div, &[i(1), i(0)]),
            Err(ConstEvalError::DivisionByZero)
        );
        assert!(math_builtin("pow").is_none());
        assert_eq!(MATH_LIBRARY_NAMESPACE, "comfy.math");
    }

    #[test]
    fn color_int_formats_pack_rgb_rgba_argb() {
        // 24bit は alpha を落とす。32bit は rgba32 / argb32 の順序を守る。
        assert_eq!(format_color_int_value("#ff8800", "rgb24"), Some(0xFF8800));
        assert_eq!(format_color_int_value("#ff880080", "rgb24"), Some(0xFF8800));
        assert_eq!(
            format_color_int_value("#ff8800", "rgba32"),
            Some(0xFF8800FF)
        );
        assert_eq!(
            format_color_int_value("#ff880080", "rgba32"),
            Some(0xFF880080)
        );
        assert_eq!(
            format_color_int_value("#ff880080", "argb32"),
            Some(0x80FF8800)
        );
        // descriptor 形式 (`int:` 接頭辞) も受理する。
        assert_eq!(
            format_color_int_value("#2266ff", "int:rgba32"),
            Some(0x2266FFFF)
        );
        assert_eq!(format_color_int_value("#ff0000", "bogus"), None);
        assert_eq!(format_color_int_value("banana", "rgb24"), None);
    }

    #[test]
    fn detects_cycle() {
        let graph = Graph {
            nodes: vec![
                Node::new("a", "X").with_input(
                    "in",
                    InputValue::Link {
                        node: "b".into(),
                        slot: 0,
                    },
                ),
                Node::new("b", "Y").with_input(
                    "in",
                    InputValue::Link {
                        node: "a".into(),
                        slot: 0,
                    },
                ),
            ],
            params: Vec::new(),
            outputs: vec!["a".into()],
            variants: Vec::new(),
        };
        assert!(topological_order(&graph).is_err());
    }
}

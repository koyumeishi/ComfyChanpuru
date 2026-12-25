//! グラフ IR (M0)。仕様: `docs/en/agent/design/02-architecture.md` §5。
//!
//! 言語処理 (パース・型検査) を経ず、手書きでも組み立てられる純粋なデータモデル。
//! `comfyc-emit` がこれを API 形式 JSON に変換する。
// テスト内の大きな json! スキーマ展開のため。
#![recursion_limit = "256"]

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
    /// 連結結果がサイズ上限を超えた (倍々連結によるメモリ枯渇対策)。
    ResultTooLarge,
}

/// 定数文字列連結の結果サイズ上限 (バイト)。
pub const MAX_CONST_STR_BYTES: usize = 4 * 1024 * 1024;
/// 定数リスト連結の結果要素数上限。
pub const MAX_CONST_LIST_ITEMS: usize = 100_000;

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
            ConstEvalError::ResultTooLarge => {
                "constant result too large (string/list concatenation limit exceeded)"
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
                // 倍々に連結する定数式でメモリを食い潰すのを防ぐ (2-pass M2)。
                if a.len().saturating_add(b.len()) > MAX_CONST_STR_BYTES {
                    return Err(ConstEvalError::ResultTooLarge);
                }
                Ok(ConstValue::Str(format!("{a}{b}")))
            }
            (ConstValue::List(a), ConstValue::List(b)) if matches!(op, BinOp::Add) => {
                if a.len().saturating_add(b.len()) > MAX_CONST_LIST_ITEMS {
                    return Err(ConstEvalError::ResultTooLarge);
                }
                let mut out = a.clone();
                out.extend(b.iter().cloned());
                Ok(ConstValue::List(out))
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

/// 基本 math ライブラリ (`use math;` の名前空間) が解決される
/// 正準パス。エイリアス名ではなく宣言パスで判定する。
pub const MATH_LIBRARY_NAMESPACE: &str = "math";

/// 基本 string ライブラリ (`use string;` の名前空間) が解決される正準パス。
pub const STRING_LIBRARY_NAMESPACE: &str = "string";

/// 実行時 lowering 先の ComfyUI ノード (コア `comfy_extras.nodes_math`)。
pub const MATH_EXPRESSION_NODE: &str = "ComfyMathExpression";

/// math 組み込み関数の種類 (定数評価と結果型の決め手)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathKind {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Neg,
    Abs,
    Min,
    Max,
    Clamp,
    Sqrt,
    Floor,
    Ceil,
    Round,
    Pow,
    Log,
    Log2,
    Log10,
    Sin,
    Cos,
    Tan,
    Gcd,
    Lcm,
}

impl MathKind {
    /// 結果が常に float になる関数か。
    pub fn result_always_float(self) -> bool {
        matches!(
            self,
            MathKind::Sqrt
                | MathKind::Pow
                | MathKind::Log
                | MathKind::Log2
                | MathKind::Log10
                | MathKind::Sin
                | MathKind::Cos
                | MathKind::Tan
        )
    }
    /// 結果が常に int になる関数か。
    pub fn result_always_int(self) -> bool {
        matches!(
            self,
            MathKind::Floor | MathKind::Ceil | MathKind::Round | MathKind::Gcd | MathKind::Lcm
        )
    }
    /// 実行時低下先が無い (定数専用) 関数か。`ComfyMathExpression` の式言語に
    /// `gcd`/`lcm` は無いため、実行時オペランドは CCP0314 になる。
    pub fn const_only(self) -> bool {
        matches!(self, MathKind::Gcd | MathKind::Lcm)
    }
    /// オペランドが int 専用の関数か。
    pub fn int_only_operands(self) -> bool {
        matches!(self, MathKind::Gcd | MathKind::Lcm)
    }
    /// 結果型を決める。`any_float` はオペランドに float が含まれるかどうか。
    pub fn result_is_float(self, any_float: bool) -> bool {
        if self.result_always_float() {
            true
        } else if self.result_always_int() {
            false
        } else {
            any_float
        }
    }
}

/// math ライブラリの組み込み関数1件の定義。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MathBuiltin {
    /// 関数名 (`add` 等)。
    pub name: &'static str,
    /// ComfyMathExpression の `expression` 入力に渡す式 (`a`/`b`/`c` は values)。
    /// 定数専用関数は空文字列。
    pub expression: &'static str,
    /// パラメータ名 (位置順。`a`/`b`/`c`)。
    pub params: &'static [&'static str],
    /// 定数評価の種類。
    pub kind: MathKind,
}

/// math ライブラリの組み込み関数一覧。
pub const MATH_BUILTINS: &[MathBuiltin] = &[
    MathBuiltin {
        name: "add",
        expression: "a + b",
        params: &["a", "b"],
        kind: MathKind::Add,
    },
    MathBuiltin {
        name: "sub",
        expression: "a - b",
        params: &["a", "b"],
        kind: MathKind::Sub,
    },
    MathBuiltin {
        name: "mul",
        expression: "a * b",
        params: &["a", "b"],
        kind: MathKind::Mul,
    },
    MathBuiltin {
        name: "div",
        expression: "a / b",
        params: &["a", "b"],
        kind: MathKind::Div,
    },
    MathBuiltin {
        name: "mod",
        expression: "a % b",
        params: &["a", "b"],
        kind: MathKind::Mod,
    },
    MathBuiltin {
        name: "neg",
        expression: "-a",
        params: &["a"],
        kind: MathKind::Neg,
    },
    MathBuiltin {
        name: "abs",
        expression: "abs(a)",
        params: &["a"],
        kind: MathKind::Abs,
    },
    MathBuiltin {
        name: "min",
        expression: "min(a, b)",
        params: &["a", "b"],
        kind: MathKind::Min,
    },
    MathBuiltin {
        name: "max",
        expression: "max(a, b)",
        params: &["a", "b"],
        kind: MathKind::Max,
    },
    MathBuiltin {
        name: "clamp",
        expression: "min(max(a, b), c)",
        params: &["a", "b", "c"],
        kind: MathKind::Clamp,
    },
    MathBuiltin {
        name: "sqrt",
        expression: "sqrt(a)",
        params: &["a"],
        kind: MathKind::Sqrt,
    },
    MathBuiltin {
        name: "floor",
        expression: "floor(a)",
        params: &["a"],
        kind: MathKind::Floor,
    },
    MathBuiltin {
        name: "ceil",
        expression: "ceil(a)",
        params: &["a"],
        kind: MathKind::Ceil,
    },
    MathBuiltin {
        name: "round",
        expression: "round(a)",
        params: &["a"],
        kind: MathKind::Round,
    },
    MathBuiltin {
        name: "pow",
        expression: "pow(a, b)",
        params: &["a", "b"],
        kind: MathKind::Pow,
    },
    MathBuiltin {
        name: "log",
        expression: "log(a)",
        params: &["a"],
        kind: MathKind::Log,
    },
    MathBuiltin {
        name: "log2",
        expression: "log2(a)",
        params: &["a"],
        kind: MathKind::Log2,
    },
    MathBuiltin {
        name: "log10",
        expression: "log10(a)",
        params: &["a"],
        kind: MathKind::Log10,
    },
    MathBuiltin {
        name: "sin",
        expression: "sin(a)",
        params: &["a"],
        kind: MathKind::Sin,
    },
    MathBuiltin {
        name: "cos",
        expression: "cos(a)",
        params: &["a"],
        kind: MathKind::Cos,
    },
    MathBuiltin {
        name: "tan",
        expression: "tan(a)",
        params: &["a"],
        kind: MathKind::Tan,
    },
    MathBuiltin {
        name: "gcd",
        expression: "",
        params: &["a", "b"],
        kind: MathKind::Gcd,
    },
    MathBuiltin {
        name: "lcm",
        expression: "",
        params: &["a", "b"],
        kind: MathKind::Lcm,
    },
];

/// 名前から math 組み込み関数の定義を引く。
pub fn math_builtin(name: &str) -> Option<MathBuiltin> {
    MATH_BUILTINS.iter().copied().find(|b| b.name == name)
}

fn const_f64_checked(v: &ConstValue) -> Result<f64, ConstEvalError> {
    const_f64(v).ok_or(ConstEvalError::UnsupportedOperands)
}

fn float_const_result(v: f64) -> Result<ConstValue, ConstEvalError> {
    if v.is_finite() {
        Ok(ConstValue::Float(v))
    } else {
        Err(ConstEvalError::NonFiniteResult)
    }
}

/// float を int へ寄せる (範囲外は Overflow、非有限は NonFiniteResult)。
fn float_to_int_range(v: f64) -> Result<i64, ConstEvalError> {
    if !v.is_finite() {
        return Err(ConstEvalError::NonFiniteResult);
    }
    if v < -9223372036854775808.0 || v >= 9223372036854775808.0 {
        return Err(ConstEvalError::Overflow);
    }
    Ok(v as i64)
}

/// 選択された定数を共通の結果型 (float なら float) へ寄せる。
fn promote_const(v: &ConstValue, to_float: bool) -> ConstValue {
    if to_float {
        match v {
            ConstValue::Int(i) => ConstValue::Float(*i as f64),
            other => other.clone(),
        }
    } else {
        v.clone()
    }
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

/// math 組み込み関数の定数折り込み評価。
/// オペランド数は定義に一致すること (不一致は UnsupportedOperands)。
/// 意味論は実行時低下先 (`ComfyMathExpression` の式言語 = Python) と一致させる:
/// `round` は ties-to-even、`pow` は常に float、`sqrt` は常に float。
pub fn eval_math_const(
    builtin: &MathBuiltin,
    operands: &[ConstValue],
) -> Result<ConstValue, ConstEvalError> {
    use MathKind::*;
    match builtin.kind {
        Add | Sub | Mul | Div | Mod => {
            let op = match builtin.kind {
                Add => BinOp::Add,
                Sub => BinOp::Sub,
                Mul => BinOp::Mul,
                Div => BinOp::Div,
                _ => BinOp::Mod,
            };
            match operands {
                [a, b] => eval_binary_const(op, a, b),
                _ => Err(ConstEvalError::UnsupportedOperands),
            }
        }
        Neg => match operands {
            [a] => eval_unary_const(UnOp::Neg, a),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Abs => match operands {
            [ConstValue::Int(i)] => i
                .checked_abs()
                .map(ConstValue::Int)
                .ok_or(ConstEvalError::Overflow),
            [ConstValue::Float(f)] if f.is_finite() => Ok(ConstValue::Float(f.abs())),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Min | Max => match operands {
            [a, b] => {
                let ord = compare_consts(a, b).ok_or(ConstEvalError::UnsupportedOperands)?;
                let pick_a = if builtin.kind == Min {
                    ord != std::cmp::Ordering::Greater
                } else {
                    ord != std::cmp::Ordering::Less
                };
                let to_float =
                    matches!(a, ConstValue::Float(_)) || matches!(b, ConstValue::Float(_));
                Ok(promote_const(if pick_a { a } else { b }, to_float))
            }
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Clamp => match operands {
            [x, lo, hi] => {
                let to_float = [x, lo, hi]
                    .iter()
                    .any(|v| matches!(v, ConstValue::Float(_)));
                // min(max(x, lo), hi) と同じ意味 (lo > hi のときは hi)。
                let vs_lo = compare_consts(x, lo).ok_or(ConstEvalError::UnsupportedOperands)?;
                let raised = if vs_lo == std::cmp::Ordering::Less {
                    lo
                } else {
                    x
                };
                let vs_hi =
                    compare_consts(raised, hi).ok_or(ConstEvalError::UnsupportedOperands)?;
                let picked = if vs_hi == std::cmp::Ordering::Greater {
                    hi
                } else {
                    raised
                };
                Ok(promote_const(picked, to_float))
            }
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Sqrt => match operands {
            [a] => float_const_result(const_f64_checked(a)?.sqrt()),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Floor => match operands {
            [a] => float_to_int_range(const_f64_checked(a)?.floor()).map(ConstValue::Int),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Ceil => match operands {
            [a] => float_to_int_range(const_f64_checked(a)?.ceil()).map(ConstValue::Int),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Round => match operands {
            [a] => float_to_int_range(const_f64_checked(a)?.round_ties_even()).map(ConstValue::Int),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Pow => match operands {
            [a, b] => float_const_result(const_f64_checked(a)?.powf(const_f64_checked(b)?)),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Log => match operands {
            [a] => float_const_result(const_f64_checked(a)?.ln()),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Log2 => match operands {
            [a] => float_const_result(const_f64_checked(a)?.log2()),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Log10 => match operands {
            [a] => float_const_result(const_f64_checked(a)?.log10()),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Sin => match operands {
            [a] => float_const_result(const_f64_checked(a)?.sin()),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Cos => match operands {
            [a] => float_const_result(const_f64_checked(a)?.cos()),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Tan => match operands {
            [a] => float_const_result(const_f64_checked(a)?.tan()),
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Gcd => match operands {
            [ConstValue::Int(a), ConstValue::Int(b)] => {
                let g = gcd_u64(a.unsigned_abs(), b.unsigned_abs());
                i64::try_from(g)
                    .map(ConstValue::Int)
                    .map_err(|_| ConstEvalError::Overflow)
            }
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
        Lcm => match operands {
            [ConstValue::Int(a), ConstValue::Int(b)] => {
                if *a == 0 || *b == 0 {
                    return Ok(ConstValue::Int(0));
                }
                let g = gcd_u64(a.unsigned_abs(), b.unsigned_abs()) as i128;
                let l = (*a as i128 / g) * (*b as i128);
                if l < i64::MIN as i128 || l > i64::MAX as i128 {
                    Err(ConstEvalError::Overflow)
                } else {
                    Ok(ConstValue::Int(l.abs() as i64))
                }
            }
            _ => Err(ConstEvalError::UnsupportedOperands),
        },
    }
}

/// string 組み込み関数の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringKind {
    Concat,
    Format,
    Substring,
    Length,
    Trim,
    ConvertCase,
    Replace,
    Contains,
    Compare,
    Join,
    RegexMatch,
    RegexExtract,
    RegexReplace,
}

/// string 組み込み関数の戻り値型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringRet {
    Str,
    Int,
    Bool,
}

/// string ライブラリの組み込み関数1件の定義。
/// 実行時低下先は `comfy_extras.nodes_string` のノード (`node`)。
/// `node` が空の関数は定数専用 (`join` は要素が実行時でも結合チェーンへ低下する)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringBuiltin {
    /// 関数名 (`trim` 等)。
    pub name: &'static str,
    /// lowering 先のノードクラス名。定数専用の場合は空文字列。
    pub node: &'static str,
    /// パラメータ名 (位置順)。
    pub params: &'static [&'static str],
    /// 定数評価の種類。
    pub kind: StringKind,
    /// 戻り値型。
    pub ret: StringRet,
}

/// string ライブラリの組み込み関数一覧。
pub const STRING_BUILTINS: &[StringBuiltin] = &[
    StringBuiltin {
        name: "concat",
        node: "StringConcatenate",
        params: &["string_a", "string_b", "delimiter"],
        kind: StringKind::Concat,
        ret: StringRet::Str,
    },
    StringBuiltin {
        name: "format",
        node: "StringFormat",
        params: &["f_string", "values"],
        kind: StringKind::Format,
        ret: StringRet::Str,
    },
    StringBuiltin {
        name: "substring",
        node: "StringSubstring",
        params: &["string", "start", "end"],
        kind: StringKind::Substring,
        ret: StringRet::Str,
    },
    StringBuiltin {
        name: "length",
        node: "StringLength",
        params: &["string"],
        kind: StringKind::Length,
        ret: StringRet::Int,
    },
    StringBuiltin {
        name: "trim",
        node: "StringTrim",
        params: &["string", "mode"],
        kind: StringKind::Trim,
        ret: StringRet::Str,
    },
    StringBuiltin {
        name: "convert_case",
        node: "CaseConverter",
        params: &["string", "mode"],
        kind: StringKind::ConvertCase,
        ret: StringRet::Str,
    },
    StringBuiltin {
        name: "replace",
        node: "StringReplace",
        params: &["string", "find", "replacement"],
        kind: StringKind::Replace,
        ret: StringRet::Str,
    },
    StringBuiltin {
        name: "contains",
        node: "StringContains",
        params: &["string", "substring", "case_sensitive"],
        kind: StringKind::Contains,
        ret: StringRet::Bool,
    },
    StringBuiltin {
        name: "compare",
        node: "StringCompare",
        params: &["string_a", "string_b", "mode", "case_sensitive"],
        kind: StringKind::Compare,
        ret: StringRet::Bool,
    },
    StringBuiltin {
        name: "join",
        node: "",
        params: &["values", "delimiter"],
        kind: StringKind::Join,
        ret: StringRet::Str,
    },
    StringBuiltin {
        name: "regex_match",
        node: "RegexMatch",
        params: &[
            "string",
            "regex_pattern",
            "case_insensitive",
            "multiline",
            "dotall",
        ],
        kind: StringKind::RegexMatch,
        ret: StringRet::Bool,
    },
    StringBuiltin {
        name: "regex_extract",
        node: "RegexExtract",
        params: &[
            "string",
            "regex_pattern",
            "mode",
            "case_insensitive",
            "multiline",
            "dotall",
            "group_index",
        ],
        kind: StringKind::RegexExtract,
        ret: StringRet::Str,
    },
    StringBuiltin {
        name: "regex_replace",
        node: "RegexReplace",
        params: &[
            "string",
            "regex_pattern",
            "replacement",
            "case_insensitive",
            "multiline",
            "dotall",
            "count",
        ],
        kind: StringKind::RegexReplace,
        ret: StringRet::Str,
    },
];

/// 名前から string 組み込み関数の定義を引く。
pub fn string_builtin(name: &str) -> Option<StringBuiltin> {
    STRING_BUILTINS.iter().copied().find(|b| b.name == name)
}

/// string パラメータの既定値 (無ければ必須)。
pub fn string_param_default(kind: StringKind, param: &str) -> Option<ConstValue> {
    use StringKind::*;
    let s = |v: &str| Some(ConstValue::Str(v.to_owned()));
    match (kind, param) {
        (Concat, "delimiter") => s(""),
        (Trim, "mode") => s("Both"),
        (ConvertCase, "mode") => s("lowercase"),
        (Contains, "case_sensitive") => Some(ConstValue::Bool(true)),
        (Compare, "mode") => s("Equal"),
        (Compare, "case_sensitive") => Some(ConstValue::Bool(true)),
        (Join, "delimiter") => s(", "),
        (RegexMatch, "case_insensitive") => Some(ConstValue::Bool(true)),
        (RegexMatch, "multiline" | "dotall") => Some(ConstValue::Bool(false)),
        (RegexExtract, "mode") => s("First Match"),
        (RegexExtract, "case_insensitive") => Some(ConstValue::Bool(true)),
        (RegexExtract, "multiline" | "dotall") => Some(ConstValue::Bool(false)),
        (RegexExtract, "group_index") => Some(ConstValue::Int(1)),
        (RegexReplace, "case_insensitive") => Some(ConstValue::Bool(true)),
        (RegexReplace, "multiline" | "dotall") => Some(ConstValue::Bool(false)),
        (RegexReplace, "count") => Some(ConstValue::Int(0)),
        _ => None,
    }
}

/// string パラメータが `list<str>` (リストリテラル必須) か。
pub fn string_param_is_list(kind: StringKind, param: &str) -> bool {
    matches!(
        (kind, param),
        (StringKind::Format, "values") | (StringKind::Join, "values")
    )
}

/// string パラメータの lowered 先ノード入力名。
pub fn string_node_input_name(kind: StringKind, param: &str) -> &str {
    match (kind, param) {
        (StringKind::Replace, "replacement") => "replace",
        (StringKind::RegexReplace, "replacement") => "replace",
        _ => param,
    }
}

/// `mode` パラメータを持つ関数の定数 mode として許容する語彙。
/// 型検査で定数 mode を検証する (CCP0306)。
pub fn string_mode_options(kind: StringKind) -> Option<&'static [&'static str]> {
    match kind {
        StringKind::Trim => Some(&["Both", "Left", "Right"]),
        StringKind::ConvertCase => Some(&["UPPERCASE", "lowercase", "Capitalize", "Title Case"]),
        StringKind::Compare => Some(&["Starts With", "Ends With", "Equal"]),
        StringKind::RegexExtract => {
            Some(&["First Match", "All Matches", "First Group", "All Groups"])
        }
        _ => None,
    }
}

fn const_str(v: &ConstValue) -> Option<&str> {
    match v {
        ConstValue::Str(s) => Some(s),
        _ => None,
    }
}

fn const_int(v: &ConstValue) -> Option<i64> {
    match v {
        ConstValue::Int(i) => Some(*i),
        _ => None,
    }
}

/// Python のスライス添字 (`s[start:end]`) を文字単位で解決する。
fn py_slice_index(idx: i64, len: i64) -> usize {
    if idx < 0 {
        (len + idx).max(0) as usize
    } else {
        idx.min(len) as usize
    }
}

/// `string.format` の定数折り込み。
/// 単純な `{a}` 形式のプレースホルダと `{{`/`}}` エスケープのみ畳む。
/// 書式指定 (`{a:>5}` 等) を含む場合は `None` (ノードへ低下させる)。
fn fold_format(template: &str, values: &[ConstValue]) -> Option<String> {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    out.push('{');
                    continue;
                }
                let mut name = String::new();
                let mut closed = false;
                for nc in chars.by_ref() {
                    if nc == '}' {
                        closed = true;
                        break;
                    }
                    name.push(nc);
                }
                if !closed || name.len() != 1 {
                    return None;
                }
                let idx = (name.chars().next()? as u32).checked_sub('a' as u32)? as usize;
                out.push_str(const_str(values.get(idx)?)?);
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                    out.push('}');
                } else {
                    return None;
                }
            }
            _ => out.push(c),
        }
    }
    Some(out)
}

/// string 組み込み関数の定数折り込み評価。
/// `operands` はパラメータ定義順 (既定値は呼び出し側で補完済み)。
/// 折り込めない場合は `None` (実行時ノードへ低下させる)。
/// 意味論は低下先ノードの Python 実装に合わせる
/// (`substring` は Python スライス、`length` はコードポイント数 等)。
/// 正規表現系は Python と同じ構文のエンジンを持たないため常に `None`。
pub fn eval_string_const(
    kind: StringKind,
    operands: &[ConstValue],
) -> Option<Result<ConstValue, ConstEvalError>> {
    use StringKind::*;
    let unsupported = || Some(Err(ConstEvalError::UnsupportedOperands));
    let ok_str = |s: String| Some(Ok(ConstValue::Str(s)));
    match (kind, operands) {
        (Concat, [a, b, d]) => match (const_str(a), const_str(b), const_str(d)) {
            (Some(a), Some(b), Some(d)) => ok_str(format!("{a}{d}{b}")),
            _ => unsupported(),
        },
        (Format, [ConstValue::Str(tpl), ConstValue::List(values)]) => {
            fold_format(tpl, values).map(|s| Ok(ConstValue::Str(s)))
        }
        (Substring, [ConstValue::Str(s), a, b]) => {
            let (start, end) = (const_int(a)?, const_int(b)?);
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i64;
            let from = py_slice_index(start, len);
            let to = py_slice_index(end, len);
            if from >= to {
                ok_str(String::new())
            } else {
                ok_str(chars[from..to].iter().collect())
            }
        }
        (Length, [ConstValue::Str(s)]) => Some(Ok(ConstValue::Int(s.chars().count() as i64))),
        (Trim, [ConstValue::Str(s), ConstValue::Str(mode)]) => match mode.as_str() {
            "Both" => ok_str(s.trim().to_owned()),
            "Left" => ok_str(s.trim_start().to_owned()),
            "Right" => ok_str(s.trim_end().to_owned()),
            _ => None,
        },
        (ConvertCase, [ConstValue::Str(s), ConstValue::Str(mode)]) => match mode.as_str() {
            "UPPERCASE" => ok_str(s.to_uppercase()),
            "lowercase" => ok_str(s.to_lowercase()),
            "Capitalize" => {
                let mut chars = s.chars();
                let first: String = match chars.next() {
                    Some(c) => c.to_uppercase().collect(),
                    None => String::new(),
                };
                let rest: String = chars.as_str().to_lowercase();
                ok_str(format!("{first}{rest}"))
            }
            // Python の title() は境界規則が複雑なため畳まない (ノードへ低下)。
            _ => None,
        },
        (Replace, [ConstValue::Str(s), ConstValue::Str(find), ConstValue::Str(repl)]) => {
            ok_str(s.replace(find.as_str(), repl.as_str()))
        }
        (Contains, [ConstValue::Str(s), ConstValue::Str(sub), ConstValue::Bool(sensitive)]) => {
            let found = if *sensitive {
                s.contains(sub.as_str())
            } else {
                s.to_lowercase().contains(sub.to_lowercase().as_str())
            };
            Some(Ok(ConstValue::Bool(found)))
        }
        (
            Compare,
            [ConstValue::Str(a), ConstValue::Str(b), ConstValue::Str(mode), ConstValue::Bool(sensitive)],
        ) => {
            let (a2, b2) = if *sensitive {
                (a.clone(), b.clone())
            } else {
                (a.to_lowercase(), b.to_lowercase())
            };
            match mode.as_str() {
                "Equal" => Some(Ok(ConstValue::Bool(a2 == b2))),
                "Starts With" => Some(Ok(ConstValue::Bool(a2.starts_with(b2.as_str())))),
                "Ends With" => Some(Ok(ConstValue::Bool(a2.ends_with(b2.as_str())))),
                _ => None,
            }
        }
        (Join, [ConstValue::List(values), ConstValue::Str(delim)]) => {
            let mut parts: Vec<&str> = Vec::with_capacity(values.len());
            for v in values {
                parts.push(const_str(v)?);
            }
            ok_str(parts.join(delim.as_str()))
        }
        _ => None,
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
    /// (`@ui(checkbox)` → `Some("checkbox")`、仕様 docs/en/reference/language.md §7.4)。
    /// ヒントが無い場合は None (種別は宣言型からの既定写像で決まる)。
    #[serde(default)]
    pub widget: Option<String>,
    /// color param の出力形式 (`.to_str(fmt = ...)` の指定。未指定は hex)。
    /// 複数の使用箇所で指定が食い違う場合は lowering が診断を出す。
    #[serde(default)]
    pub format: Option<String>,
    /// `@ui(custom, plugin = "...", ...)` (10-custom-widgets.md §6)。
    /// plugin は generate ページ上で値を編集する JS の id で、
    /// 値は宣言型のまま (§3.1) なので型・既定値には影響しない。
    #[serde(default)]
    pub custom_widget: Option<CustomWidget>,
    /// `@ui(step = ...)` で明示した数値ステップ (issue #38)。
    /// widget 側の `step` より優先して recipe descriptor に載せる。
    #[serde(default)]
    pub step: Option<f64>,
}

/// ユーザー定義ウィジェット (JS plugin) の参照。id は
/// [`valid_widget_plugin_id`] の形式で、options は plugin への JSON オブジェクト。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomWidget {
    pub plugin: String,
    #[serde(default)]
    pub options: serde_json::Value,
}

/// custom widget の plugin id の形式 (`[a-z0-9][a-z0-9_-]{0,63}`)。
///
/// ファイル名 (`<id>.js`) を兼ねるため、パス要素や拡張子は許さない。
/// 型検査 (`CCP0317`)・web サーバの配信・generate 側の検証で共有する単一の源泉。
pub fn valid_widget_plugin_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {}
        _ => return false,
    }
    id.len() <= 64
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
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
    /// `@subgraph` 宣言の戻り値露出 (node id, slot) (issue #33)。
    /// Run 完結形 (シンク呼び出し) を取らない function 的 graph の戻り値を
    /// workflow の出力として公開する。通常グラフでは空。
    #[serde(default)]
    pub return_outputs: Vec<(NodeId, u32)>,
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
mod tests;

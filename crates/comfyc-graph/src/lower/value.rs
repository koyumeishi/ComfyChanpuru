//! 低下中の内部値表現と環境 (スコープ・bool 論理式)。

use std::collections::HashMap;

use comfyc_schema::InputKind;
use comfyc_syntax::ast::*;

use crate::{ConstValue, InputValue};

use super::Builder;

#[derive(Debug, Clone)]
pub(super) enum SeedKind {
    Random,
    Fixed(i64),
    Increment { from: i64 },
}

#[derive(Debug, Clone)]
pub(super) enum Value {
    Const(ConstValue),
    Handle {
        node: String,
        slot: u32,
    },
    Record(Vec<(String, Value)>),
    /// list リテラル (autogrow 入力用)。定数だけの場合は Const(List) になる。
    Handles(Vec<Value>),
    /// タプルリテラル `(a, b)` の値。
    Tuple(Vec<Value>),
    /// graph の param (index は Param.index)
    Param(u32),
    /// color param (型 `color`)。`format` は `.to_str(fmt = ...)` の指定。
    ColorParam {
        index: u32,
        format: Option<String>,
    },
    /// seed 型 param、または int param を seed として使う場合
    SeedParam(u32),
    Seed(SeedKind),
    Unit,
}

pub(super) struct Env {
    scopes: Vec<HashMap<String, Value>>,
}

impl Env {
    pub(super) fn new() -> Self {
        Env {
            scopes: vec![HashMap::new()],
        }
    }

    pub(super) fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    pub(super) fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    pub(super) fn lookup(&self, name: &str) -> Option<Value> {
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                return Some(v.clone());
            }
        }
        None
    }

    /// 現在のブロックに束縛する (字句スコープ。外側の同名はシャドーイングされる
    /// だけで更新されない。条件に応じた値は `if` 式で受け渡す)。
    pub(super) fn bind(&mut self, name: &str, value: Value) {
        self.bind_current(name, value);
    }

    pub(super) fn bind_current(&mut self, name: &str, value: Value) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_owned(), value);
        }
    }

    /// `let mut` 束縛への代入 (最も近い可視束縛を更新する)。見つからなければ false。
    pub(super) fn assign(&mut self, name: &str, value: Value) -> bool {
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                scope.insert(name.to_owned(), value);
                return true;
            }
        }
        false
    }
}

/// `if` 条件の bool 論理式 (定数と bool param の識別子のみ)。
#[derive(Debug, Clone)]
pub(super) enum BoolFormula {
    Const(bool),
    Param(u32),
    Not(Box<BoolFormula>),
    And(Box<BoolFormula>, Box<BoolFormula>),
    Or(Box<BoolFormula>, Box<BoolFormula>),
    Eq(Box<BoolFormula>, Box<BoolFormula>),
    Ne(Box<BoolFormula>, Box<BoolFormula>),
}

impl BoolFormula {
    pub(super) fn collect_params(&self, out: &mut Vec<u32>) {
        match self {
            BoolFormula::Const(_) => {}
            BoolFormula::Param(index) => {
                if !out.contains(index) {
                    out.push(*index);
                }
            }
            BoolFormula::Not(inner) => inner.collect_params(out),
            BoolFormula::And(a, b)
            | BoolFormula::Or(a, b)
            | BoolFormula::Eq(a, b)
            | BoolFormula::Ne(a, b) => {
                a.collect_params(out);
                b.collect_params(out);
            }
        }
    }

    /// param 値の解決子で評価する。解決できない param があれば None。
    pub(super) fn eval(&self, resolve: &mut dyn FnMut(u32) -> Option<bool>) -> Option<bool> {
        match self {
            BoolFormula::Const(b) => Some(*b),
            BoolFormula::Param(index) => resolve(*index),
            BoolFormula::Not(inner) => inner.eval(resolve).map(|b| !b),
            BoolFormula::And(a, b) => match (a.eval(resolve), b.eval(resolve)) {
                (Some(x), Some(y)) => Some(x && y),
                _ => None,
            },
            BoolFormula::Or(a, b) => match (a.eval(resolve), b.eval(resolve)) {
                (Some(x), Some(y)) => Some(x || y),
                _ => None,
            },
            BoolFormula::Eq(a, b) => match (a.eval(resolve), b.eval(resolve)) {
                (Some(x), Some(y)) => Some(x == y),
                _ => None,
            },
            BoolFormula::Ne(a, b) => match (a.eval(resolve), b.eval(resolve)) {
                (Some(x), Some(y)) => Some(x != y),
                _ => None,
            },
        }
    }
}

/// 式を bool 論理式として解釈する (対象外なら None)。
/// `let` エイリアスは環境の値 (param / 定数) を引くことで解決される。
pub(super) fn bool_formula_of(expr: &Expr, env: &Env) -> Option<BoolFormula> {
    match &expr.kind {
        ExprKind::Bool(b) => Some(BoolFormula::Const(*b)),
        ExprKind::Ident(name) => match env.lookup(name) {
            Some(Value::Const(ConstValue::Bool(b))) => Some(BoolFormula::Const(b)),
            Some(Value::Param(index)) => Some(BoolFormula::Param(index)),
            _ => None,
        },
        ExprKind::Unary {
            op: UnOp::Not,
            expr: inner,
        } => bool_formula_of(inner, env).map(|f| BoolFormula::Not(Box::new(f))),
        ExprKind::Binary { op, lhs, rhs } => {
            let l = bool_formula_of(lhs, env)?;
            let r = bool_formula_of(rhs, env)?;
            let (l, r) = (Box::new(l), Box::new(r));
            match op {
                BinOp::And => Some(BoolFormula::And(l, r)),
                BinOp::Or => Some(BoolFormula::Or(l, r)),
                BinOp::Eq => Some(BoolFormula::Eq(l, r)),
                BinOp::Ne => Some(BoolFormula::Ne(l, r)),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(super) fn input_value_for(value: &Value, spec_kind: Option<&InputKind>) -> InputValue {
    match value {
        Value::Const(v) => {
            // bool-enum 吸収済み widget は文字列へ変換する (01 §3.2.2)
            if let (ConstValue::Bool(b), Some(InputKind::Widget { spec, .. })) = (v, spec_kind) {
                if let Some(map) = &spec.bool_map {
                    return InputValue::Const(ConstValue::Str(if *b {
                        map.on.clone()
                    } else {
                        map.off.clone()
                    }));
                }
            }
            InputValue::Const(v.clone())
        }
        Value::Handle { node, slot } => InputValue::Link {
            node: node.clone(),
            slot: *slot,
        },
        Value::Record(_) | Value::Unit | Value::Handles(_) | Value::Tuple(_) => {
            InputValue::Defaulted
        }
        Value::Param(i) => InputValue::Param {
            index: *i,
            format: None,
        },
        Value::ColorParam { index, format } => InputValue::Param {
            index: *index,
            format: format.clone(),
        },
        Value::SeedParam(i) => InputValue::Param {
            index: *i,
            format: None,
        },
        Value::Seed(SeedKind::Random) => InputValue::Defaulted,
        Value::Seed(SeedKind::Fixed(n)) => InputValue::Const(ConstValue::Int(*n)),
        Value::Seed(SeedKind::Increment { from }) => InputValue::Const(ConstValue::Int(*from)),
    }
}

impl Builder<'_> {
    /// 値が文字列系 (str / color param) かを推定する。
    pub(super) fn value_is_string(&self, v: &Value) -> bool {
        matches!(self.operand_prim_kind(v), Some("str") | Some("color"))
    }

    /// 値のプリミティブ種別 ("int" / "float" / "str" / "bool" / "seed") を推定する。
    /// 定数・param・ノード出力から判定し、判定できない場合は None。
    pub(super) fn operand_prim_kind(&self, v: &Value) -> Option<&'static str> {
        match v {
            Value::Const(ConstValue::Float(_)) => Some("float"),
            Value::Const(ConstValue::Int(_)) => Some("int"),
            Value::Const(ConstValue::Str(_)) => Some("str"),
            Value::Const(ConstValue::Bool(_)) => Some("bool"),
            Value::Const(ConstValue::List(_)) => Some("list"),
            Value::Param(i) => {
                let ty = self.params.get(*i as usize)?.ty.as_str();
                if ty.eq_ignore_ascii_case("float") {
                    Some("float")
                } else if ty.eq_ignore_ascii_case("int") {
                    Some("int")
                } else if ty.eq_ignore_ascii_case("str") {
                    Some("str")
                } else if ty.eq_ignore_ascii_case("bool") {
                    Some("bool")
                } else {
                    None
                }
            }
            Value::ColorParam { .. } => Some("color"),
            Value::SeedParam(_) => Some("seed"),
            Value::Seed(_) => Some("int"),
            Value::Handle { node, slot } => {
                let class = self
                    .nodes
                    .iter()
                    .find(|n| &n.id == node)
                    .map(|n| n.class.clone())?;
                let ns = self.schema.get(&class)?;
                match ns.outputs.get(*slot as usize).map(String::as_str) {
                    Some("FLOAT") => Some("float"),
                    Some("INT") => Some("int"),
                    Some("STRING") => Some("str"),
                    Some("BOOLEAN") => Some("bool"),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

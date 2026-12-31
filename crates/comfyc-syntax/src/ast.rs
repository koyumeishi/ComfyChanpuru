//! AST 型定義 (案A 構文 — `docs/en/agent/design/01-language.md` §4)。
//!
//! ロードマップ M1 では rowan による lossless CST が予定されているが、
//! 本ラウンドでは型検査層を先に固めるため AST 直通パーサとする。
//! 全ノードにバイトオフセットの [`Span`] を保持し、将来の CST 化や
//! LSP への移行に備える。

use serde::{Deserialize, Serialize};

/// ソース中のバイト範囲 (開始含む〜終了含む)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Span { start, end }
    }

    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    pub fn join(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }
}

/// 診断の深刻度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Warning,
}

/// 構文層の診断 (コード体系は `docs/en/agent/design/04-diagnostics.md`)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: String,
    pub span: Span,
    pub message: String,
    pub severity: Severity,
}

impl Diagnostic {
    pub fn error(code: &str, span: Span, message: impl Into<String>) -> Self {
        Diagnostic {
            code: code.to_owned(),
            span,
            message: message.into(),
            severity: Severity::Error,
        }
    }
}

/// 比較演算子 (型の絞り込みと二項演算で共用)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmpOp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

/// 二項演算子。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

/// 単項演算子。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnOp {
    Neg,
    Not,
}

/// 数値リテラル (型の範囲境界用)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NumLit {
    Int(i64),
    Float(f64),
}

/// 絞り込み型の制約 (`int<64..=2048>`、`str<len>=1>` など)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Refinement {
    Range {
        min: Option<NumLit>,
        max: Option<NumLit>,
        inclusive_end: bool,
    },
    LenCmp {
        op: CmpOp,
        value: NumLit,
    },
}

/// 型式。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypeExpr {
    pub span: Span,
    pub kind: TypeKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TypeKind {
    /// プリミティブ (`int`/`float`/`str`/`bool`/`seed`) およびソケット型名
    /// (`MODEL`/`IMAGE` …) の両方を含む名前。
    Name(String),
    /// `list<IMAGE>`、`Unchecked<int>` のような単一型引数。
    Generic { base: String, arg: Box<TypeExpr> },
    /// `int<64..=2048>`、`str<len>=1>`。
    Refined {
        base: String,
        refinement: Refinement,
    },
    /// `(MODEL, CLIP, VAE)`。
    Tuple(Vec<TypeExpr>),
    /// `{model: MODEL, clip: CLIP, vae: VAE}`。
    Record(Vec<(String, Span, TypeExpr)>),
}

/// 呼び出し引数。位置引数は構文上は受理し、組込み関数以外は型検査で CCP0106 にする。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Arg {
    pub name: Option<String>,
    pub name_span: Option<Span>,
    pub value: Expr,
}

/// アトリビュート (`@bypass(if = …)` / `@no_cse`。一形式のみ)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attr {
    pub name: String,
    pub name_span: Span,
    pub args: Vec<Arg>,
}

/// 式。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Expr {
    pub span: Span,
    pub kind: ExprKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Str(String),
    /// f-string の生本文 (`{...}` 補間を含む)。評価は型検査層。
    FString(String),
    Bool(bool),
    Ident(String),
    /// `base.name` (レコードフィールド / 名前空間のパス要素)。
    Field {
        base: Box<Expr>,
        name: String,
        name_span: Span,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Arg>,
    },
    List(Vec<Expr>),
    /// タプルリテラル `(a, b)` (単独の `(a)` は括弧として消える)。
    Tuple(Vec<Expr>),
    /// 添字 `base[index]` (list / tuple の定数インデックス)。
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    /// レコードリテラル `{field: expr, ...}` (`fn` の複数戻り値などに使う)。
    /// フィールド名・その Span・値式の組を宣言順に保持する。
    Record(Vec<(String, Span, Expr)>),
    /// 範囲式 `a..b` / `a..=b`。コンパイル時のリスト展開専用
    /// (型検査層で `list<int>` の定数に展開される。`inclusive` は `..=` のとき true)。
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
        inclusive: bool,
    },
    Unary {
        op: UnOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// `if` 式 (`let x = if cond { ... } else { ... };`)。
    /// 枝はブロックであり、末尾式が値になる。`else` は必須
    /// (`else if` 連鎖は `else_block` の末尾式が入れ子の `if` 式)。
    /// 枝は字句スコープであり、`let` は枝の外に漏れない。
    If {
        cond: Box<Expr>,
        then_block: Block,
        else_block: Box<Block>,
    },
}

/// 文。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stmt {
    pub span: Span,
    pub attrs: Vec<Attr>,
    pub kind: StmtKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StmtKind {
    /// `let x = e` の束縛 (再束縛も `let` で書く)。
    /// 型注釈 (`ty`) は `let` 形式でのみ書ける。
    /// `mutable` は `let mut x = e` の宣言 (代入文の対象になれる。Rust 流)。
    Let {
        name: String,
        name_span: Span,
        ty: Option<TypeExpr>,
        value: Expr,
        mutable: bool,
    },
    /// `x = e` の代入文。`let mut` で宣言された束縛にのみ書ける
    /// (型検査で判定し、違反は CCP0107)。
    Assign {
        name: String,
        name_span: Span,
        value: Expr,
    },
    Expr(Expr),
    For {
        var: String,
        var_span: Span,
        iter: Expr,
        body: Block,
    },
    If {
        cond: Expr,
        then_block: Block,
        else_block: Option<Block>,
    },
}

/// ブロック。末尾式が戻り値になる (案A の規則)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub trailing: Option<Box<Expr>>,
}

/// 関数/グラフのパラメータ。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub span: Span,
    pub attrs: Vec<Attr>,
    pub name: String,
    pub name_span: Span,
    pub ty: TypeExpr,
    pub default: Option<Expr>,
}

/// トップレベル宣言の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeclKind {
    Graph,
    Fn,
}

/// `graph` / `fn` 宣言。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decl {
    pub span: Span,
    pub public: bool,
    pub kind: DeclKind,
    pub attrs: Vec<Attr>,
    pub name: String,
    pub name_span: Span,
    pub params: Vec<Param>,
    pub ret_ty: Option<TypeExpr>,
    pub body: Block,
}

/// `const NAME [: Type] = const式;` (ファイルスコープの不変定数。仕様 language §4)。
/// グローバルな可変変数は持たず、共有する値はこの不変 `const` で表す。
/// 初期化式はコンパイル時定数でなければならない (型検査で CCP0314)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConstDecl {
    pub span: Span,
    pub public: bool,
    pub attrs: Vec<Attr>,
    pub name: String,
    pub name_span: Span,
    pub ty: Option<TypeExpr>,
    pub value: Expr,
}

/// `use a.b.c as alias`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UseDecl {
    pub span: Span,
    pub attrs: Vec<Attr>,
    pub path: Vec<String>,
    pub alias: Option<String>,
    pub alias_span: Option<Span>,
}

/// `enum Name { A, B, ... }` (名前付き列挙型。issue #49)。
/// バリアントは文字列値として扱い、`Name.Variant` で参照する。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnumDecl {
    pub span: Span,
    pub public: bool,
    pub attrs: Vec<Attr>,
    pub name: String,
    pub name_span: Span,
    /// (バリアント名, Span) (宣言順)。
    pub variants: Vec<(String, Span)>,
}

/// トップレベル項目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Item {
    Use(UseDecl),
    Decl(Decl),
    Const(ConstDecl),
    Enum(EnumDecl),
}

impl Item {
    pub fn span(&self) -> Span {
        match self {
            Item::Use(u) => u.span,
            Item::Decl(d) => d.span,
            Item::Const(c) => c.span,
            Item::Enum(e) => e.span,
        }
    }
}

/// ファイル全体 (AST ルート)。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub items: Vec<Item>,
}

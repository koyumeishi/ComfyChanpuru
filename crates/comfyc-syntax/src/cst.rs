//! lossless CST (rowan) ビルダ。
//!
//! 字句解析結果 (有意トークン) の合間に原文の空白・コメントを trivia として
//! 挿入し、構文木全体で原文を再現可能にする (`text == source`)。
//! AST への低下は `parser` モジュールが行う。診断コード体系は
//! `docs/en/reference/language.md` §9 に従う。

use crate::ast::{Diagnostic, Span};
use crate::lexer::{lex, Token, TokenKind};

/// CST のノード/トークン種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
pub enum SyntaxKind {
    // trivia
    Whitespace,
    Comment,
    // トークン (lexer と対応)
    Ident,
    Int,
    Float,
    Str,
    FStr,
    Bool,
    Pub,
    Use,
    As,
    Graph,
    Fn,
    Let,
    For,
    In,
    If,
    Else,
    Const,
    Mut,
    Enum,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    Semi,
    Dot,
    Eq,
    EqEq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Arrow,
    DotDot,
    DotDotEq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    AndAnd,
    OrOr,
    PipeGt,
    At,
    Hash,
    // ノード
    File,
    UseDecl,
    Decl,
    Params,
    Param,
    Type,
    Block,
    Stmt,
    BinExpr,
    UnaryExpr,
    RangeExpr,
    FieldExpr,
    CallExpr,
    ListExpr,
    RecordExpr,
    ParenExpr,
    TupleExpr,
    IndexExpr,
    ArgList,
    Arg,
    Attr,
    ConstDecl,
    EnumDecl,
    IfExpr,
}

impl SyntaxKind {
    pub fn is_trivia(self) -> bool {
        matches!(self, SyntaxKind::Whitespace | SyntaxKind::Comment)
    }

    /// 名前として使えるトークンか (キーワード含む)。
    pub fn is_name(self) -> bool {
        matches!(
            self,
            SyntaxKind::Ident
                | SyntaxKind::Pub
                | SyntaxKind::Use
                | SyntaxKind::As
                | SyntaxKind::Graph
                | SyntaxKind::Fn
                | SyntaxKind::Let
                | SyntaxKind::For
                | SyntaxKind::In
                | SyntaxKind::If
                | SyntaxKind::Else
                | SyntaxKind::Const
                | SyntaxKind::Mut
                | SyntaxKind::Enum
        )
    }
}

impl From<TokenKind> for SyntaxKind {
    fn from(k: TokenKind) -> Self {
        match k {
            TokenKind::Ident => SyntaxKind::Ident,
            TokenKind::Int => SyntaxKind::Int,
            TokenKind::Float => SyntaxKind::Float,
            TokenKind::Str => SyntaxKind::Str,
            TokenKind::FStr => SyntaxKind::FStr,
            TokenKind::Bool => SyntaxKind::Bool,
            TokenKind::Pub => SyntaxKind::Pub,
            TokenKind::Use => SyntaxKind::Use,
            TokenKind::As => SyntaxKind::As,
            TokenKind::Graph => SyntaxKind::Graph,
            TokenKind::Fn => SyntaxKind::Fn,
            TokenKind::Let => SyntaxKind::Let,
            TokenKind::For => SyntaxKind::For,
            TokenKind::In => SyntaxKind::In,
            TokenKind::If => SyntaxKind::If,
            TokenKind::Else => SyntaxKind::Else,
            TokenKind::Const => SyntaxKind::Const,
            TokenKind::Mut => SyntaxKind::Mut,
            TokenKind::Enum => SyntaxKind::Enum,
            TokenKind::LParen => SyntaxKind::LParen,
            TokenKind::RParen => SyntaxKind::RParen,
            TokenKind::LBrace => SyntaxKind::LBrace,
            TokenKind::RBrace => SyntaxKind::RBrace,
            TokenKind::LBracket => SyntaxKind::LBracket,
            TokenKind::RBracket => SyntaxKind::RBracket,
            TokenKind::Comma => SyntaxKind::Comma,
            TokenKind::Colon => SyntaxKind::Colon,
            TokenKind::Semi => SyntaxKind::Semi,
            TokenKind::Dot => SyntaxKind::Dot,
            TokenKind::Eq => SyntaxKind::Eq,
            TokenKind::EqEq => SyntaxKind::EqEq,
            TokenKind::NotEq => SyntaxKind::NotEq,
            TokenKind::Lt => SyntaxKind::Lt,
            TokenKind::LtEq => SyntaxKind::LtEq,
            TokenKind::Gt => SyntaxKind::Gt,
            TokenKind::GtEq => SyntaxKind::GtEq,
            TokenKind::Arrow => SyntaxKind::Arrow,
            TokenKind::DotDot => SyntaxKind::DotDot,
            TokenKind::DotDotEq => SyntaxKind::DotDotEq,
            TokenKind::Plus => SyntaxKind::Plus,
            TokenKind::Minus => SyntaxKind::Minus,
            TokenKind::Star => SyntaxKind::Star,
            TokenKind::Slash => SyntaxKind::Slash,
            TokenKind::Percent => SyntaxKind::Percent,
            TokenKind::Bang => SyntaxKind::Bang,
            TokenKind::AndAnd => SyntaxKind::AndAnd,
            TokenKind::OrOr => SyntaxKind::OrOr,
            TokenKind::PipeGt => SyntaxKind::PipeGt,
            TokenKind::At => SyntaxKind::At,
            TokenKind::Hash => SyntaxKind::Hash,
            // EOF は CST に含めない (interleave 側で除外する)
            TokenKind::Eof => SyntaxKind::Whitespace,
        }
    }
}

/// rowan 言語型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CstLanguage;

impl rowan::Language for CstLanguage {
    type Kind = SyntaxKind;

    fn kind_from_raw(raw: rowan::SyntaxKind) -> Self::Kind {
        // SAFETY: SyntaxKind は #[repr(u16)] で、raw は kind_to_raw 経由でのみ
        // 生成されるため範囲内の値に限られる。
        unsafe { std::mem::transmute::<u16, SyntaxKind>(raw.0) }
    }

    fn kind_to_raw(kind: Self::Kind) -> rowan::SyntaxKind {
        rowan::SyntaxKind(kind as u16)
    }
}

/// rowan の生の SyntaxKind へ変換する。
fn raw_kind(kind: SyntaxKind) -> rowan::SyntaxKind {
    rowan::SyntaxKind(kind as u16)
}

pub type SyntaxNode = rowan::SyntaxNode<CstLanguage>;
pub type SyntaxToken = rowan::SyntaxToken<CstLanguage>;

#[derive(Debug, Clone)]
struct Leaf {
    kind: SyntaxKind,
    text: String,
    start: usize,
}

impl Leaf {
    fn span(&self) -> Span {
        Span::new(self.start, self.start + self.text.len())
    }
}

/// 式のネスト深さの上限。再帰下降パーサ (+ 以降の型検査・低下) が
/// スタックオーバーフローでプロセスごと落ちるのを防ぐため、CST 構築前に
/// トークンを走査して深さを概算する。超過時は CCP0109。
pub const MAX_EXPR_DEPTH: usize = 256;

fn nesting_violation(tokens: &[Token]) -> Option<Span> {
    let mut bracket = 0usize;
    let mut unary = 0usize;
    // 二項/後置演算子の連続チェーン長 (左深な CST を作る)。
    // 文 (`;`) と引数・要素の区切り (`,`) でリセットする。
    let mut chain = 0usize;
    // `else if` ラダーの長さ。括弧深さは腕ごとに釣り合うため別に数える。
    // 関数・グラフ本体レベルの文境界 (`;` が括弧深さ 1 以下で出現) でリセット。
    let mut else_if_chain = 0usize;
    let mut prev_kind: Option<TokenKind> = None;
    for (idx, tok) in tokens.iter().enumerate() {
        // `else if` ペアを数える (2-pass レビュー M1: ラダーは括弧では検出不能)。
        if tok.kind == TokenKind::Else
            && matches!(tokens.get(idx + 1).map(|t| t.kind), Some(TokenKind::If))
        {
            else_if_chain += 1;
            if else_if_chain > MAX_EXPR_DEPTH {
                return Some(tok.span);
            }
        }
        if tok.kind == TokenKind::Semi && bracket <= 1 {
            else_if_chain = 0;
        }
        // 後置チェーン (`a[0][0]...` / `f()()()...`): オペランドの直後の
        // `[` / `(` をチェーンとして数える (括弧深さは最大1しか増えない)。
        let prev_is_operand_end = matches!(
            prev_kind,
            Some(
                TokenKind::Ident
                    | TokenKind::Int
                    | TokenKind::Float
                    | TokenKind::Str
                    | TokenKind::FStr
                    | TokenKind::Bool
                    | TokenKind::RParen
                    | TokenKind::RBracket
                    | TokenKind::RBrace
            )
        );
        if prev_is_operand_end && matches!(tok.kind, TokenKind::LBracket | TokenKind::LParen) {
            chain += 1;
            if chain > MAX_EXPR_DEPTH {
                return Some(tok.span);
            }
        }
        prev_kind = Some(tok.kind);
        match tok.kind {
            TokenKind::LParen | TokenKind::LBrace | TokenKind::LBracket => {
                bracket += 1;
                if bracket > MAX_EXPR_DEPTH {
                    return Some(tok.span);
                }
            }
            TokenKind::RParen | TokenKind::RBrace | TokenKind::RBracket => {
                bracket = bracket.saturating_sub(1);
            }
            _ => {}
        }
        if matches!(tok.kind, TokenKind::Bang | TokenKind::Minus) {
            unary += 1;
            if unary > MAX_EXPR_DEPTH {
                return Some(tok.span);
            }
        } else {
            unary = 0;
        }
        match tok.kind {
            TokenKind::Semi | TokenKind::Comma => chain = 0,
            TokenKind::Plus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::Percent
            | TokenKind::AndAnd
            | TokenKind::OrOr
            | TokenKind::EqEq
            | TokenKind::NotEq
            | TokenKind::Lt
            | TokenKind::LtEq
            | TokenKind::Gt
            | TokenKind::GtEq
            | TokenKind::DotDot
            | TokenKind::DotDotEq
            | TokenKind::Dot => {
                chain += 1;
                if chain > MAX_EXPR_DEPTH {
                    return Some(tok.span);
                }
            }
            // `1 - 2 - 3` の Minus は二項演算子としても数える (上記の
            // 単項カウントとは別に、チェーン側でも数える)。
            TokenKind::Minus => {
                chain += 1;
                if chain > MAX_EXPR_DEPTH {
                    return Some(tok.span);
                }
            }
            _ => {}
        }
    }
    None
}

/// ソースを lossless CST としてパースする。
/// 字句診断と構文診断を合わせて位置順で返す。
pub fn parse_cst(source: &str) -> (rowan::GreenNode, Vec<Diagnostic>) {
    let (tokens, mut diags) = lex(source);
    // 深さ超過時は再帰するビルダを走らせず、空の File 木 + 診断を返す
    // (この異常系に限って lossless 性は崩れる)。
    if let Some(span) = nesting_violation(&tokens) {
        diags.push(Diagnostic::error(
            "CCP0109",
            span,
            format!(
                "expression structure is nested too deeply (over {MAX_EXPR_DEPTH} levels); \
                 split it into smaller expressions with `let` bindings"
            ),
        ));
        let mut gb = rowan::GreenNodeBuilder::<'static>::new();
        gb.start_node(raw_kind(SyntaxKind::File));
        gb.finish_node();
        let green = gb.finish();
        diags.sort_by_key(|d| (d.span.start, d.code.clone()));
        return (green, diags);
    }
    let leaves = interleave(source, &tokens);
    let mut builder = Builder {
        leaves,
        pos: 0,
        green: rowan::GreenNodeBuilder::new(),
        diags: Vec::new(),
        source_len: source.len(),
    };
    builder.file();
    let green = builder.green.finish();
    diags.extend(builder.diags);
    diags.sort_by_key(|d| (d.span.start, d.code.clone()));
    (green, diags)
}

/// ソース中の 1 件のコメント (`//` / `///`、改行は含まない)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentSpan {
    /// バイトオフセット (開始)。
    pub start: usize,
    /// バイトオフセット (終了、改行の手前)。
    pub end: usize,
    /// コメント本文 (行末空白と `\r` を除いた `//...` の原文)。
    pub text: String,
}

/// ソース中の全コメントを出現順に返す (整形器のコメント保持用)。
/// 字句解析がコメントを捨てるため、lossless CST の trivia から拾う。
pub fn extract_comments(source: &str) -> Vec<CommentSpan> {
    let (green, _) = parse_cst(source);
    let root = SyntaxNode::new_root(green);
    let mut out = Vec::new();
    for el in root.descendants_with_tokens() {
        if let rowan::NodeOrToken::Token(tok) = el {
            if tok.kind() == SyntaxKind::Comment {
                let range = tok.text_range();
                let text = tok
                    .text()
                    .trim_end()
                    .trim_end_matches('\r')
                    .trim_end()
                    .to_owned();
                out.push(CommentSpan {
                    start: u32::from(range.start()) as usize,
                    end: u32::from(range.end()) as usize,
                    text,
                });
            }
        }
    }
    out
}

/// ソース中の raw string トークン (`r"..."` / `r#"..."#`) を
/// (開始バイトオフセット, トークン全文) の組で出現順に返す。
/// 整形器が raw string を原文のまま維持するための参照に使う
/// (raw string は字句解析で 1 トークンになり、改行もその中に含まれる)。
pub fn extract_raw_strings(source: &str) -> Vec<(usize, String)> {
    let (green, _) = parse_cst(source);
    let root = SyntaxNode::new_root(green);
    let mut out = Vec::new();
    for el in root.descendants_with_tokens() {
        if let rowan::NodeOrToken::Token(tok) = el {
            if tok.kind() == SyntaxKind::Str && tok.text().starts_with('r') {
                let range = tok.text_range();
                out.push((u32::from(range.start()) as usize, tok.text().to_owned()));
            }
        }
    }
    out
}

fn interleave(source: &str, tokens: &[Token]) -> Vec<Leaf> {
    let mut leaves: Vec<Leaf> = Vec::new();
    let mut prev_end = 0usize;
    for tok in tokens {
        if tok.kind == TokenKind::Eof {
            break;
        }
        push_trivia(&mut leaves, &source[prev_end..tok.span.start], prev_end);
        leaves.push(Leaf {
            kind: tok.kind.into(),
            text: source[tok.span.start..tok.span.end].to_owned(),
            start: tok.span.start,
        });
        prev_end = tok.span.end;
    }
    push_trivia(&mut leaves, &source[prev_end..], prev_end);
    leaves
}

fn push_trivia(leaves: &mut Vec<Leaf>, gap: &str, base: usize) {
    let mut i = 0;
    while i < gap.len() {
        if gap[i..].starts_with("//") {
            let end = gap[i..].find('\n').map(|p| i + p).unwrap_or(gap.len());
            leaves.push(Leaf {
                kind: SyntaxKind::Comment,
                text: gap[i..end].to_owned(),
                start: base + i,
            });
            i = end;
        } else {
            // 空白 (BOM を含む) を文字単位で進める。バイト単位で進めると
            // マルチバイト文字の途中で切って panic する。
            let mut j = i;
            while j < gap.len() {
                let ch = gap[j..].chars().next().unwrap();
                if matches!(ch, ' ' | '\t' | '\r' | '\n' | '\u{feff}') {
                    j += ch.len_utf8();
                } else {
                    break;
                }
            }
            // 最初の1文字は必ず消費する (空白でない文字が来ても進めるため)
            if j == i {
                j = i + gap[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            }
            leaves.push(Leaf {
                kind: SyntaxKind::Whitespace,
                text: gap[i..j].to_owned(),
                start: base + i,
            });
            i = j;
        }
    }
}

/// 文のパース結果がブロック側に要求する終端 (grammar §5)。
enum StmtOutcome {
    /// 末尾式として Block 直子になった (終端なし)。
    Trailing,
    /// `;` が必須 (let 文・式文・裸束縛)。
    NeedsSemi,
    /// `}` で終わるブロック文 (for / if)。`;` は取らない。
    NoSemi,
}

struct Builder {
    leaves: Vec<Leaf>,
    pos: usize,
    green: rowan::GreenNodeBuilder<'static>,
    diags: Vec<Diagnostic>,
    source_len: usize,
}

impl Builder {
    // ---- トークン操作 ----

    fn sig_leaf(&self, nth: usize) -> Option<&Leaf> {
        let mut seen = 0;
        for leaf in self.leaves.iter().skip(self.pos) {
            if leaf.kind.is_trivia() {
                continue;
            }
            if seen == nth {
                return Some(leaf);
            }
            seen += 1;
        }
        None
    }

    fn at(&self, kind: SyntaxKind) -> bool {
        self.sig_leaf(0).is_some_and(|l| l.kind == kind)
    }

    fn at_name(&self) -> bool {
        self.sig_leaf(0).is_some_and(|l| l.kind.is_name())
    }

    fn at_eof(&self) -> bool {
        self.sig_leaf(0).is_none()
    }

    fn cur_span(&self) -> Span {
        self.sig_leaf(0)
            .map(|l| l.span())
            .unwrap_or(Span::new(self.source_len, self.source_len))
    }

    fn emit_trivia(&mut self) {
        while self.pos < self.leaves.len() && self.leaves[self.pos].kind.is_trivia() {
            let leaf = self.leaves[self.pos].clone();
            self.green.token(raw_kind(leaf.kind), &leaf.text);
            self.pos += 1;
        }
    }

    fn bump(&mut self) -> SyntaxKind {
        self.emit_trivia();
        if self.pos < self.leaves.len() {
            let leaf = self.leaves[self.pos].clone();
            self.green.token(raw_kind(leaf.kind), &leaf.text);
            self.pos += 1;
            leaf.kind
        } else {
            SyntaxKind::Whitespace
        }
    }

    fn eat(&mut self, kind: SyntaxKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: SyntaxKind) -> bool {
        if self.eat(kind) {
            return true;
        }
        let code = if matches!(
            kind,
            SyntaxKind::RParen | SyntaxKind::RBrace | SyntaxKind::RBracket
        ) {
            "CCP0102"
        } else {
            "CCP0101"
        };
        self.err(code, self.cur_span(), format!("expected {kind:?}"));
        false
    }

    fn err(&mut self, code: &str, span: Span, message: impl Into<String>) {
        self.diags.push(Diagnostic::error(code, span, message));
    }

    fn start(&mut self, kind: SyntaxKind) {
        self.green.start_node(raw_kind(kind));
    }

    fn finish(&mut self) {
        self.green.finish_node();
    }

    fn sync_to_comma_or_rparen(&mut self) {
        while !self.at_eof() && !self.at(SyntaxKind::Comma) && !self.at(SyntaxKind::RParen) {
            self.bump();
        }
    }

    // ---- 構文 (構造のみ。意味解釈は AST 低下側) ----

    /// 属性の列の後に `const` が続くか (属性付き `const` を decl と誤認しないため)。
    fn attrs_then_const(&self) -> bool {
        self.attrs_then_kw(SyntaxKind::Const)
    }

    /// 属性列 (任意で `pub` を挟む) の後にキーワード `target` が続くか。
    fn attrs_then_kw(&self, target: SyntaxKind) -> bool {
        let mut n = 0usize;
        while self.sig_leaf(n).is_some_and(|l| l.kind == SyntaxKind::At) {
            n += 2; // `@` と名前
            if self
                .sig_leaf(n)
                .is_some_and(|l| l.kind == SyntaxKind::LParen)
            {
                let mut depth = 0usize;
                while let Some(leaf) = self.sig_leaf(n) {
                    n += 1;
                    match leaf.kind {
                        SyntaxKind::LParen => depth += 1,
                        SyntaxKind::RParen => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        // 属性の後に `pub const` の形も受ける
        if self.sig_leaf(n).is_some_and(|l| l.kind == SyntaxKind::Pub) {
            n += 1;
        }
        self.sig_leaf(n).is_some_and(|l| l.kind == target)
    }

    /// 属性の列の後に `use` が続くか (属性付き `use` を decl と誤認しないため)。
    fn attrs_then_use(&self) -> bool {
        let mut n = 0usize;
        while self.sig_leaf(n).is_some_and(|l| l.kind == SyntaxKind::At) {
            n += 2; // `@` と名前
            if self
                .sig_leaf(n)
                .is_some_and(|l| l.kind == SyntaxKind::LParen)
            {
                let mut depth = 0usize;
                while let Some(leaf) = self.sig_leaf(n) {
                    n += 1;
                    match leaf.kind {
                        SyntaxKind::LParen => depth += 1,
                        SyntaxKind::RParen => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        self.sig_leaf(n).is_some_and(|l| l.kind == SyntaxKind::Use)
    }

    fn expect_semi(&mut self, what: &str) {
        if !self.eat(SyntaxKind::Semi) {
            let span = self.cur_span();
            self.err("CCP0108", span, format!("expected ';' after {what}"));
        }
    }

    fn file(&mut self) {
        self.start(SyntaxKind::File);
        while !self.at_eof() {
            if self.at(SyntaxKind::Semi) {
                let span = self.cur_span();
                self.err(
                    "CCP0108",
                    span,
                    "unexpected ';' (empty statements do not exist)",
                );
                self.bump();
                continue;
            }
            let before = self.pos;
            if self.at(SyntaxKind::Use) || self.attrs_then_use() {
                self.use_decl();
            } else if self.at(SyntaxKind::Const)
                || (self.at(SyntaxKind::Pub)
                    && self
                        .sig_leaf(1)
                        .is_some_and(|l| l.kind == SyntaxKind::Const))
                || self.attrs_then_const()
            {
                self.const_decl();
            } else if self.at(SyntaxKind::Enum)
                || (self.at(SyntaxKind::Pub)
                    && self.sig_leaf(1).is_some_and(|l| l.kind == SyntaxKind::Enum))
                || self.attrs_then_kw(SyntaxKind::Enum)
            {
                self.enum_decl();
            } else if self.at(SyntaxKind::Pub)
                || self.at(SyntaxKind::Graph)
                || self.at(SyntaxKind::Fn)
                || self.at(SyntaxKind::At)
            {
                self.decl();
            } else {
                let span = self.cur_span();
                self.err("CCP0101", span, "unexpected token at top level");
                self.bump();
            }
            if self.pos == before {
                self.bump();
            }
        }
        // 末尾の trivia も含めて原文を再現する
        self.emit_trivia();
        self.finish();
    }

    fn attrs(&mut self) {
        loop {
            if self.at(SyntaxKind::At) {
                self.start(SyntaxKind::Attr);
                self.bump();
                if self.at_name() {
                    self.bump();
                } else {
                    let span = self.cur_span();
                    self.err("CCP0101", span, "expected attribute name after '@'");
                }
                if self.at(SyntaxKind::LParen) {
                    self.arg_list();
                }
                self.finish();
            } else {
                break;
            }
        }
    }

    fn use_decl(&mut self) {
        self.start(SyntaxKind::UseDecl);
        self.attrs();
        self.bump(); // use
        if self.at(SyntaxKind::Ident) {
            self.bump();
            while self.at(SyntaxKind::Dot) {
                self.bump();
                if self.at(SyntaxKind::Ident) {
                    self.bump();
                } else {
                    let span = self.cur_span();
                    self.err("CCP0101", span, "expected identifier in use path");
                    break;
                }
            }
        } else {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected module path after 'use'");
            self.finish();
            return;
        }
        if self.eat(SyntaxKind::As) {
            if self.at(SyntaxKind::Ident) {
                self.bump();
            } else {
                let span = self.cur_span();
                self.err("CCP0101", span, "expected alias after 'as'");
            }
        }
        self.expect_semi("use declaration");
        self.finish();
    }

    fn const_decl(&mut self) {
        self.start(SyntaxKind::ConstDecl);
        self.attrs();
        self.eat(SyntaxKind::Pub);
        self.bump(); // const
        if self.at(SyntaxKind::Ident) {
            self.bump();
        } else {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected constant name after 'const'");
            self.finish();
            return;
        }
        if self.eat(SyntaxKind::Colon) {
            self.type_node();
        }
        if !self.eat(SyntaxKind::Eq) {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected '=' in const declaration");
            self.finish();
            return;
        }
        self.expr(0);
        self.expect_semi("const declaration");
        self.finish();
    }

    fn enum_decl(&mut self) {
        self.start(SyntaxKind::EnumDecl);
        self.attrs();
        self.eat(SyntaxKind::Pub);
        self.bump(); // enum
        if self.at(SyntaxKind::Ident) {
            self.bump();
        } else {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected enum name after 'enum'");
            self.finish();
            return;
        }
        if !self.eat(SyntaxKind::LBrace) {
            let span = self.cur_span();
            self.err("CCP0102", span, "missing '{' in enum declaration");
            self.finish();
            return;
        }
        let mut variants = 0usize;
        loop {
            if self.eat(SyntaxKind::RBrace) {
                break;
            }
            if self.at_eof() {
                let span = self.cur_span();
                self.err("CCP0102", span, "missing closing '}' in enum declaration");
                break;
            }
            if self.at(SyntaxKind::Ident) {
                self.bump();
                variants += 1;
                self.eat(SyntaxKind::Comma);
            } else {
                let span = self.cur_span();
                self.err("CCP0101", span, "expected variant name in enum declaration");
                self.bump();
            }
        }
        if variants == 0 {
            let span = self.cur_span();
            self.err(
                "CCP0101",
                span,
                "enum declaration requires at least one variant",
            );
        }
        self.finish();
    }

    fn decl(&mut self) {
        self.start(SyntaxKind::Decl);
        self.attrs();
        self.eat(SyntaxKind::Pub);
        if !(self.eat(SyntaxKind::Graph) || self.eat(SyntaxKind::Fn)) {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected 'graph' or 'fn'");
            self.finish();
            return;
        }
        if self.at(SyntaxKind::Ident) {
            self.bump();
        } else {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected declaration name");
            self.finish();
            return;
        }
        if self.at(SyntaxKind::LParen) {
            self.params();
        } else {
            let _ = self.expect(SyntaxKind::LParen);
        }
        if self.eat(SyntaxKind::Arrow) {
            self.type_node();
        }
        self.block(true);
        self.finish();
    }

    fn params(&mut self) {
        self.start(SyntaxKind::Params);
        self.bump(); // (
        loop {
            if self.eat(SyntaxKind::RParen) {
                break;
            }
            if self.at_eof() {
                let span = self.cur_span();
                self.err("CCP0102", span, "missing closing ')'");
                break;
            }
            if !self.param() {
                self.sync_to_comma_or_rparen();
                if self.at_eof() {
                    let span = self.cur_span();
                    self.err("CCP0102", span, "missing closing ')'");
                    break;
                }
            }
            if self.eat(SyntaxKind::Comma) {
                continue;
            }
            if self.at(SyntaxKind::RParen) {
                continue;
            }
            if self.at_eof() {
                let span = self.cur_span();
                self.err("CCP0102", span, "missing closing ')'");
                break;
            }
            let span = self.cur_span();
            self.err("CCP0101", span, "expected ',' or ')' in parameter list");
            break;
        }
        self.finish();
    }

    fn param(&mut self) -> bool {
        self.start(SyntaxKind::Param);
        self.attrs();
        if !self.at(SyntaxKind::Ident) {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected parameter name");
            self.finish();
            return false;
        }
        self.bump();
        if !self.eat(SyntaxKind::Colon) {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected ':' after parameter name");
            self.finish();
            return false;
        }
        self.type_node();
        if self.eat(SyntaxKind::Eq) {
            self.expr(0);
        }
        self.finish();
        true
    }

    fn type_node(&mut self) {
        self.start(SyntaxKind::Type);
        match self.sig_leaf(0).map(|l| l.kind) {
            Some(SyntaxKind::LParen) => {
                self.bump();
                if !self.at(SyntaxKind::RParen) {
                    loop {
                        self.type_node();
                        if self.eat(SyntaxKind::Comma) {
                            if self.at(SyntaxKind::RParen) {
                                break;
                            }
                            continue;
                        }
                        break;
                    }
                }
                let _ = self.expect(SyntaxKind::RParen);
            }
            Some(SyntaxKind::LBrace) => {
                self.bump();
                while !self.at(SyntaxKind::RBrace) && !self.at_eof() {
                    if !self.at(SyntaxKind::Ident) {
                        let span = self.cur_span();
                        self.err("CCP0101", span, "expected field name in record type");
                        break;
                    }
                    self.bump();
                    let _ = self.expect(SyntaxKind::Colon);
                    self.type_node();
                    if !self.eat(SyntaxKind::Comma) {
                        break;
                    }
                }
                let _ = self.expect(SyntaxKind::RBrace);
            }
            _ if self.at_name() => {
                self.bump();
                // 型名は単一の識別子のみ (ドット区切り型名は v2 で廃止)。
                if self.at(SyntaxKind::Lt) {
                    let next = self.sig_leaf(1).map(|l| l.kind);
                    let len_cmp = self
                        .sig_leaf(1)
                        .is_some_and(|l| l.kind == SyntaxKind::Ident && l.text == "len")
                        && matches!(
                            self.sig_leaf(2).map(|l| l.kind),
                            Some(SyntaxKind::GtEq) | Some(SyntaxKind::LtEq)
                        );
                    if matches!(
                        next,
                        Some(
                            SyntaxKind::Int
                                | SyntaxKind::Float
                                | SyntaxKind::Minus
                                | SyntaxKind::DotDot
                                | SyntaxKind::DotDotEq
                        )
                    ) {
                        self.bump(); // <
                        self.num_lit();
                        if !(self.eat(SyntaxKind::DotDotEq) || self.eat(SyntaxKind::DotDot)) {
                            let span = self.cur_span();
                            self.err("CCP0101", span, "expected '..' or '..=' in range type");
                        }
                        self.num_lit();
                        let _ = self.expect(SyntaxKind::Gt);
                    } else if len_cmp {
                        self.bump(); // <
                        self.bump(); // len
                        if !(self.eat(SyntaxKind::GtEq) || self.eat(SyntaxKind::LtEq)) {
                            let span = self.cur_span();
                            self.err("CCP0101", span, "expected '>=' or '<=' after 'len'");
                        }
                        if self.num_lit().is_none() {
                            let span = self.cur_span();
                            self.err("CCP0101", span, "expected number after 'len' comparison");
                        }
                        let _ = self.expect(SyntaxKind::Gt);
                    } else {
                        self.bump(); // <
                        self.type_node();
                        let _ = self.expect(SyntaxKind::Gt);
                    }
                }
            }
            _ => {
                let span = self.cur_span();
                self.err("CCP0101", span, "expected a type");
                if !matches!(
                    self.sig_leaf(0).map(|l| l.kind),
                    Some(SyntaxKind::RParen | SyntaxKind::RBrace | SyntaxKind::Comma) | None
                ) {
                    self.bump();
                }
            }
        }
        self.finish();
    }

    fn num_lit(&mut self) -> Option<SyntaxKind> {
        self.eat(SyntaxKind::Minus);
        match self.sig_leaf(0).map(|l| l.kind) {
            Some(k @ (SyntaxKind::Int | SyntaxKind::Float)) => {
                self.bump();
                Some(k)
            }
            _ => None,
        }
    }

    fn block(&mut self, top: bool) {
        self.start(SyntaxKind::Block);
        if !self.eat(SyntaxKind::LBrace) {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected '{'");
            self.finish();
            return;
        }
        loop {
            if self.eat(SyntaxKind::RBrace) {
                break;
            }
            if self.at_eof() {
                let span = self.cur_span();
                self.err("CCP0102", span, "missing closing '}'");
                break;
            }
            if self.at(SyntaxKind::Semi) {
                let span = self.cur_span();
                self.err(
                    "CCP0108",
                    span,
                    "unexpected ';' (empty statements do not exist)",
                );
                self.bump();
                continue;
            }
            let before = self.pos;
            let outcome = self.stmt(top);
            if self.pos == before {
                self.bump();
            }
            match outcome {
                StmtOutcome::Trailing => {
                    if self.eat(SyntaxKind::RBrace) {
                        break;
                    }
                    if self.at_eof() {
                        let span = self.cur_span();
                        self.err("CCP0102", span, "missing closing '}'");
                        break;
                    }
                    let span = self.cur_span();
                    self.err(
                        "CCP0101",
                        span,
                        "unexpected token after trailing expression",
                    );
                    while !self.at(SyntaxKind::RBrace) && !self.at_eof() {
                        self.bump();
                    }
                    self.eat(SyntaxKind::RBrace);
                    break;
                }
                StmtOutcome::NeedsSemi => self.expect_semi("statement"),
                StmtOutcome::NoSemi => {}
            }
        }
        self.finish();
    }

    /// トークン列の先読みで `if` 構築 (条件 + 枝) の終端を探す。
    /// `start` は `if` トークンの有意トークン位置。戻り値は
    /// (else を伴うか, 構築直後の有意トークン位置)。
    /// 末尾式として置ける `if` 式 (else 付きで直後に `}`) の判定にだけ使う。
    fn scan_if_construct(&self, start: usize) -> Option<(bool, usize)> {
        fn skip_block(b: &Builder, mut i: usize) -> Option<usize> {
            // i は `{` の位置から数える
            let mut depth = 0usize;
            loop {
                match b.sig_leaf(i).map(|l| l.kind)? {
                    SyntaxKind::LBrace => depth += 1,
                    SyntaxKind::RBrace => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
        }
        if !self
            .sig_leaf(start)
            .is_some_and(|l| l.kind == SyntaxKind::If)
        {
            return None;
        }
        // 条件を読み飛ばす: 全深さ 0 の `{` が then ブロックの開始。
        let mut i = start + 1;
        let (mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize);
        loop {
            match self.sig_leaf(i).map(|l| l.kind)? {
                SyntaxKind::LParen => paren += 1,
                SyntaxKind::RParen => paren = paren.saturating_sub(1),
                SyntaxKind::LBracket => bracket += 1,
                SyntaxKind::RBracket => bracket = bracket.saturating_sub(1),
                SyntaxKind::LBrace => {
                    if paren == 0 && bracket == 0 && brace == 0 {
                        break;
                    }
                    brace += 1;
                }
                SyntaxKind::RBrace => brace = brace.checked_sub(1)?,
                _ => {}
            }
            i += 1;
        }
        let after_then = skip_block(self, i)?;
        if self
            .sig_leaf(after_then)
            .is_some_and(|l| l.kind == SyntaxKind::Else)
        {
            let j = after_then + 1;
            if self.sig_leaf(j).is_some_and(|l| l.kind == SyntaxKind::If) {
                let (_, after) = self.scan_if_construct(j)?;
                return Some((true, after));
            }
            let after_else = skip_block(self, j)?;
            return Some((true, after_else));
        }
        Some((false, after_then))
    }

    fn stmt(&mut self, top: bool) -> StmtOutcome {
        // 末尾位置の `if` 式 (else 付きで直後に `}`) は式として読む。
        // else の無い末尾の `if` は従来通り文として読む。
        let trailing_if = top
            && self.at(SyntaxKind::If)
            && self.scan_if_construct(0).is_some_and(|(has_else, after)| {
                has_else
                    && self
                        .sig_leaf(after)
                        .is_some_and(|l| l.kind == SyntaxKind::RBrace)
            });
        let bare_expr = !self.at(SyntaxKind::At)
            && !self.at(SyntaxKind::For)
            && (!self.at(SyntaxKind::If) || trailing_if)
            && !self.at(SyntaxKind::Let)
            && !(self.at(SyntaxKind::Ident)
                && self.sig_leaf(1).is_some_and(|l| l.kind == SyntaxKind::Eq));
        if bare_expr {
            let checkpoint = self.green.checkpoint();
            self.expr(0);
            if top && self.at(SyntaxKind::RBrace) {
                return StmtOutcome::Trailing;
            }
            self.green
                .start_node_at(checkpoint, raw_kind(SyntaxKind::Stmt));
            self.green.finish_node();
            return StmtOutcome::NeedsSemi;
        }

        self.start(SyntaxKind::Stmt);
        self.attrs();
        let block_like = self.at(SyntaxKind::For) || self.at(SyntaxKind::If);

        if self.at(SyntaxKind::For) {
            self.bump();
            if self.at(SyntaxKind::Ident) {
                self.bump();
            } else {
                let span = self.cur_span();
                self.err("CCP0101", span, "expected loop variable after 'for'");
            }
            let _ = self.expect(SyntaxKind::In);
            self.expr(0);
            self.block(false);
        } else if self.at(SyntaxKind::If) {
            self.bump();
            self.expr(0);
            self.block(false);
            if self.eat(SyntaxKind::Else) {
                if self.at(SyntaxKind::If) {
                    self.stmt(false);
                } else {
                    self.block(false);
                }
            }
        } else if self.at(SyntaxKind::Let) {
            self.bump();
            self.let_tail();
        } else if self.at(SyntaxKind::Ident)
            && self.sig_leaf(1).is_some_and(|l| l.kind == SyntaxKind::Eq)
        {
            self.bump(); // name
            self.bump(); // =
            self.expr(0);
        } else {
            self.expr(0);
        }
        self.finish();
        if block_like {
            StmtOutcome::NoSemi
        } else {
            StmtOutcome::NeedsSemi
        }
    }

    fn let_tail(&mut self) {
        self.eat(SyntaxKind::Mut);
        if self.at(SyntaxKind::Ident) {
            self.bump();
        } else {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected variable name after 'let'");
            return;
        }
        if self.eat(SyntaxKind::Colon) {
            self.type_node();
        }
        if !self.eat(SyntaxKind::Eq) {
            let span = self.cur_span();
            self.err("CCP0101", span, "expected '=' in let binding");
            return;
        }
        self.expr(0);
    }

    fn expr(&mut self, min_bp: u8) {
        // 後置・二項のラップはすべて式開始前の checkpoint を再利用する
        // (同じ位置への複数回の start_node_at が正しい入れ子になる)。
        let checkpoint = self.green.checkpoint();
        self.prefix();
        loop {
            if self.at(SyntaxKind::Dot) {
                self.bump();
                // フィールド名に加えて tuple/record の位置アクセス `.0` も受ける。
                if self.at_name() || self.at(SyntaxKind::Int) {
                    self.bump();
                    self.green
                        .start_node_at(checkpoint, raw_kind(SyntaxKind::FieldExpr));
                    self.green.finish_node();
                    continue;
                }
                let span = self.cur_span();
                self.err("CCP0101", span, "expected field name after '.'");
                break;
            }
            if self.at(SyntaxKind::LBracket) {
                self.bump();
                self.expr(0);
                let _ = self.expect(SyntaxKind::RBracket);
                self.green
                    .start_node_at(checkpoint, raw_kind(SyntaxKind::IndexExpr));
                self.green.finish_node();
                continue;
            }
            if self.at(SyntaxKind::LParen) {
                self.arg_list();
                self.green
                    .start_node_at(checkpoint, raw_kind(SyntaxKind::CallExpr));
                self.green.finish_node();
                continue;
            }
            if self.at(SyntaxKind::DotDot) || self.at(SyntaxKind::DotDotEq) {
                // 範囲式 `a..b` / `a..=b`: コンパイル時のリスト展開専用。
                // 型の絞り込み `int<64..=2048>` は type_node 側で処理される。
                // 優先順位は二項演算子より低く (Rust と同じく最弱):
                // `0..2 * 2` は `0..(2 * 2)`、`0..n + 1` は `0..(n + 1)`。
                // 右辺は min_bp=1 で読み、通常の二項演算をすべて取り込む。
                if 0 < min_bp {
                    break;
                }
                let inclusive = self.at(SyntaxKind::DotDotEq);
                self.bump();
                self.expr(1);
                self.green
                    .start_node_at(checkpoint, raw_kind(SyntaxKind::RangeExpr));
                let _ = inclusive;
                self.green.finish_node();
                continue;
            }
            if self.at(SyntaxKind::PipeGt) {
                // `|>` は言語に無い。診断して右辺まで消費し、次文への再解釈を防ぐ。
                let span = self.cur_span();
                self.err("CCP0101", span, "unexpected token '|>'");
                self.bump();
                self.expr(0);
                break;
            }
            let Some((_, l_bp, r_bp)) = self.sig_leaf(0).and_then(|l| binop_info(l.kind)) else {
                break;
            };
            if l_bp < min_bp {
                break;
            }
            self.bump();
            self.expr(r_bp);
            self.green
                .start_node_at(checkpoint, raw_kind(SyntaxKind::BinExpr));
            self.green.finish_node();
        }
    }

    /// `if` 式: `if` 条件 thenブロック `else` (ブロック | if式)。
    /// 枝ブロックは末尾式を持てる (ブロックの値)。`else` は必須。
    fn if_expr(&mut self) {
        self.start(SyntaxKind::IfExpr);
        self.bump(); // if
        self.expr(0); // 条件
        self.block(true); // then 枝 (末尾式可)
        if self.eat(SyntaxKind::Else) {
            if self.at(SyntaxKind::If) {
                self.expr(0); // else if 連鎖
            } else {
                self.block(true);
            }
        } else {
            let span = self.cur_span();
            self.err(
                "CCP0101",
                span,
                "if expression requires an `else` branch (write `else { ... }`, or use the statement form to discard the value)",
            );
        }
        self.finish();
    }

    fn prefix(&mut self) {
        match self.sig_leaf(0).map(|l| l.kind) {
            Some(SyntaxKind::If) => {
                self.if_expr();
            }
            Some(SyntaxKind::Minus) | Some(SyntaxKind::Bang) => {
                let checkpoint = self.green.checkpoint();
                self.bump();
                self.expr(7);
                self.green
                    .start_node_at(checkpoint, raw_kind(SyntaxKind::UnaryExpr));
                self.green.finish_node();
            }
            Some(
                SyntaxKind::Int
                | SyntaxKind::Float
                | SyntaxKind::Str
                | SyntaxKind::FStr
                | SyntaxKind::Bool
                | SyntaxKind::Ident,
            ) => {
                self.bump();
            }
            Some(SyntaxKind::LParen) => {
                // '(' expr ')' は括弧、カンマがあればタプルリテラル `(a, b)`。
                let checkpoint = self.green.checkpoint();
                self.bump();
                self.expr(0);
                if self.eat(SyntaxKind::Comma) {
                    loop {
                        if self.at(SyntaxKind::RParen) || self.at_eof() {
                            break;
                        }
                        self.expr(0);
                        if !self.eat(SyntaxKind::Comma) {
                            break;
                        }
                    }
                    let _ = self.expect(SyntaxKind::RParen);
                    self.green
                        .start_node_at(checkpoint, raw_kind(SyntaxKind::TupleExpr));
                    self.green.finish_node();
                } else {
                    let _ = self.expect(SyntaxKind::RParen);
                    self.green
                        .start_node_at(checkpoint, raw_kind(SyntaxKind::ParenExpr));
                    self.green.finish_node();
                }
            }
            Some(SyntaxKind::LBracket) => {
                self.start(SyntaxKind::ListExpr);
                self.bump();
                loop {
                    if self.eat(SyntaxKind::RBracket) {
                        break;
                    }
                    if self.at_eof() {
                        let span = self.cur_span();
                        self.err("CCP0102", span, "missing closing ']'");
                        break;
                    }
                    let before = self.pos;
                    self.expr(0);
                    if self.eat(SyntaxKind::Comma) {
                        continue;
                    }
                    if self.at(SyntaxKind::RBracket) {
                        continue;
                    }
                    if self.at_eof() {
                        let span = self.cur_span();
                        self.err("CCP0102", span, "missing closing ']'");
                        break;
                    }
                    if self.pos == before {
                        self.bump();
                    } else {
                        let span = self.cur_span();
                        self.err("CCP0101", span, "expected ',' or ']' in list literal");
                        break;
                    }
                }
                self.finish();
            }
            Some(SyntaxKind::LBrace) => {
                // レコードリテラル `{field: expr, ...}` (fn の複数戻り値など)。
                self.start(SyntaxKind::RecordExpr);
                self.bump();
                loop {
                    if self.eat(SyntaxKind::RBrace) {
                        break;
                    }
                    if self.at_eof() {
                        let span = self.cur_span();
                        self.err("CCP0102", span, "missing closing '}' in record literal");
                        break;
                    }
                    if !self.at_name() {
                        let span = self.cur_span();
                        self.err("CCP0101", span, "expected field name in record literal");
                        break;
                    }
                    self.bump();
                    if !self.eat(SyntaxKind::Colon) {
                        let span = self.cur_span();
                        self.err(
                            "CCP0101",
                            span,
                            "expected ':' after field name in record literal",
                        );
                        break;
                    }
                    self.expr(0);
                    if self.eat(SyntaxKind::Comma) {
                        continue;
                    }
                    if self.at(SyntaxKind::RBrace) {
                        continue;
                    }
                    if self.at_eof() {
                        let span = self.cur_span();
                        self.err("CCP0102", span, "missing closing '}' in record literal");
                        break;
                    }
                    let span = self.cur_span();
                    self.err("CCP0101", span, "expected ',' or '}' in record literal");
                    break;
                }
                self.finish();
            }
            _ => {
                let span = self.cur_span();
                self.err("CCP0101", span, "unexpected token");
                if !matches!(
                    self.sig_leaf(0).map(|l| l.kind),
                    Some(
                        SyntaxKind::RBrace
                            | SyntaxKind::RParen
                            | SyntaxKind::RBracket
                            | SyntaxKind::Comma
                    ) | None
                ) {
                    self.bump();
                }
            }
        }
    }

    fn arg_list(&mut self) {
        self.start(SyntaxKind::ArgList);
        self.bump(); // (
        loop {
            if self.eat(SyntaxKind::RParen) {
                break;
            }
            if self.at_eof() {
                let span = self.cur_span();
                self.err("CCP0102", span, "missing closing ')'");
                break;
            }
            self.arg();
            if self.eat(SyntaxKind::Comma) {
                continue;
            }
            if self.at(SyntaxKind::RParen) {
                continue;
            }
            if self.at_eof() {
                let span = self.cur_span();
                self.err("CCP0102", span, "missing closing ')'");
                break;
            }
            let span = self.cur_span();
            self.err("CCP0101", span, "expected ',' or ')' in argument list");
            break;
        }
        self.finish();
    }

    fn arg(&mut self) {
        self.start(SyntaxKind::Arg);
        // 名前付き引数: 名前 ("." 名前)* "=" (DYNAMICCOMBO サブ入力のドット名を含む)。
        // 先読みで `name (.name)* =` の形を確認してから取り込む (値の式は対象外)。
        if self.at_name() {
            let mut i = 1usize;
            let mut is_named = false;
            loop {
                match self.sig_leaf(i).map(|l| l.kind) {
                    Some(SyntaxKind::Eq) => {
                        is_named = true;
                        break;
                    }
                    Some(SyntaxKind::Dot)
                        if self
                            .sig_leaf(i + 1)
                            .is_some_and(|l| l.kind.is_name() || l.kind == SyntaxKind::Int) =>
                    {
                        i += 2;
                    }
                    _ => break,
                }
            }
            if is_named {
                for _ in 0..=i {
                    self.bump();
                }
            }
        }
        // 位置引数 (名前なし) は構文としては受理し、禁止判定は呼び出し先が
        // 分かる型検査層で行う (CCP0106)。math ライブラリ関数のみ位置引数可。
        self.expr(0);
        self.finish();
    }
}

fn binop_info(kind: SyntaxKind) -> Option<((), u8, u8)> {
    Some(match kind {
        SyntaxKind::OrOr => ((), 1, 2),
        SyntaxKind::AndAnd => ((), 2, 3),
        SyntaxKind::EqEq => ((), 3, 4),
        SyntaxKind::NotEq => ((), 3, 4),
        SyntaxKind::Lt => ((), 4, 5),
        SyntaxKind::LtEq => ((), 4, 5),
        SyntaxKind::Gt => ((), 4, 5),
        SyntaxKind::GtEq => ((), 4, 5),
        SyntaxKind::Plus => ((), 5, 6),
        SyntaxKind::Minus => ((), 5, 6),
        SyntaxKind::Star => ((), 6, 7),
        SyntaxKind::Slash => ((), 6, 7),
        SyntaxKind::Percent => ((), 6, 7),
        _ => return None,
    })
}

#[cfg(test)]
mod tests;

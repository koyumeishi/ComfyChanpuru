//! ComfyChanpuru 言語の構文層: 字句解析 → lossless CST (rowan) → AST。
//!
//! 仕様: `docs/design/01-language.md` §4 (案A 採用) / §5。
//! パイプライン: `lexer` (有意トークン) → `cst` (trivia 含む全量ツリー) →
//! `parser` (AST 低下)。全 AST ノードは Span を保持する。

pub mod ast;
pub mod cst;
pub mod lexer;
pub mod parser;

pub use ast::{Diagnostic, File, Severity, Span};
pub use cst::{parse_cst, SyntaxKind};

/// ソーステキストを字句解析 + CST 構築 + AST 低下し、AST と診断 (位置順) を返す。
pub fn parse_source(src: &str) -> (File, Vec<Diagnostic>) {
    let (green, mut diags) = cst::parse_cst(src);
    let root = cst::SyntaxNode::new_root(green);
    let (file, mut lower_diags) = parser::lower_file(&root);
    diags.append(&mut lower_diags);
    // 位置順にし、同一診断の二重出力を除く
    let mut seen = std::collections::HashSet::new();
    diags.retain(|d| {
        seen.insert((d.code.clone(), d.span.start, d.span.end, d.message.clone()))
    });
    diags.sort_by_key(|d| (d.span.start, d.code.clone()));
    (file, diags)
}

//! ドキュメントシンボル (アウトライン) の構築。

use comfyc_syntax::ast::*;
use tower_lsp_server::ls_types::*;

use crate::features::display::fmt_type;
use crate::features::position::range_of;
fn make_symbol(
    name: String,
    kind: SymbolKind,
    range: Range,
    selection_range: Range,
    detail: Option<String>,
    children: Option<Vec<DocumentSymbol>>,
) -> DocumentSymbol {
    DocumentSymbol {
        name,
        detail,
        kind,
        tags: None,
        #[allow(deprecated)]
        deprecated: None,
        range,
        selection_range,
        children,
    }
}

/// ドキュメントシンボル (宣言・パラメータ・let・for 変数) を階層化して返す。
pub fn document_symbols(source: &str) -> Vec<DocumentSymbol> {
    let (file, _diags) = comfyc_syntax::parse_source(source);
    let mut out = Vec::new();
    for item in &file.items {
        match item {
            Item::Use(u) => {
                let name = match &u.alias {
                    Some(a) => a.clone(),
                    None => u.path.last().cloned().unwrap_or_default(),
                };
                if name.is_empty() {
                    continue;
                }
                let (s, e) = match &u.alias_span {
                    Some(span) => (span.start, span.end),
                    None => {
                        let pos = source[..u.span.end]
                            .rfind(name.as_str())
                            .filter(|p| *p >= u.span.start)
                            .unwrap_or(u.span.start);
                        (pos, pos + name.len())
                    }
                };
                out.push(make_symbol(
                    name,
                    SymbolKind::NAMESPACE,
                    range_of(source, u.span.start, u.span.end),
                    range_of(source, s, e),
                    None,
                    None,
                ));
            }
            Item::Const(c) => {
                out.push(make_symbol(
                    c.name.clone(),
                    SymbolKind::CONSTANT,
                    range_of(source, c.span.start, c.span.end),
                    range_of(source, c.name_span.start, c.name_span.end),
                    c.ty.as_ref().map(fmt_type),
                    None,
                ));
            }
            Item::Enum(e) => {
                out.push(make_symbol(
                    e.name.clone(),
                    SymbolKind::ENUM,
                    range_of(source, e.span.start, e.span.end),
                    range_of(source, e.name_span.start, e.name_span.end),
                    Some(format!(
                        "enum ({})",
                        e.variants
                            .iter()
                            .map(|(v, _)| v.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                    if e.variants.is_empty() {
                        None
                    } else {
                        Some(
                            e.variants
                                .iter()
                                .map(|(v, s)| {
                                    make_symbol(
                                        v.clone(),
                                        SymbolKind::ENUM_MEMBER,
                                        range_of(source, s.start, s.end),
                                        range_of(source, s.start, s.end),
                                        None,
                                        None,
                                    )
                                })
                                .collect::<Vec<_>>()
                                .into(),
                        )
                    },
                ));
            }
            Item::Decl(d) => {
                let mut children = Vec::new();
                for p in &d.params {
                    children.push(make_symbol(
                        p.name.clone(),
                        SymbolKind::VARIABLE,
                        range_of(source, p.span.start, p.span.end),
                        range_of(source, p.name_span.start, p.name_span.end),
                        Some(fmt_type(&p.ty)),
                        None,
                    ));
                }
                collect_block_symbols(&d.body, source, &mut children);
                let kind = match d.kind {
                    DeclKind::Graph => SymbolKind::MODULE,
                    DeclKind::Fn => SymbolKind::FUNCTION,
                };
                out.push(make_symbol(
                    d.name.clone(),
                    kind,
                    range_of(source, d.span.start, d.span.end),
                    range_of(source, d.name_span.start, d.name_span.end),
                    None,
                    if children.is_empty() {
                        None
                    } else {
                        Some(children)
                    },
                ));
            }
        }
    }
    out
}

fn collect_block_symbols(block: &Block, source: &str, out: &mut Vec<DocumentSymbol>) {
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Let {
                name,
                name_span,
                ty,
                ..
            } => {
                out.push(make_symbol(
                    name.clone(),
                    SymbolKind::VARIABLE,
                    range_of(source, stmt.span.start, stmt.span.end),
                    range_of(source, name_span.start, name_span.end),
                    ty.as_ref().map(fmt_type),
                    None,
                ));
            }
            StmtKind::For {
                var,
                var_span,
                body,
                ..
            } => {
                let mut children = Vec::new();
                collect_block_symbols(body, source, &mut children);
                out.push(make_symbol(
                    var.clone(),
                    SymbolKind::KEY,
                    range_of(source, stmt.span.start, stmt.span.end),
                    range_of(source, var_span.start, var_span.end),
                    None,
                    if children.is_empty() {
                        None
                    } else {
                        Some(children)
                    },
                ));
            }
            StmtKind::If {
                then_block,
                else_block,
                ..
            } => {
                collect_block_symbols(then_block, source, out);
                if let Some(eb) = else_block {
                    collect_block_symbols(eb, source, out);
                }
            }
            StmtKind::Assign { .. } => {}
            StmtKind::Expr(_) => {}
        }
    }
}

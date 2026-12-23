//! 定義ジャンプ (単語から宣言位置を解決する)。

use comfyc_syntax::ast::*;

use crate::features::position::snap_offset;
use crate::features::text::word_at;
/// カーソルの単語をスコープ内の宣言へ解決する (定義ジャンプ用)。
///
/// 対象: `let` 変数、パラメータ、for ループ変数、宣言名 (graph/fn)、
/// use エイリアス。`alias.Class` 形式では基部 (alias) を解決する。
/// フラットに集めて「最も近い宣言」を返す簡易スコープ解決 (入れ子スコープで
/// 同名シャドーイングがある場合は近似になる)。
pub fn definition_at(source: &str, offset: usize) -> Option<(usize, usize)> {
    let offset = snap_offset(source, offset);
    let (word, word_start) = word_at(source, offset);
    if word.is_empty() {
        return None;
    }
    let word_end = word_start + word.len();

    let (file, _diags) = comfyc_syntax::parse_source(source);

    // 宣言名へのジャンプ (使用箇所・宣言そのもののどちらからでも)
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        if d.name == word {
            return Some((d.name_span.start, d.name_span.end));
        }
    }

    // use エイリアス
    for item in &file.items {
        let Item::Use(u) = item else { continue };
        if let Some(alias) = &u.alias {
            if alias == &word {
                if let Some(span) = &u.alias_span {
                    return Some((span.start, span.end));
                }
            }
        } else if let Some(last) = u.path.last() {
            if last == &word {
                // パス要素のスパンは保持されないため、ソースから位置を推定する
                if let Some(pos) = source[..u.span.end]
                    .rfind(last.as_str())
                    .filter(|p| *p >= u.span.start)
                {
                    return Some((pos, pos + last.len()));
                }
            }
        }
    }

    // パラメータ / let / for 変数: カーソル以前で最も前方にある宣言
    let mut best: Option<(usize, usize)> = None;
    let consider = |best: &mut Option<(usize, usize)>, span: Span| {
        if span.start < word_start {
            let better = match best {
                Some((bs, _)) => span.start > *bs,
                None => true,
            };
            if better {
                *best = Some((span.start, span.end));
            }
        }
    };
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        if !(d.span.start <= offset && offset <= d.span.end) {
            continue;
        }
        for p in &d.params {
            if p.name == word {
                consider(&mut best, p.name_span);
            }
        }
        collect_var_defs(&d.body, &word, word_start, &mut best);
    }
    let _ = word_end;
    best
}

fn collect_var_defs(block: &Block, word: &str, before: usize, best: &mut Option<(usize, usize)>) {
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Let {
                name, name_span, ..
            } if name == word => {
                if name_span.start < before {
                    let better = match best {
                        Some((bs, _)) => name_span.start > *bs,
                        None => true,
                    };
                    if better {
                        *best = Some((name_span.start, name_span.end));
                    }
                }
            }
            StmtKind::For {
                var,
                var_span,
                body,
                ..
            } => {
                if var == word && var_span.start < before {
                    let better = match best {
                        Some((bs, _)) => var_span.start > *bs,
                        None => true,
                    };
                    if better {
                        *best = Some((var_span.start, var_span.end));
                    }
                }
                collect_var_defs(body, word, before, best);
            }
            StmtKind::If {
                then_block,
                else_block,
                ..
            } => {
                collect_var_defs(then_block, word, before, best);
                if let Some(eb) = else_block {
                    collect_var_defs(eb, word, before, best);
                }
            }
            _ => {}
        }
    }
}

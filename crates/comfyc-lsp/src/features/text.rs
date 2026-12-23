//! ソース文字列を直接走査するための小さなヘルパー。

use super::position::snap_offset;

pub(crate) fn current_word(source: &str, offset: usize) -> (String, usize) {
    let offset = snap_offset(source, offset);
    let before = &source[..offset];
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '_')
        .last()
        .map(|(i, _)| i)
        .unwrap_or(offset);
    (source[start..offset].to_owned(), start)
}

/// カーソル位置の単語を前後両方に広げて返す (定義ジャンプ用)。
pub(crate) fn word_at(source: &str, offset: usize) -> (String, usize) {
    let offset = snap_offset(source, offset);
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut start = offset;
    for (i, c) in source[..offset].char_indices().rev() {
        if is_word(c) {
            start = i;
        } else {
            break;
        }
    }
    let mut end = offset;
    for (i, c) in source[offset..].char_indices() {
        if is_word(c) {
            end = offset + i + c.len_utf8();
        } else {
            break;
        }
    }
    (source[start..end].to_owned(), start)
}

fn char_before(s: &str, pos: usize) -> Option<char> {
    s[..pos.min(s.len())].chars().last()
}

fn skip_ws_back(s: &str, mut pos: usize) -> usize {
    while pos > 0 {
        let c = match char_before(s, pos) {
            Some(c) => c,
            None => break,
        };
        if !c.is_whitespace() {
            break;
        }
        pos -= c.len_utf8();
    }
    pos
}

fn is_escaped_at(s: &str, idx: usize) -> bool {
    let mut n = 0usize;
    let mut pos = idx;
    while pos > 0 && s.as_bytes()[pos - 1] == b'\\' {
        n += 1;
        pos -= 1;
    }
    n % 2 == 1
}

/// 閉じ括弧の位置から対応する開き括弧を探す (文字列リテラル内は数えない)。
fn matching_open_paren(s: &str, close_pos: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_str = false;
    let mut pos = close_pos + 1;
    while pos > 0 {
        let c = char_before(s, pos)?;
        let start = pos - c.len_utf8();
        if in_str {
            if c == '"' && !is_escaped_at(s, start) {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
        } else if c == ')' {
            depth += 1;
        } else if c == '(' {
            depth -= 1;
            if depth == 0 {
                return Some(start);
            }
        }
        pos = start;
    }
    None
}

/// テキストを後方走査して、`.` の直前の式 (チェーン) の範囲を取り出す。
/// (例: `make().` → `make()`、`n.Foo(x = 1).` → その呼び出し全体)
pub(crate) fn receiver_text_span(s: &str, dot_pos: usize) -> Option<(usize, usize)> {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut pos = dot_pos;
    loop {
        pos = skip_ws_back(s, pos);
        if pos == 0 {
            break;
        }
        let c = char_before(s, pos)?;
        let seg_start = if c == ')' {
            matching_open_paren(s, pos - 1)?
        } else if is_word(c) {
            let mut p = pos;
            while p > 0 {
                let pc = char_before(s, p)?;
                if !is_word(pc) {
                    break;
                }
                p -= pc.len_utf8();
            }
            p
        } else {
            break;
        };
        pos = seg_start;
        let p2 = skip_ws_back(s, pos);
        if p2 == 0 {
            break;
        }
        let prev = char_before(s, p2)?;
        if prev == '.' {
            pos = p2 - 1;
            continue;
        }
        // 呼び出しの callee 名 (例: `make()` の `get`) を取り込む。
        if c == ')' && is_word(prev) {
            pos = p2;
            continue;
        }
        break;
    }
    if pos < dot_pos {
        Some((pos, dot_pos))
    } else {
        None
    }
}

//! テキストのバイトオフセットと LSP 位置 (行・UTF-16 列) の変換。

use tower_lsp_server::ls_types::*;
// ---- 位置変換 ----

/// 任意のオフセットを「範囲内かつ文字境界上」へ丸める (切り捨て)。
/// Web editor のように UTF-16 単位の位置をバイトオフセットと誤って渡された場合でも
/// panic せずに済むよう、全ての公開エントリで最初に通す。
pub(crate) fn snap_offset(source: &str, offset: usize) -> usize {
    let mut end = offset.min(source.len());
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    end
}

/// バイトオフセット → LSP 位置 (行・UTF-16 列)。
pub fn position_at(source: &str, offset: usize) -> Position {
    let end = snap_offset(source, offset);
    let mut line = 0u32;
    let mut character = 0u32;
    for ch in source[..end].chars() {
        if ch == '\n' {
            line += 1;
            character = 0;
        } else {
            character += ch.len_utf16() as u32;
        }
    }
    Position { line, character }
}

/// LSP 位置 → バイトオフセット。
pub fn offset_at(source: &str, pos: Position) -> usize {
    let mut line = 0u32;
    let mut col = 0u32;
    let mut byte = source.len();
    for (idx, ch) in source.char_indices() {
        if line > pos.line || (line == pos.line && col >= pos.character) {
            byte = idx;
            return byte;
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += ch.len_utf16() as u32;
        }
        byte = idx + ch.len_utf8();
    }
    byte
}

pub(crate) fn range_of(source: &str, start: usize, end: usize) -> Range {
    Range {
        start: position_at(source, start),
        end: position_at(source, end),
    }
}

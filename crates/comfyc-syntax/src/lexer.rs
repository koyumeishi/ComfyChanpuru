//! 手書き字句解析器。
//!
//! コメント (`//`, `///`) と空白は捨てる (trivia は保持しない簡易版。
//! lossless CST 化の際に再導入する)。字句エラーは診断として返し、
//! 字句解析自体は継続する (回復)。

use crate::ast::{Diagnostic, Span};

/// トークン種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Ident,
    Int,
    Float,
    Str,
    FStr,
    Bool,
    // キーワード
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
    // 記号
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
    Eof,
}

impl TokenKind {
    /// 名前として使えるトークンか (キーワード含む)。
    /// `@bypass(if = …)` のようにキーワードを引数名に使うため。
    pub fn is_name(self) -> bool {
        matches!(
            self,
            TokenKind::Ident
                | TokenKind::Pub
                | TokenKind::Use
                | TokenKind::As
                | TokenKind::Graph
                | TokenKind::Fn
                | TokenKind::Let
                | TokenKind::For
                | TokenKind::In
                | TokenKind::If
                | TokenKind::Else
                | TokenKind::Const
                | TokenKind::Mut
                | TokenKind::Enum
        )
    }
}

/// 1 トークン。`text` は識別子・リテラルの内容 (文字列はデコード済み)。
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    pub text: String,
}

/// ソースを字句解析する。末尾に `Eof` トークンを必ず含む。
pub fn lex(src: &str) -> (Vec<Token>, Vec<Diagnostic>) {
    let mut lexer = Lexer {
        src,
        bytes: src.as_bytes(),
        pos: 0,
        tokens: Vec::new(),
        diags: Vec::new(),
    };
    lexer.run();
    (lexer.tokens, lexer.diags)
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    diags: Vec<Diagnostic>,
}

impl<'a> Lexer<'a> {
    fn run(&mut self) {
        while self.pos < self.bytes.len() {
            // BOM (U+FEFF) は空白として読み飛ばす (Windows エディタ由来のファイル対策)
            if self.bytes[self.pos..].starts_with(&[0xEF, 0xBB, 0xBF]) {
                self.pos += 3;
                continue;
            }
            let b = self.bytes[self.pos];
            match b {
                b' ' | b'\t' | b'\r' | b'\n' => {
                    self.pos += 1;
                }
                b'/' if self.peek_at(1) == Some(b'/') => self.skip_line_comment(),
                b'_' | b'a'..=b'z' | b'A'..=b'Z' => self.lex_ident_or_fstring(),
                b'0'..=b'9' => self.lex_number(),
                b'"' => {
                    let start = self.pos;
                    self.pos += 1;
                    let (text, terminated) = self.scan_string();
                    let end = self.pos;
                    if !terminated {
                        self.diag(
                            "CCP0103",
                            Span::new(start, end),
                            "unterminated string literal",
                        );
                    }
                    self.push(TokenKind::Str, start, text);
                }
                _ => self.lex_punct(),
            }
        }
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: Span::new(self.pos, self.pos),
            text: String::new(),
        });
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn push(&mut self, kind: TokenKind, start: usize, text: String) {
        let end = self.pos;
        self.tokens.push(Token {
            kind,
            span: Span::new(start, end),
            text,
        });
    }

    fn diag(&mut self, code: &str, span: Span, message: impl Into<String>) {
        self.diags
            .push(Diagnostic::error(code, span, message.into()));
    }

    fn skip_line_comment(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
            self.pos += 1;
        }
    }

    fn lex_ident_or_fstring(&mut self) {
        let start = self.pos;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'_' || b.is_ascii_alphanumeric() {
                self.pos += 1;
            } else {
                break;
            }
        }
        let text = &self.src[start..self.pos];
        // raw string: r"..." / r#"..."# / r##"..."## (複数行・引用符を含む)
        if text == "r" {
            if let Some(hashes) = self.raw_string_hashes() {
                let (content, terminated) = self.scan_raw_string(hashes);
                let end = self.pos;
                if !terminated {
                    self.diag(
                        "CCP0103",
                        Span::new(start, end),
                        "unterminated string literal",
                    );
                }
                self.push(TokenKind::Str, start, content);
                return;
            }
        }
        // f("...") 形式
        if text == "f" && self.peek_at(0) == Some(b'"') {
            self.pos += 1; // 開き引用符
            let (body, terminated) = self.scan_string();
            let end = self.pos;
            if !terminated {
                self.diag(
                    "CCP0103",
                    Span::new(start, end),
                    "unterminated string literal",
                );
            }
            self.push(TokenKind::FStr, start, body);
            return;
        }
        // self.pos は push の end として使うため、text を借りたまま push する前に所有化する
        let owned = text.to_owned();
        let kind = keyword_kind(&owned).unwrap_or(TokenKind::Ident);
        self.push(kind, start, owned);
    }

    fn lex_number(&mut self) {
        let start = self.pos;
        // 16 進整数リテラル `0x...` (seed 等の hex 表記用)。
        if self.bytes[self.pos] == b'0' && matches!(self.peek_at(1), Some(b'x') | Some(b'X')) {
            self.pos += 2;
            let digits_start = self.pos;
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b.is_ascii_hexdigit() || b == b'_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let raw = &self.src[start..self.pos];
            let raw_chars: Vec<char> = raw.chars().collect();
            let mut bad = self.pos == digits_start;
            if bad {
                self.diag(
                    "CCP0104",
                    Span::new(start, self.pos),
                    "hexadecimal literal requires at least one digit (`0x...`)",
                );
            }
            for (i, c) in raw_chars.iter().enumerate() {
                if *c == '_' {
                    let prev_ok = i > 0 && raw_chars[i - 1].is_ascii_hexdigit();
                    let next_ok = raw_chars.get(i + 1).is_some_and(|n| n.is_ascii_hexdigit());
                    if !(prev_ok && next_ok) {
                        bad = true;
                        self.diag(
                            "CCP0104",
                            Span::new(start, self.pos),
                            "invalid underscore in numeric literal (underscores must be between digits)",
                        );
                        break;
                    }
                }
            }
            let digits: String = raw[2..].chars().filter(|c| *c != '_').collect();
            let text = if bad {
                "0".to_owned()
            } else {
                match i64::from_str_radix(&digits, 16) {
                    Ok(v) => v.to_string(),
                    Err(_) => {
                        self.diag(
                            "CCP0104",
                            Span::new(start, self.pos),
                            "integer literal out of range",
                        );
                        "0".to_owned()
                    }
                }
            };
            self.push(TokenKind::Int, start, text);
            return;
        }
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_digit() || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        let mut is_float = false;
        // 小数部: '.' の次が数字のときだけ (範囲 `1..=2` と区別する)
        if self.peek_at(0) == Some(b'.') && self.peek_at(1).is_some_and(|c| c.is_ascii_digit()) {
            is_float = true;
            self.pos += 1; // '.'
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b.is_ascii_digit() || b == b'_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        // 指数部: `1e3` / `1.5e-3`。`e` の後に数字 (または符号+数字) が続くときだけ。
        if matches!(self.peek_at(0), Some(b'e') | Some(b'E')) {
            let mut p = 1;
            if matches!(self.peek_at(p), Some(b'+') | Some(b'-')) {
                p += 1;
            }
            if self.peek_at(p).is_some_and(|c| c.is_ascii_digit()) {
                is_float = true;
                self.pos += p;
                while self.pos < self.bytes.len() {
                    let b = self.bytes[self.pos];
                    if b.is_ascii_digit() || b == b'_' {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
            }
        }
        let raw = &self.src[start..self.pos];
        // `_` は数字の間だけに置ける (CCP0104)。位置は字句規則 (grammar §1.2)。
        let raw_chars: Vec<char> = raw.chars().collect();
        for (i, c) in raw_chars.iter().enumerate() {
            if *c == '_' {
                let prev_ok = i > 0 && raw_chars[i - 1].is_ascii_digit();
                let next_ok = raw_chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
                if !(prev_ok && next_ok) {
                    self.diag(
                        "CCP0104",
                        Span::new(start, self.pos),
                        "invalid underscore in numeric literal (underscores must be between digits)",
                    );
                    break;
                }
            }
        }
        let text: String = raw.chars().filter(|c| *c != '_').collect();
        let kind = if is_float {
            TokenKind::Float
        } else {
            TokenKind::Int
        };
        self.push(kind, start, text);
    }

    /// 現在位置の直後が raw string の開始 (`"`, `#"`, `##"` …) かを判定し、
    /// ハッシュの個数を返す。self.pos は識別子 `r` の直後。
    fn raw_string_hashes(&self) -> Option<usize> {
        let mut hashes = 0usize;
        while self.peek_at(hashes) == Some(b'#') {
            hashes += 1;
        }
        if self.peek_at(hashes) == Some(b'"') {
            Some(hashes)
        } else {
            None
        }
    }

    /// raw string 本体を走査する。現在位置は `r` の直後。
    /// 終端は `"` の後にハッシュが `hashes` 個続くもの。
    /// 内容はエスケープせずそのまま返す (改行可)。
    fn scan_raw_string(&mut self, hashes: usize) -> (String, bool) {
        // ハッシュ列と開き引用符を飛ばす
        self.pos += hashes + 1;
        let content_start = self.pos;
        while self.pos < self.bytes.len() {
            if self.bytes[self.pos] == b'"' {
                let closing_ok = (0..hashes).all(|i| self.peek_at(1 + i) == Some(b'#'));
                if closing_ok {
                    let content = self.src[content_start..self.pos].to_owned();
                    self.pos += 1 + hashes;
                    return (content, true);
                }
            }
            self.pos += 1;
        }
        (self.src[content_start..self.pos].to_owned(), false)
    }

    /// 開き引用符の直後から走査し、デコード済み内容と終端したかを返す。
    /// 終端したら閉じ引用符の次まで進む。改行/EOF で打ち切る。
    fn scan_string(&mut self) -> (String, bool) {
        let mut out: Vec<u8> = Vec::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            match b {
                b'"' => {
                    self.pos += 1;
                    return (finish_bytes(out), true);
                }
                b'\n' => return (finish_bytes(out), false),
                b'\\' => {
                    let esc_start = self.pos;
                    self.pos += 1;
                    match self.peek_at(0) {
                        None => return (finish_bytes(out), false),
                        Some(c) => {
                            self.pos += 1;
                            match c {
                                b'n' => out.push(b'\n'),
                                b'r' => out.push(b'\r'),
                                b't' => out.push(b'\t'),
                                b'0' => out.push(0),
                                b'\\' => out.push(b'\\'),
                                b'"' => out.push(b'"'),
                                b'\'' => out.push(b'\''),
                                b'u' => {
                                    let ch = self.scan_unicode_escape(esc_start);
                                    let mut buf = [0u8; 4];
                                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                                }
                                other => {
                                    self.diag(
                                        "CCP0103",
                                        Span::new(esc_start, self.pos),
                                        format!("invalid escape sequence \\{}", other as char),
                                    );
                                    out.push(other);
                                }
                            }
                        }
                    }
                }
                _ => {
                    out.push(b);
                    self.pos += 1;
                }
            }
        }
        (finish_bytes(out), false)
    }

    fn scan_unicode_escape(&mut self, esc_start: usize) -> char {
        // 現在位置は 'u' の直後。形式は {HEX}
        if self.peek_at(0) != Some(b'{') {
            self.diag(
                "CCP0103",
                Span::new(esc_start, self.pos),
                "invalid unicode escape",
            );
            return '\u{FFFD}';
        }
        self.pos += 1;
        let mut value: u32 = 0;
        let mut any = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'}' {
                self.pos += 1;
                break;
            }
            match (b as char).to_digit(16) {
                Some(d) => {
                    value = value.wrapping_mul(16).wrapping_add(d);
                    any = true;
                    self.pos += 1;
                }
                None => {
                    self.diag(
                        "CCP0103",
                        Span::new(esc_start, self.pos),
                        "invalid unicode escape",
                    );
                    return '\u{FFFD}';
                }
            }
        }
        if !any {
            self.diag(
                "CCP0103",
                Span::new(esc_start, self.pos),
                "invalid unicode escape",
            );
            return '\u{FFFD}';
        }
        char::from_u32(value).unwrap_or_else(|| {
            self.diag(
                "CCP0103",
                Span::new(esc_start, self.pos),
                "invalid unicode escape",
            );
            '\u{FFFD}'
        })
    }

    fn lex_punct(&mut self) {
        let start = self.pos;
        let b = self.bytes[self.pos];
        let (kind, len): (Option<TokenKind>, usize) = match b {
            b'(' => (Some(TokenKind::LParen), 1),
            b')' => (Some(TokenKind::RParen), 1),
            b'{' => (Some(TokenKind::LBrace), 1),
            b'}' => (Some(TokenKind::RBrace), 1),
            b'[' => (Some(TokenKind::LBracket), 1),
            b']' => (Some(TokenKind::RBracket), 1),
            b',' => (Some(TokenKind::Comma), 1),
            b':' => (Some(TokenKind::Colon), 1),
            b';' => (Some(TokenKind::Semi), 1),
            b'+' => (Some(TokenKind::Plus), 1),
            b'*' => (Some(TokenKind::Star), 1),
            b'/' => (Some(TokenKind::Slash), 1),
            b'%' => (Some(TokenKind::Percent), 1),
            b'@' => (Some(TokenKind::At), 1),
            b'#' => (Some(TokenKind::Hash), 1),
            b'-' => {
                if self.peek_at(1) == Some(b'>') {
                    (Some(TokenKind::Arrow), 2)
                } else {
                    (Some(TokenKind::Minus), 1)
                }
            }
            b'.' => {
                if self.peek_at(1) == Some(b'.') && self.peek_at(2) == Some(b'=') {
                    (Some(TokenKind::DotDotEq), 3)
                } else if self.peek_at(1) == Some(b'.') {
                    (Some(TokenKind::DotDot), 2)
                } else {
                    (Some(TokenKind::Dot), 1)
                }
            }
            b'=' => {
                if self.peek_at(1) == Some(b'=') {
                    (Some(TokenKind::EqEq), 2)
                } else {
                    (Some(TokenKind::Eq), 1)
                }
            }
            b'!' => {
                if self.peek_at(1) == Some(b'=') {
                    (Some(TokenKind::NotEq), 2)
                } else {
                    (Some(TokenKind::Bang), 1)
                }
            }
            b'<' => {
                if self.peek_at(1) == Some(b'=') {
                    (Some(TokenKind::LtEq), 2)
                } else {
                    (Some(TokenKind::Lt), 1)
                }
            }
            b'>' => {
                if self.peek_at(1) == Some(b'=') {
                    (Some(TokenKind::GtEq), 2)
                } else {
                    (Some(TokenKind::Gt), 1)
                }
            }
            b'&' => {
                if self.peek_at(1) == Some(b'&') {
                    (Some(TokenKind::AndAnd), 2)
                } else {
                    (None, 1)
                }
            }
            b'|' => match self.peek_at(1) {
                Some(b'>') => (Some(TokenKind::PipeGt), 2),
                Some(b'|') => (Some(TokenKind::OrOr), 2),
                _ => (None, 1),
            },
            _ => (None, 1),
        };

        match kind {
            Some(kind) => {
                self.pos += len;
                let text = self.src[start..self.pos].to_owned();
                self.push(kind, start, text);
            }
            None => {
                // 予期しない1文字 (非ASCIIを含む)。文字境界まで進める。
                let ch = self.src[self.pos..].chars().next().unwrap_or('\u{FFFD}');
                let end = self.pos + ch.len_utf8();
                self.diag(
                    "CCP0101",
                    Span::new(start, end),
                    format!("unexpected character {ch:?}"),
                );
                self.pos = end;
            }
        }
    }
}

fn finish_bytes(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

fn keyword_kind(text: &str) -> Option<TokenKind> {
    Some(match text {
        "pub" => TokenKind::Pub,
        "use" => TokenKind::Use,
        "as" => TokenKind::As,
        "graph" => TokenKind::Graph,
        "fn" => TokenKind::Fn,
        "let" => TokenKind::Let,
        "for" => TokenKind::For,
        "in" => TokenKind::In,
        "if" => TokenKind::If,
        "else" => TokenKind::Else,
        "const" => TokenKind::Const,
        "mut" => TokenKind::Mut,
        "enum" => TokenKind::Enum,
        "true" | "false" => TokenKind::Bool,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;

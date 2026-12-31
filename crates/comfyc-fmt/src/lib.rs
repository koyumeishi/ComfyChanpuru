//! `comfyc-fmt`: AST から決定的に整形する。
//!
//! コメントは保持する: lossless CST の trivia から全コメントを拾い、
//! AST ノードの span をアンカーに再挿入する。独立行のコメントは次の
//! 項目・文の行頭へ、行末コメントはその行の末尾へ寄せる。式の途中の
//! コメントやパラメータ間のコメントは、直後の文の手前へ移動する場合がある。
//! 冪等性 (`format(format(x)) == format(x)`) をテストで担保する。
//!
//! 整形規則:
//! - インデント 4 スペース、`name = value` の間隔統一、カンマ後スペース
//! - 呼び出しは 1 行 100 文字以内ならインライン、超えるなら引数ごとに改行
//! - 項目間は空行、`use` 連続は改行のみ。末尾に改行を1つ
//! - raw string リテラル (`r"..."` / `r#"..."#`) は改行・内容・ハッシュ数を
//!   含めて原文をそのまま維持する (raw string 以外は通常どおり再エスケープ)

use comfyc_syntax::ast::*;
use comfyc_syntax::cst::CommentSpan;

/// テキストを整形する。構文エラーがある場合は診断を Err で返す。
/// 戻り値は末尾改行込みの正規形 (ソースが空の場合は空文字列)。
pub fn format_source(src: &str) -> Result<String, Vec<Diagnostic>> {
    let (file, diags) = comfyc_syntax::parse_source(src);
    // `;` 欠落 (CCP0108) は回復形として AST が得られるため、
    // 整形で `;` を補える。それ以外の構文エラーは Err。
    let blocking = diags
        .iter()
        .any(|d| d.severity == Severity::Error && d.code != "CCP0107" && d.code != "CCP0108");
    if blocking {
        return Err(diags);
    }
    let mut comments = CommentCursor::new(src);
    let raws = RawStrings::new(src);
    Ok(format_file(&file, &mut comments, &raws))
}

/// コメントを出現順に保持し、整形の進行に合わせて消費するカーソル。
/// 位置は原文のバイトオフセットで、AST span と突き合わせて配置する。
struct CommentCursor {
    comments: Vec<CommentSpan>,
    pos: usize,
    source: String,
}

impl CommentCursor {
    fn new(source: &str) -> Self {
        Self {
            comments: comfyc_syntax::cst::extract_comments(source),
            pos: 0,
            source: source.to_owned(),
        }
    }

    /// `bound` 以前に未消費のコメントがあるか。
    /// AST ノードの span は先行 trivia を含むため、コメント位置がノード開始と
    /// ちょうど一致するケース (`start == bound`) も「そのノードの行頭」とみなす。
    fn has_pending_before(&self, bound: usize) -> bool {
        self.pos < self.comments.len() && self.comments[self.pos].start <= bound
    }

    /// `bound` 以前の未消費コメントを、独立行として `out` へ追記する。
    fn take_leading(&mut self, bound: usize, indent: usize, out: &mut Vec<String>) {
        while self.pos < self.comments.len() && self.comments[self.pos].start <= bound {
            out.push(format!(
                "{}{}",
                spaces(indent),
                self.comments[self.pos].text
            ));
            self.pos += 1;
        }
    }

    /// ノード終端 (`node_end`) と同じ行にある後続コメント (行末コメント) を1つ取る。
    /// ノード内部の未消費コメントはここでは取らず、後続の行頭側で拾う。
    fn take_trailing(&mut self, node_end: usize) -> Option<String> {
        let c = self.comments.get(self.pos)?;
        if c.start < node_end {
            return None;
        }
        if self.source[node_end..c.start].contains('\n') {
            return None;
        }
        self.pos += 1;
        Some(c.text.clone())
    }

    /// 行末コメントがあれば `lines` の最終行へ `  // ...` と付ける。
    fn append_trailing(&mut self, lines: &mut Vec<String>, node_end: usize) {
        if let Some(text) = self.take_trailing(node_end) {
            if let Some(last) = lines.last_mut() {
                last.push_str("  ");
                last.push_str(&text);
            }
        }
    }
}

const INDENT: usize = 4;
const MAX_LINE: usize = 100;

/// 原文中の raw string トークン (開始オフセットとトークン全文)。
/// 整形では raw string の内容を書き替えず、この原文をそのまま出力する。
struct RawStrings {
    entries: Vec<(usize, String)>,
}

impl RawStrings {
    fn new(source: &str) -> Self {
        Self {
            entries: comfyc_syntax::cst::extract_raw_strings(source),
        }
    }

    /// `span` に含まれる raw string トークンの原文。
    /// 式ノードの span は先行 trivia を含むため、一致判定は
    /// トークン開始位置の包含で行う (式の中の文字列トークンは 1 つだけ)。
    fn in_span(&self, span: &Span) -> Option<&str> {
        self.entries
            .iter()
            .find(|(start, _)| *start >= span.start && *start < span.end)
            .map(|(_, text)| text.as_str())
    }
}

fn spaces(n: usize) -> String {
    " ".repeat(n)
}

/// 項目の「有意な開始位置」。ノード span は直前の空白 trivia から始まるため、
/// コメントの行頭判定の境界には名前トークン等の位置を使う。
fn item_sig_start(item: &Item) -> usize {
    match item {
        Item::Use(u) => u.alias_span.map(|s| s.start).unwrap_or(u.span.start),
        Item::Decl(d) => d
            .attrs
            .first()
            .map(|a| a.name_span.start)
            .unwrap_or(d.name_span.start),
        Item::Const(c) => c
            .attrs
            .first()
            .map(|a| a.name_span.start)
            .unwrap_or(c.name_span.start),
        Item::Enum(e) => e
            .attrs
            .first()
            .map(|a| a.name_span.start)
            .unwrap_or(e.name_span.start),
    }
}

/// 文の「有意な開始位置」 (item_sig_start と同じ理由)。
fn stmt_sig_start(stmt: &Stmt) -> usize {
    match &stmt.kind {
        StmtKind::Let { name_span, .. } => name_span.start,
        StmtKind::Assign { name_span, .. } => name_span.start,
        StmtKind::Expr(e) => e.span.start,
        StmtKind::For { var_span, .. } => var_span.start,
        StmtKind::If { cond, .. } => cond.span.start,
    }
}

fn format_file(file: &File, comments: &mut CommentCursor, raws: &RawStrings) -> String {
    let mut out = String::new();
    let mut prev_was_use = false;
    for (i, item) in file.items.iter().enumerate() {
        // 項目より前のコメント (doc コメント含む) を項目の行頭へ
        let mut block = String::new();
        let mut leading = Vec::new();
        comments.take_leading(item_sig_start(item), 0, &mut leading);
        for line in &leading {
            block.push_str(line);
            block.push('\n');
        }
        let mut text = format_item(item, comments, raws);
        // 項目と同じ行の行末コメントは最終行の末尾へ
        if let Some(trailing) = comments.take_trailing(item.span().end) {
            text.push_str("  ");
            text.push_str(&trailing);
        }
        block.push_str(&text);
        if i > 0 {
            out.push_str(if prev_was_use && matches!(item, Item::Use(_)) {
                "\n"
            } else {
                "\n\n"
            });
        }
        out.push_str(&block);
        prev_was_use = matches!(item, Item::Use(_));
    }
    // 末尾に残ったコメント (最終項目の後ろの独立行コメント等)
    let mut tail = Vec::new();
    comments.take_leading(usize::MAX, 0, &mut tail);
    if !tail.is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&tail.join("\n"));
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

fn format_item(item: &Item, comments: &mut CommentCursor, raws: &RawStrings) -> String {
    match item {
        Item::Use(u) => {
            let mut lines = format_attrs(&u.attrs, 0, raws);
            let mut s = format!("use {}", u.path.join("."));
            if let Some(alias) = &u.alias {
                s.push_str(&format!(" as {alias}"));
            }
            s.push(';');
            lines.push(s);
            lines.join("\n")
        }
        Item::Decl(d) => format_decl(d, comments, raws),
        Item::Const(c) => {
            let mut lines = format_attrs(&c.attrs, 0, raws);
            let mut s = if c.public {
                "pub const ".to_owned()
            } else {
                "const ".to_owned()
            };
            s.push_str(&c.name);
            if let Some(t) = &c.ty {
                s.push_str(&format!(": {}", format_type(t)));
            }
            s.push_str(&format!(" = {};", fmt_expr(&c.value, 0, raws)));
            lines.push(s);
            lines.join("\n")
        }
        Item::Enum(e) => {
            let mut lines = format_attrs(&e.attrs, 0, raws);
            let mut s = if e.public {
                "pub enum ".to_owned()
            } else {
                "enum ".to_owned()
            };
            s.push_str(&e.name);
            s.push_str(" {");
            lines.push(s);
            for (variant, _) in &e.variants {
                lines.push(format!("    {variant},"));
            }
            lines.push("}".to_owned());
            lines.join("\n")
        }
    }
}

fn format_attrs(attrs: &[Attr], indent: usize, raws: &RawStrings) -> Vec<String> {
    attrs
        .iter()
        .map(|a| {
            if a.args.is_empty() {
                format!("{}@{}", spaces(indent), a.name)
            } else {
                let args: Vec<String> = a
                    .args
                    .iter()
                    .map(|arg| format_arg_inline(arg, indent, raws))
                    .collect();
                format!("{}@{}({})", spaces(indent), a.name, args.join(", "))
            }
        })
        .collect()
}

fn format_decl(d: &Decl, comments: &mut CommentCursor, raws: &RawStrings) -> String {
    let mut out = String::new();
    for line in format_attrs(&d.attrs, 0, raws) {
        out.push_str(&line);
        out.push('\n');
    }
    let kind = match d.kind {
        DeclKind::Graph => "graph",
        DeclKind::Fn => "fn",
    };
    let header_prefix = if d.public {
        format!("pub {kind} {}", d.name)
    } else {
        format!("{kind} {}", d.name)
    };
    let ret = match &d.ret_ty {
        Some(t) => format!(" -> {}", format_type(t)),
        None => String::new(),
    };
    let params_inline: Vec<String> = d.params.iter().map(|p| format_param(p, 0, raws)).collect();
    let inline_header = format!("{header_prefix}({}){ret}", params_inline.join(", "));
    if inline_header.chars().count() + 2 <= MAX_LINE {
        out.push_str(&inline_header);
    } else {
        out.push_str(&format!("{header_prefix}("));
        for p in &d.params {
            // パラメータより前のコメントは行頭へ (複数行ヘッダのときだけ位置を保てる)
            let mut pre = Vec::new();
            comments.take_leading(p.name_span.start, INDENT, &mut pre);
            for line in pre {
                out.push('\n');
                out.push_str(&line);
            }
            out.push('\n');
            out.push_str(&format_param(p, INDENT, raws));
            out.push(',');
        }
        out.push('\n');
        out.push_str(&format!("){ret}"));
    }

    if block_is_empty(&d.body) {
        if comments.has_pending_before(d.span.end) {
            // 空ブロックでもコメントだけは中身として残す
            out.push_str(" {\n");
            let mut lines = Vec::new();
            comments.take_leading(d.span.end, INDENT, &mut lines);
            for line in lines {
                out.push_str(&line);
                out.push('\n');
            }
            out.push('}');
        } else {
            out.push_str(" {}");
        }
        return out;
    }
    out.push_str(" {\n");
    for line in format_block_lines(&d.body, INDENT, d.span.end, comments, raws) {
        out.push_str(&line);
        out.push('\n');
    }
    out.push('}');
    out
}

fn block_is_empty(b: &Block) -> bool {
    b.stmts.is_empty() && b.trailing.is_none()
}

fn format_attr_inline(a: &Attr, indent: usize, raws: &RawStrings) -> String {
    if a.args.is_empty() {
        format!("@{}", a.name)
    } else {
        let args: Vec<String> = a
            .args
            .iter()
            .map(|arg| format_arg_inline(arg, indent, raws))
            .collect();
        format!("@{}({})", a.name, args.join(", "))
    }
}

fn format_param(p: &Param, indent: usize, raws: &RawStrings) -> String {
    let attrs = p
        .attrs
        .iter()
        .map(|a| format_attr_inline(a, indent, raws))
        .collect::<Vec<_>>()
        .join(" ");
    let mut s = format!(
        "{}{}",
        spaces(indent),
        if attrs.is_empty() { attrs } else { attrs + " " }
    );
    s.push_str(&format!("{}: {}", p.name, format_type(&p.ty)));
    if let Some(def) = &p.default {
        s.push_str(&format!(" = {}", fmt_expr(def, indent, raws)));
    }
    s
}

/// `block_end` はブロックを囲むノードの終端オフセット。
/// ブロック末尾のコメント (最終文の後、`}` の前) をここで拾う。
fn format_block_lines(
    block: &Block,
    indent: usize,
    block_end: usize,
    comments: &mut CommentCursor,
    raws: &RawStrings,
) -> Vec<String> {
    let mut lines = Vec::new();
    for stmt in &block.stmts {
        comments.take_leading(stmt_sig_start(stmt), indent, &mut lines);
        format_stmt(stmt, indent, comments, raws, &mut lines);
    }
    if let Some(trailing) = &block.trailing {
        comments.take_leading(trailing.span.start, indent, &mut lines);
        lines.push(format!(
            "{}{}",
            spaces(indent),
            fmt_expr(trailing, indent, raws)
        ));
        comments.append_trailing(&mut lines, trailing.span.end);
    }
    comments.take_leading(block_end, indent, &mut lines);
    lines
}

fn format_stmt(
    stmt: &Stmt,
    indent: usize,
    comments: &mut CommentCursor,
    raws: &RawStrings,
    lines: &mut Vec<String>,
) {
    for line in format_attrs(&stmt.attrs, indent, raws) {
        lines.push(line);
    }
    let pad = spaces(indent);
    match &stmt.kind {
        StmtKind::Let {
            name,
            ty,
            value,
            mutable,
            ..
        } => {
            let decl = if *mutable { "let mut" } else { "let" };
            match ty {
                Some(t) => {
                    lines.push(format!(
                        "{pad}{decl} {name}: {} = {};",
                        format_type(t),
                        fmt_expr(value, indent, raws)
                    ));
                }
                None => {
                    lines.push(format!(
                        "{pad}{decl} {name} = {};",
                        fmt_expr(value, indent, raws)
                    ));
                }
            }
        }
        StmtKind::Assign { name, value, .. } => {
            lines.push(format!("{pad}{name} = {};", fmt_expr(value, indent, raws)));
        }
        StmtKind::Expr(e) => {
            lines.push(format!("{pad}{};", fmt_expr(e, indent, raws)));
        }
        StmtKind::For {
            var, iter, body, ..
        } => {
            let header = format!("{pad}for {var} in {} {{", fmt_expr(iter, indent, raws));
            if block_is_empty(body) && !comments.has_pending_before(stmt.span.end) {
                lines.push(format!(
                    "{pad}for {var} in {} {{}}",
                    fmt_expr(iter, indent, raws)
                ));
            } else {
                lines.push(header);
                for line in format_block_lines(body, indent + INDENT, stmt.span.end, comments, raws)
                {
                    lines.push(line);
                }
                lines.push(format!("{pad}}}"));
            }
        }
        StmtKind::If {
            cond,
            then_block,
            else_block,
        } => {
            format_if(
                cond,
                then_block,
                else_block.as_ref(),
                indent,
                lines,
                "if",
                stmt.span.end,
                comments,
                raws,
            );
        }
    }
    // 文と同じ行の行末コメントは最終行の末尾へ。
    // 基準は値式の終端 (ノード span は末尾 trivia を含みうるため)。
    let sig_end = match &stmt.kind {
        StmtKind::Let { value, .. } => value.span.end,
        StmtKind::Assign { value, .. } => value.span.end,
        StmtKind::Expr(e) => e.span.end,
        _ => stmt.span.end,
    };
    comments.append_trailing(lines, sig_end);
}

/// ブロックの中身が始まるオフセット (末尾コメントの拾い境界用)。
/// 中身が無いブロックは `fallback` (囲む文の終端) を使う。
fn block_content_start(block: &Block, fallback: usize) -> usize {
    if let Some(stmt) = block.stmts.first() {
        return stmt.span.start;
    }
    if let Some(trailing) = &block.trailing {
        return trailing.span.start;
    }
    fallback
}

fn format_if(
    cond: &Expr,
    then_block: &Block,
    else_block: Option<&Block>,
    indent: usize,
    lines: &mut Vec<String>,
    keyword: &str,
    stmt_end: usize,
    comments: &mut CommentCursor,
    raws: &RawStrings,
) {
    let pad = spaces(indent);
    let cond_s = fmt_expr(cond, indent, raws);
    if block_is_empty(then_block) && else_block.is_none() && !comments.has_pending_before(stmt_end)
    {
        lines.push(format!("{pad}{keyword} {cond_s} {{}}"));
        return;
    }
    lines.push(format!("{pad}{keyword} {cond_s} {{"));
    // then ブロックの末尾コメントは else の中身より手前までを拾う
    let then_bound = match else_block {
        Some(eb) => block_content_start(eb, stmt_end),
        None => stmt_end,
    };
    for line in format_block_lines(then_block, indent + INDENT, then_bound, comments, raws) {
        lines.push(line);
    }
    match else_block {
        None => lines.push(format!("{pad}}}")),
        Some(eb) => {
            // else if 連鎖は平坦化する
            if eb.stmts.len() == 1 && eb.trailing.is_none() {
                if let StmtKind::If {
                    cond: c2,
                    then_block: t2,
                    else_block: e2,
                } = &eb.stmts[0].kind
                {
                    let mut sub = Vec::new();
                    format_if(
                        c2,
                        t2,
                        e2.as_ref(),
                        indent,
                        &mut sub,
                        "else if",
                        eb.stmts[0].span.end,
                        comments,
                        raws,
                    );
                    // sub の先頭行は "pad + else if ..." 形式。"} else if" に繋ぐ
                    let first = sub.remove(0);
                    let first = first.trim_start().to_owned();
                    lines.push(format!("{pad}}} {first}"));
                    lines.extend(sub);
                    return;
                }
            }
            if block_is_empty(eb) && !comments.has_pending_before(stmt_end) {
                lines.push(format!("{pad}}} else {{}}"));
            } else {
                lines.push(format!("{pad}}} else {{"));
                for line in format_block_lines(eb, indent + INDENT, stmt_end, comments, raws) {
                    lines.push(line);
                }
                lines.push(format!("{pad}}}"));
            }
        }
    }
}

fn format_arg_inline(arg: &Arg, indent: usize, raws: &RawStrings) -> String {
    match &arg.name {
        Some(name) => format!("{name} = {}", fmt_expr(&arg.value, indent, raws)),
        None => fmt_expr(&arg.value, indent, raws),
    }
}

/// 式中のブロックをコメントなしでレンダリングする (式内部のコメントは
/// 既存の呼び出し引数と同様に扱い、次文の手前へ寄せる)。
fn fmt_block_pure_lines(block: &Block, indent: usize, raws: &RawStrings) -> Vec<String> {
    let mut dummy = CommentCursor::new("");
    let mut lines = Vec::new();
    for stmt in &block.stmts {
        format_stmt(stmt, indent, &mut dummy, raws, &mut lines);
    }
    if let Some(trailing) = &block.trailing {
        lines.push(format!(
            "{}{}",
            spaces(indent),
            fmt_expr(trailing, indent, raws)
        ));
    }
    lines
}

/// `if` 式を複数行でレンダリングする。1 行目は呼び出し側の位置に置かれ、
/// 枝の中身は一段深く、閉じ括弧は `indent` に寄せる。
/// `else if` 連鎖は平坦化する。
fn fmt_if_expr(
    cond: &Expr,
    then_block: &Block,
    else_block: &Block,
    indent: usize,
    raws: &RawStrings,
) -> String {
    let pad = spaces(indent);
    let cond_s = fmt_expr(cond, indent, raws);
    let mut out = if block_is_empty(then_block) {
        format!("if {cond_s} {{}}")
    } else {
        let mut s = format!("if {cond_s} {{\n");
        for line in fmt_block_pure_lines(then_block, indent + INDENT, raws) {
            s.push_str(&line);
            s.push('\n');
        }
        s.push_str(&pad);
        s.push('}');
        s
    };
    // else if 連鎖 (else ブロックの末尾式が入れ子の `if` 式) は平坦化する。
    let else_if = match &else_block.trailing {
        Some(t) if else_block.stmts.is_empty() => match &t.kind {
            ExprKind::If {
                cond: c2,
                then_block: t2,
                else_block: e2,
            } => Some((c2.as_ref(), t2, e2.as_ref())),
            _ => None,
        },
        _ => None,
    };
    if let Some((c2, t2, e2)) = else_if {
        out.push_str(" else ");
        out.push_str(&fmt_if_expr(c2, t2, e2, indent, raws));
        return out;
    }
    if block_is_empty(else_block) {
        out.push_str(" else {}");
    } else {
        out.push_str(" else {\n");
        for line in fmt_block_pure_lines(else_block, indent + INDENT, raws) {
            out.push_str(&line);
            out.push('\n');
        }
        out.push_str(&pad);
        out.push('}');
    }
    out
}

fn fmt_expr(expr: &Expr, indent: usize, raws: &RawStrings) -> String {
    match &expr.kind {
        ExprKind::Int(v) => v.to_string(),
        ExprKind::Float(v) => fmt_float_literal(*v),
        // raw string は原文をそのまま維持する (改行を `\n` に潰さない)。
        ExprKind::Str(s) => match raws.in_span(&expr.span) {
            Some(verbatim) => verbatim.to_owned(),
            None => quote_string(s),
        },
        ExprKind::FString(raw) => format!("f\"{}\"", escape_fstring(raw)),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Ident(name) => name.clone(),
        ExprKind::Field { base, name, .. } => {
            format!(
                "{}.{}",
                fmt_operand(base, indent, 8, Side::Left, raws),
                name
            )
        }
        ExprKind::Call { callee, args } => {
            let callee_s = fmt_operand_top(callee, indent, raws);
            let inline_args: Vec<String> = args
                .iter()
                .map(|a| format_arg_inline(a, indent, raws))
                .collect();
            let inline = format!("{}({})", callee_s, inline_args.join(", "));
            let line_len = indent + inline.chars().count();
            if line_len <= MAX_LINE && !inline.contains('\n') {
                inline
            } else {
                let mut s = format!("{callee_s}(");
                for a in args {
                    s.push('\n');
                    s.push_str(&spaces(indent + INDENT));
                    s.push_str(&format_arg_inline(a, indent + INDENT, raws));
                    s.push(',');
                }
                s.push('\n');
                s.push_str(&spaces(indent));
                s.push(')');
                s
            }
        }
        ExprKind::List(items) => {
            let parts: Vec<String> = items.iter().map(|e| fmt_expr(e, indent, raws)).collect();
            let inline = format!("[{}]", parts.join(", "));
            if indent + inline.chars().count() <= MAX_LINE && !inline.contains('\n') {
                inline
            } else {
                // 折り返し時は要素の基準インデントを一段深くする (入れ子の折り返し位置のため)
                let mut s = "[".to_owned();
                for e in items {
                    s.push('\n');
                    s.push_str(&spaces(indent + INDENT));
                    s.push_str(&fmt_expr(e, indent + INDENT, raws));
                    s.push(',');
                }
                s.push('\n');
                s.push_str(&spaces(indent));
                s.push(']');
                s
            }
        }
        ExprKind::Record(fields) => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(name, _, value)| format!("{name}: {}", fmt_expr(value, indent, raws)))
                .collect();
            let inline = format!("{{{}}}", parts.join(", "));
            if indent + inline.chars().count() <= MAX_LINE && !inline.contains('\n') {
                inline
            } else {
                let mut s = "{".to_owned();
                for (name, _, value) in fields {
                    s.push('\n');
                    s.push_str(&spaces(indent + INDENT));
                    s.push_str(&format!(
                        "{name}: {},",
                        fmt_expr(value, indent + INDENT, raws)
                    ));
                }
                s.push('\n');
                s.push_str(&spaces(indent));
                s.push('}');
                s
            }
        }
        ExprKind::Tuple(items) => {
            let parts: Vec<String> = items.iter().map(|e| fmt_expr(e, indent, raws)).collect();
            // 1要素タプルは末尾カンマが無いと括弧に戻るため必ず付ける。
            let suffix = if items.len() == 1 { "," } else { "" };
            let inline = format!("({}{suffix})", parts.join(", "));
            if indent + inline.chars().count() <= MAX_LINE && !inline.contains('\n') {
                inline
            } else {
                let mut s = "(".to_owned();
                for e in items {
                    s.push('\n');
                    s.push_str(&spaces(indent + INDENT));
                    s.push_str(&fmt_expr(e, indent + INDENT, raws));
                    s.push(',');
                }
                s.push('\n');
                s.push_str(&spaces(indent));
                s.push(')');
                s
            }
        }
        ExprKind::Index { base, index } => {
            format!(
                "{}[{}]",
                fmt_operand(base, indent, 8, Side::Left, raws),
                fmt_expr(index, indent, raws)
            )
        }
        ExprKind::Range {
            start,
            end,
            inclusive,
        } => {
            let op = if *inclusive { "..=" } else { ".." };
            format!(
                "{} {op} {}",
                fmt_operand(start, indent, 8, Side::Left, raws),
                fmt_operand(end, indent, 8, Side::Right, raws)
            )
        }
        ExprKind::Unary { op, expr: inner } => {
            let inner_s = fmt_operand(inner, indent, 7, Side::Left, raws);
            match op {
                UnOp::Neg => format!("-{inner_s}"),
                UnOp::Not => format!("!{inner_s}"),
            }
        }
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => fmt_if_expr(cond, then_block, else_block, indent, raws),
        ExprKind::Binary { op, lhs, rhs } => {
            let prec = binop_prec(*op);
            let l = fmt_operand(lhs, indent, prec, Side::Left, raws);
            let r = fmt_operand(rhs, indent, prec, Side::Right, raws);
            format!("{l} {} {r}", binop_str(*op))
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
}

fn fmt_operand_top(expr: &Expr, indent: usize, raws: &RawStrings) -> String {
    // 呼び出し対象は原子式のはず。変則形でもそのまま出す。
    fmt_expr(expr, indent, raws)
}

fn fmt_operand(
    expr: &Expr,
    indent: usize,
    parent_prec: u8,
    side: Side,
    raws: &RawStrings,
) -> String {
    let s = fmt_expr(expr, indent, raws);
    if needs_paren(&expr.kind, parent_prec, side) {
        format!("({s})")
    } else {
        s
    }
}

fn needs_paren(kind: &ExprKind, parent_prec: u8, side: Side) -> bool {
    match kind {
        ExprKind::Binary { op, .. } => {
            let p = binop_prec(*op);
            p < parent_prec || (p == parent_prec && side == Side::Right)
        }
        // 範囲式は二項演算より弱く結合するため、被演算子位置では常に括弧が要る
        // (例: `(0..3) * 2`。括弧なしでは `0..3 * 2` = `0..(3 * 2)` と再解釈される)。
        ExprKind::Range { .. } => parent_prec >= 1,
        // `if` 式は Primary として読まれるため被演算子位置でも括弧は不要
        // (後置・二項は else ブロックの `}` の後に来る)。
        ExprKind::If { .. } => false,
        _ => false,
    }
}

fn binop_prec(op: BinOp) -> u8 {
    match op {
        BinOp::Or => 1,
        BinOp::And => 2,
        BinOp::Eq | BinOp::Ne => 3,
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 4,
        BinOp::Add | BinOp::Sub => 5,
        BinOp::Mul | BinOp::Div | BinOp::Mod => 6,
    }
}

fn binop_str(op: BinOp) -> &'static str {
    match op {
        BinOp::Or => "||",
        BinOp::And => "&&",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
    }
}

fn fmt_float_literal(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

fn quote_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn escape_fstring(raw: &str) -> String {
    // 補間 `{...}` は原文のまま保持し、引用符とバックスラッシュだけ逃がす。
    // リテラル波括弧のプレースホルダ (U+E000/U+E001) は `\u{7b}` / `\u{7d}` へ戻す。
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\u{E000}' => out.push_str("\\u{7b}"),
            '\u{E001}' => out.push_str("\\u{7d}"),
            c => out.push(c),
        }
    }
    out
}

fn format_type(te: &TypeExpr) -> String {
    match &te.kind {
        TypeKind::Name(n) => n.clone(),
        TypeKind::Generic { base, arg } => format!("{base}<{}>", format_type(arg)),
        TypeKind::Refined { base, refinement } => {
            let inner = match refinement {
                Refinement::Range {
                    min,
                    max,
                    inclusive_end,
                } => {
                    let op = if *inclusive_end { "..=" } else { ".." };
                    format!(
                        "{}{}{}",
                        min.as_ref().map(format_numlit).unwrap_or_default(),
                        op,
                        max.as_ref().map(format_numlit).unwrap_or_default()
                    )
                }
                Refinement::LenCmp { op, value } => {
                    let sym = match op {
                        CmpOp::Lt => "<",
                        CmpOp::Le => "<=",
                        CmpOp::Gt => ">",
                        CmpOp::Ge => ">=",
                        CmpOp::Eq => "==",
                        CmpOp::Ne => "!=",
                    };
                    format!("len{sym}{}", format_numlit(value))
                }
            };
            format!("{base}<{inner}>")
        }
        TypeKind::Tuple(items) => {
            let parts: Vec<String> = items.iter().map(format_type).collect();
            // 1 要素タプルは末尾カンマが無いと括弧型に化けるため、カンマを保つ。
            if parts.len() == 1 {
                format!("({},)", parts[0])
            } else {
                format!("({})", parts.join(", "))
            }
        }
        TypeKind::Record(fields) => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(n, _, t)| format!("{n}: {}", format_type(t)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn format_numlit(n: &NumLit) -> String {
    match n {
        NumLit::Int(v) => v.to_string(),
        NumLit::Float(v) => fmt_float_literal(*v),
    }
}

#[cfg(test)]
mod tests;

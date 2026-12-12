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

use comfyc_syntax::ast::*;
use comfyc_syntax::cst::CommentSpan;

/// テキストを整形する。構文エラーがある場合は診断を Err で返す。
/// 戻り値は末尾改行込みの正規形 (ソースが空の場合は空文字列)。
pub fn format_source(src: &str) -> Result<String, Vec<Diagnostic>> {
    let (file, diags) = comfyc_syntax::parse_source(src);
    // `let` 無しの束縛 (CCP0107) と `;` 欠落 (CCP0108) は回復形として AST が得られるため、
    // 整形で `let` と `;` を補える。それ以外の構文エラーは Err。
    let blocking = diags
        .iter()
        .any(|d| d.severity == Severity::Error && d.code != "CCP0107" && d.code != "CCP0108");
    if blocking {
        return Err(diags);
    }
    let mut comments = CommentCursor::new(src);
    Ok(format_file(&file, &mut comments))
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
    }
}

/// 文の「有意な開始位置」 (item_sig_start と同じ理由)。
fn stmt_sig_start(stmt: &Stmt) -> usize {
    match &stmt.kind {
        StmtKind::Let { name_span, .. } => name_span.start,
        StmtKind::Expr(e) => e.span.start,
        StmtKind::For { var_span, .. } => var_span.start,
        StmtKind::If { cond, .. } => cond.span.start,
    }
}

fn format_file(file: &File, comments: &mut CommentCursor) -> String {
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
        let mut text = format_item(item, comments);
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

fn format_item(item: &Item, comments: &mut CommentCursor) -> String {
    match item {
        Item::Use(u) => {
            let mut lines = format_attrs(&u.attrs, 0);
            let mut s = format!("use {}", u.path.join("."));
            if let Some(alias) = &u.alias {
                s.push_str(&format!(" as {alias}"));
            }
            s.push(';');
            lines.push(s);
            lines.join("\n")
        }
        Item::Decl(d) => format_decl(d, comments),
    }
}

fn format_attrs(attrs: &[Attr], indent: usize) -> Vec<String> {
    attrs
        .iter()
        .map(|a| {
            if a.args.is_empty() {
                format!("{}@{}", spaces(indent), a.name)
            } else {
                let args: Vec<String> = a
                    .args
                    .iter()
                    .map(|arg| format_arg_inline(arg, indent))
                    .collect();
                format!("{}@{}({})", spaces(indent), a.name, args.join(", "))
            }
        })
        .collect()
}

fn format_decl(d: &Decl, comments: &mut CommentCursor) -> String {
    let mut out = String::new();
    for line in format_attrs(&d.attrs, 0) {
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
    let params_inline: Vec<String> = d.params.iter().map(|p| format_param(p, 0)).collect();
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
            out.push_str(&format_param(p, INDENT));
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
    for line in format_block_lines(&d.body, INDENT, d.span.end, comments) {
        out.push_str(&line);
        out.push('\n');
    }
    out.push('}');
    out
}

fn block_is_empty(b: &Block) -> bool {
    b.stmts.is_empty() && b.trailing.is_none()
}

fn format_attr_inline(a: &Attr, indent: usize) -> String {
    if a.args.is_empty() {
        format!("@{}", a.name)
    } else {
        let args: Vec<String> = a
            .args
            .iter()
            .map(|arg| format_arg_inline(arg, indent))
            .collect();
        format!("@{}({})", a.name, args.join(", "))
    }
}

fn format_param(p: &Param, indent: usize) -> String {
    let attrs = p
        .attrs
        .iter()
        .map(|a| format_attr_inline(a, indent))
        .collect::<Vec<_>>()
        .join(" ");
    let mut s = format!(
        "{}{}",
        spaces(indent),
        if attrs.is_empty() { attrs } else { attrs + " " }
    );
    s.push_str(&format!("{}: {}", p.name, format_type(&p.ty)));
    if let Some(def) = &p.default {
        s.push_str(&format!(" = {}", fmt_expr(def, indent)));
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
) -> Vec<String> {
    let mut lines = Vec::new();
    for stmt in &block.stmts {
        comments.take_leading(stmt_sig_start(stmt), indent, &mut lines);
        format_stmt(stmt, indent, comments, &mut lines);
    }
    if let Some(trailing) = &block.trailing {
        comments.take_leading(trailing.span.start, indent, &mut lines);
        lines.push(format!("{}{}", spaces(indent), fmt_expr(trailing, indent)));
        comments.append_trailing(&mut lines, trailing.span.end);
    }
    comments.take_leading(block_end, indent, &mut lines);
    lines
}

fn format_stmt(stmt: &Stmt, indent: usize, comments: &mut CommentCursor, lines: &mut Vec<String>) {
    for line in format_attrs(&stmt.attrs, indent) {
        lines.push(line);
    }
    let pad = spaces(indent);
    match &stmt.kind {
        StmtKind::Let {
            name, ty, value, ..
        } => match ty {
            Some(t) => {
                lines.push(format!(
                    "{pad}let {name}: {} = {};",
                    format_type(t),
                    fmt_expr(value, indent)
                ));
            }
            None => {
                // 束縛には常に `let` (裸の束縛は CCP0107 の回復形としてここに来る)
                lines.push(format!("{pad}let {name} = {};", fmt_expr(value, indent)));
            }
        },
        StmtKind::Expr(e) => {
            lines.push(format!("{pad}{};", fmt_expr(e, indent)));
        }
        StmtKind::For {
            var, iter, body, ..
        } => {
            let header = format!("{pad}for {var} in {} {{", fmt_expr(iter, indent));
            if block_is_empty(body) && !comments.has_pending_before(stmt.span.end) {
                lines.push(format!("{pad}for {var} in {} {{}}", fmt_expr(iter, indent)));
            } else {
                lines.push(header);
                for line in format_block_lines(body, indent + INDENT, stmt.span.end, comments) {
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
            );
        }
    }
    // 文と同じ行の行末コメントは最終行の末尾へ。
    // 基準は値式の終端 (ノード span は末尾 trivia を含みうるため)。
    let sig_end = match &stmt.kind {
        StmtKind::Let { value, .. } => value.span.end,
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
) {
    let pad = spaces(indent);
    let cond_s = fmt_expr(cond, indent);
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
    for line in format_block_lines(then_block, indent + INDENT, then_bound, comments) {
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
                for line in format_block_lines(eb, indent + INDENT, stmt_end, comments) {
                    lines.push(line);
                }
                lines.push(format!("{pad}}}"));
            }
        }
    }
}

fn format_arg_inline(arg: &Arg, indent: usize) -> String {
    match &arg.name {
        Some(name) => format!("{name} = {}", fmt_expr(&arg.value, indent)),
        None => fmt_expr(&arg.value, indent),
    }
}

fn fmt_expr(expr: &Expr, indent: usize) -> String {
    match &expr.kind {
        ExprKind::Int(v) => v.to_string(),
        ExprKind::Float(v) => fmt_float_literal(*v),
        ExprKind::Str(s) => quote_string(s),
        ExprKind::FString(raw) => format!("f\"{}\"", escape_fstring(raw)),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Ident(name) => name.clone(),
        ExprKind::Field { base, name, .. } => {
            format!("{}.{}", fmt_operand(base, indent, 8, Side::Left), name)
        }
        ExprKind::Call { callee, args } => {
            let callee_s = fmt_operand_top(callee, indent);
            let inline_args: Vec<String> =
                args.iter().map(|a| format_arg_inline(a, indent)).collect();
            let inline = format!("{}({})", callee_s, inline_args.join(", "));
            let line_len = indent + inline.chars().count();
            if line_len <= MAX_LINE && !inline.contains('\n') {
                inline
            } else {
                let mut s = format!("{callee_s}(");
                for a in args {
                    s.push('\n');
                    s.push_str(&spaces(indent + INDENT));
                    s.push_str(&format_arg_inline(a, indent + INDENT));
                    s.push(',');
                }
                s.push('\n');
                s.push_str(&spaces(indent));
                s.push(')');
                s
            }
        }
        ExprKind::List(items) => {
            let parts: Vec<String> = items.iter().map(|e| fmt_expr(e, indent)).collect();
            let inline = format!("[{}]", parts.join(", "));
            if indent + inline.chars().count() <= MAX_LINE && !inline.contains('\n') {
                inline
            } else {
                // 折り返し時は要素の基準インデントを一段深くする (入れ子の折り返し位置のため)
                let mut s = "[".to_owned();
                for e in items {
                    s.push('\n');
                    s.push_str(&spaces(indent + INDENT));
                    s.push_str(&fmt_expr(e, indent + INDENT));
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
                .map(|(name, _, value)| format!("{name}: {}", fmt_expr(value, indent)))
                .collect();
            let inline = format!("{{{}}}", parts.join(", "));
            if indent + inline.chars().count() <= MAX_LINE && !inline.contains('\n') {
                inline
            } else {
                let mut s = "{".to_owned();
                for (name, _, value) in fields {
                    s.push('\n');
                    s.push_str(&spaces(indent + INDENT));
                    s.push_str(&format!("{name}: {},", fmt_expr(value, indent + INDENT)));
                }
                s.push('\n');
                s.push_str(&spaces(indent));
                s.push('}');
                s
            }
        }
        ExprKind::Range {
            start,
            end,
            inclusive,
        } => {
            let op = if *inclusive { "..=" } else { ".." };
            format!(
                "{} {op} {}",
                fmt_operand(start, indent, 8, Side::Left),
                fmt_operand(end, indent, 8, Side::Right)
            )
        }
        ExprKind::Unary { op, expr: inner } => {
            let inner_s = fmt_operand(inner, indent, 7, Side::Left);
            match op {
                UnOp::Neg => format!("-{inner_s}"),
                UnOp::Not => format!("!{inner_s}"),
            }
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let prec = binop_prec(*op);
            let l = fmt_operand(lhs, indent, prec, Side::Left);
            let r = fmt_operand(rhs, indent, prec, Side::Right);
            format!("{l} {} {r}", binop_str(*op))
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
}

fn fmt_operand_top(expr: &Expr, indent: usize) -> String {
    // 呼び出し対象は原子式のはず。変則形でもそのまま出す。
    fmt_expr(expr, indent)
}

fn fmt_operand(expr: &Expr, indent: usize, parent_prec: u8, side: Side) -> String {
    let s = fmt_expr(expr, indent);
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
mod tests {
    use super::*;

    fn fmt(src: &str) -> String {
        format_source(src).unwrap_or_else(|d| panic!("must format: {d:?}"))
    }

    #[test]
    fn record_literal_formats_inline() {
        let src = "pub fn pair() -> {image: IMAGE, path: str} {\n    {image: img, path: \"x.png\"}\n}\n";
        let expected = "pub fn pair() -> {image: IMAGE, path: str} {\n    {image: img, path: \"x.png\"}\n}\n";
        assert_eq!(fmt(src), expected);
        assert_eq!(fmt(expected), expected, "canonical form must be idempotent");
    }

    #[test]
    fn comments_are_preserved_in_place() {
        let src = r#"use comfy.std as n;

/// 2 パス txt2img の例
pub graph txt2img(prompt: str) -> Image {
    // checkpoint を読む
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m.safetensors");  // モデル指定
    // 空白行前のコメント
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    pos  // 末尾補足
}
"#;
        let expected = r#"use comfy.std as n;

/// 2 パス txt2img の例
pub graph txt2img(prompt: str) -> Image {
    // checkpoint を読む
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m.safetensors");  // モデル指定
    // 空白行前のコメント
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    pos  // 末尾補足
}
"#;
        assert_eq!(fmt(src), expected);
        assert_eq!(fmt(expected), expected, "canonical form must be idempotent");
    }

    #[test]
    fn comments_survive_in_all_positions() {
        let src = concat!(
            "// ファイル冒頭\n",
            "use comfy.std as n // 標準ノード\n",
            "\n",
            "pub graph g() -> Image {\n",
            "    // 最初の文の前\n",
            "    let img = n.LoadImage(image = \"x.png\")\n",
            "    for i in 0..2 {\n",
            "        // ループ内\n",
            "        let up = n.ImageScaleBy(image = img.image, upscale_method = \"nearest-exact\", scale_by = 2.0) // 拡大\n",
            "    }\n",
            "    img\n",
            "}\n",
            "// ファイル末尾のコメント\n",
        );
        let once = fmt(src);
        for c in [
            "// ファイル冒頭",
            "// 標準ノード",
            "// 最初の文の前",
            "// ループ内",
            "// 拡大",
            "// ファイル末尾のコメント",
        ] {
            assert_eq!(
                once.matches(c).count(),
                1,
                "{c} must appear once in:\n{once}"
            );
        }
        assert_eq!(fmt(&once), once, "formatting must be idempotent");
    }

    #[test]
    fn comments_in_empty_blocks_and_comment_only_files() {
        let out = fmt("pub fn f() {\n    // 何もしない\n}\n");
        assert!(out.contains("// 何もしない"), "{out}");
        assert_eq!(fmt(&out), out, "empty-block comment must be idempotent");

        let only = fmt("// コメントだけ\n// 2 行目\n");
        assert_eq!(only, "// コメントだけ\n// 2 行目\n");
    }

    #[test]
    fn param_comments_stay_with_params_in_multiline_header() {
        let src = "pub graph g(\n    // プロンプト本体\n    prompt: str,\n    negative_prompt: str = \"\",\n    width: int<64..=2048> = 512,\n    height: int<64..=2048> = 512,\n    steps: int = 20,\n) -> Image {\n    prompt\n}\n";
        let out = fmt(src);
        assert!(
            out.contains("    // プロンプト本体\n    prompt: str,"),
            "param comment must stay above its param:\n{out}"
        );
        assert_eq!(fmt(&out), out, "formatting must be idempotent");
    }

    #[test]
    fn wrapped_call_args_are_indented() {
        // 折り返した呼び出しの引数が文頭インデント+4で揃うこと (実機報告の再現)
        let src = r#"pub graph img2img(prompt: str, denoise: float = 0.6, seed: seed = random) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let img = n.LoadImage(image = "example.png");
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry, low quality", clip = ckpt.clip);
    let latent = n.VAEEncode(pixels = img.image, vae = ckpt.vae);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = 20,
        cfg = 7.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = denoise,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "img2img");
    image
}
"#;
        let out = fmt(src);
        assert!(
            out.contains("    let latent = n.KSampler(\n        model = ckpt.model,\n        positive = pos,\n"),
            "wrapped args must be indented by 8:\n{out}"
        );
        assert!(
            out.contains("        denoise = denoise,\n    );\n"),
            "closing paren back at statement indent:\n{out}"
        );
        assert_eq!(fmt(&out), out, "formatted output must be idempotent");
    }

    #[test]
    fn let_is_required_and_type_hint_is_preserved() {
        // 束縛には常に `let`。裸の束縛 (CCP0107) は整形時に `let` が補われる。
        // 型注釈は let でのみ書ける。
        let src = "pub graph g() -> int {\n    let a = 1\n    b = 2\n    let steps: int = 20\n    let a = a + b + steps\n    a\n}\n";
        let expected = r"pub graph g() -> int {
    let a = 1;
    let b = 2;
    let steps: int = 20;
    let a = a + b + steps;
    a
}
";
        assert_eq!(fmt(src), expected);
    }

    #[test]
    fn messy_input_becomes_canonical() {
        let src = "use comfy.std as n\npub graph g( a:str,b:int=3 )->Image{ckpt=n.CheckpointLoaderSimple(ckpt_name=\"x\") image=n.VAEDecode(samples=ckpt.clip,vae=ckpt.vae) image}";
        let expected = r#"use comfy.std as n;

pub graph g(a: str, b: int = 3) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "x");
    let image = n.VAEDecode(samples = ckpt.clip, vae = ckpt.vae);
    image
}
"#;
        assert_eq!(fmt(src), expected);
    }

    const SAMPLE: &str = r#"use comfy.std as n;

/// 2 パス txt2img
pub graph txt2img(
    prompt: str,
    negative: str = "",
    width: int<64..=2048> = 512,
    seed: seed = random,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = width, height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        latent_image = latent,
        seed = seed,
        steps = 20,
        cfg = 8.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    for scale in [1.5, 2.0] {
        let up = n.LatentUpscaleBy(samples = latent, scale_by = scale);
        n.SaveImage(
            images = n.VAEDecode(samples = up, vae = ckpt.vae),
            filename_prefix = f"x{scale}",
        );
    }
    @bypass(if = true)
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "hires");
    image
}
"#;

    #[test]
    fn formatting_is_idempotent_and_preserves_shape() {
        let once = fmt(SAMPLE);
        let twice = fmt(&once);
        assert_eq!(once, twice, "formatting must be idempotent");
        // 再パースも診断なし
        let (file, diags) = comfyc_syntax::parse_source(&once);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(file.items.len(), 2);
        // 構造が残っていること
        for needle in [
            "/// 2 パス txt2img\npub graph txt2img(",
            "pub graph txt2img(",
            "for scale in [1.5, 2.0] {",
            "@bypass(if = true)",
            "f\"x{scale}\"",
            "    image\n}",
        ] {
            assert!(once.contains(needle), "missing {needle:?} in:\n{once}");
        }
    }

    #[test]
    fn long_calls_wrap_one_arg_per_line() {
        let out = fmt(SAMPLE);
        // KSampler の長い呼び出しは複数行になること
        assert!(
            out.contains("model = ckpt.model,\n"),
            "args must wrap:\n{out}"
        );
        assert!(
            out.contains("sampler_name = \"euler\""),
            "args must be present:\n{out}"
        );
    }

    #[test]
    fn precedence_parens_are_preserved() {
        let src = r"pub fn f(a: int, b: int, c: int) {
    let x = (a + b) * c;
}
";
        let out = fmt(src);
        assert!(out.contains("(a + b) * c"), "parens must be kept: {out}");
        let src2 = r"pub fn f(a: int, b: int, c: int) {
    let x = a + b * c;
}
";
        let out2 = fmt(src2);
        assert!(out2.contains("a + b * c"), "no parens needed: {out2}");
        assert!(
            !out2.contains("(b * c)"),
            "redundant parens must be dropped: {out2}"
        );
    }

    #[test]
    fn range_arithmetic_roundtrips() {
        // 範囲は最弱に結合する: `0..2 * 2` は `0..(2 * 2)` のまま保たれる
        let src = r"pub graph g() -> int {
    for i in 0 .. (2 * 2) {
        let x = i;
    }
    1
}
";
        let out = fmt(src);
        assert!(
            out.contains("for i in 0 .. (2 * 2) {"),
            "range end arithmetic: {out}"
        );
        assert_eq!(fmt(&out), out, "formatted output must be idempotent");
        // 範囲自体が被演算子の場合は括弧が残る (`(0..3) * 2` は再解釈されない)
        let src2 = r"pub fn f() {
    let x = (0 .. 3) * 2;
}
";
        let out2 = fmt(src2);
        assert!(
            out2.contains("(0 .. 3) * 2"),
            "range operand parens: {out2}"
        );
        assert_eq!(fmt(&out2), out2, "formatted output must be idempotent");
    }

    #[test]
    fn math_positional_arguments_roundtrip() {
        let src = "pub graph g(width: int) -> int {\n    math.add(width, 768)\n}\n";
        let out = fmt(src);
        assert!(
            out.contains("math.add(width, 768)"),
            "positional math args: {out}"
        );
        assert_eq!(fmt(&out), out, "formatted output must be idempotent");
    }

    #[test]
    fn syntax_error_is_returned() {
        let err = format_source("pub graph g( { ");
        assert!(err.is_err());
    }
}

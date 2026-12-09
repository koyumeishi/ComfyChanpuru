//! `cfl-fmt`: AST から決定的に整形する。
//!
//! v0 の制約 (明示): コメントは保持しない (字句解析側で捨てているため)。
//! rowan lossless CST への移行時に trivia 保持版へ置換する予定。
//! 冪等性 (`format(format(x)) == format(x)`) をテストで担保する。
//!
//! 整形規則:
//! - インデント 4 スペース、`name = value` の間隔統一、カンマ後スペース
//! - 呼び出しは 1 行 100 文字以内ならインライン、超えるなら引数ごとに改行
//! - 項目間は空行、`use` 連続は改行のみ。末尾に改行を1つ

use cfl_syntax::ast::*;

/// テキストを整形する。構文エラーがある場合は診断を Err で返す。
/// 戻り値は末尾改行込みの正規形。
pub fn format_source(src: &str) -> Result<String, Vec<Diagnostic>> {
    let (file, diags) = cfl_syntax::parse_source(src);
    if diags.iter().any(|d| d.severity == Severity::Error) {
        return Err(diags);
    }
    Ok(format_file(&file))
}

/// 既に構築済みの AST を直接整形する (decompile 等の生成経路用)。
pub fn format_ast(file: &File) -> String {
    format_file(file)
}

const INDENT: usize = 4;
const MAX_LINE: usize = 100;

fn spaces(n: usize) -> String {
    " ".repeat(n)
}

fn format_file(file: &File) -> String {
    let mut out = String::new();
    let mut prev_was_use = false;
    for (i, item) in file.items.iter().enumerate() {
        if i > 0 {
            out.push_str(if prev_was_use && matches!(item, Item::Use(_)) {
                "\n"
            } else {
                "\n\n"
            });
        }
        out.push_str(&format_item(item));
        prev_was_use = matches!(item, Item::Use(_));
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

fn format_item(item: &Item) -> String {
    match item {
        Item::Use(u) => {
            let mut lines = format_attrs(&u.attrs, 0);
            let mut s = format!("use {}", u.path.join("."));
            if let Some(alias) = &u.alias {
                s.push_str(&format!(" as {alias}"));
            }
            lines.push(s);
            lines.join("\n")
        }
        Item::Decl(d) => format_decl(d),
    }
}

fn format_attrs(attrs: &[Attr], indent: usize) -> Vec<String> {
    attrs
        .iter()
        .map(|a| {
            if a.args.is_empty() {
                // `#[no_cse]` 形式も `@no_cse` に正規化する (両形式を受理するため)
                format!("{}@{}", spaces(indent), a.name)
            } else {
                let args: Vec<String> =
                    a.args.iter().map(|arg| format_arg_inline(arg, indent)).collect();
                format!("{}@{}({})", spaces(indent), a.name, args.join(", "))
            }
        })
        .collect()
}

fn format_decl(d: &Decl) -> String {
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
    let inline_header =
        format!("{header_prefix}({}){ret}", params_inline.join(", "));
    if inline_header.chars().count() + 2 <= MAX_LINE {
        out.push_str(&inline_header);
    } else {
        out.push_str(&format!("{header_prefix}("));
        for p in &d.params {
            out.push('\n');
            out.push_str(&format_param(p, INDENT));
            out.push(',');
        }
        out.push('\n');
        out.push_str(&format!("){ret}"));
    }

    if block_is_empty(&d.body) {
        out.push_str(" {}");
        return out;
    }
    out.push_str(" {\n");
    for line in format_block_lines(&d.body, INDENT) {
        out.push_str(&line);
        out.push('\n');
    }
    out.push('}');
    out
}

fn block_is_empty(b: &Block) -> bool {
    b.stmts.is_empty() && b.trailing.is_none()
}

fn format_param(p: &Param, indent: usize) -> String {
    let mut s = format!("{}{}: {}", spaces(indent), p.name, format_type(&p.ty));
    if let Some(def) = &p.default {
        s.push_str(&format!(" = {}", fmt_expr(def, indent)));
    }
    s
}

fn format_block_lines(block: &Block, indent: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for stmt in &block.stmts {
        format_stmt(stmt, indent, &mut lines);
    }
    if let Some(trailing) = &block.trailing {
        lines.push(format!("{}{}", spaces(indent), fmt_expr(trailing, indent)));
    }
    lines
}

fn format_stmt(stmt: &Stmt, indent: usize, lines: &mut Vec<String>) {
    for line in format_attrs(&stmt.attrs, indent) {
        lines.push(line);
    }
    let pad = spaces(indent);
    match &stmt.kind {
        StmtKind::Let { name, ty, value, .. } => match ty {
            Some(t) => {
                lines.push(format!(
                    "{pad}let {name}: {} = {}",
                    format_type(t),
                    fmt_expr(value, indent)
                ));
            }
            None => {
                lines.push(format!("{pad}{name} = {}", fmt_expr(value, indent)));
            }
        },
        StmtKind::Expr(e) => {
            lines.push(format!("{pad}{}", fmt_expr(e, indent)));
        }
        StmtKind::For { var, iter, body, .. } => {
            let header = format!("{pad}for {var} in {} {{", fmt_expr(iter, indent));
            if block_is_empty(body) {
                lines.push(format!("{pad}for {var} in {} {{}}", fmt_expr(iter, indent)));
            } else {
                lines.push(header);
                for line in format_block_lines(body, indent + INDENT) {
                    lines.push(line);
                }
                lines.push(format!("{pad}}}"));
            }
        }
        StmtKind::If { cond, then_block, else_block } => {
            format_if(cond, then_block, else_block.as_ref(), indent, lines, "if");
        }
    }
}

fn format_if(
    cond: &Expr,
    then_block: &Block,
    else_block: Option<&Block>,
    indent: usize,
    lines: &mut Vec<String>,
    keyword: &str,
) {
    let pad = spaces(indent);
    let cond_s = fmt_expr(cond, indent);
    if block_is_empty(then_block) && else_block.is_none() {
        lines.push(format!("{pad}{keyword} {cond_s} {{}}"));
        return;
    }
    lines.push(format!("{pad}{keyword} {cond_s} {{"));
    for line in format_block_lines(then_block, indent + INDENT) {
        lines.push(line);
    }
    match else_block {
        None => lines.push(format!("{pad}}}")),
        Some(eb) => {
            // else if 連鎖は平坦化する
            if eb.stmts.len() == 1 && eb.trailing.is_none() {
                if let StmtKind::If { cond: c2, then_block: t2, else_block: e2 } =
                    &eb.stmts[0].kind
                {
                    let mut sub = Vec::new();
                    format_if(c2, t2, e2.as_ref(), indent, &mut sub, "else if");
                    // sub の先頭行は "pad + else if ..." 形式。"} else if" に繋ぐ
                    let first = sub.remove(0);
                    let first = first.trim_start().to_owned();
                    lines.push(format!("{pad}}} {first}"));
                    lines.extend(sub);
                    return;
                }
            }
            if block_is_empty(eb) {
                lines.push(format!("{pad}}} else {{}}"));
            } else {
                lines.push(format!("{pad}}} else {{"));
                for line in format_block_lines(eb, indent + INDENT) {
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
                let mut s = "[".to_owned();
                for part in &parts {
                    s.push('\n');
                    s.push_str(&spaces(indent + INDENT));
                    s.push_str(part);
                    s.push(',');
                }
                s.push('\n');
                s.push_str(&spaces(indent));
                s.push(']');
                s
            }
        }
        ExprKind::Range { start, end, inclusive } => {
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
        ExprKind::Range { .. } => parent_prec > 8 || (parent_prec == 8 && side == Side::Right),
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
    // 補間 `{...}` は原文のまま保持し、引用符とバックスラッシュだけ逃がす
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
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
                Refinement::Range { min, max, inclusive_end } => {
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
            format!("({})", parts.join(", "))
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
    fn messy_input_becomes_canonical() {
        let src = "use comfy.std as n\npub graph g( a:str,b:int=3 )->Image{ckpt=n.CheckpointLoaderSimple(ckpt_name=\"x\") image=n.VAEDecode(samples=ckpt.clip,vae=ckpt.vae) image}";
        let expected = "use comfy.std as n\n\npub graph g(a: str, b: int = 3) -> Image {\n    ckpt = n.CheckpointLoaderSimple(ckpt_name = \"x\")\n    image = n.VAEDecode(samples = ckpt.clip, vae = ckpt.vae)\n    image\n}\n";
        assert_eq!(fmt(src), expected);
    }

    const SAMPLE: &str = r##"
use comfy.std as n

/// 2 パス txt2img
pub graph txt2img(
    prompt: str,
    negative: str = "",
    width: int<64..=2048> = 512,
    seed: seed = random,
) -> Image {
    ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip)
    latent = n.EmptyLatentImage(width = width, height = 512, batch_size = 1)
    latent = n.KSampler(model = ckpt.model, positive = pos, latent_image = latent,
                        seed = seed, steps = 20, cfg = 8.0,
                        sampler_name = "euler", scheduler = "normal", denoise = 1.0)
    for scale in [1.5, 2.0] {
        up = n.LatentUpscaleBy(samples = latent, scale_by = scale)
        n.SaveImage(images = n.VAEDecode(samples = up, vae = ckpt.vae), filename_prefix = f"x{scale}")
    }
    @bypass(if = true)
    image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "hires")
    image
}
"##;

    #[test]
    fn formatting_is_idempotent_and_preserves_shape() {
        let once = fmt(SAMPLE);
        let twice = fmt(&once);
        assert_eq!(once, twice, "formatting must be idempotent");
        // 再パースも診断なし
        let (file, diags) = cfl_syntax::parse_source(&once);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(file.items.len(), 2);
        // 構造が残っていること
        for needle in [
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
        assert!(out.contains("model = ckpt.model,\n"), "args must wrap:\n{out}");
        assert!(out.contains("sampler_name = \"euler\""), "args must be present:\n{out}");
    }

    #[test]
    fn precedence_parens_are_preserved() {
        let src = "pub fn f(a: int, b: int, c: int) { x = (a + b) * c }";
        let out = fmt(src);
        assert!(out.contains("(a + b) * c"), "parens must be kept: {out}");
        let src2 = "pub fn f(a: int, b: int, c: int) { x = a + b * c }";
        let out2 = fmt(src2);
        assert!(out2.contains("a + b * c"), "no parens needed: {out2}");
        assert!(!out2.contains("(b * c)"), "redundant parens must be dropped: {out2}");
    }

    #[test]
    fn syntax_error_is_returned() {
        let err = format_source("pub graph g( { ");
        assert!(err.is_err());
    }
}

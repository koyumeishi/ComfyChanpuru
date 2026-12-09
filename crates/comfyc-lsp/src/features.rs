//! LSP 機能の純粋ロジック (補完・hover・位置変換)。
//!
//! テキストとスキーマだけから結果を計算する (I/O なし) ため単体テスト可能。
//! 文脈判定は CST の祖先関係で行い、カーソル直前の単語も併用する。

use std::collections::HashSet;

use comfyc_schema::{ConstValue as SchemaConst, InputKind, InputSpec, SchemaSet, TypeRef as SchemaTypeRef};
use comfyc_syntax::ast::*;
use comfyc_syntax::cst::{parse_cst, SyntaxKind, SyntaxNode, SyntaxToken};
use rowan::NodeOrToken;
use tower_lsp_server::ls_types::*;

type El = rowan::SyntaxElement<comfyc_syntax::cst::CstLanguage>;

// ---- 位置変換 ----

/// 任意のオフセットを「範囲内かつ文字境界上」へ丸める (切り捨て)。
/// Web editor のように UTF-16 単位の位置をバイトオフセットと誤って渡された場合でも
/// panic せずに済むよう、全ての公開エントリで最初に通す。
fn snap_offset(source: &str, offset: usize) -> usize {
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

fn range_of(source: &str, start: usize, end: usize) -> Range {
    Range {
        start: position_at(source, start),
        end: position_at(source, end),
    }
}

// ---- CST 走査 ----

fn bytesel_range(start: rowan::TextSize, end: rowan::TextSize) -> (usize, usize) {
    (u32::from(start) as usize, u32::from(end) as usize)
}

fn token_range(tok: &SyntaxToken) -> (usize, usize) {
    let r = tok.text_range();
    bytesel_range(r.start(), r.end())
}

fn node_range(node: &SyntaxNode) -> (usize, usize) {
    let r = node.text_range();
    bytesel_range(r.start(), r.end())
}

/// offset を含む最小トークンとそのノード祖先 (ルート→親順) を返す。
fn token_at(
    root: &SyntaxNode,
    offset: usize,
) -> Option<(SyntaxToken, Vec<SyntaxNode>)> {
    fn find(
        node: &SyntaxNode,
        offset: usize,
        path: &mut Vec<SyntaxNode>,
    ) -> Option<SyntaxToken> {
        for el in node.children_with_tokens() {
            match el {
                NodeOrToken::Token(t) => {
                    if t.kind().is_trivia() {
                        continue;
                    }
                    let (s, e) = token_range(&t);
                    if s <= offset && offset <= e {
                        return Some(t);
                    }
                }
                NodeOrToken::Node(n) => {
                    let (s, e) = node_range(&n);
                    if s <= offset && offset <= e {
                        path.push(n.clone());
                        if let Some(t) = find(&n, offset, path) {
                            return Some(t);
                        }
                        path.pop();
                    }
                }
            }
        }
        None
    }
    let mut path = vec![root.clone()];
    find(root, offset, &mut path).map(|t| (t, path))
}

fn sig_children(node: &SyntaxNode) -> Vec<El> {
    node.children_with_tokens()
        .filter(|e| match e {
            NodeOrToken::Token(t) => !t.kind().is_trivia(),
            NodeOrToken::Node(_) => true,
        })
        .collect()
}

fn ancestor_of_kind<'a>(path: &'a [SyntaxNode], kind: SyntaxKind) -> Option<&'a SyntaxNode> {
    path.iter().rev().find(|n| n.kind() == kind)
}

/// CALL_EXPR ノードからクラス名を取り出す (callee の末尾要素)。
fn callee_class(call: &SyntaxNode) -> Option<String> {
    let elems = sig_children(call);
    let callee = elems.first()?;
    match callee {
        NodeOrToken::Token(t) => Some(t.text().to_owned()),
        NodeOrToken::Node(n) if n.kind() == SyntaxKind::FieldExpr => {
            // 最後の IDENT トークンがクラス名
            sig_children(n)
                .iter()
                .rev()
                .find_map(|e| match e {
                    NodeOrToken::Token(t) if t.kind() == SyntaxKind::Ident => {
                        Some(t.text().to_owned())
                    }
                    _ => None,
                })
        }
        _ => None,
    }
}

/// ARG ノードの名前 (あれば) と名前トークンの範囲を返す。
fn arg_name(arg: &SyntaxNode) -> Option<(String, (usize, usize))> {
    let elems = sig_children(arg);
    if elems.len() >= 2 {
        if let (NodeOrToken::Token(name_tok), NodeOrToken::Token(eq)) =
            (&elems[0], &elems[1])
        {
            if name_tok.kind().is_name() && eq.kind() == SyntaxKind::Eq {
                return Some((name_tok.text().to_owned(), token_range(name_tok)));
            }
        }
    }
    None
}

/// ARG_LIST の子 ARG のうち、カーソルより前に終わっている最後のもの。
fn last_arg_before(arg_list: &SyntaxNode, offset: usize) -> Option<SyntaxNode> {
    let mut last = None;
    for elem in sig_children(arg_list) {
        if let NodeOrToken::Node(n) = &elem {
            if n.kind() == SyntaxKind::Arg {
                let (_, e) = node_range(n);
                if e <= offset {
                    last = Some(n.clone());
                }
            }
        }
    }
    last
}

fn spec_of<'a>(schema: &'a SchemaSet, class: &str, input: &str) -> Option<&'a InputSpec> {
    let ns = schema.get(class)?;
    ns.inputs_required
        .iter()
        .chain(ns.inputs_optional.iter())
        .find(|s| s.name == input)
}

// ---- 補完 ----

pub fn completion_items(
    source: &str,
    offset: usize,
    schema: Option<&SchemaSet>,
) -> Vec<CompletionItem> {
    let offset = snap_offset(source, offset);
    let (green, _diags) = parse_cst(source);
    let root = SyntaxNode::new_root(green);
    let at = token_at(&root, offset);

    // 前方単語と直前の文字
    let (prefix, word_start) = current_word(source, offset);
    let char_before = if word_start > 0 {
        source[..word_start].chars().last()
    } else {
        None
    };

    // 1. 文字列トークン内: 列挙値 (enum widget) の候補
    if let Some((tok, path)) = &at {
        if matches!(tok.kind(), SyntaxKind::Str | SyntaxKind::FStr) {
            if let Some(items) = enum_value_items(path, schema) {
                return items;
            }
        }
    }

    // 2. `alias.` の後: クラス名候補 (alias が use 宣言にある場合のみ)
    if char_before == Some('.') {
        let base = source[..word_start - 1]
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap_or("");
        let aliases = file_aliases(source);
        if aliases.contains(base) {
            if let Some(schema) = schema {
                return class_items(schema, &prefix);
            }
            return Vec::new();
        }
        // レコード変数のフィールドは型情報なしには出せないため空を返す
        return Vec::new();
    }

    // 3. ARG_LIST 内: 引数名 / 列挙値 / 変数
    if let Some((_, path)) = &at {
        if let Some(arg_list) = ancestor_of_kind(path, SyntaxKind::ArgList) {
            let class = ancestor_of_kind(path, SyntaxKind::CallExpr)
                .and_then(callee_class);
            let prev_sig = source[..offset]
                .chars()
                .rev()
                .find(|c| !c.is_whitespace());
            let after_open_or_comma = matches!(prev_sig, Some('(') | Some(','));
            // 現在の引数: 祖先の ARG、無ければカーソル直前の ARG (値が未入力のケース)
            let arg_node = ancestor_of_kind(path, SyntaxKind::Arg);
            let current_name = arg_node
                .and_then(|a| arg_name(a))
                .map(|(n, _)| n)
                .or_else(|| last_arg_before(arg_list, offset).and_then(|a| arg_name(&a).map(|(n, _)| n)));
            let on_name_token = arg_node.is_some_and(|a| {
                arg_name(a).is_some_and(|(_, (s, e))| s <= offset && offset <= e)
            });
            if let (Some(class), Some(schema)) = (&class, schema) {
                if !after_open_or_comma && !on_name_token {
                    if let Some(an) = &current_name {
                        if let Some(spec) = spec_of(schema, class, an) {
                            if let Some(items) = enum_items_for_spec(spec) {
                                return items;
                            }
                        }
                        return variable_items(source, offset, &prefix);
                    }
                }
                return arg_name_items(arg_list, class, schema);
            }
            return variable_items(source, offset, &prefix);
        }
    }

    // 4. callee 位置: クラス名候補
    if let Some((tok, path)) = &at {
        if is_callee_token(tok, path) {
            if let Some(schema) = schema {
                return class_items(schema, &prefix);
            }
            return Vec::new();
        }
    }

    // 5. 汎用: 変数名 + キーワード
    let mut items = variable_items(source, offset, &prefix);
    for kw in ["pub", "graph", "fn", "let", "for", "if", "else", "use"] {
        if kw.starts_with(&prefix) {
            items.push(CompletionItem {
                label: kw.to_owned(),
                kind: Some(CompletionItemKind::KEYWORD),
                ..Default::default()
            });
        }
    }
    items
}

fn current_word(source: &str, offset: usize) -> (String, usize) {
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
fn word_at(source: &str, offset: usize) -> (String, usize) {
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

fn file_aliases(source: &str) -> HashSet<String> {
    let (file, _diags) = comfyc_syntax::parse_source(source);
    let mut aliases = HashSet::new();
    for item in &file.items {
        if let Item::Use(u) = item {
            if let Some(alias) = &u.alias {
                aliases.insert(alias.clone());
            } else if let Some(last) = u.path.last() {
                aliases.insert(last.clone());
            }
        }
    }
    aliases
}

fn class_items(schema: &SchemaSet, prefix: &str) -> Vec<CompletionItem> {
    schema
        .nodes
        .values()
        .filter(|n| n.class.starts_with(prefix))
        .map(|n| {
            let detail = if n.display_name == n.class {
                n.category.clone()
            } else {
                format!("{} · {}", n.display_name, n.category)
            };
            CompletionItem {
                label: n.class.clone(),
                kind: Some(CompletionItemKind::CLASS),
                detail: Some(detail),
                documentation: markdown_doc(&n.description),
                ..Default::default()
            }
        })
        .collect()
}

fn markdown_doc(text: &str) -> Option<Documentation> {
    if text.trim().is_empty() {
        None
    } else {
        Some(Documentation::MarkupContent(MarkupContent {
            kind: MarkupKind::Markdown,
            value: text.to_owned(),
        }))
    }
}

fn schema_type_display(ty: &SchemaTypeRef) -> String {
    match ty {
        SchemaTypeRef::Int => "int".to_owned(),
        SchemaTypeRef::Float => "float".to_owned(),
        SchemaTypeRef::Str => "str".to_owned(),
        SchemaTypeRef::Bool => "bool".to_owned(),
        SchemaTypeRef::Enum { .. } => "enum".to_owned(),
        SchemaTypeRef::RemoteCombo => "str (remote combo)".to_owned(),
        SchemaTypeRef::Any => "any".to_owned(),
    }
}

fn spec_detail(spec: &InputSpec, required: bool) -> String {
    let kind = match &spec.kind {
        InputKind::Socket { ty } => {
            if ty == "*" {
                "any".to_owned()
            } else {
                ty.clone()
            }
        }
        InputKind::Widget { ty, spec: w } => {
            let mut s = schema_type_display(ty);
            if let Some(def) = &w.default {
                s.push_str(&format!(" = {}", const_display(def)));
            }
            if let Some(range) = &w.range {
                let lo = range
                    .min
                    .as_ref()
                    .map(const_display)
                    .unwrap_or_default();
                let hi = range
                    .max
                    .as_ref()
                    .map(const_display)
                    .unwrap_or_default();
                s.push_str(&format!(" <{lo}..={hi}>"));
            }
            s
        }
        InputKind::Hidden => "hidden".to_owned(),
    };
    if required {
        format!("{kind} · required")
    } else {
        format!("{kind} · optional")
    }
}

fn const_display(v: &SchemaConst) -> String {
    match v {
        SchemaConst::Int(n) => n.to_string(),
        SchemaConst::Float(f) => {
            if f.fract() == 0.0 && f.is_finite() {
                format!("{f:.1}")
            } else {
                format!("{f}")
            }
        }
        SchemaConst::Str(s) => format!("\"{s}\""),
        SchemaConst::Bool(b) => b.to_string(),
        SchemaConst::List(items) => {
            let parts: Vec<String> = items.iter().map(const_display).collect();
            format!("[{}]", parts.join(", "))
        }
    }
}

fn arg_name_items(
    arg_list: &SyntaxNode,
    class: &str,
    schema: &SchemaSet,
) -> Vec<CompletionItem> {
    let Some(ns) = schema.get(class) else {
        return Vec::new();
    };
    let mut used: HashSet<String> = HashSet::new();
    for elem in sig_children(arg_list) {
        if let NodeOrToken::Node(n) = &elem {
            if n.kind() == SyntaxKind::Arg {
                if let Some((name, _)) = arg_name(n) {
                    used.insert(name);
                }
            }
        }
    }
    let mut items = Vec::new();
    for (spec, required) in ns
        .inputs_required
        .iter()
        .map(|s| (s, true))
        .chain(ns.inputs_optional.iter().map(|s| (s, false)))
    {
        if used.contains(&spec.name) {
            continue;
        }
        let tooltip = match &spec.kind {
            InputKind::Widget { spec: w, .. } => w.tooltip.clone(),
            _ => None,
        };
        items.push(CompletionItem {
            label: spec.name.clone(),
            kind: Some(CompletionItemKind::PROPERTY),
            detail: Some(spec_detail(spec, required)),
            documentation: tooltip.and_then(|t| markdown_doc(&t)),
            ..Default::default()
        });
    }
    items
}

fn enum_items_for_spec(spec: &InputSpec) -> Option<Vec<CompletionItem>> {
    let InputKind::Widget { ty: SchemaTypeRef::Enum { options }, .. } = &spec.kind else {
        return None;
    };
    let items = options
        .iter()
        .filter_map(|o| match o {
            SchemaConst::Str(s) => Some(CompletionItem {
                label: s.clone(),
                kind: Some(CompletionItemKind::ENUM_MEMBER),
                ..Default::default()
            }),
            _ => None,
        })
        .collect();
    Some(items)
}

fn enum_value_items(path: &[SyntaxNode], schema: Option<&SchemaSet>) -> Option<Vec<CompletionItem>> {
    let schema = schema?;
    let class = ancestor_of_kind(path, SyntaxKind::CallExpr).and_then(callee_class)?;
    let arg = ancestor_of_kind(path, SyntaxKind::Arg)?;
    let (arg_name, _) = arg_name(arg)?;
    let spec = spec_of(schema, &class, &arg_name)?;
    enum_items_for_spec(spec)
}

fn is_callee_token(tok: &SyntaxToken, path: &[SyntaxNode]) -> bool {
    // トークンが CALL_EXPR の callee 要素そのものか
    let Some(call) = path.iter().rev().find(|n| n.kind() == SyntaxKind::CallExpr) else {
        return false;
    };
    let elems = sig_children(call);
    let Some(first) = elems.first() else { return false };
    match first {
        NodeOrToken::Token(t) => token_range(t) == token_range(tok),
        NodeOrToken::Node(n) => {
            // callee が FIELD_EXPR の場合、最後の IDENT トークンが対象
            if n.kind() != SyntaxKind::FieldExpr {
                return false;
            }
            sig_children(n)
                .iter()
                .rev()
                .find_map(|e| match e {
                    NodeOrToken::Token(t) if t.kind() == SyntaxKind::Ident => {
                        Some(token_range(t) == token_range(tok))
                    }
                    _ => None,
                })
                .unwrap_or(false)
        }
    }
}

fn variable_items(source: &str, offset: usize, prefix: &str) -> Vec<CompletionItem> {
    let names = scope_variables(source, offset);
    names
        .into_iter()
        .filter(|n| n.starts_with(prefix))
        .map(|name| CompletionItem {
            label: name,
            kind: Some(CompletionItemKind::VARIABLE),
            ..Default::default()
        })
        .collect()
}

/// カーソル位置で見える変数名 (パラメータと、それまでに束縛された名前)。
fn scope_variables(source: &str, offset: usize) -> Vec<String> {
    let (file, _diags) = comfyc_syntax::parse_source(source);
    let mut names: Vec<String> = Vec::new();
    let push = |names: &mut Vec<String>, name: &str| {
        if !name.is_empty() && !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
    };
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        if !(d.span.start <= offset && offset <= d.span.end) {
            continue;
        }
        for p in &d.params {
            push(&mut names, &p.name);
        }
        collect_block_vars(&d.body, offset, &mut names);
    }
    names
}

fn collect_block_vars(block: &Block, offset: usize, names: &mut Vec<String>) {
    for stmt in &block.stmts {
        if stmt.span.start > offset && !(stmt.span.start <= offset && offset <= stmt.span.end) {
            continue;
        }
        match &stmt.kind {
            StmtKind::Let { name, .. } => {
                if !names.iter().any(|n| n == name) {
                    names.push(name.clone());
                }
            }
            StmtKind::For { var, body, .. } => {
                if stmt.span.start <= offset && offset <= stmt.span.end {
                    if !names.iter().any(|n| n == var) {
                        names.push(var.clone());
                    }
                    collect_block_vars(body, offset, names);
                }
            }
            StmtKind::If { then_block, else_block, .. } => {
                if stmt.span.start <= offset && offset <= stmt.span.end {
                    collect_block_vars(then_block, offset, names);
                    if let Some(eb) = else_block {
                        collect_block_vars(eb, offset, names);
                    }
                }
            }
            StmtKind::Expr(_) => {}
        }
    }
}

// ---- signature help ----

pub fn signature_help(
    source: &str,
    offset: usize,
    schema: Option<&SchemaSet>,
) -> Option<SignatureHelp> {
    let schema = schema?;
    let offset = snap_offset(source, offset);
    let (green, _diags) = parse_cst(source);
    let root = SyntaxNode::new_root(green);
    let (_tok, path) = token_at(&root, offset)?;
    let arg_list = ancestor_of_kind(&path, SyntaxKind::ArgList)?;
    let class = ancestor_of_kind(&path, SyntaxKind::CallExpr).and_then(callee_class)?;
    let ns = schema.get(&class)?;

    // パラメータは input_order 順 (required→optional でなければ宣言順にフォールバック)
    let mut ordered: Vec<&InputSpec> = Vec::new();
    for name in &ns.input_order {
        if let Some(spec) = ns
            .inputs_required
            .iter()
            .chain(ns.inputs_optional.iter())
            .find(|s| &s.name == name)
        {
            ordered.push(spec);
        }
    }
    if ordered.is_empty() {
        ordered.extend(ns.inputs_required.iter().chain(ns.inputs_optional.iter()));
    }
    if ordered.is_empty() {
        return None;
    }

    // 使用済み引数名
    let mut used: HashSet<String> = HashSet::new();
    for elem in sig_children(arg_list) {
        if let NodeOrToken::Node(n) = &elem {
            if n.kind() == SyntaxKind::Arg {
                if let Some((name, _)) = arg_name(n) {
                    used.insert(name);
                }
            }
        }
    }

    // 現在の引数 (祖先 ARG、無ければ直前の ARG)
    let current_arg_node = ancestor_of_kind(&path, SyntaxKind::Arg)
        .cloned()
        .or_else(|| last_arg_before(arg_list, offset));
    let current_name = current_arg_node
        .as_ref()
        .and_then(|a| arg_name(a))
        .map(|(n, _)| n);
    // `=` まで未入力の引数名の断片 (例: "st" → steps)
    let current_partial = current_arg_node.as_ref().and_then(|a| {
        sig_children(a).iter().find_map(|e| match e {
            NodeOrToken::Token(t) if t.kind() == SyntaxKind::Ident => {
                Some(t.text().to_owned())
            }
            _ => None,
        })
    });
    let active = current_name
        .as_ref()
        .and_then(|cn| ordered.iter().position(|s| &s.name == cn))
        .or_else(|| {
            current_partial.as_ref().and_then(|p| {
                ordered.iter().position(|s| s.name.starts_with(p.as_str()))
            })
        })
        .or_else(|| ordered.iter().position(|s| !used.contains(&s.name)))
        .unwrap_or(0);

    let parameters: Vec<ParameterInformation> = ordered
        .iter()
        .map(|spec| {
            let required = ns.inputs_required.iter().any(|s| &s.name == &spec.name);
            let tooltip = match &spec.kind {
                InputKind::Widget { spec: w, .. } => w.tooltip.clone(),
                _ => None,
            };
            let documentation = tooltip
                .filter(|t| !t.trim().is_empty())
                .map(|t| Documentation::MarkupContent(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: t,
                }))
                .or_else(|| {
                    Some(Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: spec_detail(spec, required),
                    }))
                });
            ParameterInformation {
                label: ParameterLabel::Simple(spec.name.clone()),
                documentation,
            }
        })
        .collect();
    let param_names: Vec<&str> = ordered.iter().map(|s| s.name.as_str()).collect();
    let label = format!("{class}({})", param_names.join(", "));
    Some(SignatureHelp {
        signatures: vec![SignatureInformation {
            label,
            documentation: markdown_doc(&ns.description),
            parameters: Some(parameters),
            active_parameter: Some(active as u32),
        }],
        active_signature: Some(0),
        active_parameter: Some(active as u32),
    })
}

// ---- hover ----

pub fn hover_at(
    source: &str,
    offset: usize,
    schema: Option<&SchemaSet>,
) -> Option<Hover> {
    let offset = snap_offset(source, offset);
    let (green, _diags) = parse_cst(source);
    let root = SyntaxNode::new_root(green);
    let (tok, path) = token_at(&root, offset)?;
    let (ts, te) = token_range(&tok);
    let range = range_of(source, ts, te);

    // 1. クラス名 (callee)
    if is_callee_token(&tok, &path) {
        if let Some(schema) = schema {
            if let Some(call) = ancestor_of_kind(&path, SyntaxKind::CallExpr) {
                if let Some(class) = callee_class(call) {
                    if let Some(ns) = schema.get(&class) {
                        return Some(Hover {
                            contents: HoverContents::Markup(MarkupContent {
                                kind: MarkupKind::Markdown,
                                value: class_hover(ns),
                            }),
                            range: Some(range),
                        });
                    }
                }
            }
        }
    }

    // 2. 引数名
    if let Some(schema) = schema {
        if let Some(arg) = ancestor_of_kind(&path, SyntaxKind::Arg) {
            if let Some((name, name_range)) = arg_name(arg) {
                if name_range == (ts, te) {
                    if let Some(class) =
                        ancestor_of_kind(&path, SyntaxKind::CallExpr).and_then(callee_class)
                    {
                        if let Some(spec) = spec_of(schema, &class, &name) {
                            let required = schema
                                .get(&class)
                                .is_some_and(|ns| {
                                    ns.inputs_required.iter().any(|s| s.name == name)
                                });
                            return Some(Hover {
                                contents: HoverContents::Markup(MarkupContent {
                                    kind: MarkupKind::Markdown,
                                    value: arg_hover(&class, spec, required),
                                }),
                                range: Some(range),
                            });
                        }
                    }
                }
            }
        }
    }

    // 3. パラメータ名 (宣言側)
    let (file, _diags) = comfyc_syntax::parse_source(source);
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        for p in &d.params {
            if p.name_span.start == ts && p.name_span.end == te {
                let value = format!(
                    "### `{}`\n\n`{}: {}`",
                    p.name,
                    p.name,
                    fmt_type(&p.ty)
                );
                return Some(Hover {
                    contents: HoverContents::Markup(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value,
                    }),
                    range: Some(range),
                });
            }
        }
    }

    None
}

fn class_hover(ns: &comfyc_schema::NodeSchema) -> String {
    let mut out = format!("### `{}`\n", ns.class);
    let subtitle = if ns.display_name == ns.class {
        ns.category.clone()
    } else {
        format!("{} · {}", ns.display_name, ns.category)
    };
    out.push_str(&format!("\n{subtitle}"));
    if !ns.description.trim().is_empty() {
        out.push_str(&format!("\n\n{}", ns.description));
    }
    if !ns.inputs_required.is_empty() || !ns.inputs_optional.is_empty() {
        out.push_str("\n\n**Inputs**\n");
        for (spec, required) in ns
            .inputs_required
            .iter()
            .map(|s| (s, true))
            .chain(ns.inputs_optional.iter().map(|s| (s, false)))
        {
            out.push_str(&format!(
                "- `{}`: {}\n",
                spec.name,
                spec_detail(spec, required)
            ));
        }
    }
    if !ns.outputs.is_empty() {
        out.push_str("\n**Outputs**\n");
        for (name, ty) in ns.output_names.iter().zip(ns.outputs.iter()) {
            if ns.outputs.len() == 1 {
                out.push_str(&format!("- `{ty}`\n"));
            } else {
                out.push_str(&format!("- `{name}`: `{ty}`\n"));
            }
        }
    }
    out.trim_end().to_owned()
}

fn arg_hover(class: &str, spec: &InputSpec, required: bool) -> String {
    let mut out = format!("### `{class}.{}`\n", spec.name);
    if let InputKind::Widget { spec: w, .. } = &spec.kind {
        if let Some(tip) = &w.tooltip {
            out.push_str(&format!("\n{tip}\n"));
        }
    }
    out.push_str(&format!("\n{}", spec_detail(spec, required)));
    out.trim_end().to_owned()
}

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

fn collect_var_defs(
    block: &Block,
    word: &str,
    before: usize,
    best: &mut Option<(usize, usize)>,
) {
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Let { name, name_span, .. } if name == word => {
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
                    if children.is_empty() { None } else { Some(children) },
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
                    if children.is_empty() { None } else { Some(children) },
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
            StmtKind::Expr(_) => {}
        }
    }
}

fn fmt_type(te: &TypeExpr) -> String {
    match &te.kind {
        TypeKind::Name(n) => n.clone(),
        TypeKind::Generic { base, arg } => format!("{base}<{}>", fmt_type(arg)),
        TypeKind::Refined { base, refinement } => {
            let inner = match refinement {
                Refinement::Range { min, max, inclusive_end } => {
                    let op = if *inclusive_end { "..=" } else { ".." };
                    let fmt_num = |n: &Option<NumLit>| match n {
                        Some(NumLit::Int(v)) => v.to_string(),
                        Some(NumLit::Float(v)) => {
                            if v.fract() == 0.0 {
                                format!("{v:.1}")
                            } else {
                                format!("{v}")
                            }
                        }
                        None => String::new(),
                    };
                    format!("{}{}{}", fmt_num(min), op, fmt_num(max))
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
                    let v = match value {
                        NumLit::Int(n) => n.to_string(),
                        NumLit::Float(f) => f.to_string(),
                    };
                    format!("len{sym}{v}")
                }
            };
            format!("{base}<{inner}>")
        }
        TypeKind::Tuple(items) => {
            let parts: Vec<String> = items.iter().map(fmt_type).collect();
            format!("({})", parts.join(", "))
        }
        TypeKind::Record(fields) => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(n, _, t)| format!("{n}: {}", fmt_type(t)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn test_schema() -> SchemaSet {
        comfyc_schema::normalize_object_info(&json!({
            "CheckpointLoaderSimple": {
                "input": { "required": {
                    "ckpt_name": ["COMBO", {"options": ["v1-5.safetensors"]}]
                }},
                "output": ["MODEL", "CLIP", "VAE"],
                "output_name": ["MODEL", "CLIP", "VAE"],
                "description": "Loads a diffusion checkpoint.",
                "display_name": "Load Checkpoint",
                "category": "model/loaders"
            },
            "CLIPTextEncode": {
                "input": { "required": {
                    "text": ["STRING", {"default": ""}],
                    "clip": ["CLIP", {}]
                }},
                "output": ["CONDITIONING"],
                "output_name": ["CONDITIONING"]
            },
            "KSampler": {
                "input": { "required": {
                    "model": ["MODEL", {}],
                    "seed": ["INT", {"default": 0, "min": 0, "max": 1000000000000000i64, "control_after_generate": true, "tooltip": "The random seed."}],
                    "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
                    "sampler_name": [["euler", "heun"]],
                    "positive": ["CONDITIONING", {}]
                }},
                "output": ["LATENT"],
                "output_name": ["LATENT"],
                "description": "Samples latent noise.",
                "display_name": "KSampler",
                "category": "model/sampling"
            }
        }))
    }

    fn labels(items: &[CompletionItem]) -> Vec<&str> {
        items.iter().map(|i| i.label.as_str()).collect()
    }

    #[test]
    fn completion_tolerates_non_boundary_and_utf16_offsets() {
        // 日本語コメントがあるソースで、文字の途中を指すオフセットや
        // UTF-16 単位のオフセット (旧 Web editor の selectionStart そのまま) が
        // 来ても panic しないこと (2026-12-10 の実機パニック再発防止)。
        let src = "// 画像を拡大とか・日本語コメントです\nuse comfy.std as n\npub graph g() { let x = n.KS }";
        let schema = test_schema();
        let inside = src.find('・').unwrap() + 1; // '・' (3 bytes) の途中
        let _ = completion_items(src, inside, Some(&schema));
        let _ = completion_items(src, inside + 1, Some(&schema));
        let _ = completion_items(src, usize::MAX, Some(&schema));
        // UTF-16 列をバイト列と誤って渡された場合でも落とさない
        let utf16_offset = src[..src.find("n.KS").unwrap() + 4].encode_utf16().count();
        let _ = completion_items(src, utf16_offset, Some(&schema));
        // 正しいバイトオフセットなら従来通り候補が出る
        let offset = src.find("n.KS").unwrap() + 4;
        let items = completion_items(src, offset, Some(&schema));
        assert!(labels(&items).contains(&"KSampler"), "{:?}", labels(&items));
        // word_at も境界外オフセットで panic しない
        let _ = word_at(src, inside);
        let _ = definition_at(src, inside);
    }

    #[test]
    fn completes_classes_after_alias_dot() {
        let src = "use comfy.std as n\npub graph g() { let x = n.KS }";
        let offset = src.find("n.KS").unwrap() + 4;
        let items = completion_items(src, offset, Some(&test_schema()));
        assert!(labels(&items).contains(&"KSampler"), "{:?}", labels(&items));
    }

    #[test]
    fn completes_arg_names_inside_call() {
        let src = "use comfy.std as n\npub graph g() { let x = n.KSampler(";
        let items = completion_items(src, src.len(), Some(&test_schema()));
        let labels = labels(&items);
        assert!(labels.contains(&"model"), "{labels:?}");
        assert!(labels.contains(&"seed"), "{labels:?}");
        assert!(labels.contains(&"steps"), "{labels:?}");
    }

    #[test]
    fn completes_enum_values_in_string() {
        let src = "use comfy.std as n\npub graph g() { let x = n.KSampler(sampler_name = \"eu\") }";
        let offset = src.find("\"eu\"").unwrap() + 3;
        let items = completion_items(src, offset, Some(&test_schema()));
        assert!(labels(&items).contains(&"euler"), "{:?}", labels(&items));
    }

    #[test]
    fn completes_variables_in_value_position() {
        let src = "use comfy.std as n\npub graph g(prompt: str) { let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5.safetensors\")\n let x = n.CLIPTextEncode(text = prompt, clip = ) }";
        let offset = src.find("clip = )").unwrap() + "clip = ".len();
        let items = completion_items(src, offset, Some(&test_schema()));
        let labels = labels(&items);
        assert!(labels.contains(&"ckpt"), "{labels:?}");
        assert!(labels.contains(&"prompt"), "{labels:?}");
    }

    #[test]
    fn hover_shows_class_documentation() {
        let src = "use comfy.std as n\npub graph g() { let x = n.KSampler(seed = 1) }";
        let offset = src.find("KSampler").unwrap() + 2;
        let hover = hover_at(src, offset, Some(&test_schema())).expect("hover");
        let HoverContents::Markup(m) = hover.contents else {
            panic!("expected markup hover");
        };
        assert!(m.value.contains("KSampler"), "{}", m.value);
        assert!(m.value.contains("Samples latent noise"), "{}", m.value);
        assert!(m.value.contains("seed"), "{}", m.value);
    }

    #[test]
    fn hover_shows_arg_documentation() {
        let src = "use comfy.std as n\npub graph g() { let x = n.KSampler(seed = 1) }";
        let offset = src.find("seed =").unwrap() + 2;
        let hover = hover_at(src, offset, Some(&test_schema())).expect("hover");
        let HoverContents::Markup(m) = hover.contents else {
            panic!("expected markup hover");
        };
        assert!(m.value.contains("KSampler.seed"), "{}", m.value);
        assert!(m.value.contains("The random seed."), "{}", m.value);
    }

    #[test]
    fn hover_shows_param_type() {
        let src = "pub graph g(width: int<64..=2048> = 512) { width }";
        let offset = src.find("width:").unwrap() + 2;
        let hover = hover_at(src, offset, None).expect("hover");
        let HoverContents::Markup(m) = hover.contents else {
            panic!("expected markup hover");
        };
        assert!(m.value.contains("int<64..=2048>"), "{}", m.value);
    }

    #[test]
    fn signature_help_tracks_current_arg() {
        let schema = test_schema();
        // seed の値位置 → active は seed (index 1)
        let src = "use comfy.std as n\npub graph g() { let x = n.KSampler(seed = 1) }";
        let offset = src.find("seed = 1").unwrap() + "seed = ".len();
        let help = signature_help(src, offset, Some(&schema)).expect("signature help");
        assert_eq!(help.active_parameter, Some(1));
        assert!(help.signatures[0].label.contains("KSampler(model, seed, steps"));

        // カンマの後 (st...) → 次の未使用引数 steps (index 2)
        let src2 = "use comfy.std as n\npub graph g() { let x = n.KSampler(model = m, st }";
        let offset2 = src2.find("st }").unwrap() + 2;
        let help2 = signature_help(src2, offset2, Some(&schema)).expect("signature help");
        assert_eq!(help2.active_parameter, Some(2));
    }

    #[test]
    fn offset_position_roundtrip() {
        let src = "ab\n日本語cd\nx";
        for off in [0usize, 1, 3, 6, 12, 14, 16] {
            if off > src.len() {
                continue;
            }
            let pos = position_at(src, off);
            assert_eq!(offset_at(src, pos), off, "offset {off} via {pos:?}");
        }
    }

    #[test]
    fn definition_jumps_to_let_and_param() {
        let src = "use comfy.std as n\npub graph g(prompt: str) { let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5.safetensors\"); let t = n.CLIPTextEncode(text = prompt, clip = ckpt.clip) }";
        // prompt 使用箇所 → パラメータ宣言
        let off = src.find("text = prompt").unwrap() + "text = ".len() + 2;
        let (s, e) = definition_at(src, off).expect("prompt def");
        assert_eq!(&src[s..e], "prompt");
        assert!(s < src.find("text = prompt").unwrap());
        // ckpt.clip の ckpt → let 宣言
        let off2 = src.find("clip = ckpt").unwrap() + "clip = ".len() + 2;
        let (s2, e2) = definition_at(src, off2).expect("ckpt def");
        assert_eq!(&src[s2..e2], "ckpt");
        assert!(s2 < src.find("clip = ckpt").unwrap(), "def must precede use");
    }

    #[test]
    fn definition_jumps_alias_and_decl() {
        let src = "use comfy.std as n\npub fn helper(x: int) { x }\npub graph main() { let y = helper(1); let z = n.KSampler(seed = y) }";
        // n → use エイリアス ("n.KSampler" の 'n' の上にカーソルがある場合)
        let off = src.rfind("n.KSampler").unwrap();
        let (s, e) = definition_at(src, off).expect("alias def");
        assert_eq!(&src[s..e], "n");
        assert!(src[..e].contains("use comfy.std as n"), "alias def before use: s={s}");
        // helper(...) → 宣言名
        let off2 = src.find("helper(1)").unwrap() + 2;
        let (s2, e2) = definition_at(src, off2).expect("fn def");
        assert_eq!(&src[s2..e2], "helper");
        assert!(s2 < src.find("helper(1)").unwrap());
    }

    #[test]
    fn document_symbols_are_hierarchical() {
        let src = "use comfy.std as n\npub fn helper(x: int) { x }\npub graph main(width: int = 512) { let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"m\"); for i in 0..3 { let y = n.KSampler(seed = i) }; ckpt }";
        let syms = document_symbols(src);
        assert_eq!(syms.len(), 3, "use + fn + graph: {syms:?}");
        assert_eq!(syms[0].name, "n");
        assert_eq!(syms[0].kind, SymbolKind::NAMESPACE);
        assert_eq!(syms[1].name, "helper");
        assert_eq!(syms[1].kind, SymbolKind::FUNCTION);
        let main_sym = &syms[2];
        assert_eq!(main_sym.name, "main");
        assert_eq!(main_sym.kind, SymbolKind::MODULE);
        let children = main_sym.children.as_ref().expect("children");
        let names: Vec<&str> = children.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"width"), "{names:?}");
        assert!(names.contains(&"ckpt"), "{names:?}");
        assert!(names.contains(&"i"), "{names:?}");
        // for 変数の子 (y) も階層化される
        let for_sym = children.iter().find(|c| c.name == "i").expect("for var");
        let for_children = for_sym.children.as_ref().expect("for children");
        assert!(for_children.iter().any(|c| c.name == "y"));
    }
}

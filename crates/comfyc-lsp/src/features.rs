//! LSP 機能の純粋ロジック (補完・hover・位置変換)。
//!
//! テキストとスキーマだけから結果を計算する (I/O なし) ため単体テスト可能。
//! 文脈判定は CST の祖先関係で行い、カーソル直前の単語も併用する。

use std::collections::{HashMap, HashSet};

use comfyc_schema::{
    ConstValue as SchemaConst, InputKind, InputSpec, SchemaSet, TypeRef as SchemaTypeRef,
};
use comfyc_syntax::ast::*;
use comfyc_syntax::cst::{parse_cst, SyntaxKind, SyntaxNode, SyntaxToken};
use comfyc_typeck::{ty_from_type_expr, Ty};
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
///
/// トークン境界 (前のトークンの終了位置＝次のトークンの開始位置) では
/// 右側のトークンを優先する。エディタは単語頭のオフセットで hover / 補完を
/// 呼ぶため、`n.CLIPTextEncode` のクラス名頭で `.` を掴んでしまうと
/// クラス情報が返らない (境界を含む範囲で左から拾うと前のトークンが勝つ)。
/// 末尾位置だけは従来通り含めて拾う (フォールバック)。
fn token_at(root: &SyntaxNode, offset: usize) -> Option<(SyntaxToken, Vec<SyntaxNode>)> {
    fn find(
        node: &SyntaxNode,
        offset: usize,
        inclusive_end: bool,
        path: &mut Vec<SyntaxNode>,
    ) -> Option<SyntaxToken> {
        for el in node.children_with_tokens() {
            match el {
                NodeOrToken::Token(t) => {
                    if t.kind().is_trivia() {
                        continue;
                    }
                    let (s, e) = token_range(&t);
                    if s <= offset && (offset < e || (inclusive_end && offset == e)) {
                        return Some(t);
                    }
                }
                NodeOrToken::Node(n) => {
                    let (s, e) = node_range(&n);
                    if s <= offset && offset <= e {
                        path.push(n.clone());
                        if let Some(t) = find(&n, offset, inclusive_end, path) {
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
    match find(root, offset, false, &mut path) {
        Some(t) => Some((t, path)),
        None => {
            let mut path = vec![root.clone()];
            find(root, offset, true, &mut path).map(|t| (t, path))
        }
    }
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
            sig_children(n).iter().rev().find_map(|e| match e {
                NodeOrToken::Token(t) if t.kind() == SyntaxKind::Ident => Some(t.text().to_owned()),
                _ => None,
            })
        }
        _ => None,
    }
}

/// ARG ノードの名前 (あれば) と名前トークンの範囲を返す。
/// ドット付き名 (`size_mode.width`) は "." 結合で 1 つの名前として返す。
fn arg_name(arg: &SyntaxNode) -> Option<(String, (usize, usize))> {
    let elems = sig_children(arg);
    // 名前 ("." 名前)* "=" の形か確認する。
    let mut i = 0usize;
    let mut joined = String::new();
    let mut range: Option<(usize, usize)> = None;
    loop {
        match elems.get(i) {
            // 行インデックス (DYNAMICGROUP の `loras.0.strength`) は2セグメント目以降で許可。
            Some(NodeOrToken::Token(tok))
                if tok.kind().is_name()
                    || (tok.kind() == SyntaxKind::Int && !joined.is_empty()) =>
            {
                if !joined.is_empty() {
                    joined.push('.');
                }
                joined.push_str(tok.text());
                let (s, e) = token_range(tok);
                range = Some(match range {
                    Some((ps, _)) => (ps, e),
                    None => (s, e),
                });
                i += 1;
            }
            _ => return None,
        }
        match elems.get(i) {
            Some(NodeOrToken::Token(eq)) if eq.kind() == SyntaxKind::Eq => {
                return range.map(|r| (joined, r));
            }
            Some(NodeOrToken::Token(dot)) if dot.kind() == SyntaxKind::Dot => {
                i += 1;
            }
            _ => return None,
        }
    }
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

/// ドット名 (`size_mode.width`) のサブ入力仕様を解決する (値補完用)。
fn spec_of_dotted(schema: &SchemaSet, class: &str, full: &str) -> Option<InputSpec> {
    let (head, rest) = full.split_once('.')?;
    let parent = spec_of(schema, class, head)?;
    let InputKind::Widget { spec: w, .. } = &parent.kind else {
        return None;
    };
    let segs: Vec<&str> = rest.split('.').collect();
    let kind = w.dynamic_sub_kind(&segs)?.clone();
    Some(InputSpec {
        name: full.to_owned(),
        kind,
    })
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
    let at = token_at(&root, offset).or_else(|| {
        // カーソルが空白の後 (例: `fmt = ` の末尾) でトークンに当たらない場合は
        // 直前の非空白文字の位置で取り直す (祖先関係はそのトークンのものを使う)。
        let mut p = offset;
        while p > 0 {
            match source[..p].chars().last() {
                Some(c) if c.is_whitespace() => p -= c.len_utf8(),
                _ => break,
            }
        }
        if p < offset && p > 0 {
            token_at(&root, p)
        } else {
            None
        }
    });

    // 前方単語と直前の文字
    let (prefix, word_start) = current_word(source, offset);
    let char_before = if word_start > 0 {
        source[..word_start].chars().last()
    } else {
        None
    };

    // 1. 文字列トークン内: 列挙値 (enum widget) / `.to_str(fmt = "...")` の形式名
    if let Some((tok, path)) = &at {
        if matches!(tok.kind(), SyntaxKind::Str | SyntaxKind::FStr) {
            if let Some(method) = fmt_call_method(path) {
                return if method == "to_int" {
                    color_int_format_items(&prefix)
                } else {
                    color_format_items(&prefix)
                };
            }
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
            // `comfy.math` 名前空間なら組み込み math 関数を候補にする。
            if alias_paths(source).get(base).map(String::as_str)
                == Some(comfyc_graph::MATH_LIBRARY_NAMESPACE)
            {
                return math_builtin_items(&prefix);
            }
            if let Some(schema) = schema {
                return class_items(schema, &prefix);
            }
            return Vec::new();
        }
        // それ以外はレシーバのメンバー (ノード出力レコードのフィールド /
        // 色の `.to_str()` 等) を型推論から提案する。
        // メソッドチェーン (`tint.to_str(...)` 等) にも効くよう、`.` の直前の
        // 式全体をレシーバとして評価する (member_items 参照)。
        let dot_pos = word_start - 1;
        return member_items(source, dot_pos, &prefix, schema);
    }

    // 3. ARG_LIST 内: 引数名 / 列挙値 / 変数
    if let Some((_, path)) = &at {
        if let Some(arg_list) = ancestor_of_kind(path, SyntaxKind::ArgList) {
            let class = ancestor_of_kind(path, SyntaxKind::CallExpr).and_then(callee_class);
            let prev_sig = source[..offset].chars().rev().find(|c| !c.is_whitespace());
            let after_open_or_comma = matches!(prev_sig, Some('(') | Some(','));
            // 現在の引数: 祖先の ARG、無ければカーソル直前の ARG (値が未入力のケース)
            let arg_node = ancestor_of_kind(path, SyntaxKind::Arg);
            let current_name = arg_node
                .and_then(|a| arg_name(a))
                .map(|(n, _)| n)
                .or_else(|| {
                    last_arg_before(arg_list, offset).and_then(|a| arg_name(&a).map(|(n, _)| n))
                });
            let on_name_token = arg_node
                .is_some_and(|a| arg_name(a).is_some_and(|(_, (s, e))| s <= offset && offset <= e));
            // math ライブラリ呼び出し内: 引数名は a/b、値位置では変数候補。
            if let Some(call) = ancestor_of_kind(path, SyntaxKind::CallExpr) {
                if let Some((alias, fname)) = callee_field_parts(call) {
                    if alias_paths(source).get(&alias).map(String::as_str)
                        == Some(comfyc_graph::MATH_LIBRARY_NAMESPACE)
                    {
                        if let Some(b) = comfyc_graph::math_builtin(&fname) {
                            if after_open_or_comma || on_name_token {
                                let params: &[&str] = if b.unary { &["a"] } else { &["a", "b"] };
                                let mut used: HashSet<String> = HashSet::new();
                                for elem in sig_children(arg_list) {
                                    if let NodeOrToken::Node(n) = &elem {
                                        if n.kind() == SyntaxKind::Arg {
                                            if let Some((n2, _)) = arg_name(n) {
                                                used.insert(n2);
                                            }
                                        }
                                    }
                                }
                                return params
                                    .iter()
                                    .filter(|p| !used.contains(**p))
                                    .map(|p| CompletionItem {
                                        label: (*p).to_owned(),
                                        kind: Some(CompletionItemKind::PROPERTY),
                                        detail: Some("int | float".to_owned()),
                                        ..Default::default()
                                    })
                                    .collect();
                            }
                            return variable_items(source, offset, &prefix);
                        }
                    }
                }
            }
            // `.to_str(...)` / `.to_int(...)`: 唯一の引数 `fmt` と色形式名を提案する。
            if let Some(call) = ancestor_of_kind(path, SyntaxKind::CallExpr) {
                if let Some((_, fname)) = callee_field_parts(call) {
                    if fname == "to_str" || fname == "to_int" {
                        if after_open_or_comma || on_name_token {
                            let fmt_used = sig_children(arg_list).iter().any(|e| {
                                if let NodeOrToken::Node(n) = e {
                                    if n.kind() == SyntaxKind::Arg {
                                        let (_, ae) = node_range(n);
                                        let is_current = arg_node
                                            .is_some_and(|a| node_range(a) == node_range(n));
                                        return !is_current
                                            && ae <= offset
                                            && arg_name(n).is_some_and(|(nm, _)| nm == "fmt");
                                    }
                                }
                                false
                            });
                            return if fmt_used {
                                Vec::new()
                            } else {
                                vec![to_str_fmt_item()]
                            };
                        }
                        if current_name.as_deref() == Some("fmt") {
                            return if fname == "to_int" {
                                color_int_format_items(&prefix)
                            } else {
                                color_format_items(&prefix)
                            };
                        }
                        return Vec::new();
                    }
                }
            }
            if let (Some(class), Some(schema)) = (&class, schema) {
                if !after_open_or_comma && !on_name_token {
                    if let Some(an) = &current_name {
                        let resolved = spec_of(schema, class, an)
                            .cloned()
                            .or_else(|| spec_of_dotted(schema, class, an));
                        if let Some(spec) = &resolved {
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

/// `use` エイリアス → パス (`comfy.math` 判定用)。
fn alias_paths(source: &str) -> HashMap<String, String> {
    let (file, _diags) = comfyc_syntax::parse_source(source);
    let mut paths = HashMap::new();
    for item in &file.items {
        if let Item::Use(u) = item {
            let alias = u
                .alias
                .clone()
                .or_else(|| u.path.last().cloned())
                .unwrap_or_default();
            if !alias.is_empty() {
                paths.insert(alias, u.path.join("."));
            }
        }
    }
    paths
}

/// math ライブラリ組み込み関数の補完候補。
fn math_builtin_items(prefix: &str) -> Vec<CompletionItem> {
    comfyc_graph::MATH_BUILTINS
        .iter()
        .filter(|b| b.name.starts_with(prefix))
        .map(|b| {
            let params = if b.unary { "a" } else { "a, b" };
            CompletionItem {
                label: b.name.to_owned(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some(format!("math.{}({params}) -> int | float", b.name)),
                documentation: markdown_doc(&format!(
                    "ComfyChanpuru math library (`{}`). Constant operands fold at \
                     compile time; runtime operands lower to a \
                     `ComfyMathExpression` node.",
                    b.expression
                )),
                ..Default::default()
            }
        })
        .collect()
}

/// ノード配下の IDENT トークンを出現順に再帰収集する。
/// チェーン (`make().to_str` のような入れ子の Field/Call) でも
/// 先頭と末尾を取り出せるようにするためのもの。
fn collect_ident_tokens(node: &SyntaxNode, out: &mut Vec<(String, (usize, usize))>) {
    for el in node.children_with_tokens() {
        match el {
            NodeOrToken::Token(t) => {
                if t.kind() == SyntaxKind::Ident {
                    out.push((t.text().to_owned(), token_range(&t)));
                }
            }
            NodeOrToken::Node(n) => collect_ident_tokens(&n, out),
        }
    }
}

/// CALL_EXPR の callee が `alias.Field` 形なら (alias, field) を返す。
/// チェーン呼び出し (`make().to_str(...)`) では先頭の識別子と
/// 最後のフィールド名 (`to_str`) を返す。
fn callee_field_parts(call: &SyntaxNode) -> Option<(String, String)> {
    let elems = sig_children(call);
    let callee = elems.first()?;
    let NodeOrToken::Node(n) = callee else {
        return None;
    };
    if n.kind() != SyntaxKind::FieldExpr {
        return None;
    }
    let mut idents = Vec::new();
    collect_ident_tokens(n, &mut idents);
    if idents.len() >= 2 {
        let field = idents.last()?.0.clone();
        Some((idents[0].0.clone(), field))
    } else {
        None
    }
}

// ---- メンバー補完 (`.` の後のフィールド / メソッド) ----

/// 色形式名 → 出力例 (`.to_str(fmt = ...)` の候補表示用)。
fn color_format_example(fmt: &str) -> &'static str {
    match fmt {
        "hex" => "\"#rrggbb\"",
        "hex_alpha" => "\"#rrggbbaa\"",
        "0x" => "\"0xrrggbb\"",
        "0x_alpha" => "\"0xrrggbbaa\"",
        "rgb" => "\"rgb(r, g, b)\"",
        "rgba" => "\"rgba(r, g, b, a)\"",
        "hsv" => "\"hsv(h, s%, v%)\"",
        "hsva" => "\"hsva(h, s%, v%, a)\"",
        _ => "",
    }
}

fn color_format_doc() -> String {
    let mut s = String::from("Color output format (constant string; default `\"hex\"`):\n");
    for fmt in comfyc_graph::COLOR_FORMATS {
        s.push_str(&format!("- `{fmt}` → `{}`\n", color_format_example(fmt)));
    }
    s.trim_end().to_owned()
}

fn color_format_items(prefix: &str) -> Vec<CompletionItem> {
    comfyc_graph::COLOR_FORMATS
        .iter()
        .filter(|f| f.starts_with(prefix))
        .map(|f| CompletionItem {
            label: (*f).to_owned(),
            kind: Some(CompletionItemKind::ENUM_MEMBER),
            detail: Some(color_format_example(f).to_owned()),
            documentation: markdown_doc(&format!(
                "`{f}` → {}\n\n{}",
                color_format_example(f),
                color_format_doc()
            )),
            ..Default::default()
        })
        .collect()
}

fn to_str_fmt_item() -> CompletionItem {
    CompletionItem {
        label: "fmt".to_owned(),
        kind: Some(CompletionItemKind::PROPERTY),
        detail: Some("str · optional".to_owned()),
        documentation: markdown_doc(&format!(
            "The only argument of `.to_str()` — the color output format.\n\n{}",
            color_format_doc()
        )),
        ..Default::default()
    }
}

fn to_str_method_doc() -> String {
    format!(
        "Converts a color value to `str` (no implicit conversion exists).\n\n{}",
        color_format_doc()
    )
}

fn to_str_method_item() -> CompletionItem {
    CompletionItem {
        label: "to_str".to_owned(),
        kind: Some(CompletionItemKind::METHOD),
        detail: Some("to_str(fmt = \"hex\") -> str".to_owned()),
        documentation: markdown_doc(&to_str_method_doc()),
        ..Default::default()
    }
}

fn color_int_format_example(fmt: &str) -> &'static str {
    match fmt {
        "rgb24" => "0xff0000",
        "rgba32" => "0xff0000ff",
        _ => "0xffff0000",
    }
}

fn color_int_format_doc() -> String {
    let mut s = "Integer output formats for `.to_int(fmt = ...)`:\n".to_owned();
    for fmt in comfyc_graph::COLOR_INT_FORMATS {
        s.push_str(&format!(
            "- `{fmt}` → `{}` (example for #ff0000)\n",
            color_int_format_example(fmt)
        ));
    }
    s.trim_end().to_owned()
}

fn color_int_format_items(prefix: &str) -> Vec<CompletionItem> {
    comfyc_graph::COLOR_INT_FORMATS
        .iter()
        .filter(|f| f.starts_with(prefix))
        .map(|f| CompletionItem {
            label: (*f).to_owned(),
            kind: Some(CompletionItemKind::ENUM_MEMBER),
            detail: Some(color_int_format_example(f).to_owned()),
            documentation: markdown_doc(&format!(
                "`{f}` → {}\n\n{}",
                color_int_format_example(f),
                color_int_format_doc()
            )),
            ..Default::default()
        })
        .collect()
}

fn to_int_method_doc() -> String {
    format!(
        "Converts a color value to `int` (24bit RGB or 32bit RGBA/ARGB).\n\n{}",
        color_int_format_doc()
    )
}

fn to_int_method_item() -> CompletionItem {
    CompletionItem {
        label: "to_int".to_owned(),
        kind: Some(CompletionItemKind::METHOD),
        detail: Some("to_int(fmt = \"rgb24\") -> int".to_owned()),
        documentation: markdown_doc(&to_int_method_doc()),
        ..Default::default()
    }
}

/// `path` が `.to_str(fmt = ...)` / `.to_int(fmt = ...)` の `fmt` 引数内ならメソッド名を返す。
fn fmt_call_method(path: &[SyntaxNode]) -> Option<String> {
    let arg = ancestor_of_kind(path, SyntaxKind::Arg)?;
    let (name, _) = arg_name(arg)?;
    if name != "fmt" {
        return None;
    }
    let call = ancestor_of_kind(path, SyntaxKind::CallExpr)?;
    let (_, f) = callee_field_parts(call)?;
    if f == "to_str" || f == "to_int" {
        Some(f.to_owned())
    } else {
        None
    }
}

/// 型からメンバーの候補を作る (レコードのフィールド / widget のメソッド / 色のメソッド)。
fn members_of_ty(ty: &Ty, prefix: &str) -> Vec<CompletionItem> {
    let lower = prefix.to_lowercase();
    let mut items = Vec::new();
    match ty {
        Ty::Color => {
            items.push(to_str_method_item());
            items.push(to_int_method_item());
        }
        Ty::Record(fields) => {
            for (name, fty) in fields {
                items.push(CompletionItem {
                    label: name.clone(),
                    kind: Some(CompletionItemKind::FIELD),
                    detail: Some(fty.to_string()),
                    ..Default::default()
                });
            }
        }
        _ => {}
    }
    items
        .into_iter()
        .filter(|i| i.label.to_lowercase().starts_with(&lower))
        .collect()
}

/// `.` の直前の式 (レシーバ) の型を推論する。
///
/// まず AST から「span の末尾が `.` の位置に一致する式」を探す (let 値や
/// 引数値の中ではパーサ回復後もレシーバが残る)。見つからない場合
/// (ブロック末尾式の `tint.` のように回復で消える位置) はテキストを
/// 後方走査してレシーバを取り出し、単独式としてパースし直す。
fn receiver_ty_at(source: &str, dot_pos: usize, schema: Option<&SchemaSet>) -> Option<Ty> {
    let (file, _diags) = comfyc_syntax::parse_source(source);
    let decl = file.items.iter().find_map(|i| match i {
        Item::Decl(d) if d.span.start <= dot_pos && dot_pos <= d.span.end => Some(d),
        _ => None,
    })?;
    let bindings = bindings_upto(source, &file, dot_pos);
    let aliases = aliases_of(&file);
    let expr = find_expr_ending_at_in_block(&decl.body, dot_pos).or_else(|| {
        let (s, e) = receiver_text_span(source, dot_pos)?;
        parse_expr_text(&source[s..e])
    })?;
    infer_typed(
        &expr,
        &bindings,
        &file,
        schema,
        &aliases,
        0,
        &mut Vec::new(),
    )
}

fn member_items(
    source: &str,
    dot_pos: usize,
    prefix: &str,
    schema: Option<&SchemaSet>,
) -> Vec<CompletionItem> {
    let Some(ty) = receiver_ty_at(source, dot_pos, schema) else {
        return Vec::new();
    };
    members_of_ty(&ty, prefix)
}

fn find_expr_ending_at_in_block(block: &Block, end: usize) -> Option<Expr> {
    for stmt in &block.stmts {
        let hit = match &stmt.kind {
            StmtKind::Let { value, .. } => find_expr_ending_at(value, end),
            StmtKind::Expr(e) => find_expr_ending_at(e, end),
            StmtKind::For { iter, body, .. } => {
                find_expr_ending_at(iter, end).or_else(|| find_expr_ending_at_in_block(body, end))
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => find_expr_ending_at(cond, end)
                .or_else(|| find_expr_ending_at_in_block(then_block, end))
                .or_else(|| {
                    else_block
                        .as_ref()
                        .and_then(|b| find_expr_ending_at_in_block(b, end))
                }),
        };
        if hit.is_some() {
            return hit;
        }
    }
    block
        .trailing
        .as_ref()
        .and_then(|t| find_expr_ending_at(t, end))
}

fn find_expr_ending_at(expr: &Expr, end: usize) -> Option<Expr> {
    let child_hit = match &expr.kind {
        ExprKind::Field { base, .. } => find_expr_ending_at(base, end),
        ExprKind::Call { callee, args } => find_expr_ending_at(callee, end)
            .or_else(|| args.iter().find_map(|a| find_expr_ending_at(&a.value, end))),
        ExprKind::List(items) => items.iter().find_map(|e| find_expr_ending_at(e, end)),
        ExprKind::Range { start, end: e2, .. } => {
            find_expr_ending_at(start, end).or_else(|| find_expr_ending_at(e2, end))
        }
        ExprKind::Unary { expr, .. } => find_expr_ending_at(expr, end),
        ExprKind::Binary { lhs, rhs, .. } => {
            find_expr_ending_at(lhs, end).or_else(|| find_expr_ending_at(rhs, end))
        }
        _ => None,
    };
    if child_hit.is_some() {
        return child_hit;
    }
    if expr.span.end == end {
        Some(expr.clone())
    } else {
        None
    }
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
fn receiver_text_span(s: &str, dot_pos: usize) -> Option<(usize, usize)> {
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

/// 式テキストを単独でパースして AST 式を取り出す (レシーバ評価用)。
fn parse_expr_text(text: &str) -> Option<Expr> {
    if text.trim().is_empty() {
        return None;
    }
    let wrapped = format!("pub graph __member_probe__() {{ let __r = {text} }}");
    let (file, _diags) = comfyc_syntax::parse_source(&wrapped);
    for item in &file.items {
        if let Item::Decl(d) = item {
            for stmt in &d.body.stmts {
                if let StmtKind::Let { value, .. } = &stmt.kind {
                    if matches!(&value.kind, ExprKind::Ident(n) if n.is_empty() || n == ".") {
                        return None;
                    }
                    return Some(value.clone());
                }
            }
        }
    }
    None
}

fn socket_ty_like(name: &str) -> Ty {
    // comfyc-typeck の socket_ty と同じ規則 (プリミティブ出力の写像)。
    match name {
        "*" => Ty::Any,
        "INT" => Ty::Int,
        "FLOAT" => Ty::Float,
        "STRING" => Ty::Str,
        "BOOLEAN" => Ty::Bool,
        other => Ty::Socket(other.to_uppercase()),
    }
}

fn node_call_ty(class: &str, schema: &SchemaSet) -> Option<Ty> {
    let ns = schema.get(class)?;
    Some(match ns.outputs.len() {
        0 => Ty::Unit,
        1 => socket_ty_like(&ns.outputs[0]),
        _ => Ty::Record(
            ns.output_names
                .iter()
                .zip(ns.outputs.iter())
                .map(|(n, t)| (n.to_lowercase(), socket_ty_like(t)))
                .collect(),
        ),
    })
}

fn alias_path_of(file: &File, alias: &str) -> Option<String> {
    for item in &file.items {
        if let Item::Use(u) = item {
            let a = u
                .alias
                .clone()
                .or_else(|| u.path.last().cloned())
                .unwrap_or_default();
            if a == alias {
                return Some(u.path.join("."));
            }
        }
    }
    None
}

/// 補完/hover/signature 用の浅い型推論 (`Ty` を返す版)。
/// 型検査そのものは typeck の領分で、ここは「候補を出すために十分な精度」でよい。
fn infer_typed(
    expr: &Expr,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
    depth: usize,
    seen: &mut Vec<usize>,
) -> Option<Ty> {
    if depth > 8 {
        return None;
    }
    match &expr.kind {
        ExprKind::Int(_) => Some(Ty::Int),
        ExprKind::Float(_) => Some(Ty::Float),
        ExprKind::Str(_) | ExprKind::FString(_) => Some(Ty::Str),
        ExprKind::Bool(_) => Some(Ty::Bool),
        ExprKind::Ident(name) => {
            let Some(b) = bindings.iter().rev().find(|b| &b.name == name) else {
                // 束縛が無い `random` は seed リテラル (typeck と同じ規則)。
                return if name == "random" {
                    Some(Ty::Seed)
                } else {
                    None
                };
            };
            if seen.contains(&b.span.start) {
                return None;
            }
            if let Some(te) = &b.ty {
                return Some(ty_from_type_expr(te));
            }
            seen.push(b.span.start);
            let out = match b.kind {
                BindingKind::Let => b.init.as_ref().and_then(|init| {
                    infer_typed(init, bindings, file, schema, aliases, depth + 1, seen)
                }),
                BindingKind::For => match b.iter.as_ref() {
                    Some(iter) => {
                        match infer_typed(iter, bindings, file, schema, aliases, depth + 1, seen) {
                            Some(Ty::List(elem)) => Some(*elem),
                            _ => None,
                        }
                    }
                    None => None,
                },
                BindingKind::Param => None,
            };
            seen.pop();
            out
        }
        ExprKind::Field { base, name, .. } => {
            if let ExprKind::Ident(a) = &base.kind {
                if aliases.contains(a) {
                    return None; // 名前空間パスは値ではない
                }
            }
            let bt = infer_typed(base, bindings, file, schema, aliases, depth + 1, seen)?;
            match bt.unraw().clone() {
                Ty::Record(fields) => fields
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(name))
                    .map(|(_, t)| t.clone()),
                _ => None,
            }
        }
        ExprKind::Call { callee, args } => {
            match &callee.kind {
                ExprKind::Field { base, name, .. } => {
                    if name == "to_str" || name == "to_int" {
                        let want_int = name == "to_int";
                        return match infer_typed(
                            base,
                            bindings,
                            file,
                            schema,
                            aliases,
                            depth + 1,
                            seen,
                        )? {
                            t if matches!(t.unraw(), Ty::Color) => {
                                Some(if want_int { Ty::Int } else { Ty::Str })
                            }
                            _ => None,
                        };
                    }
                    if let ExprKind::Ident(alias) = &base.kind {
                        if aliases.contains(alias) {
                            if alias_path_of(file, alias).as_deref()
                                == Some(comfyc_graph::MATH_LIBRARY_NAMESPACE)
                            {
                                // math 関数の戻り値 (int | float の近似)
                                let any_float = args.iter().any(|a| {
                                    matches!(
                                        infer_typed(
                                            &a.value,
                                            bindings,
                                            file,
                                            schema,
                                            aliases,
                                            depth + 1,
                                            &mut Vec::new(),
                                        ),
                                        Some(Ty::Float) | Some(Ty::RefinedFloat { .. })
                                    )
                                });
                                return Some(if any_float { Ty::Float } else { Ty::Int });
                            }
                            let schema = schema?;
                            return node_call_ty(name, schema);
                        }
                    }
                    None
                }
                ExprKind::Ident(fname) => {
                    if fname == "fixed" || fname == "increment" {
                        return Some(Ty::Seed);
                    }
                    if let Some(decl) = file.items.iter().find_map(|i| match i {
                        Item::Decl(d) if &d.name == fname => Some(d),
                        _ => None,
                    }) {
                        if let Some(ret) = &decl.ret_ty {
                            return Some(ty_from_type_expr(ret));
                        }
                        return None;
                    }
                    let schema = schema?;
                    node_call_ty(fname, schema)
                }
                _ => None,
            }
        }
        ExprKind::List(items) => {
            let elem = items
                .first()
                .and_then(|e| infer_typed(e, bindings, file, schema, aliases, depth + 1, seen));
            Some(Ty::List(Box::new(elem.unwrap_or(Ty::Unknown))))
        }
        ExprKind::Record(fields) => {
            let tys = fields
                .iter()
                .map(|(name, _, value)| {
                    (
                        name.clone(),
                        infer_typed(value, bindings, file, schema, aliases, depth + 1, seen)
                            .unwrap_or(Ty::Unknown),
                    )
                })
                .collect();
            Some(Ty::Record(tys))
        }
        ExprKind::Range { start, .. } => {
            let is_float = matches!(
                infer_typed(start, bindings, file, schema, aliases, depth + 1, seen),
                Some(Ty::Float) | Some(Ty::RefinedFloat { .. })
            );
            Some(Ty::List(Box::new(if is_float {
                Ty::Float
            } else {
                Ty::Int
            })))
        }
        ExprKind::Unary { op, expr } => match op {
            UnOp::Not => Some(Ty::Bool),
            UnOp::Neg => infer_typed(expr, bindings, file, schema, aliases, depth + 1, seen),
        },
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Eq
            | BinOp::Ne
            | BinOp::Lt
            | BinOp::Le
            | BinOp::Gt
            | BinOp::Ge
            | BinOp::And
            | BinOp::Or => Some(Ty::Bool),
            _ => {
                let floatish = |e: &Expr| {
                    matches!(
                        infer_typed(
                            e,
                            bindings,
                            file,
                            schema,
                            aliases,
                            depth + 1,
                            &mut Vec::new()
                        ),
                        Some(Ty::Float) | Some(Ty::RefinedFloat { .. })
                    )
                };
                Some(if floatish(rhs) || floatish(lhs) {
                    Ty::Float
                } else {
                    Ty::Int
                })
            }
        },
    }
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
            let mut s = if w.dynamic_choices.is_some() {
                // 選択肢キーを添えて DYNAMICCOMBO であることを示す。
                let keys: Vec<String> = w
                    .options
                    .as_ref()
                    .map(|opts| opts.iter().map(const_display).collect())
                    .unwrap_or_default();
                if keys.is_empty() {
                    "dynamic combo".to_owned()
                } else {
                    format!("dynamic combo ({})", keys.join(" | "))
                }
            } else {
                schema_type_display(ty)
            };
            if let Some(def) = &w.default {
                s.push_str(&format!(" = {}", const_display(def)));
            }
            if let Some(range) = &w.range {
                let lo = range.min.as_ref().map(const_display).unwrap_or_default();
                let hi = range.max.as_ref().map(const_display).unwrap_or_default();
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

fn arg_name_items(arg_list: &SyntaxNode, class: &str, schema: &SchemaSet) -> Vec<CompletionItem> {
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
    let mut pushed: HashSet<String> = HashSet::new();
    for (spec, required) in ns
        .inputs_required
        .iter()
        .map(|s| (s, true))
        .chain(ns.inputs_optional.iter().map(|s| (s, false)))
    {
        if !used.contains(&spec.name) {
            let tooltip = match &spec.kind {
                InputKind::Widget { spec: w, .. } => w.tooltip.clone(),
                _ => None,
            };
            pushed.insert(spec.name.clone());
            items.push(CompletionItem {
                label: spec.name.clone(),
                kind: Some(CompletionItemKind::PROPERTY),
                detail: Some(spec_detail(spec, required)),
                documentation: tooltip.and_then(|t| markdown_doc(&t)),
                ..Default::default()
            });
        }
        // DYNAMICGROUP の行フィールドもドット名で提案する (`loras.0.strength` 等)。
        if let InputKind::Widget { spec: w, .. } = &spec.kind {
            if let Some(tpl) = &w.dynamic_group {
                for idx in [0u32, 1] {
                    if idx >= tpl.max {
                        break;
                    }
                    for f in &tpl.fields {
                        let label = format!("{}.{idx}.{}", spec.name, f.name);
                        if used.contains(&label) || !pushed.insert(label.clone()) {
                            continue;
                        }
                        let tmp = InputSpec {
                            name: label.clone(),
                            kind: f.kind.clone(),
                        };
                        let tooltip = match &f.kind {
                            InputKind::Widget { spec: sw, .. } => sw.tooltip.clone(),
                            _ => None,
                        };
                        items.push(CompletionItem {
                            label,
                            kind: Some(CompletionItemKind::PROPERTY),
                            detail: Some(spec_detail(&tmp, f.required)),
                            documentation: tooltip.and_then(|t| markdown_doc(&t)),
                            ..Default::default()
                        });
                    }
                }
            }
        }
        // DYNAMICCOMBO のサブ入力もドット名で提案する (全選択肢の和集合, 入れ子含む)。
        if let InputKind::Widget { spec: w, .. } = &spec.kind {
            if w.dynamic_choices.is_some() {
                let mut subs: Vec<(String, InputKind, bool, Option<String>)> = Vec::new();
                collect_dynamic_sub_items(w, &spec.name, &mut subs);
                for (label, kind, sub_required, tooltip) in subs {
                    if used.contains(&label) || !pushed.insert(label.clone()) {
                        continue;
                    }
                    let tmp = InputSpec {
                        name: label.clone(),
                        kind,
                    };
                    items.push(CompletionItem {
                        label,
                        kind: Some(CompletionItemKind::PROPERTY),
                        detail: Some(spec_detail(&tmp, sub_required)),
                        documentation: tooltip.and_then(|t| markdown_doc(&t)),
                        ..Default::default()
                    });
                }
            }
        }
    }
    items
}

/// DYNAMICCOMBO のサブ入力 (ドット名, 入れ子含む) を重複除去して集める。
fn collect_dynamic_sub_items(
    w: &comfyc_schema::WidgetSpec,
    prefix: &str,
    out: &mut Vec<(String, InputKind, bool, Option<String>)>,
) {
    let Some(choices) = &w.dynamic_choices else {
        return;
    };
    let mut seen: HashSet<&str> = HashSet::new();
    for choice in choices {
        for sub in &choice.inputs {
            if !seen.insert(sub.name.as_str()) {
                continue;
            }
            let label = format!("{prefix}.{}", sub.name);
            let tooltip = match &sub.kind {
                InputKind::Widget { spec: sw, .. } => sw.tooltip.clone(),
                _ => None,
            };
            out.push((label.clone(), sub.kind.clone(), sub.required, tooltip));
            if let InputKind::Widget { spec: sw, .. } = &sub.kind {
                if sw.dynamic_choices.is_some() {
                    collect_dynamic_sub_items(sw, &label, out);
                }
            }
        }
    }
}

fn enum_items_for_spec(spec: &InputSpec) -> Option<Vec<CompletionItem>> {
    let InputKind::Widget {
        ty: SchemaTypeRef::Enum { options },
        ..
    } = &spec.kind
    else {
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

fn enum_value_items(
    path: &[SyntaxNode],
    schema: Option<&SchemaSet>,
) -> Option<Vec<CompletionItem>> {
    let schema = schema?;
    let class = ancestor_of_kind(path, SyntaxKind::CallExpr).and_then(callee_class)?;
    let arg = ancestor_of_kind(path, SyntaxKind::Arg)?;
    let (arg_name, _) = arg_name(arg)?;
    let spec = spec_of(schema, &class, &arg_name)
        .cloned()
        .or_else(|| spec_of_dotted(schema, &class, &arg_name))?;
    enum_items_for_spec(&spec)
}

fn is_callee_token(tok: &SyntaxToken, path: &[SyntaxNode]) -> bool {
    // トークンが CALL_EXPR の callee 要素そのものか
    let Some(call) = path.iter().rev().find(|n| n.kind() == SyntaxKind::CallExpr) else {
        return false;
    };
    let elems = sig_children(call);
    let Some(first) = elems.first() else {
        return false;
    };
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
            StmtKind::If {
                then_block,
                else_block,
                ..
            } => {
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
    let offset = snap_offset(source, offset);
    let (green, _diags) = parse_cst(source);
    let root = SyntaxNode::new_root(green);
    let (_tok, path) = token_at(&root, offset)?;
    let arg_list = ancestor_of_kind(&path, SyntaxKind::ArgList)?;
    // メソッド (`.get()` / `.to_str()`)・math 関数・ユーザー fn を先に見る
    // (スキーマなしでもヒントが出る)。
    if let Some(help) = method_or_fn_signature_help(source, offset, &path, arg_list, schema) {
        return Some(help);
    }
    let schema = schema?;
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
            NodeOrToken::Token(t) if t.kind() == SyntaxKind::Ident => Some(t.text().to_owned()),
            _ => None,
        })
    });
    let active = current_name
        .as_ref()
        .and_then(|cn| ordered.iter().position(|s| &s.name == cn))
        .or_else(|| {
            current_partial
                .as_ref()
                .and_then(|p| ordered.iter().position(|s| s.name.starts_with(p.as_str())))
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
                .map(|t| {
                    Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: t,
                    })
                })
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

fn make_signature_help(
    label: String,
    documentation: Option<String>,
    parameters: Vec<ParameterInformation>,
    active: Option<u32>,
) -> SignatureHelp {
    SignatureHelp {
        signatures: vec![SignatureInformation {
            label,
            documentation: documentation.and_then(|d| markdown_doc(&d)),
            parameters: Some(parameters),
            active_parameter: active,
        }],
        active_signature: Some(0),
        active_parameter: active,
    }
}

/// 現在の引数のインデックス: 名前付き引数の位置 > 完了した引数の個数。
fn active_param_index(
    path: &[SyntaxNode],
    arg_list: &SyntaxNode,
    offset: usize,
    names: &[String],
) -> Option<u32> {
    let current = ancestor_of_kind(path, SyntaxKind::Arg)
        .and_then(|a| arg_name(a))
        .map(|(n, _)| n)
        .or_else(|| last_arg_before(arg_list, offset).and_then(|a| arg_name(&a).map(|(n, _)| n)));
    if let Some(name) = current {
        if let Some(pos) = names.iter().position(|n| n == &name) {
            return Some(pos as u32);
        }
    }
    let done = sig_children(arg_list)
        .iter()
        .filter(|e| match e {
            NodeOrToken::Node(n) if n.kind() == SyntaxKind::Arg => node_range(n).1 <= offset,
            _ => false,
        })
        .count();
    if names.is_empty() {
        None
    } else {
        Some((done.min(names.len() - 1)) as u32)
    }
}

/// `.get()` / `.to_str()` / math 関数 / ユーザー fn 呼び出しの signature help。
/// ノード呼び出しは呼び出し側 (スキーマ分岐) が処理する。
fn method_or_fn_signature_help(
    source: &str,
    offset: usize,
    path: &[SyntaxNode],
    arg_list: &SyntaxNode,
    schema: Option<&SchemaSet>,
) -> Option<SignatureHelp> {
    let call = ancestor_of_kind(path, SyntaxKind::CallExpr)?;
    let elems = sig_children(call);
    let callee = elems.first()?;
    match callee {
        NodeOrToken::Node(n) if n.kind() == SyntaxKind::FieldExpr => {
            let mut idents: Vec<(String, (usize, usize))> = Vec::new();
            collect_ident_tokens(n, &mut idents);
            if idents.len() < 2 {
                return None;
            }
            let (fname, (fname_start, _)) = idents.last()?;
            let (alias, _) = &idents[0];
            // math ライブラリ関数
            if alias_path_of_source(source, alias).as_deref()
                == Some(comfyc_graph::MATH_LIBRARY_NAMESPACE)
            {
                if let Some(b) = comfyc_graph::math_builtin(fname) {
                    let names: Vec<String> = if b.unary {
                        vec!["a".to_owned()]
                    } else {
                        vec!["a".to_owned(), "b".to_owned()]
                    };
                    let active = active_param_index(path, arg_list, offset, &names);
                    let params = names
                        .iter()
                        .map(|nm| ParameterInformation {
                            label: ParameterLabel::Simple(nm.clone()),
                            documentation: markdown_doc("int | float"),
                        })
                        .collect();
                    return Some(make_signature_help(
                        format!("math.{fname}({}) -> int | float", names.join(", ")),
                        Some(format!(
                            "ComfyChanpuru math library (`{}`). Constant operands fold at \
                             compile time; runtime operands lower to a \
                             `ComfyMathExpression` node.",
                            b.expression
                        )),
                        params,
                        active,
                    ));
                }
                return None;
            }
            if fname != "to_str" && fname != "to_int" {
                return None;
            }
            // レシーバ式を取り出して型を見る (例: `tint.get` → `tint`、
            // `make().to_str` → `make()`)。
            let (callee_start, _) = node_range(n);
            let receiver_text = source
                .get(callee_start..*fname_start)?
                .trim_end()
                .trim_end_matches('.');
            let receiver = parse_expr_text(receiver_text)?;
            let (file, _diags) = comfyc_syntax::parse_source(source);
            let bindings = bindings_upto(source, &file, offset);
            let aliases = aliases_of(&file);
            let base_ty = infer_typed(
                &receiver,
                &bindings,
                &file,
                schema,
                &aliases,
                0,
                &mut Vec::new(),
            )?;
            // to_str / to_int
            if matches!(base_ty.unraw(), Ty::Color) {
                let (label, doc, fmt_doc) = if fname == "to_int" {
                    (
                        "to_int(fmt: str) -> int".to_owned(),
                        to_int_method_doc(),
                        color_int_format_doc(),
                    )
                } else {
                    (
                        "to_str(fmt: str) -> str".to_owned(),
                        to_str_method_doc(),
                        color_format_doc(),
                    )
                };
                return Some(make_signature_help(
                    label,
                    Some(doc),
                    vec![ParameterInformation {
                        label: ParameterLabel::Simple("fmt".to_owned()),
                        documentation: markdown_doc(&fmt_doc),
                    }],
                    Some(0),
                ));
            }
            None
        }
        NodeOrToken::Token(t) if t.kind() == SyntaxKind::Ident => {
            let fname = t.text();
            let (file, _diags) = comfyc_syntax::parse_source(source);
            let decl = file.items.iter().find_map(|i| match i {
                Item::Decl(d) if d.name == fname => Some(d),
                _ => None,
            })?;
            let names: Vec<String> = decl.params.iter().map(|p| p.name.clone()).collect();
            let active = active_param_index(path, arg_list, offset, &names);
            let parameters: Vec<ParameterInformation> = decl
                .params
                .iter()
                .map(|p| {
                    let mut doc = format!("`{}: {}`", p.name, fmt_type(&p.ty));
                    if let Some(def) = &p.default {
                        if let Some(slice) = source.get(def.span.start..def.span.end) {
                            doc.push_str(&format!(
                                " = {}",
                                slice.split_whitespace().collect::<Vec<_>>().join(" ")
                            ));
                        }
                    }
                    ParameterInformation {
                        label: ParameterLabel::Simple(p.name.clone()),
                        documentation: markdown_doc(&doc),
                    }
                })
                .collect();
            let kind_word = match decl.kind {
                DeclKind::Graph => "pub graph",
                DeclKind::Fn => "fn",
            };
            let label_params: Vec<String> = decl
                .params
                .iter()
                .map(|p| format!("{}: {}", p.name, fmt_type(&p.ty)))
                .collect();
            let ret = match &decl.ret_ty {
                Some(rt) => format!(" -> {}", fmt_type(rt)),
                None => String::new(),
            };
            Some(make_signature_help(
                format!("{kind_word} {fname}({}){ret}", label_params.join(", ")),
                Some(decl_signature_hover(source, decl)),
                parameters,
                active,
            ))
        }
        _ => None,
    }
}

fn alias_path_of_source(source: &str, alias: &str) -> Option<String> {
    let (file, _diags) = comfyc_syntax::parse_source(source);
    alias_path_of(&file, alias)
}

// ---- hover ----

pub fn hover_at(source: &str, offset: usize, schema: Option<&SchemaSet>) -> Option<Hover> {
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
                            let required = schema.get(&class).is_some_and(|ns| {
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
                let value = format!("### `{}`\n\n`{}: {}`", p.name, p.name, fmt_type(&p.ty));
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

    let tok_text = tok.text().to_owned();
    let mk_hover = |value: String| {
        Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value,
            }),
            range: Some(range),
        })
    };

    // 4a. `.to_str(fmt = ...)` / `.to_int(fmt = ...)` の `fmt` 引数名と形式値の文字列
    if let Some(method) = fmt_call_method(&path) {
        let on_fmt_name = ancestor_of_kind(&path, SyntaxKind::Arg)
            .and_then(|a| arg_name(a))
            .is_some_and(|(_, (s, e))| s == ts && e == te);
        if on_fmt_name {
            return mk_hover(if method == "to_int" {
                format!(
                    "### `to_int(fmt = ...)`\n\nThe only argument of `.to_int()` — the color integer format (constant string; omitted means `\"rgb24\"`).\n\n{}",
                    color_int_format_doc()
                )
            } else {
                format!(
                    "### `to_str(fmt = ...)`\n\nThe only argument of `.to_str()` — the color output format (constant string; omitted means `\"hex\"`).\n\n{}",
                    color_format_doc()
                )
            });
        }
        if matches!(tok.kind(), SyntaxKind::Str | SyntaxKind::FStr) {
            let value = tok.text().trim_matches('"');
            if method == "to_int" && comfyc_graph::COLOR_INT_FORMATS.contains(&value) {
                return mk_hover(format!(
                    "### `\"{value}\"`\n\nColor int format `{value}` → `{}` (example for #ff0000)\n\n{}",
                    color_int_format_example(value),
                    color_int_format_doc()
                ));
            }
            if comfyc_graph::COLOR_FORMATS.contains(&value) {
                return mk_hover(format!(
                    "### `\"{value}\"`\n\nColor format `{value}` → `{}`\n\n{}",
                    color_format_example(value),
                    color_format_doc()
                ));
            }
            return mk_hover(format!(
                "### color format\n\n{}\n\nUnknown format `{value}` — completion (`fmt = \"` の後) lists the accepted names.",
                color_format_doc()
            ));
        }
    }

    // 4b. メソッド名 `.to_str()` / `.to_int()`
    if tok_text == "to_str" || tok_text == "to_int" {
        for item in &file.items {
            let Item::Decl(d) = item else { continue };
            if let Some((base, field)) = find_field_in_block(&d.body, ts, te) {
                if field != tok_text {
                    continue;
                }
                let bindings = bindings_upto(source, &file, ts);
                let aliases = aliases_of(&file);
                let Some(base_ty) = infer_typed(
                    &base,
                    &bindings,
                    &file,
                    schema,
                    &aliases,
                    0,
                    &mut Vec::new(),
                ) else {
                    continue;
                };
                if matches!(base_ty.unraw(), Ty::Color) {
                    return mk_hover(if tok_text == "to_int" {
                        format!(
                            "### `to_int(fmt = ...)`\n\n`{base_ty}` → `int`\n\n{}",
                            to_int_method_doc()
                        )
                    } else {
                        format!(
                            "### `to_str(fmt = ...)`\n\n`{base_ty}` → `str`\n\n{}",
                            to_str_method_doc()
                        )
                    });
                }
            }
        }
    }

    // 4. 宣言名 (graph/fn) と helper 呼び出し
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        let is_decl_name = d.name_span.start == ts && d.name_span.end == te;
        let is_call_site = d.name == tok_text && source[te..].trim_start().starts_with('(');
        if is_decl_name || is_call_site {
            return mk_hover(decl_signature_hover(source, d));
        }
    }

    // 5. フィールドアクセス (ckpt.model 等)
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        if let Some((base, field)) = find_field_in_block(&d.body, ts, te) {
            let bindings = bindings_upto(source, &file, ts);
            let aliases = aliases_of(&file);
            let ty = infer_field_ty(&base, &field, &bindings, &file, schema, &aliases);
            let base_text = source
                .get(base.span.start..base.span.end)
                .unwrap_or("")
                .trim()
                .to_owned();
            let mut value = format!("### `{}.{}`\n", base_text, field);
            if let Some(ty) = &ty {
                value.push_str(&format!("\n`{ty}`\n"));
            }
            if let Some(class) = call_class_of(&base, &bindings, &file, schema, &aliases) {
                let out_name = schema
                    .and_then(|s| s.get(&class))
                    .and_then(|ns| {
                        ns.output_names
                            .iter()
                            .find(|n| n.eq_ignore_ascii_case(&field))
                            .cloned()
                    })
                    .unwrap_or_else(|| field.clone());
                value.push_str(&format!("\n`{class}` output `{out_name}`"));
            } else if let ExprKind::Ident(base_name) = &base.kind {
                value.push_str(&format!("\nfield of `{base_name}`"));
            }
            return mk_hover(value.trim_end().to_owned());
        }
    }

    // 6. use エイリアス (宣言側と `alias.Class` の基部)
    {
        let aliases = aliases_of(&file);
        if aliases.contains(&tok_text) {
            let in_use = file.items.iter().any(|i| {
                let Item::Use(u) = i else { return false };
                u.span.start <= ts && te <= u.span.end
            });
            let before_dot = source[te..].starts_with('.');
            if in_use || before_dot {
                for item in &file.items {
                    let Item::Use(u) = item else { continue };
                    let alias = u
                        .alias
                        .clone()
                        .unwrap_or_else(|| u.path.last().cloned().unwrap_or_default());
                    if alias == tok_text {
                        let use_text = if u.alias.is_some() {
                            format!("use {} as {}", u.path.join("."), tok_text)
                        } else {
                            format!("use {}", u.path.join("."))
                        };
                        return mk_hover(format!("### `{}`\n\n`{}`", tok_text, use_text));
                    }
                }
            }
        }
    }

    // 7. 変数 (パラメータ / let / for の使用箇所と宣言箇所)
    if let Some(binding) = binding_at(&file, &tok_text, ts) {
        let bindings = bindings_upto(source, &file, ts);
        let aliases = aliases_of(&file);
        let ty = binding_ty_display(&binding, &bindings, &file, schema, &aliases);
        let mut value = format!("### `{}`\n", binding.name);
        if let Some(ty) = &ty {
            value.push_str(&format!("\n`{}: {}`\n", binding.name, ty));
        }
        let where_part = match binding.kind {
            BindingKind::Param => format!("parameter of `{}`", binding.decl_name),
            BindingKind::Let => format!("let binding in `{}`", binding.decl_name),
            BindingKind::For => format!("for variable in `{}`", binding.decl_name),
        };
        value.push_str(&format!("\n{where_part}"));
        let init_expr = match binding.kind {
            BindingKind::Let => binding.init.as_ref(),
            BindingKind::For => binding.iter.as_ref(),
            BindingKind::Param => binding.default.as_ref(),
        };
        if let Some(e) = init_expr {
            if let Some(slice) = source.get(e.span.start..e.span.end) {
                let one_line = slice.split_whitespace().collect::<Vec<_>>().join(" ");
                let shown: String = one_line.chars().take(80).collect();
                let suffix = if one_line.chars().count() > 80 {
                    "…"
                } else {
                    ""
                };
                let label = match binding.kind {
                    BindingKind::Param => "default",
                    BindingKind::For => "over",
                    BindingKind::Let => "=",
                };
                value.push_str(&format!("\n\n{label} `{shown}{suffix}`"));
            }
        }
        return mk_hover(value.trim_end().to_owned());
    }

    None
}

// ---- hover 拡張用のスコープ/推論ヘルパー ----

#[derive(Debug, Clone, Copy, PartialEq)]
enum BindingKind {
    Param,
    Let,
    For,
}

#[derive(Debug, Clone)]
struct BindingInfo {
    name: String,
    span: Span,
    kind: BindingKind,
    ty: Option<TypeExpr>,
    init: Option<Expr>,
    iter: Option<Expr>,
    default: Option<Expr>,
    decl_name: String,
}

fn aliases_of(file: &File) -> HashSet<String> {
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

/// `offset` を含む宣言のスコープで見える束縛を出現順に集める
/// (パラメータ→文の順。入れ子はおよその近似でよい hover 用途)。
fn bindings_upto(_source: &str, file: &File, offset: usize) -> Vec<BindingInfo> {
    let mut out = Vec::new();
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        if !(d.span.start <= offset && offset <= d.span.end) {
            continue;
        }
        for p in &d.params {
            out.push(BindingInfo {
                name: p.name.clone(),
                span: p.name_span,
                kind: BindingKind::Param,
                ty: Some(p.ty.clone()),
                init: None,
                iter: None,
                default: p.default.clone(),
                decl_name: d.name.clone(),
            });
        }
        collect_bindings(&d.body, offset, &d.name, &mut out);
    }
    out
}

fn collect_bindings(block: &Block, offset: usize, decl_name: &str, out: &mut Vec<BindingInfo>) {
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Let {
                name,
                name_span,
                ty,
                value,
            } => {
                if name_span.start <= offset {
                    out.push(BindingInfo {
                        name: name.clone(),
                        span: *name_span,
                        kind: BindingKind::Let,
                        ty: ty.clone(),
                        init: Some(value.clone()),
                        iter: None,
                        default: None,
                        decl_name: decl_name.to_owned(),
                    });
                }
            }
            StmtKind::For {
                var,
                var_span,
                iter,
                body,
            } => {
                if var_span.start <= offset {
                    out.push(BindingInfo {
                        name: var.clone(),
                        span: *var_span,
                        kind: BindingKind::For,
                        ty: None,
                        init: None,
                        iter: Some(iter.clone()),
                        default: None,
                        decl_name: decl_name.to_owned(),
                    });
                    collect_bindings(body, offset, decl_name, out);
                }
            }
            StmtKind::If {
                then_block,
                else_block,
                ..
            } => {
                collect_bindings(then_block, offset, decl_name, out);
                if let Some(eb) = else_block {
                    collect_bindings(eb, offset, decl_name, out);
                }
            }
            StmtKind::Expr(_) => {}
        }
    }
}

/// カーソルの単語を最も近い束縛へ解決する (宣言箇所そのものも含む)。
fn binding_at(file: &File, word: &str, word_start: usize) -> Option<BindingInfo> {
    let mut best: Option<BindingInfo> = None;
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        let mut all = Vec::new();
        for p in &d.params {
            all.push(BindingInfo {
                name: p.name.clone(),
                span: p.name_span,
                kind: BindingKind::Param,
                ty: Some(p.ty.clone()),
                init: None,
                iter: None,
                default: p.default.clone(),
                decl_name: d.name.clone(),
            });
        }
        collect_bindings(&d.body, usize::MAX, &d.name, &mut all);
        for b in all {
            if b.name == word && b.span.start <= word_start {
                let better = match &best {
                    None => true,
                    Some(prev) => b.span.start >= prev.span.start,
                };
                if better {
                    best = Some(b);
                }
            }
        }
    }
    best
}

fn decl_signature_hover(source: &str, d: &Decl) -> String {
    let kind_word = match d.kind {
        DeclKind::Graph => "pub graph",
        DeclKind::Fn => "fn",
    };
    let params: Vec<String> = d
        .params
        .iter()
        .map(|p| {
            let mut s = format!("{}: {}", p.name, fmt_type(&p.ty));
            if let Some(def) = &p.default {
                if let Some(slice) = source.get(def.span.start..def.span.end) {
                    let one = slice.split_whitespace().collect::<Vec<_>>().join(" ");
                    let shown: String = one.chars().take(40).collect();
                    s.push_str(&format!(" = {shown}"));
                }
            }
            s
        })
        .collect();
    let ret = match &d.ret_ty {
        Some(t) => format!(" -> {}", fmt_type(t)),
        None => String::new(),
    };
    let mut value = format!(
        "### `{}`\n\n`{} {}({}){}`",
        d.name,
        kind_word,
        d.name,
        params.join(", "),
        ret
    );
    if d.kind == DeclKind::Graph {
        value.push_str("\n\nparameters become the recipe/generate form fields");
    }
    value
}

/// 名前スパンが一致するフィールド式を探し、(基部式, フィールド名) を返す。
fn find_field_in_block(block: &Block, start: usize, end: usize) -> Option<(Expr, String)> {
    for stmt in &block.stmts {
        let hit = match &stmt.kind {
            StmtKind::Let { value, .. } => find_field_in_expr(value, start, end),
            StmtKind::Expr(e) => find_field_in_expr(e, start, end),
            StmtKind::For { iter, body, .. } => find_field_in_expr(iter, start, end)
                .or_else(|| find_field_in_block(body, start, end)),
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => find_field_in_expr(cond, start, end)
                .or_else(|| find_field_in_block(then_block, start, end))
                .or_else(|| {
                    else_block
                        .as_ref()
                        .and_then(|b| find_field_in_block(b, start, end))
                }),
        };
        if hit.is_some() {
            return hit;
        }
    }
    match &block.trailing {
        Some(t) => find_field_in_expr(t, start, end),
        None => None,
    }
}

fn find_field_in_expr(expr: &Expr, start: usize, end: usize) -> Option<(Expr, String)> {
    match &expr.kind {
        ExprKind::Field {
            base,
            name,
            name_span,
        } => {
            if name_span.start == start && name_span.end == end {
                return Some(((**base).clone(), name.clone()));
            }
            find_field_in_expr(base, start, end)
        }
        ExprKind::Call { callee, args } => find_field_in_expr(callee, start, end).or_else(|| {
            args.iter()
                .find_map(|a| find_field_in_expr(&a.value, start, end))
        }),
        ExprKind::List(items) => items.iter().find_map(|e| find_field_in_expr(e, start, end)),
        ExprKind::Range {
            start: s, end: e, ..
        } => find_field_in_expr(s, start, end).or_else(|| find_field_in_expr(e, start, end)),
        ExprKind::Unary { expr, .. } => find_field_in_expr(expr, start, end),
        ExprKind::Binary { lhs, rhs, .. } => {
            find_field_in_expr(lhs, start, end).or_else(|| find_field_in_expr(rhs, start, end))
        }
        _ => None,
    }
}

/// 式が (alias.)Class 形式のノード呼び出しならクラス名を返す。
/// 変数経由 (`let ckpt = n.CheckpointLoaderSimple(..); ckpt.model`) もたどる。
fn call_class_of(
    expr: &Expr,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
) -> Option<String> {
    match &expr.kind {
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Field { base, name, .. } => {
                if let ExprKind::Ident(a) = &base.kind {
                    if aliases.contains(a) {
                        return Some(name.clone());
                    }
                }
                None
            }
            ExprKind::Ident(name) => {
                if schema.is_some_and(|s| s.get(name).is_some()) {
                    Some(name.clone())
                } else {
                    None
                }
            }
            _ => None,
        },
        ExprKind::Ident(name) => {
            let binding = bindings.iter().rev().find(|b| &b.name == name)?;
            let init = binding.init.as_ref()?;
            // 変数自身の初期化式をたどる (循環は init が前方参照のため起きない範囲で)
            call_class_of(init, bindings, file, schema, aliases)
        }
        _ => {
            let _ = file;
            None
        }
    }
}

fn binding_ty_display(
    binding: &BindingInfo,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
) -> Option<String> {
    if let Some(ty) = &binding.ty {
        return Some(fmt_type(ty));
    }
    match binding.kind {
        BindingKind::Param => None,
        BindingKind::Let => {
            let init = binding.init.as_ref()?;
            let mut seen = vec![binding.span.start];
            infer_ty(init, bindings, file, schema, aliases, 0, &mut seen)
        }
        BindingKind::For => {
            let iter = binding.iter.as_ref()?;
            infer_iter_elem_ty(iter, bindings, file, schema, aliases)
        }
    }
}

fn infer_iter_elem_ty(
    iter: &Expr,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
) -> Option<String> {
    match &iter.kind {
        ExprKind::List(items) => {
            let first = items.first()?;
            let mut seen = Vec::new();
            infer_ty(first, bindings, file, schema, aliases, 0, &mut seen)
        }
        ExprKind::Range { start, .. } => {
            let mut seen = Vec::new();
            match infer_ty(start, bindings, file, schema, aliases, 0, &mut seen).as_deref() {
                Some("float") => Some("float".to_owned()),
                _ => Some("int".to_owned()),
            }
        }
        _ => None,
    }
}

fn infer_field_ty(
    base: &Expr,
    field: &str,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
) -> Option<String> {
    // ノード呼び出しの出力フィールド
    if let Some(class) = call_class_of(base, bindings, file, schema, aliases) {
        if let Some(ns) = schema.and_then(|s| s.get(&class)) {
            if ns.outputs.len() == 1 {
                if ns
                    .output_names
                    .first()
                    .is_none_or(|n| n.eq_ignore_ascii_case(field))
                {
                    return ns.outputs.first().cloned();
                }
            } else if let Some(idx) = ns
                .output_names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(field))
            {
                return ns.outputs.get(idx).cloned();
            }
        }
    }
    // レコード型パラメータ / let のフィールド
    if let ExprKind::Ident(name) = &base.kind {
        if let Some(b) = bindings.iter().rev().find(|b| &b.name == name) {
            if let Some(TypeExpr {
                kind: TypeKind::Record(fields),
                ..
            }) = &b.ty
            {
                return fields
                    .iter()
                    .find(|(fname, _, _)| fname.eq_ignore_ascii_case(field))
                    .map(|(_, _, fty)| fmt_type(fty));
            }
            if let Some(init) = &b.init {
                if let ExprKind::Call { callee, .. } = &init.kind {
                    if let ExprKind::Ident(fname) = &callee.kind {
                        if let Some(decl) = file.items.iter().find_map(|i| match i {
                            Item::Decl(d) if &d.name == fname => Some(d),
                            _ => None,
                        }) {
                            if let Some(TypeExpr {
                                kind: TypeKind::Record(fields),
                                ..
                            }) = &decl.ret_ty
                            {
                                return fields
                                    .iter()
                                    .find(|(n, _, _)| n.eq_ignore_ascii_case(field))
                                    .map(|(_, _, fty)| fmt_type(fty));
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// 表示用の浅い型推論 (hover 専用。型検査そのものは typeck の領分)。
fn infer_ty(
    expr: &Expr,
    bindings: &[BindingInfo],
    file: &File,
    schema: Option<&SchemaSet>,
    aliases: &HashSet<String>,
    depth: usize,
    seen: &mut Vec<usize>,
) -> Option<String> {
    if depth > 5 {
        return None;
    }
    match &expr.kind {
        ExprKind::Int(_) => Some("int".to_owned()),
        ExprKind::Float(_) => Some("float".to_owned()),
        ExprKind::Str(_) | ExprKind::FString(_) => Some("str".to_owned()),
        ExprKind::Bool(_) => Some("bool".to_owned()),
        ExprKind::Ident(name) => {
            let b = bindings.iter().rev().find(|b| &b.name == name)?;
            if seen.contains(&b.span.start) {
                return None;
            }
            if let Some(ty) = &b.ty {
                return Some(fmt_type(ty));
            }
            seen.push(b.span.start);
            let out = match b.kind {
                BindingKind::Let => b.init.as_ref().and_then(|init| {
                    infer_ty(init, bindings, file, schema, aliases, depth + 1, seen)
                }),
                BindingKind::For => b
                    .iter
                    .as_ref()
                    .and_then(|iter| infer_iter_elem_ty(iter, bindings, file, schema, aliases)),
                BindingKind::Param => None,
            };
            seen.pop();
            out
        }
        ExprKind::Field { base, name, .. } => {
            infer_field_ty(base, name, bindings, file, schema, aliases)
        }
        ExprKind::Call { callee, .. } => {
            if let Some(class) = call_class_of(expr, bindings, file, schema, aliases) {
                let ns = schema.and_then(|s| s.get(&class))?;
                return Some(match ns.outputs.len() {
                    0 => "()".to_owned(),
                    1 => ns.outputs[0].clone(),
                    _ => format!("({})", ns.outputs.join(", ")),
                });
            }
            if let ExprKind::Ident(fname) = &callee.kind {
                if let Some(decl) = file.items.iter().find_map(|i| match i {
                    Item::Decl(d) if &d.name == fname => Some(d),
                    _ => None,
                }) {
                    return decl.ret_ty.as_ref().map(fmt_type);
                }
            }
            None
        }
        ExprKind::List(items) => {
            let elem = items
                .first()
                .and_then(|e| infer_ty(e, bindings, file, schema, aliases, depth + 1, seen));
            Some(match elem {
                Some(t) => format!("list<{t}>"),
                None => "list".to_owned(),
            })
        }
        ExprKind::Record(fields) => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(name, _, value)| {
                    let t = infer_ty(value, bindings, file, schema, aliases, depth + 1, seen)
                        .unwrap_or_else(|| "?".to_owned());
                    format!("{name}: {t}")
                })
                .collect();
            Some(format!("{{{}}}", parts.join(", ")))
        }
        ExprKind::Range { start, .. } => {
            match infer_ty(start, bindings, file, schema, aliases, depth + 1, seen).as_deref() {
                Some("float") => Some("list<float>".to_owned()),
                _ => Some("list<int>".to_owned()),
            }
        }
        ExprKind::Unary { op, expr } => match op {
            UnOp::Not => Some("bool".to_owned()),
            UnOp::Neg => infer_ty(expr, bindings, file, schema, aliases, depth + 1, seen),
        },
        ExprKind::Binary { op, lhs, rhs } => match op {
            BinOp::Eq
            | BinOp::Ne
            | BinOp::Lt
            | BinOp::Le
            | BinOp::Gt
            | BinOp::Ge
            | BinOp::And
            | BinOp::Or => Some("bool".to_owned()),
            _ => {
                // 四則演算: 片側でも float なら float (型検査層の昇格規則に合わせる)。
                let rt = infer_ty(rhs, bindings, file, schema, aliases, depth + 1, seen);
                if rt.as_deref() == Some("float") {
                    return Some("float".to_owned());
                }
                infer_ty(lhs, bindings, file, schema, aliases, depth + 1, seen)
            }
        },
    }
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
                Refinement::Range {
                    min,
                    max,
                    inclusive_end,
                } => {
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
        let src = r"// 画像を拡大とか・日本語コメントです
use comfy.std as n;

pub graph g() {
    let x = n.KS;
}
";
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
        let src = r"use comfy.std as n;

pub graph g() {
    let x = n.KS;
}
";
        let offset = src.find("n.KS").unwrap() + 4;
        let items = completion_items(src, offset, Some(&test_schema()));
        assert!(labels(&items).contains(&"KSampler"), "{:?}", labels(&items));
    }

    #[test]
    fn completes_math_library_functions_and_args() {
        let schema = test_schema();
        let src = "use comfy.math as math\npub graph g(width: int = 512) { let x = math. }";
        let offset = src.rfind("math.").unwrap() + 5;
        let items = completion_items(src, offset, Some(&schema));
        let got = labels(&items);
        assert!(got.contains(&"add"), "{got:?}");
        assert!(got.contains(&"mul"), "{got:?}");
        assert!(got.contains(&"neg"), "{got:?}");
        assert!(!got.contains(&"KSampler"), "{got:?}");

        // 引数名位置では a/b が候補に出る。
        let src2 = "use comfy.math as math\npub graph g(width: int = 512) { let x = math.add(";
        let items2 = completion_items(src2, src2.len(), Some(&schema));
        let got2 = labels(&items2);
        assert!(got2.contains(&"a"), "{got2:?}");
        assert!(got2.contains(&"b"), "{got2:?}");

        // neg は a だけ提案される (a 使用済みの次引数位置では候補無し)。
        let src3 =
            "use comfy.math as math\npub graph g(width: int = 512) { let x = math.neg(a = width,";
        let items3 = completion_items(src3, src3.len(), Some(&schema));
        assert!(labels(&items3).is_empty(), "{:?}", labels(&items3));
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
    fn completes_node_output_fields_after_dot() {
        let schema = test_schema();
        // let 変数経由 (`ckpt.` → model / clip / vae)
        let src = "use comfy.std as n\npub graph g() { let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"m\"); let c = ckpt. }";
        let offset = src.find("ckpt. }").unwrap() + "ckpt.".len();
        let items = completion_items(src, offset, Some(&schema));
        let got = labels(&items);
        assert!(got.contains(&"model"), "{got:?}");
        assert!(got.contains(&"clip"), "{got:?}");
        assert!(got.contains(&"vae"), "{got:?}");
        let model = items.iter().find(|i| i.label == "model").unwrap();
        assert_eq!(model.detail.as_deref(), Some("MODEL"), "{model:?}");
        // 絞り込み: `ckpt.cl` → clip のみ
        let src2 = r#"use comfy.std as n;

pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m");
    let c = ckpt.cl;
}
"#;
        let offset2 = src2.find("ckpt.cl").unwrap() + "ckpt.cl".len();
        let items2 = completion_items(src2, offset2, Some(&schema));
        assert_eq!(labels(&items2), vec!["clip"], "{:?}", labels(&items2));
        // ノード呼び出し直後 (`n.CheckpointLoaderSimple(...).`)
        let src3 = "use comfy.std as n\npub graph g() { let c = n.CheckpointLoaderSimple(ckpt_name = \"m\"). }";
        let offset3 = src3.find("\").").unwrap() + 3;
        let items3 = completion_items(src3, offset3, Some(&schema));
        let got3 = labels(&items3);
        assert!(got3.contains(&"clip"), "{got3:?}");
        // ブロック末尾式 (`ckpt.` の回復で AST から消える位置) でもテキスト走査で拾う
        let src4 = "use comfy.std as n\npub graph g() { let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"m\"); ckpt. }";
        let offset4 = src4.rfind("ckpt.").unwrap() + "ckpt.".len();
        let items4 = completion_items(src4, offset4, Some(&schema));
        assert!(labels(&items4).contains(&"vae"), "{:?}", labels(&items4));
    }

    #[test]
    fn completes_record_typed_param_fields() {
        let src = "fn h(pt: {x: int, y: float}) -> int { let v = pt. }";
        let offset = src.find("pt.").unwrap() + 3;
        let items = completion_items(src, offset, None);
        let got = labels(&items);
        assert!(got.contains(&"x"), "{got:?}");
        assert!(got.contains(&"y"), "{got:?}");
        // fn の戻り値がレコードの場合も呼び出し直後で拾える
        let src2 = "fn make() -> {x: int, y: int} { 1 }\npub graph g() { let p = make(). }";
        let offset2 = src2.find("make().").unwrap() + "make().".len();
        let items2 = completion_items(src2, offset2, None);
        let got2 = labels(&items2);
        assert!(got2.contains(&"x"), "{got2:?}");
        assert!(got2.contains(&"y"), "{got2:?}");
    }

    #[test]
    fn completes_color_methods() {
        let schema = test_schema();
        // color 変数: to_str のみ (`.get()` は無い)
        let src = "pub graph g(tint: color = \"#ffffff\") { let x = tint. }";
        let offset = src.find("tint.").unwrap() + 5;
        let items = completion_items(src, offset, Some(&schema));
        let got = labels(&items);
        assert!(got.contains(&"to_str"), "{got:?}");
        assert!(got.contains(&"to_int"), "{got:?}");
        assert!(!got.contains(&"get"), "{got:?}");
        let to_str = items.iter().find(|i| i.label == "to_str").unwrap();
        assert!(
            to_str.detail.as_deref().unwrap_or("").contains("-> str"),
            "{to_str:?}"
        );
        // bool 変数: メンバーなし
        let src2 = "pub graph g(outline: bool = true) { let x = outline. }";
        let offset2 = src2.find("outline.").unwrap() + 8;
        let items2 = completion_items(src2, offset2, Some(&schema));
        let got2 = labels(&items2);
        assert!(!got2.contains(&"get"), "{got2:?}");
        assert!(!got2.contains(&"to_str"), "{got2:?}");
        // let で受けた色値にも to_str が出る
        let src4 = "pub graph g(tint: color = \"#ffffff\") { let c = tint; let x = c. }";
        let offset4 = src4.rfind("c.").unwrap() + 2;
        let items4 = completion_items(src4, offset4, Some(&schema));
        assert!(labels(&items4).contains(&"to_str"), "{:?}", labels(&items4));
        // メンバーが無い型 (int) の後には何も出ない
        let src5 = "pub graph g(width: int = 512) { let x = width. }";
        let offset5 = src5.find("width.").unwrap() + 6;
        let items5 = completion_items(src5, offset5, Some(&schema));
        assert!(items5.is_empty(), "{:?}", labels(&items5));
    }

    #[test]
    fn completes_to_str_fmt_argument_and_formats() {
        let schema = test_schema();
        // `to_str(` の直後: fmt 引数名
        let src = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(";
        let items = completion_items(src, src.len(), Some(&schema));
        assert!(labels(&items).contains(&"fmt"), "{:?}", labels(&items));
        // `fmt = ` の後: 形式名すべて
        let src2 = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(fmt = ";
        let items2 = completion_items(src2, src2.len(), Some(&schema));
        let got2 = labels(&items2);
        for f in [
            "hex",
            "hex_alpha",
            "0x",
            "0x_alpha",
            "rgb",
            "rgba",
            "hsv",
            "hsva",
        ] {
            assert!(got2.contains(&f), "{f} not in {got2:?}");
        }
        // 文字列の中: プレフィックスで絞る (`"0` → 0x 系のみ)
        let src3 = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(fmt = \"0\") }";
        let offset3 = src3.find("fmt = \"0").unwrap() + "fmt = \"0".len();
        let items3 = completion_items(src3, offset3, Some(&schema));
        assert_eq!(
            labels(&items3),
            vec!["0x", "0x_alpha"],
            "{:?}",
            labels(&items3)
        );
    }

    #[test]
    fn hover_shows_method_and_fmt_docs() {
        let schema = test_schema();
        let src = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(fmt = \"0x\") }";
        // `.to_str` のメソッド名
        let off_to_str = src.find(".to_str").unwrap() + 1;
        let text_ts = hover_text(src, off_to_str, Some(&schema));
        assert!(text_ts.contains("to_str(fmt"), "{text_ts}");
        assert!(text_ts.contains("0x_alpha"), "{text_ts}");
        // `fmt` 引数名
        let off_fmt = src.find("fmt =").unwrap() + 1;
        let text_fmt = hover_text(src, off_fmt, Some(&schema));
        assert!(text_fmt.contains("only argument"), "{text_fmt}");
        // 形式値の文字列 `"0x"`
        let off_val = src.find("\"0x\"").unwrap() + 1;
        let text_val = hover_text(src, off_val, Some(&schema));
        assert!(text_val.contains("0xrrggbb"), "{text_val}");
    }

    #[test]
    fn signature_help_shows_methods_math_and_user_fn() {
        let schema = test_schema();
        // to_str (スキーマ無しでも出る)
        let src = "pub graph g(tint: color = \"#ffffff\") { let x = tint.to_str(fmt = \"0x\") }";
        let offset = src.find("\"0x\"").unwrap() + 1;
        let help = signature_help(src, offset, None).expect("to_str signature");
        assert!(
            help.signatures[0].label.contains("to_str(fmt: str) -> str"),
            "{help:?}"
        );
        assert_eq!(help.active_parameter, Some(0));
        // math 関数: 2 番目の引数で active = 1
        let src3 =
            "use comfy.math as math\npub graph g(width: int = 512) { let x = math.add(a = width, }";
        let offset3 = src3.rfind(", }").unwrap() + 1;
        let help3 = signature_help(src3, offset3, Some(&schema)).expect("math signature");
        assert!(help3.signatures[0].label.contains("math.add"), "{help3:?}");
        assert_eq!(help3.active_parameter, Some(1));
        // ユーザー fn
        let src4 =
            "fn helper(x: int, y: int) -> int { x }\npub graph g() { let z = helper(x = 1, }";
        let offset4 = src4.rfind(", }").unwrap() + 1;
        let help4 = signature_help(src4, offset4, Some(&schema)).expect("fn signature");
        assert!(
            help4.signatures[0]
                .label
                .contains("fn helper(x: int, y: int)"),
            "{help4:?}"
        );
        assert_eq!(help4.active_parameter, Some(1));
    }

    #[test]
    fn completes_enum_values_in_string() {
        let src = r#"use comfy.std as n;

pub graph g() {
    let x = n.KSampler(sampler_name = "eu");
}
"#;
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
        let src = r"use comfy.std as n;

pub graph g() {
    let x = n.KSampler(seed = 1);
}
";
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
    fn hover_at_token_start_boundary_shows_class_and_arg() {
        // エディタは単語頭オフセットで hover を呼ぶ。`n.CLIPTextEncode` の
        // クラス名頭は `.` の終了位置と一致するため、境界で前のトークンを
        // 掴むと情報が返らなくなる (実機報告の再現)。
        let schema = test_schema();
        let src = r#"use comfy.std as n;

pub graph g() {
    let x = n.CLIPTextEncode(text = "x", clip = ckpt.clip);
}
"#;
        let off_class = src.find("CLIPTextEncode").unwrap();
        let text = hover_text(src, off_class, Some(&schema));
        assert!(text.contains("CLIPTextEncode"), "{text}");
        assert!(text.contains("**Inputs**"), "{text}");
        assert!(text.contains("`text`"), "{text}");

        let off_arg = src.find("text =").unwrap();
        let text_arg = hover_text(src, off_arg, Some(&schema));
        assert!(text_arg.contains("CLIPTextEncode.text"), "{text_arg}");
    }

    #[test]
    fn hover_shows_arg_documentation() {
        let src = r"use comfy.std as n;

pub graph g() {
    let x = n.KSampler(seed = 1);
}
";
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
        let src = r"pub graph g(width: int<64..=2048> = 512) {
    width
}
";
        let offset = src.find("width:").unwrap() + 2;
        let hover = hover_at(src, offset, None).expect("hover");
        let HoverContents::Markup(m) = hover.contents else {
            panic!("expected markup hover");
        };
        assert!(m.value.contains("int<64..=2048>"), "{}", m.value);
    }

    fn hover_text(src: &str, offset: usize, schema: Option<&SchemaSet>) -> String {
        let hover = hover_at(src, offset, schema).expect("hover expected");
        let HoverContents::Markup(m) = hover.contents else {
            panic!("expected markup hover");
        };
        m.value
    }

    #[test]
    fn hover_shows_variable_usage_type_and_definition() {
        let schema = test_schema();
        // パラメータ使用箇所: 宣言型と既定値が見える
        let src = r"pub graph g(width: int<64..=2048> = 512) {
    let w = width;
}
";
        let off = src.find("= width").unwrap() + 3;
        let text = hover_text(src, off, Some(&schema));
        assert!(text.contains("int<64..=2048>"), "{text}");
        assert!(text.contains("parameter of `g`"), "{text}");
        assert!(text.contains("512"), "{text}");

        // let 使用箇所: ノード呼び出しの出力型が推論される
        let src2 = r#"use comfy.std as n;

pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m");
    ckpt
}
"#;
        let off2 = src2.rfind("ckpt\n}").unwrap() + 2;
        let text2 = hover_text(src2, off2, Some(&schema));
        assert!(text2.contains("(MODEL, CLIP, VAE)"), "{text2}");
        assert!(text2.contains("let binding in `g`"), "{text2}");
        assert!(text2.contains("CheckpointLoaderSimple"), "{text2}");
    }

    #[test]
    fn hover_shows_field_output_type() {
        let schema = test_schema();
        let src = r#"use comfy.std as n;

pub graph g() {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m");
    let c = ckpt.clip;
    c
}
"#;
        let off = src.find("ckpt.clip").unwrap() + "ckpt.".len() + 1;
        let text = hover_text(src, off, Some(&schema));
        assert!(text.contains("ckpt.clip"), "{text}");
        assert!(text.contains("CLIP"), "{text}");
        assert!(text.contains("CheckpointLoaderSimple"), "{text}");
    }

    #[test]
    fn hover_shows_fn_signature_and_alias() {
        let src = r"use comfy.std as n;

pub fn helper(x: int) -> float {
    x
}

pub graph main() {
    let y = helper(1);
    let z = n.KSampler(seed = y);
}
";
        // helper 呼び出し箇所
        let off = src.find("helper(1)").unwrap() + 2;
        let text = hover_text(src, off, None);
        assert!(text.contains("fn helper(x: int) -> float"), "{text}");
        // alias 基部
        let off2 = src.find("n.KSampler").unwrap();
        let text2 = hover_text(src, off2, None);
        assert!(text2.contains("use comfy.std as n"), "{text2}");
    }

    #[test]
    fn signature_help_tracks_current_arg() {
        let schema = test_schema();
        // seed の値位置 → active は seed (index 1)
        let src = r"use comfy.std as n;

pub graph g() {
    let x = n.KSampler(seed = 1);
}
";
        let offset = src.find("seed = 1").unwrap() + "seed = ".len();
        let help = signature_help(src, offset, Some(&schema)).expect("signature help");
        assert_eq!(help.active_parameter, Some(1));
        assert!(help.signatures[0]
            .label
            .contains("KSampler(model, seed, steps"));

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
        let src = r#"use comfy.std as n;

pub graph g(prompt: str) {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5.safetensors");
    let t = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
}
"#;
        // prompt 使用箇所 → パラメータ宣言
        let off = src.find("text = prompt").unwrap() + "text = ".len() + 2;
        let (s, e) = definition_at(src, off).expect("prompt def");
        assert_eq!(&src[s..e], "prompt");
        assert!(s < src.find("text = prompt").unwrap());
        // ckpt.clip の ckpt → let 宣言
        let off2 = src.find("clip = ckpt").unwrap() + "clip = ".len() + 2;
        let (s2, e2) = definition_at(src, off2).expect("ckpt def");
        assert_eq!(&src[s2..e2], "ckpt");
        assert!(
            s2 < src.find("clip = ckpt").unwrap(),
            "def must precede use"
        );
    }

    #[test]
    fn definition_jumps_alias_and_decl() {
        let src = r"use comfy.std as n;

pub fn helper(x: int) {
    x
}

pub graph main() {
    let y = helper(1);
    let z = n.KSampler(seed = y);
}
";
        // n → use エイリアス ("n.KSampler" の 'n' の上にカーソルがある場合)
        let off = src.rfind("n.KSampler").unwrap();
        let (s, e) = definition_at(src, off).expect("alias def");
        assert_eq!(&src[s..e], "n");
        assert!(
            src[..e].contains("use comfy.std as n"),
            "alias def before use: s={s}"
        );
        // helper(...) → 宣言名
        let off2 = src.find("helper(1)").unwrap() + 2;
        let (s2, e2) = definition_at(src, off2).expect("fn def");
        assert_eq!(&src[s2..e2], "helper");
        assert!(s2 < src.find("helper(1)").unwrap());
    }

    #[test]
    fn document_symbols_are_hierarchical() {
        let src = r#"use comfy.std as n;

pub fn helper(x: int) {
    x
}

pub graph main(width: int = 512) {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "m");
    for i in 0 .. 3 {
        let y = n.KSampler(seed = i);
    }
    ckpt
}
"#;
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

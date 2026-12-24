//! 補完 (`completion_items`) の入口と文脈判定。

use std::collections::{HashMap, HashSet};

use comfyc_schema::SchemaSet;
use comfyc_syntax::ast::*;
use comfyc_syntax::cst::{parse_cst, SyntaxKind, SyntaxNode};
use comfyc_typeck::Ty;
use rowan::NodeOrToken;
use tower_lsp_server::ls_types::*;

mod builtins;
mod member;
mod schema;
mod scope;

use self::builtins::{
    color_format_items, color_int_format_items, math_builtin_items, string_builtin_items,
    to_str_fmt_item,
};
use self::member::member_items;
use self::schema::{arg_name_items, class_items, enum_items_for_spec, enum_value_items};
use self::scope::variable_items;
use crate::features::analysis::bindings::{aliases_of, bindings_upto, parse_expr_text};
use crate::features::analysis::infer::infer_typed;
use crate::features::cst::{
    ancestor_of_kind, arg_name, callee_class, callee_field_parts, fmt_call_method, is_callee_token,
    last_arg_before, node_range, sig_children, token_at,
};
use crate::features::display::{primitive_type_items, string_param_detail};
use crate::features::position::snap_offset;
use crate::features::schema_info::{spec_of, spec_of_dotted};
use crate::features::text::current_word;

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

    // 2. `alias.` / `comfy.nodes.` の後: クラス名候補
    if char_before == Some('.') {
        // 組み込み名前空間の完全パス (issue #12) は use 宣言なしでも補完する。
        let before_dot = source[..word_start - 1].trim_end();
        if before_dot.ends_with("comfy.nodes")
            && before_dot[..before_dot.len() - "comfy.nodes".len()]
                .chars()
                .last()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        {
            if let Some(schema) = schema {
                return class_items(schema, &prefix);
            }
            return Vec::new();
        }
        let base = source[..word_start - 1]
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap_or("");
        let aliases = file_aliases(source);
        if aliases.contains(base) {
            // `math` 名前空間なら組み込み math 関数を候補にする。
            if alias_paths(source).get(base).map(String::as_str)
                == Some(comfyc_graph::MATH_LIBRARY_NAMESPACE)
            {
                return math_builtin_items(&prefix);
            }
            // `string` 名前空間なら組み込み string 関数を候補にする。
            if alias_paths(source).get(base).map(String::as_str)
                == Some(comfyc_graph::STRING_LIBRARY_NAMESPACE)
            {
                return string_builtin_items(&prefix);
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
                                let params: &[&str] = b.params;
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
                                let detail = if b.kind.int_only_operands() {
                                    "int"
                                } else {
                                    "int | float"
                                };
                                return params
                                    .iter()
                                    .filter(|p| !used.contains(**p))
                                    .map(|p| CompletionItem {
                                        label: (*p).to_owned(),
                                        kind: Some(CompletionItemKind::PROPERTY),
                                        detail: Some(detail.to_owned()),
                                        ..Default::default()
                                    })
                                    .collect();
                            }
                            return variable_items(source, offset, &prefix);
                        }
                    }
                    if alias_paths(source).get(&alias).map(String::as_str)
                        == Some(comfyc_graph::STRING_LIBRARY_NAMESPACE)
                    {
                        if let Some(b) = comfyc_graph::string_builtin(&fname) {
                            if after_open_or_comma || on_name_token {
                                let params: &[&str] = b.params;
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
                                        detail: Some(string_param_detail(b.kind, p)),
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
            // ただし数値・seed レシーバの変換メソッドは引数なし (fmt は無い)。
            if let Some(call) = ancestor_of_kind(path, SyntaxKind::CallExpr) {
                if let Some((base_name, fname)) = callee_field_parts(call) {
                    if fname == "to_str" || fname == "to_int" {
                        let is_color_recv = {
                            let (file2, _) = comfyc_syntax::parse_source(source);
                            let bindings = bindings_upto(source, &file2, offset);
                            let aliases = aliases_of(&file2);
                            parse_expr_text(&base_name)
                                .and_then(|e| {
                                    infer_typed(
                                        &e,
                                        &bindings,
                                        &file2,
                                        schema,
                                        &aliases,
                                        0,
                                        &mut Vec::new(),
                                    )
                                })
                                .map(|t| matches!(t.unraw(), Ty::Color))
                                .unwrap_or(true)
                        };
                        if !is_color_recv {
                            return Vec::new();
                        }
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

    // 4b. 型注釈位置 (graph/fn 引数、戻り値、let): プリミティブ型 / socket 型の一覧 (issue #29)
    if in_type_annotation(source, offset) {
        return primitive_type_items(&prefix);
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

/// カーソルが型注釈 (`: <type>` / `-> <type>`) の中かどうかを判定する。
fn in_type_annotation(source: &str, offset: usize) -> bool {
    let (file, _) = comfyc_syntax::parse_source(source);
    for item in &file.items {
        let Item::Decl(d) = item else { continue };
        for p in &d.params {
            if p.ty.span.start <= offset && offset <= p.ty.span.end {
                return true;
            }
        }
        if let Some(ret) = &d.ret_ty {
            if ret.span.start <= offset && offset <= ret.span.end {
                return true;
            }
        }
    }
    // 入力途中で parse が型を確定できていない場合のフォールバック
    let line_start = source[..offset].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let before = &source[line_start..offset];
    let trimmed = before.trim_end();
    if trimmed.ends_with(':') || trimmed.ends_with("->") {
        return true;
    }
    before
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .last()
        .is_some_and(|word| {
            let idx = offset - word.len();
            idx > 0 && source[..idx].trim_end().ends_with(':')
        })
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

/// `use` エイリアス → パス (`math` 判定用)。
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

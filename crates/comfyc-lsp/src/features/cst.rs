//! CST (具象構文木) を走査するための共通ヘルパー。

use comfyc_syntax::cst::{SyntaxKind, SyntaxNode, SyntaxToken};
use rowan::NodeOrToken;

type El = rowan::SyntaxElement<comfyc_syntax::cst::CstLanguage>;

fn bytesel_range(start: rowan::TextSize, end: rowan::TextSize) -> (usize, usize) {
    (u32::from(start) as usize, u32::from(end) as usize)
}

pub(crate) fn token_range(tok: &SyntaxToken) -> (usize, usize) {
    let r = tok.text_range();
    bytesel_range(r.start(), r.end())
}

pub(crate) fn node_range(node: &SyntaxNode) -> (usize, usize) {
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
pub(crate) fn token_at(root: &SyntaxNode, offset: usize) -> Option<(SyntaxToken, Vec<SyntaxNode>)> {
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

pub(crate) fn sig_children(node: &SyntaxNode) -> Vec<El> {
    node.children_with_tokens()
        .filter(|e| match e {
            NodeOrToken::Token(t) => !t.kind().is_trivia(),
            NodeOrToken::Node(_) => true,
        })
        .collect()
}

pub(crate) fn ancestor_of_kind<'a>(
    path: &'a [SyntaxNode],
    kind: SyntaxKind,
) -> Option<&'a SyntaxNode> {
    path.iter().rev().find(|n| n.kind() == kind)
}

/// CALL_EXPR ノードからクラス名を取り出す (callee の末尾要素)。
pub(crate) fn callee_class(call: &SyntaxNode) -> Option<String> {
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
pub(crate) fn arg_name(arg: &SyntaxNode) -> Option<(String, (usize, usize))> {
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
pub(crate) fn last_arg_before(arg_list: &SyntaxNode, offset: usize) -> Option<SyntaxNode> {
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

/// ノード配下の IDENT トークンを出現順に再帰収集する。
/// チェーン (`make().to_str` のような入れ子の Field/Call) でも
/// 先頭と末尾を取り出せるようにするためのもの。
pub(crate) fn collect_ident_tokens(node: &SyntaxNode, out: &mut Vec<(String, (usize, usize))>) {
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
pub(crate) fn callee_field_parts(call: &SyntaxNode) -> Option<(String, String)> {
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

/// `path` が `.to_str(fmt = ...)` / `.to_int(fmt = ...)` の `fmt` 引数内ならメソッド名を返す。
pub(crate) fn fmt_call_method(path: &[SyntaxNode]) -> Option<String> {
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

pub(crate) fn is_callee_token(tok: &SyntaxToken, path: &[SyntaxNode]) -> bool {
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

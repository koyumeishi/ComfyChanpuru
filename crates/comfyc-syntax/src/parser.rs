//! CST → AST 低下 (lowering)。
//!
//! `cst` モジュールが構築する lossless CST を歩き、既存の AST 型へ変換する。
//! 診断は原則として CST ビルダ側で出尽くしている前提とし、低下側は
//! 構造の欠落に対してダミー値を入れて回復する (字句側の CCP0104 等のみ追加)。

use rowan::NodeOrToken;

use crate::ast::*;
use crate::cst::{CstLanguage, SyntaxKind, SyntaxNode, SyntaxToken};

type El = rowan::SyntaxElement<CstLanguage>;

/// CST ルートから AST と低下診断を返す。
pub fn lower_file(root: &SyntaxNode) -> (File, Vec<Diagnostic>) {
    let mut lowerer = Lowerer { diags: Vec::new() };
    let file = lowerer.file(root);
    (file, lowerer.diags)
}

struct Lowerer {
    diags: Vec<Diagnostic>,
}

impl Lowerer {
    fn diag(&mut self, code: &str, span: Span, message: impl Into<String>) {
        self.diags.push(Diagnostic::error(code, span, message));
    }

    fn file(&mut self, root: &SyntaxNode) -> File {
        let mut items = Vec::new();
        for elem in sig_elems(root) {
            let Some(node) = as_node(&elem) else { continue };
            match node.kind() {
                SyntaxKind::UseDecl => items.push(Item::Use(self.use_decl(node))),
                SyntaxKind::Decl => items.push(Item::Decl(self.decl(node))),
                SyntaxKind::ConstDecl => items.push(Item::Const(self.const_decl(node))),
                SyntaxKind::EnumDecl => items.push(Item::Enum(self.enum_decl(node))),
                _ => {}
            }
        }
        File { items }
    }

    fn use_decl(&mut self, node: &SyntaxNode) -> UseDecl {
        let elems = sig_elems(node);
        let mut cur = Cur::new(&elems);
        let attrs = self.attrs(&mut cur);
        cur.eat_token(SyntaxKind::Use);
        let mut path = Vec::new();
        let mut path_spans = Vec::new();
        if let Some(tok) = cur.eat_ident() {
            path.push(tok.text().to_owned());
            path_spans.push(token_span(tok));
            while cur.eat_token(SyntaxKind::Dot) {
                match cur.eat_ident() {
                    Some(tok) => {
                        path.push(tok.text().to_owned());
                        path_spans.push(token_span(tok));
                    }
                    None => break,
                }
            }
        }
        let _ = path_spans;
        let mut alias = None;
        let mut alias_span = None;
        if cur.eat_token(SyntaxKind::As) {
            if let Some(tok) = cur.eat_ident() {
                alias = Some(tok.text().to_owned());
                alias_span = Some(token_span(tok));
            }
        }
        UseDecl {
            span: node_span(node),
            attrs,
            path,
            alias,
            alias_span,
        }
    }

    fn const_decl(&mut self, node: &SyntaxNode) -> ConstDecl {
        let elems = sig_elems(node);
        let mut cur = Cur::new(&elems);
        let attrs = self.attrs(&mut cur);
        let public = cur.eat_token(SyntaxKind::Pub);
        cur.eat_token(SyntaxKind::Const);
        let (name, name_span) = match cur.eat_ident() {
            Some(tok) => (tok.text().to_owned(), token_span(tok)),
            None => (String::new(), node_span(node)),
        };
        let ty = if cur.eat_token(SyntaxKind::Colon) {
            cur.eat_node_kind(SyntaxKind::Type)
                .map(|tn| self.type_node(tn))
        } else {
            None
        };
        cur.eat_token(SyntaxKind::Eq);
        let value = match cur.next_elem() {
            Some(e) => self.expr(e.clone()),
            None => self.dummy_expr(node_span(node)),
        };
        ConstDecl {
            span: node_span(node),
            public,
            attrs,
            name,
            name_span,
            ty,
            value,
        }
    }

    fn enum_decl(&mut self, node: &SyntaxNode) -> EnumDecl {
        let elems = sig_elems(node);
        let mut cur = Cur::new(&elems);
        let attrs = self.attrs(&mut cur);
        let public = cur.eat_token(SyntaxKind::Pub);
        cur.eat_token(SyntaxKind::Enum);
        let (name, name_span) = match cur.eat_ident() {
            Some(tok) => (tok.text().to_owned(), token_span(tok)),
            None => (String::new(), node_span(node)),
        };
        cur.eat_token(SyntaxKind::LBrace);
        let mut variants = Vec::new();
        loop {
            match cur.peek_token_kind_at(0) {
                Some(SyntaxKind::RBrace) | None => {
                    cur.eat_token(SyntaxKind::RBrace);
                    break;
                }
                Some(SyntaxKind::Ident) => {
                    let tok = cur.eat_ident().expect("ident checked above");
                    variants.push((tok.text().to_owned(), token_span(tok)));
                    cur.eat_token(SyntaxKind::Comma);
                }
                Some(_) => {
                    cur.bump_elem();
                }
            }
        }
        EnumDecl {
            span: node_span(node),
            public,
            attrs,
            name,
            name_span,
            variants,
        }
    }

    fn decl(&mut self, node: &SyntaxNode) -> Decl {
        let elems = sig_elems(node);
        let mut cur = Cur::new(&elems);
        let attrs = self.attrs(&mut cur);
        let public = cur.eat_token(SyntaxKind::Pub);
        let kind = if cur.eat_token(SyntaxKind::Graph) {
            DeclKind::Graph
        } else if cur.eat_token(SyntaxKind::Fn) {
            DeclKind::Fn
        } else {
            DeclKind::Fn
        };
        let (name, name_span) = match cur.eat_ident() {
            Some(tok) => (tok.text().to_owned(), token_span(tok)),
            None => (String::new(), node_span(node)),
        };
        let mut params = Vec::new();
        if let Some(pnode) = cur.eat_node_kind(SyntaxKind::Params) {
            params = self.params(pnode);
        }
        let mut ret_ty = None;
        if cur.eat_token(SyntaxKind::Arrow) {
            if let Some(tnode) = cur.eat_node_kind(SyntaxKind::Type) {
                ret_ty = Some(self.type_node(tnode));
            }
        }
        let body = match cur.eat_node_kind(SyntaxKind::Block) {
            Some(bnode) => self.block(bnode),
            None => Block {
                stmts: Vec::new(),
                trailing: None,
            },
        };
        Decl {
            span: node_span(node),
            public,
            kind,
            attrs,
            name,
            name_span,
            params,
            ret_ty,
            body,
        }
    }

    fn params(&mut self, node: &SyntaxNode) -> Vec<Param> {
        let mut params = Vec::new();
        for elem in sig_elems(node) {
            let Some(pnode) = as_node(&elem) else {
                continue;
            };
            if pnode.kind() != SyntaxKind::Param {
                continue;
            }
            params.push(self.param(pnode));
        }
        params
    }

    fn param(&mut self, node: &SyntaxNode) -> Param {
        let elems = sig_elems(node);
        let mut cur = Cur::new(&elems);
        let attrs = self.attrs(&mut cur);
        let (name, name_span) = match cur.eat_ident() {
            Some(tok) => (tok.text().to_owned(), token_span(tok)),
            None => (String::new(), node_span(node)),
        };
        cur.eat_token(SyntaxKind::Colon);
        let ty = match cur.eat_node_kind(SyntaxKind::Type) {
            Some(tnode) => self.type_node(tnode),
            None => TypeExpr {
                span: node_span(node),
                kind: TypeKind::Name(String::new()),
            },
        };
        let default = if cur.eat_token(SyntaxKind::Eq) {
            cur.next_elem().map(|e| self.expr(e.clone()))
        } else {
            None
        };
        Param {
            span: node_span(node),
            attrs,
            name,
            name_span,
            ty,
            default,
        }
    }

    fn attrs(&mut self, cur: &mut Cur) -> Vec<Attr> {
        let mut attrs = Vec::new();
        while let Some(anode) = cur.eat_node_kind(SyntaxKind::Attr) {
            attrs.push(self.attr(anode));
        }
        attrs
    }

    fn attr(&mut self, node: &SyntaxNode) -> Attr {
        let elems = sig_elems(node);
        let mut name = String::new();
        let mut name_span = node_span(node);
        let mut args = Vec::new();
        for elem in &elems {
            match elem {
                NodeOrToken::Token(tok) if tok.kind().is_name() && name.is_empty() => {
                    name = tok.text().to_owned();
                    name_span = token_span(tok);
                }
                NodeOrToken::Node(n) if n.kind() == SyntaxKind::ArgList => {
                    args = self.arg_list(n);
                }
                _ => {}
            }
        }
        Attr {
            name,
            name_span,
            args,
        }
    }

    fn arg_list(&mut self, node: &SyntaxNode) -> Vec<Arg> {
        let mut args = Vec::new();
        for elem in sig_elems(node) {
            let Some(anode) = as_node(&elem) else {
                continue;
            };
            if anode.kind() == SyntaxKind::Arg {
                args.push(self.arg(anode));
            }
        }
        args
    }

    fn arg(&mut self, node: &SyntaxNode) -> Arg {
        let elems = sig_elems(node);
        let mut cur = Cur::new(&elems);
        let (name, name_span) = if cur.peek_is_name() && cur.dotted_name_eq_ahead() {
            // 名前 ("." 名前)* "=" — ドット名は文字列として保持する
            // (例: DYNAMICCOMBO サブ入力の `size_mode.width`)。
            let mut joined = String::new();
            let mut span: Option<Span> = None;
            loop {
                let tok = cur.bump_elem().and_then(|e| as_token(e).cloned());
                match tok {
                    Some(t) => {
                        let ts = token_span(&t);
                        span = Some(match span {
                            Some(prev) => prev.join(ts),
                            None => ts,
                        });
                        if !joined.is_empty() {
                            joined.push('.');
                        }
                        joined.push_str(t.text());
                    }
                    None => break,
                }
                if cur.peek_token_kind_at(0) == Some(SyntaxKind::Dot)
                    && cur
                        .peek_token_kind_at(1)
                        .is_some_and(|k| k.is_name() || k == SyntaxKind::Int)
                {
                    cur.eat_token(SyntaxKind::Dot);
                    continue;
                }
                break;
            }
            cur.eat_token(SyntaxKind::Eq);
            (Some(joined), span)
        } else {
            (None, None)
        };
        let value = match cur.next_elem() {
            Some(e) => self.expr(e.clone()),
            None => Expr {
                span: node_span(node),
                kind: ExprKind::Ident(String::new()),
            },
        };
        Arg {
            name,
            name_span,
            value,
        }
    }

    fn type_node(&mut self, node: &SyntaxNode) -> TypeExpr {
        let span = node_span(node);
        let elems = sig_elems(node);
        // '(' TYPE... ')' → タプル (または括弧で囲まれた単一型)
        if matches!(elems.first(), Some(el) if token_kind(el) == Some(SyntaxKind::LParen)) {
            let mut items = Vec::new();
            let mut had_comma = false;
            for elem in &elems {
                match elem {
                    NodeOrToken::Node(n) if n.kind() == SyntaxKind::Type => {
                        items.push(self.type_node(n));
                    }
                    NodeOrToken::Token(t) if t.kind() == SyntaxKind::Comma => {
                        had_comma = true;
                    }
                    _ => {}
                }
            }
            if items.len() == 1 && !had_comma {
                return items.into_iter().next().expect("one item");
            }
            return TypeExpr {
                span,
                kind: TypeKind::Tuple(items),
            };
        }
        // '{' ... '}' → レコード型
        if matches!(elems.first(), Some(el) if token_kind(el) == Some(SyntaxKind::LBrace)) {
            let mut fields = Vec::new();
            let mut cur = Cur::new(&elems);
            cur.bump_elem(); // {
            while let Some(name_tok) = cur.eat_ident() {
                let fname = name_tok.text().to_owned();
                let fspan = token_span(name_tok);
                cur.eat_token(SyntaxKind::Colon);
                let fty = match cur.eat_node_kind(SyntaxKind::Type) {
                    Some(tn) => self.type_node(tn),
                    None => TypeExpr {
                        span: fspan,
                        kind: TypeKind::Name(String::new()),
                    },
                };
                fields.push((fname, fspan, fty));
                cur.eat_token(SyntaxKind::Comma);
            }
            return TypeExpr {
                span,
                kind: TypeKind::Record(fields),
            };
        }
        // 名前 [ '<' ... '>' ]
        let Some(first) = elems.first() else {
            return TypeExpr {
                span,
                kind: TypeKind::Name(String::new()),
            };
        };
        let base = match first {
            NodeOrToken::Token(tok) => tok.text().to_owned(),
            NodeOrToken::Node(_) => String::new(),
        };
        if elems.len() == 1 {
            return TypeExpr {
                span,
                kind: TypeKind::Name(base),
            };
        }
        // '<' の中身を探す
        let inner: Vec<&El> = elems
            .iter()
            .filter(|e| !matches!(e, NodeOrToken::Token(t) if t.kind() == SyntaxKind::Lt || t.kind() == SyntaxKind::Gt))
            .collect();
        let has_dotdot = inner.iter().any(|e| {
            matches!(
                token_kind(e),
                Some(SyntaxKind::DotDot) | Some(SyntaxKind::DotDotEq)
            )
        });
        let inclusive = inner
            .iter()
            .any(|e| token_kind(e) == Some(SyntaxKind::DotDotEq));
        if has_dotdot {
            let split = inner
                .iter()
                .position(|e| {
                    matches!(
                        token_kind(e),
                        Some(SyntaxKind::DotDot) | Some(SyntaxKind::DotDotEq)
                    )
                })
                .unwrap_or(inner.len());
            let min = self.numlit_from(&inner[..split]);
            let max = self.numlit_from(&inner[split + 1..]);
            return TypeExpr {
                span,
                kind: TypeKind::Refined {
                    base,
                    refinement: Refinement::Range {
                        min,
                        max,
                        inclusive_end: inclusive,
                    },
                },
            };
        }
        let is_len_cmp = inner.len() >= 3
            && matches!(&inner[1], NodeOrToken::Token(t) if t.kind() == SyntaxKind::Ident && t.text() == "len")
            && matches!(
                token_kind(inner[2]),
                Some(SyntaxKind::GtEq) | Some(SyntaxKind::LtEq)
            );
        if is_len_cmp {
            let op = match token_kind(inner[2]) {
                Some(SyntaxKind::LtEq) => CmpOp::Le,
                _ => CmpOp::Ge,
            };
            let value = self.numlit_from(&inner[3..]).unwrap_or(NumLit::Int(0));
            return TypeExpr {
                span,
                kind: TypeKind::Refined {
                    base,
                    refinement: Refinement::LenCmp { op, value },
                },
            };
        }
        // ジェネリクス: 内側の TYPE ノードが引数
        let arg = inner
            .iter()
            .find_map(|e| as_node(e).filter(|n| n.kind() == SyntaxKind::Type));
        match arg {
            Some(anode) => {
                let arg_ty = self.type_node(anode);
                TypeExpr {
                    span,
                    kind: TypeKind::Generic {
                        base,
                        arg: Box::new(arg_ty),
                    },
                }
            }
            None => TypeExpr {
                span,
                kind: TypeKind::Name(base),
            },
        }
    }

    fn numlit_from(&mut self, elems: &[&El]) -> Option<NumLit> {
        let mut neg = false;
        for elem in elems {
            match elem {
                NodeOrToken::Token(tok) => match tok.kind() {
                    SyntaxKind::Minus => neg = true,
                    SyntaxKind::Int => {
                        let v: i64 = parse_int_literal(tok.text()).unwrap_or_else(|_| {
                            self.diag("CCP0104", token_span(tok), "integer literal out of range");
                            0
                        });
                        return Some(NumLit::Int(if neg { -v } else { v }));
                    }
                    SyntaxKind::Float => {
                        let text: String = tok.text().chars().filter(|c| *c != '_').collect();
                        let v: f64 = text.parse().unwrap_or_else(|_| {
                            self.diag("CCP0104", token_span(tok), "malformed float literal");
                            0.0
                        });
                        return Some(NumLit::Float(if neg { -v } else { v }));
                    }
                    _ => {}
                },
                NodeOrToken::Node(_) => {}
            }
        }
        None
    }

    fn block(&mut self, node: &SyntaxNode) -> Block {
        let mut stmts = Vec::new();
        let mut trailing = None;
        for elem in sig_elems(node) {
            match &elem {
                NodeOrToken::Node(n) if n.kind() == SyntaxKind::Stmt => {
                    stmts.push(self.stmt(n));
                }
                NodeOrToken::Token(tok)
                    if matches!(
                        tok.kind(),
                        SyntaxKind::LBrace | SyntaxKind::RBrace | SyntaxKind::Semi
                    ) => {}
                other => {
                    // 末尾式 (ビルダが直接の子として出したもの)
                    trailing = Some(Box::new(self.expr(other.clone())));
                }
            }
        }
        Block { stmts, trailing }
    }

    fn stmt(&mut self, node: &SyntaxNode) -> Stmt {
        let elems = sig_elems(node);
        let mut cur = Cur::new(&elems);
        let attrs = self.attrs(&mut cur);
        let span = trimmed_span(node);

        let kind = if cur.eat_token(SyntaxKind::For) {
            let (var, var_span) = match cur.eat_ident() {
                Some(tok) => (tok.text().to_owned(), token_span(tok)),
                None => (String::new(), span),
            };
            cur.eat_token(SyntaxKind::In);
            let iter = match cur.next_elem() {
                Some(e) => self.expr(e.clone()),
                None => self.dummy_expr(span),
            };
            let body = match cur.eat_node_kind(SyntaxKind::Block) {
                Some(bn) => self.block(bn),
                None => Block {
                    stmts: Vec::new(),
                    trailing: None,
                },
            };
            StmtKind::For {
                var,
                var_span,
                iter,
                body,
            }
        } else if cur.eat_token(SyntaxKind::If) {
            let cond = match cur.next_elem() {
                Some(e) => self.expr(e.clone()),
                None => self.dummy_expr(span),
            };
            let then_block = match cur.eat_node_kind(SyntaxKind::Block) {
                Some(bn) => self.block(bn),
                None => Block {
                    stmts: Vec::new(),
                    trailing: None,
                },
            };
            let else_block = if cur.eat_token(SyntaxKind::Else) {
                if cur.peek_node_kind() == Some(SyntaxKind::Stmt) {
                    match cur
                        .next_elem()
                        .and_then(|e| as_node(e).cloned().map(|n| self.stmt(&n)))
                    {
                        Some(inner) => Some(Block {
                            stmts: vec![inner],
                            trailing: None,
                        }),
                        None => None,
                    }
                } else if let Some(bn) = cur.eat_node_kind(SyntaxKind::Block) {
                    Some(self.block(bn))
                } else {
                    None
                }
            } else {
                None
            };
            StmtKind::If {
                cond,
                then_block,
                else_block,
            }
        } else if cur.eat_token(SyntaxKind::Let) {
            self.let_tail(&mut cur, span)
        } else if cur.peek_is_name()
            && cur.peek_token_kind_at(1) == Some(SyntaxKind::Eq)
            && matches!(cur.peek_token_kind_at(0), Some(SyntaxKind::Ident))
        {
            let name_tok = cur.bump_elem().and_then(|e| as_token(e).cloned());
            cur.eat_token(SyntaxKind::Eq);
            let (name, name_span) = match &name_tok {
                Some(t) => (t.text().to_owned(), token_span(t)),
                None => (String::new(), span),
            };
            // 代入文 (`let mut` 束縛への代入。型検査で CCP0107 を判定する)。
            let value = match cur.next_elem() {
                Some(e) => self.expr(e.clone()),
                None => self.dummy_expr(span),
            };
            StmtKind::Assign {
                name,
                name_span,
                value,
            }
        } else {
            match cur.next_elem() {
                Some(e) => StmtKind::Expr(self.expr(e.clone())),
                None => StmtKind::Expr(self.dummy_expr(span)),
            }
        };
        Stmt { span, attrs, kind }
    }

    fn let_tail(&mut self, cur: &mut Cur, span: Span) -> StmtKind {
        let mutable = cur.eat_token(SyntaxKind::Mut);
        let (name, name_span) = match cur.eat_ident() {
            Some(tok) => (tok.text().to_owned(), token_span(tok)),
            None => (String::new(), span),
        };
        let ty = if cur.eat_token(SyntaxKind::Colon) {
            cur.eat_node_kind(SyntaxKind::Type)
                .map(|tn| self.type_node(tn))
        } else {
            None
        };
        cur.eat_token(SyntaxKind::Eq);
        let value = match cur.next_elem() {
            Some(e) => self.expr(e.clone()),
            None => self.dummy_expr(span),
        };
        StmtKind::Let {
            name,
            name_span,
            ty,
            value,
            mutable,
        }
    }

    fn dummy_expr(&self, span: Span) -> Expr {
        Expr {
            span,
            kind: ExprKind::Ident(String::new()),
        }
    }

    fn expr(&mut self, elem: El) -> Expr {
        match &elem {
            NodeOrToken::Token(tok) => self.token_expr(tok),
            NodeOrToken::Node(node) => self.node_expr(node),
        }
    }

    fn token_expr(&mut self, tok: &SyntaxToken) -> Expr {
        let span = token_span(tok);
        let kind = match tok.kind() {
            SyntaxKind::Int => {
                let v: i64 = parse_int_literal(tok.text()).unwrap_or_else(|_| {
                    self.diag("CCP0104", span, "integer literal out of range");
                    0
                });
                ExprKind::Int(v)
            }
            SyntaxKind::Float => {
                let text: String = tok.text().chars().filter(|c| *c != '_').collect();
                let v: f64 = text.parse().unwrap_or_else(|_| {
                    self.diag("CCP0104", span, "malformed float literal");
                    0.0
                });
                ExprKind::Float(v)
            }
            SyntaxKind::Str => ExprKind::Str(decode_str_token(tok.text())),
            SyntaxKind::FStr => ExprKind::FString(decode_fstr_token(tok.text())),
            SyntaxKind::Bool => ExprKind::Bool(tok.text() == "true"),
            SyntaxKind::Ident => ExprKind::Ident(tok.text().to_owned()),
            _ => ExprKind::Ident(tok.text().to_owned()),
        };
        Expr { span, kind }
    }

    fn node_expr(&mut self, node: &SyntaxNode) -> Expr {
        let span = trimmed_span(node);
        let elems = sig_elems(node);
        let kind = match node.kind() {
            SyntaxKind::ParenExpr => {
                // '(' EXPR ')' → 中身をそのまま返す (span は内側に合わせない)
                return match elems.iter().find(|e| {
                    !is_token_kind(e, SyntaxKind::LParen) && !is_token_kind(e, SyntaxKind::RParen)
                }) {
                    Some(e) => self.expr(e.clone()),
                    None => self.dummy_expr(span),
                };
            }
            SyntaxKind::UnaryExpr => {
                let op = match elems.first() {
                    Some(el) if token_kind(el) == Some(SyntaxKind::Bang) => UnOp::Not,
                    _ => UnOp::Neg,
                };
                let inner = elems
                    .get(1)
                    .map(|e| self.expr(e.clone()))
                    .unwrap_or(self.dummy_expr(span));
                ExprKind::Unary {
                    op,
                    expr: Box::new(inner),
                }
            }
            SyntaxKind::BinExpr => {
                let lhs = elems
                    .first()
                    .map(|e| self.expr(e.clone()))
                    .unwrap_or(self.dummy_expr(span));
                let op = elems
                    .get(1)
                    .and_then(token_kind)
                    .and_then(binop_of_kind)
                    .unwrap_or(BinOp::Add);
                let rhs = elems
                    .get(2)
                    .map(|e| self.expr(e.clone()))
                    .unwrap_or(self.dummy_expr(span));
                ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                }
            }
            SyntaxKind::RangeExpr => {
                let start = elems
                    .first()
                    .map(|e| self.expr(e.clone()))
                    .unwrap_or(self.dummy_expr(span));
                let inclusive = elems
                    .iter()
                    .any(|e| token_kind(e) == Some(SyntaxKind::DotDotEq));
                let (end, end_elem) = match (elems.get(1), elems.get(2)) {
                    (Some(op), Some(e)) if token_kind(op).is_some() => {
                        (self.expr(e.clone()), Some(e.clone()))
                    }
                    (Some(e), _) => (self.expr(e.clone()), Some(e.clone())),
                    _ => (self.dummy_expr(span), None),
                };
                let _ = end_elem;
                ExprKind::Range {
                    start: Box::new(start),
                    end: Box::new(end),
                    inclusive,
                }
            }
            SyntaxKind::FieldExpr => {
                let base = elems
                    .first()
                    .map(|e| self.expr(e.clone()))
                    .unwrap_or(self.dummy_expr(span));
                let (name, name_span) = match elems.get(2) {
                    Some(NodeOrToken::Token(t)) => (t.text().to_owned(), token_span(t)),
                    _ => (String::new(), span),
                };
                ExprKind::Field {
                    base: Box::new(base),
                    name,
                    name_span,
                }
            }
            SyntaxKind::CallExpr => {
                let callee = elems
                    .first()
                    .map(|e| self.expr(e.clone()))
                    .unwrap_or(self.dummy_expr(span));
                let args = elems
                    .iter()
                    .find_map(|e| as_node(e).filter(|n| n.kind() == SyntaxKind::ArgList))
                    .map(|n| self.arg_list(n))
                    .unwrap_or_default();
                ExprKind::Call {
                    callee: Box::new(callee),
                    args,
                }
            }
            SyntaxKind::RecordExpr => {
                // `{` (名前 `:` 式 (`,` ...)* `)?` `}` — トークン列から組を取り出す。
                let mut fields: Vec<(String, Span, Expr)> = Vec::new();
                let mut i = 0;
                while i < elems.len() {
                    match token_kind(&elems[i]) {
                        Some(SyntaxKind::LBrace)
                        | Some(SyntaxKind::RBrace)
                        | Some(SyntaxKind::Comma) => {
                            i += 1;
                        }
                        _ => {
                            let (name, name_span) = match &elems[i] {
                                NodeOrToken::Token(t) => (t.text().to_owned(), token_span(t)),
                                _ => (String::new(), span),
                            };
                            i += 1;
                            if i < elems.len() && token_kind(&elems[i]) == Some(SyntaxKind::Colon) {
                                i += 1;
                            }
                            let value = elems
                                .get(i)
                                .map(|e| self.expr(e.clone()))
                                .unwrap_or(self.dummy_expr(span));
                            i += 1;
                            fields.push((name, name_span, value));
                        }
                    }
                }
                ExprKind::Record(fields)
            }
            SyntaxKind::TupleExpr => {
                let items = elems
                    .iter()
                    .filter(|e| {
                        !matches!(
                            token_kind(e),
                            Some(SyntaxKind::LParen)
                                | Some(SyntaxKind::RParen)
                                | Some(SyntaxKind::Comma)
                        )
                    })
                    .map(|e| self.expr(e.clone()))
                    .collect();
                ExprKind::Tuple(items)
            }
            SyntaxKind::IndexExpr => {
                let expr_elems: Vec<_> = elems
                    .iter()
                    .filter(|e| {
                        !matches!(
                            token_kind(e),
                            Some(SyntaxKind::LBracket) | Some(SyntaxKind::RBracket)
                        )
                    })
                    .collect();
                let base = expr_elems
                    .first()
                    .map(|e| self.expr((*e).clone()))
                    .unwrap_or_else(|| self.dummy_expr(span));
                let index = expr_elems
                    .get(1)
                    .map(|e| self.expr((*e).clone()))
                    .unwrap_or_else(|| self.dummy_expr(span));
                ExprKind::Index {
                    base: Box::new(base),
                    index: Box::new(index),
                }
            }
            SyntaxKind::IfExpr => {
                // `if` 条件 thenブロック [`else` (ブロック | if式)]
                // elems[0] は `if` トークン、elems[1] が条件式。
                let cond = elems
                    .get(1)
                    .map(|e| self.expr(e.clone()))
                    .unwrap_or_else(|| self.dummy_expr(span));
                let mut then_block = Block {
                    stmts: Vec::new(),
                    trailing: None,
                };
                let mut else_block: Option<Block> = None;
                let mut seen_then = false;
                let mut i = 2usize;
                while i < elems.len() {
                    match &elems[i] {
                        NodeOrToken::Node(n) if n.kind() == SyntaxKind::Block => {
                            let b = self.block(n);
                            if !seen_then {
                                // 最初の Block が then 枝。
                                then_block = b;
                                seen_then = true;
                            } else if else_block.is_none() {
                                else_block = Some(b);
                            }
                        }
                        NodeOrToken::Token(t) if t.kind() == SyntaxKind::Else => {}
                        NodeOrToken::Node(n) if n.kind() == SyntaxKind::IfExpr => {
                            // else if 連鎖: else ブロックの末尾式として表す。
                            let inner = self.node_expr(n);
                            else_block = Some(Block {
                                stmts: Vec::new(),
                                trailing: Some(Box::new(inner)),
                            });
                        }
                        _ => {}
                    }
                    i += 1;
                }
                // else 欠落 (CST 側で CCP0101 診断済み) は空ブロックで回復する。
                let else_block = else_block.unwrap_or(Block {
                    stmts: Vec::new(),
                    trailing: None,
                });
                ExprKind::If {
                    cond: Box::new(cond),
                    then_block,
                    else_block: Box::new(else_block),
                }
            }
            SyntaxKind::ListExpr => {
                let items = elems
                    .iter()
                    .filter(|e| {
                        !matches!(
                            token_kind(e),
                            Some(SyntaxKind::LBracket)
                                | Some(SyntaxKind::RBracket)
                                | Some(SyntaxKind::Comma)
                        )
                    })
                    .map(|e| self.expr(e.clone()))
                    .collect();
                ExprKind::List(items)
            }
            _ => {
                // 不明なノード: 最初の子を式として扱う
                return match elems.first() {
                    Some(e) => self.expr(e.clone()),
                    None => self.dummy_expr(span),
                };
            }
        };
        Expr { span, kind }
    }
}

// ---- CST 走査ヘルパ ----

fn sig_elems(node: &SyntaxNode) -> Vec<El> {
    node.children_with_tokens()
        .filter(|e| match e {
            NodeOrToken::Token(t) => !t.kind().is_trivia(),
            NodeOrToken::Node(_) => true,
        })
        .collect()
}

fn as_node(el: &El) -> Option<&SyntaxNode> {
    match el {
        NodeOrToken::Node(n) => Some(n),
        NodeOrToken::Token(_) => None,
    }
}

fn as_token(el: &El) -> Option<&SyntaxToken> {
    match el {
        NodeOrToken::Token(t) => Some(t),
        NodeOrToken::Node(_) => None,
    }
}

fn token_kind(el: &El) -> Option<SyntaxKind> {
    as_token(el).map(|t| t.kind())
}

fn is_token_kind(el: &El, kind: SyntaxKind) -> bool {
    token_kind(el) == Some(kind)
}

/// 整数リテラル文字列 (10 進 / `0x` 16 進、`_` 区切り可) を i64 へ。
fn parse_int_literal(text: &str) -> Result<i64, std::num::ParseIntError> {
    let clean: String = text.chars().filter(|c| *c != '_').collect();
    if let Some(hex) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        i64::from_str_radix(hex, 16)
    } else {
        clean.parse::<i64>()
    }
}

fn range_span(range: rowan::TextRange) -> Span {
    Span::new(
        u32::from(range.start()) as usize,
        u32::from(range.end()) as usize,
    )
}

fn node_span(node: &SyntaxNode) -> Span {
    range_span(node.text_range())
}

/// 先頭の有意要素から始まる span。CST ノードには前行の空白・コメントの
/// トリビアが含まれるため、そのまま使うと診断範囲が前の文の末尾から
/// 始まって見えてしまう (裸の式文で顕著)。子ノードもトリビアを含みうるため再帰する。
fn trimmed_span(node: &SyntaxNode) -> Span {
    let end = node_span(node).end;
    fn first_sig_start(el: &El) -> usize {
        match el {
            NodeOrToken::Token(t) => u32::from(t.text_range().start()) as usize,
            NodeOrToken::Node(n) => match n.children_with_tokens().find(|e| match e {
                NodeOrToken::Token(t) => !t.kind().is_trivia(),
                NodeOrToken::Node(_) => true,
            }) {
                Some(inner) => first_sig_start(&inner),
                None => u32::from(n.text_range().start()) as usize,
            },
        }
    }
    match node.children_with_tokens().find(|e| match e {
        NodeOrToken::Token(t) => !t.kind().is_trivia(),
        NodeOrToken::Node(_) => true,
    }) {
        Some(el) => Span::new(first_sig_start(&el), end),
        None => Span::new(end, end),
    }
}

fn token_span(tok: &SyntaxToken) -> Span {
    range_span(tok.text_range())
}

struct Cur<'a> {
    elems: &'a [El],
    pos: usize,
}

impl<'a> Cur<'a> {
    fn new(elems: &'a [El]) -> Self {
        Cur { elems, pos: 0 }
    }

    fn peek_token_kind_at(&self, n: usize) -> Option<SyntaxKind> {
        self.elems.get(self.pos + n).and_then(token_kind)
    }

    fn peek_is_name(&self) -> bool {
        self.peek_token_kind_at(0).is_some_and(|k| k.is_name())
    }

    /// 先読み: `名前 ("." 名前)* "="` の形か (ドット付き引数名の判定)。
    fn dotted_name_eq_ahead(&self) -> bool {
        let mut i = 1usize;
        loop {
            match self.peek_token_kind_at(i) {
                Some(SyntaxKind::Eq) => return true,
                Some(SyntaxKind::Dot)
                    if self
                        .peek_token_kind_at(i + 1)
                        .is_some_and(|k| k.is_name() || k == SyntaxKind::Int) =>
                {
                    i += 2;
                }
                _ => return false,
            }
        }
    }

    fn peek_node_kind(&self) -> Option<SyntaxKind> {
        self.elems
            .get(self.pos)
            .and_then(|e| as_node(e).map(|n| n.kind()))
    }

    fn next_elem(&mut self) -> Option<&'a El> {
        let e = self.elems.get(self.pos);
        if e.is_some() {
            self.pos += 1;
        }
        e
    }

    fn bump_elem(&mut self) -> Option<&'a El> {
        self.next_elem()
    }

    fn eat_token(&mut self, kind: SyntaxKind) -> bool {
        if self.peek_token_kind_at(0) == Some(kind) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_ident(&mut self) -> Option<&'a SyntaxToken> {
        if self.peek_token_kind_at(0) == Some(SyntaxKind::Ident) {
            let tok = as_token(&self.elems[self.pos]);
            self.pos += 1;
            tok
        } else {
            None
        }
    }

    fn eat_node_kind(&mut self, kind: SyntaxKind) -> Option<&'a SyntaxNode> {
        if self.peek_node_kind() == Some(kind) {
            let node = as_node(&self.elems[self.pos]);
            self.pos += 1;
            node
        } else {
            None
        }
    }
}

fn binop_of_kind(kind: SyntaxKind) -> Option<BinOp> {
    Some(match kind {
        SyntaxKind::OrOr => BinOp::Or,
        SyntaxKind::AndAnd => BinOp::And,
        SyntaxKind::EqEq => BinOp::Eq,
        SyntaxKind::NotEq => BinOp::Ne,
        SyntaxKind::Lt => BinOp::Lt,
        SyntaxKind::LtEq => BinOp::Le,
        SyntaxKind::Gt => BinOp::Gt,
        SyntaxKind::GtEq => BinOp::Ge,
        SyntaxKind::Plus => BinOp::Add,
        SyntaxKind::Minus => BinOp::Sub,
        SyntaxKind::Star => BinOp::Mul,
        SyntaxKind::Slash => BinOp::Div,
        SyntaxKind::Percent => BinOp::Mod,
        _ => return None,
    })
}

// ---- 文字列デコード (CST トークンは原文のため再デコードする) ----

fn decode_str_token(raw: &str) -> String {
    // raw string: r"..." / r#"..."# (エスケープなしでそのまま)
    if let Some(rest) = raw.strip_prefix('r') {
        let hashes = rest.bytes().take_while(|b| *b == b'#').count();
        if rest.as_bytes().get(hashes) == Some(&b'"') {
            let after_open = &rest[hashes + 1..];
            let closing = format!("\"{}", "#".repeat(hashes));
            if let Some(inner) = after_open.strip_suffix(&closing) {
                return inner.to_owned();
            }
            return after_open.to_owned();
        }
    }
    let inner = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw);
    decode_escapes(inner)
}

fn decode_fstr_token(raw: &str) -> String {
    let inner = raw
        .strip_prefix("f\"")
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw);
    decode_escapes_fstring(inner)
}

/// f-string のデコード。リテラル波括弧用の `\u{7b}` / `\u{7d}` は補間分割前に
/// プレースホルダ (U+E000 / U+E001) へ退避し、型検査側で戻す (仕様 language §5.5)。
fn decode_escapes_fstring(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('u') => {
                if chars.next() == Some('{') {
                    let mut hex = String::new();
                    for c2 in chars.by_ref() {
                        if c2 == '}' {
                            break;
                        }
                        hex.push(c2);
                    }
                    let ch = u32::from_str_radix(&hex, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .unwrap_or('\u{FFFD}');
                    out.push(match ch {
                        '{' => '\u{E000}',
                        '}' => '\u{E001}',
                        other => other,
                    });
                } else {
                    out.push('u');
                }
            }
            Some(other) => out.push(other),
        }
    }
    out
}

fn decode_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('u') => {
                if chars.next() == Some('{') {
                    let mut hex = String::new();
                    for c2 in chars.by_ref() {
                        if c2 == '}' {
                            break;
                        }
                        hex.push(c2);
                    }
                    let ch = u32::from_str_radix(&hex, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .unwrap_or('\u{FFFD}');
                    out.push(ch);
                } else {
                    out.push('u');
                }
            }
            Some(other) => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests;

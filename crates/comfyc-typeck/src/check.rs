//! 宣言・文・式の型検査と定数評価。
//!
//! 方針 (01 §3 / §5):
//! - すべての式は「型 + 定数値 (あれば)」のペアで伝播する
//! - ノード呼び出しはスキーマ (required/optional) と照合する
//! - widget への定数はレンジ・列挙値も検査する (CCP0306 / CCP0307)
//! - `seed` 型は INT widget への代入を許可する
//! - `if` はコンパイル時定数条件のみ。定数真の枝の定義は外側から見える
//! - `for` は定数リストを要素ごとに本体検査する (上限 256、CCP0404)

use std::collections::{HashMap, HashSet};

use comfyc_graph::ConstValue;
use comfyc_schema::{
    ConstValue as SchemaConst, InputKind, InputSpec, SchemaSet, TypeRef as SchemaTypeRef,
    WidgetSpec,
};
use comfyc_syntax::ast::*;

use crate::{const_ty, fmt_const_float, schema_const_to_graph, ty_from_type_expr, Ty};

/// ファイル全体を型検査し、診断を位置順 (重複除去済み) で返す。
pub fn check_file(file: &File, schema: &SchemaSet) -> Vec<Diagnostic> {
    let mut checker = Checker {
        schema,
        aliases: HashMap::new(),
        sigs: HashMap::new(),
        diags: Vec::new(),
        current_decl: String::new(),
        output_count: 0,
    };

    // use エイリアス収集
    for item in &file.items {
        if let Item::Use(u) = item {
            let alias = u
                .alias
                .clone()
                .or_else(|| u.path.last().cloned())
                .unwrap_or_default();
            if !alias.is_empty() {
                checker.aliases.insert(alias, u.path.join("."));
            }
        }
    }

    // 宣言シグネチャ先行収集 (前方参照可能にする)
    for item in &file.items {
        if let Item::Decl(d) = item {
            let sig = Sig {
                params: d
                    .params
                    .iter()
                    .map(|p| (p.name.clone(), ty_from_type_expr(&p.ty), p.default.is_some()))
                    .collect(),
                ret: d.ret_ty.as_ref().map(ty_from_type_expr).unwrap_or(Ty::Unknown),
            };
            if checker.sigs.contains_key(&d.name) {
                checker.diag(
                    "CCP0206",
                    d.name_span,
                    format!("duplicate definition of `{}`", d.name),
                );
            } else {
                checker.sigs.insert(d.name.clone(), sig);
            }
        }
    }

    for item in &file.items {
        if let Item::Decl(d) = item {
            checker.check_decl(d);
        }
    }

    // ループ展開による重複診断を除く (同一コード・位置・文面)
    let mut seen: HashSet<(String, usize, usize, String)> = HashSet::new();
    checker.diags.retain(|d| {
        seen.insert((d.code.clone(), d.span.start, d.span.end, d.message.clone()))
    });
    checker.diags.sort_by_key(|d| d.span.start);
    checker.diags
}

/// 型付き式 (型 + 定数値)。
#[derive(Debug, Clone)]
struct Typed {
    ty: Ty,
    konst: Option<ConstValue>,
}

impl Typed {
    fn new(ty: Ty) -> Self {
        Typed { ty, konst: None }
    }

    fn constant(ty: Ty, value: ConstValue) -> Self {
        Typed { ty, konst: Some(value) }
    }

    fn unknown() -> Self {
        Typed { ty: Ty::Unknown, konst: None }
    }
}

/// スコープ付き環境。代入は既存の束縛があればそちらを更新し、
/// 無ければ現在のスコープに作る (コンパイル時 `if` の枝の定義が
/// 外に漏れるのは定数条件の枝のみ — `check_stmt` 側で制御する)。
struct Env {
    scopes: Vec<HashMap<String, Typed>>,
}

impl Env {
    fn new() -> Self {
        Env { scopes: vec![HashMap::new()] }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn lookup(&self, name: &str) -> Option<Typed> {
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                return Some(v.clone());
            }
        }
        None
    }

    fn contains_current(&self, name: &str) -> bool {
        self.scopes.last().is_some_and(|s| s.contains_key(name))
    }

    fn bind(&mut self, name: &str, value: Typed) {
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                scope.insert(name.to_owned(), value);
                return;
            }
        }
        self.bind_current(name, value);
    }

    fn bind_current(&mut self, name: &str, value: Typed) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_owned(), value);
        }
    }
}

#[derive(Debug, Clone)]
struct Sig {
    params: Vec<(String, Ty, bool)>, // (名前, 型, 既定値あり)
    ret: Ty,
}

struct Checker<'a> {
    schema: &'a SchemaSet,
    aliases: HashMap<String, String>,
    sigs: HashMap<String, Sig>,
    diags: Vec<Diagnostic>,
    current_decl: String,
    output_count: usize,
}

const UNROLL_LIMIT: usize = 256;

impl<'a> Checker<'a> {
    fn diag(&mut self, code: &str, span: Span, message: String) {
        self.diags.push(Diagnostic::error(code, span, message));
    }

    fn warn(&mut self, code: &str, span: Span, message: String) {
        self.diags.push(Diagnostic {
            code: code.to_owned(),
            span,
            message,
            severity: Severity::Warning,
        });
    }

    // ---- 宣言 ----

    fn check_decl(&mut self, d: &Decl) {
        self.current_decl = d.name.clone();
        self.output_count = 0;
        let mut env = Env::new();

        for p in &d.params {
            let ty = ty_from_type_expr(&p.ty);
            if d.kind == DeclKind::Graph
                && matches!(ty.unraw(), Ty::Socket(_) | Ty::Record(_) | Ty::Tuple(_))
            {
                self.diag(
                    "CCP0315",
                    p.name_span,
                    format!("parameter `{}` cannot have socket type `{ty}`", p.name),
                );
            }
            if env.contains_current(&p.name) {
                self.diag("CCP0206", p.name_span, format!("duplicate parameter `{}`", p.name));
            }
            env.bind_current(&p.name, Typed::new(ty.clone()));
            if let Some(def) = &p.default {
                let typed = self.check_expr(def, &mut env);
                self.check_assignable(
                    &ty,
                    &typed,
                    def.span,
                    "CCP0302",
                    &format!("default value of parameter `{}`", p.name),
                );
            }
        }

        let trailing = self.check_block(&d.body, &mut env);

        if d.kind == DeclKind::Graph && self.output_count == 0 {
            self.diag(
                "CCP0401",
                d.name_span,
                format!("graph `{}` has no output node call (e.g. SaveImage)", d.name),
            );
        }

        if let Some(rt) = &d.ret_ty {
            let expected = ty_from_type_expr(rt);
            match &trailing {
                Some((typed, span)) => {
                    self.check_assignable(&expected, typed, *span, "CCP0310", "return value")
                }
                None => self.diag(
                    "CCP0310",
                    d.name_span,
                    "missing trailing expression for the declared return type".to_owned(),
                ),
            }
        }
    }

    fn check_block(&mut self, block: &Block, env: &mut Env) -> Option<(Typed, Span)> {
        for stmt in &block.stmts {
            self.check_stmt(stmt, env);
        }
        match &block.trailing {
            Some(e) => {
                let typed = self.check_expr(e, env);
                Some((typed, e.span))
            }
            None => None,
        }
    }

    fn check_stmt(&mut self, stmt: &Stmt, env: &mut Env) {
        match &stmt.kind {
            StmtKind::Let { name, ty, value, .. } => {
                let typed = self.check_expr(value, env);
                let declared = ty.as_ref().map(ty_from_type_expr);
                if let Some(dt) = &declared {
                    self.check_assignable(
                        dt,
                        &typed,
                        value.span,
                        "CCP0301",
                        &format!("binding `{name}`"),
                    );
                }
                let eff_ty = declared.unwrap_or_else(|| typed.ty.clone());
                env.bind(
                    name,
                    Typed { ty: eff_ty, konst: typed.konst.clone() },
                );
            }
            StmtKind::Expr(e) => {
                self.check_expr(e, env);
            }
            StmtKind::For { var, iter, body, .. } => {
                let iter_typed = self.check_expr(iter, env);
                match &iter_typed.konst {
                    Some(ConstValue::List(items)) => {
                        if items.len() > UNROLL_LIMIT {
                            self.diag(
                                "CCP0404",
                                iter.span,
                                format!(
                                    "unroll limit exceeded ({} > {UNROLL_LIMIT})",
                                    items.len()
                                ),
                            );
                        }
                        env.push_scope();
                        for item in items.iter().take(UNROLL_LIMIT) {
                            env.bind_current(
                                var,
                                Typed {
                                    ty: const_ty(item),
                                    konst: Some(item.clone()),
                                },
                            );
                            self.check_block(body, env);
                        }
                        env.pop_scope();
                    }
                    _ => {
                        self.diag(
                            "CCP0314",
                            iter.span,
                            "for iterator must be a compile-time constant list".to_owned(),
                        );
                        env.push_scope();
                        env.bind_current(var, Typed::unknown());
                        self.check_block(body, env);
                        env.pop_scope();
                    }
                }
            }
            StmtKind::If { cond, then_block, else_block } => {
                let ct = self.check_expr(cond, env);
                let (then_visible, else_visible) = match &ct.konst {
                    Some(ConstValue::Bool(true)) => (true, false),
                    Some(ConstValue::Bool(false)) => (false, true),
                    _ => {
                        if ct.konst.is_none() {
                            self.diag(
                                "CCP0314",
                                cond.span,
                                "if condition must be a compile-time constant".to_owned(),
                            );
                        }
                        (false, false)
                    }
                };
                if then_visible {
                    self.check_block(then_block, env);
                } else {
                    env.push_scope();
                    self.check_block(then_block, env);
                    env.pop_scope();
                }
                if let Some(eb) = else_block {
                    if else_visible {
                        self.check_block(eb, env);
                    } else {
                        env.push_scope();
                        self.check_block(eb, env);
                        env.pop_scope();
                    }
                }
            }
        }
    }

    // ---- 式 ----

    fn check_expr(&mut self, expr: &Expr, env: &mut Env) -> Typed {
        match &expr.kind {
            ExprKind::Int(v) => Typed::constant(Ty::Int, ConstValue::Int(*v)),
            ExprKind::Float(v) => Typed::constant(Ty::Float, ConstValue::Float(*v)),
            ExprKind::Str(s) => Typed::constant(Ty::Str, ConstValue::Str(s.clone())),
            ExprKind::Bool(b) => Typed::constant(Ty::Bool, ConstValue::Bool(*b)),
            ExprKind::FString(raw) => self.check_fstring(raw, expr.span, env),
            ExprKind::Ident(name) => {
                if let Some(t) = env.lookup(name) {
                    return t;
                }
                if name == "random" {
                    return Typed::new(Ty::Seed);
                }
                self.diag("CCP0201", expr.span, format!("undefined variable `{name}`"));
                Typed::unknown()
            }
            ExprKind::Field { base, name, name_span } => {
                let bt = self.check_expr(base, env);
                match bt.ty.unraw().clone() {
                    Ty::Record(fields) => {
                        match fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                            Some((_, fty)) => Typed::new(fty.clone()),
                            None => {
                                let available: Vec<&str> =
                                    fields.iter().map(|(n, _)| n.as_str()).collect();
                                self.diag(
                                    "CCP0313",
                                    *name_span,
                                    format!(
                                        "`{}` has no field `{name}` (available: {})",
                                        bt.ty,
                                        available.join(", ")
                                    ),
                                );
                                Typed::unknown()
                            }
                        }
                    }
                    Ty::Unknown => Typed::unknown(),
                    Ty::Unit => {
                        self.diag(
                            "CCP0311",
                            expr.span,
                            "cannot read a field of a node with no outputs".to_owned(),
                        );
                        Typed::unknown()
                    }
                    other => {
                        self.diag(
                            "CCP0313",
                            *name_span,
                            format!("`{other}` has no field `{name}`"),
                        );
                        Typed::unknown()
                    }
                }
            }
            ExprKind::List(elems) => {
                let mut tys = Vec::new();
                let mut konst_items = Vec::new();
                let mut all_const = true;
                for e in elems {
                    let t = self.check_expr(e, env);
                    match t.konst {
                        Some(k) => konst_items.push(k),
                        None => all_const = false,
                    }
                    tys.push(t.ty);
                }
                let elem_ty = tys
                    .iter()
                    .find(|t| !t.is_unknown())
                    .cloned()
                    .unwrap_or(Ty::Unknown);
                Typed {
                    ty: Ty::List(Box::new(elem_ty)),
                    konst: if all_const {
                        Some(ConstValue::List(konst_items))
                    } else {
                        None
                    },
                }
            }
            ExprKind::Unary { op, expr: inner } => {
                let t = self.check_expr(inner, env);
                self.check_unary(*op, t, expr.span)
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let l = self.check_expr(lhs, env);
                let r = self.check_expr(rhs, env);
                self.check_binary(*op, l, r, expr.span)
            }
            ExprKind::Range { start, end, inclusive } => {
                let s = self.check_expr(start, env);
                let e = self.check_expr(end, env);
                match (&s.konst, &e.konst) {
                    (Some(ConstValue::Int(lo)), Some(ConstValue::Int(hi))) => {
                        let hi_eff = if *inclusive {
                            hi.checked_add(1)
                        } else {
                            Some(*hi)
                        };
                        match hi_eff {
                            Some(hi_eff)
                                if hi_eff
                                    .checked_sub(*lo)
                                    .is_some_and(|n| (0..=UNROLL_LIMIT as i64).contains(&n)) =>
                            {
                                let items: Vec<ConstValue> = (*lo..hi_eff)
                                    .map(ConstValue::Int)
                                    .collect();
                                Typed {
                                    ty: Ty::List(Box::new(Ty::Int)),
                                    konst: Some(ConstValue::List(items)),
                                }
                            }
                            _ => {
                                self.diag(
                                    "CCP0404",
                                    expr.span,
                                    "range expansion exceeds the unroll limit (256)".to_string(),
                                );
                                Typed {
                                    ty: Ty::List(Box::new(Ty::Int)),
                                    konst: None,
                                }
                            }
                        }
                    }
                    _ => {
                        if s.konst.is_none() || e.konst.is_none() {
                            self.diag(
                                "CCP0314",
                                expr.span,
                                "range bounds must be compile-time constants".to_string(),
                            );
                        } else {
                            self.diag(
                                "CCP0301",
                                expr.span,
                                "range bounds must be integers".to_string(),
                            );
                        }
                        Typed {
                            ty: Ty::List(Box::new(Ty::Int)),
                            konst: None,
                        }
                    }
                }
            }
            ExprKind::Call { callee, args } => self.check_call(expr, callee, args, env),
        }
    }

    fn check_unary(&mut self, op: UnOp, t: Typed, span: Span) -> Typed {
        if t.konst.is_none() && !t.ty.is_unknown() {
            self.diag(
                "CCP0314",
                span,
                "unary operand must be a compile-time constant".to_owned(),
            );
        }
        let ty = t.ty.unraw().clone();
        match op {
            UnOp::Neg => {
                let result_ty = match &ty {
                    Ty::Int | Ty::RefinedInt { .. } => negated_refined_int(&ty),
                    Ty::Float | Ty::RefinedFloat { .. } => ty.clone(),
                    Ty::Unknown => Ty::Unknown,
                    _ => {
                        self.diag(
                            "CCP0301",
                            span,
                            format!("cannot apply unary '-' to `{}`", t.ty),
                        );
                        return Typed::unknown();
                    }
                };
                let konst = match &t.konst {
                    Some(ConstValue::Int(v)) => Some(ConstValue::Int(v.wrapping_neg())),
                    Some(ConstValue::Float(v)) => Some(ConstValue::Float(-v)),
                    _ => None,
                };
                Typed { ty: result_ty, konst }
            }
            UnOp::Not => match &ty {
                Ty::Bool => Typed {
                    ty: Ty::Bool,
                    konst: match &t.konst {
                        Some(ConstValue::Bool(b)) => Some(ConstValue::Bool(!b)),
                        _ => None,
                    },
                },
                Ty::Unknown => Typed::unknown(),
                _ => {
                    self.diag("CCP0301", span, format!("cannot apply '!' to `{}`", t.ty));
                    Typed::unknown()
                }
            },
        }
    }

    fn check_binary(&mut self, op: BinOp, l: Typed, r: Typed, span: Span) -> Typed {
        // 二項演算はコンパイル時定数のみ (lower 側 CCP0314 と合わせる)
        if l.konst.is_none() || r.konst.is_none() {
            self.diag(
                "CCP0314",
                span,
                "operands must be compile-time constants".to_owned(),
            );
        }
        let lt = l.ty.unraw().clone();
        let rt = r.ty.unraw().clone();
        match op {
            BinOp::And | BinOp::Or => {
                let ok = |t: &Ty| matches!(t, Ty::Bool | Ty::Unknown);
                if !(ok(&lt) && ok(&rt)) {
                    self.diag(
                        "CCP0301",
                        span,
                        format!("operands of '{}' must be bool, found `{}` and `{}`", binop_str(op), l.ty, r.ty),
                    );
                }
                let konst = match (&l.konst, &r.konst, op) {
                    (Some(ConstValue::Bool(a)), Some(ConstValue::Bool(b)), BinOp::And) => {
                        Some(ConstValue::Bool(*a && *b))
                    }
                    (Some(ConstValue::Bool(a)), Some(ConstValue::Bool(b)), BinOp::Or) => {
                        Some(ConstValue::Bool(*a || *b))
                    }
                    _ => None,
                };
                Typed { ty: Ty::Bool, konst }
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let konst = match (&l.konst, &r.konst) {
                    (Some(a), Some(b)) => eval_compare(op, a, b),
                    _ => None,
                };
                Typed {
                    ty: Ty::Bool,
                    konst: konst.map(ConstValue::Bool),
                }
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                if lt.is_unknown() || rt.is_unknown() {
                    return Typed::unknown();
                }
                if matches!(op, BinOp::Add)
                    && is_str_ty(&lt)
                    && is_str_ty(&rt)
                {
                    let konst = match (&l.konst, &r.konst) {
                        (Some(ConstValue::Str(a)), Some(ConstValue::Str(b))) => {
                            Some(ConstValue::Str(format!("{a}{b}")))
                        }
                        _ => None,
                    };
                    return Typed { ty: Ty::Str, konst };
                }
                if is_num_ty(&lt) && is_num_ty(&rt) {
                    let result_ty = if is_float_ty(&lt) || is_float_ty(&rt) {
                        Ty::Float
                    } else {
                        Ty::Int
                    };
                    let konst = match (&l.konst, &r.konst) {
                        (Some(a), Some(b)) => eval_arith(op, a, b),
                        _ => None,
                    };
                    return Typed { ty: result_ty, konst };
                }
                self.diag(
                    "CCP0301",
                    span,
                    format!(
                        "operands of '{}' must be numeric, found `{}` and `{}`",
                        binop_str(op),
                        l.ty,
                        r.ty
                    ),
                );
                Typed::unknown()
            }
        }
    }

    fn check_fstring(&mut self, raw: &str, span: Span, env: &mut Env) -> Typed {
        let mut out = String::new();
        let mut all_const = true;
        let mut nonconst_diag_done = false;
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            if bytes[i] == b'{' {
                match raw[i + 1..].find('}') {
                    Some(rel) => {
                        let inner = raw[i + 1..i + 1 + rel].trim();
                        match parse_inner_expr(inner) {
                            Some(e) => {
                                let t = self.check_expr(&e, env);
                                match &t.konst {
                                    Some(ConstValue::Str(s)) => out.push_str(s),
                                    Some(ConstValue::Int(n)) => out.push_str(&n.to_string()),
                                    Some(ConstValue::Float(f)) => {
                                        out.push_str(&fmt_const_float(*f))
                                    }
                                    Some(ConstValue::Bool(b)) => {
                                        out.push_str(if *b { "true" } else { "false" })
                                    }
                                    _ => {
                                        all_const = false;
                                        if !nonconst_diag_done {
                                            nonconst_diag_done = true;
                                            self.diag(
                                                "CCP0314",
                                                span,
                                                "f-string interpolation must be a compile-time constant"
                                                    .to_owned(),
                                            );
                                        }
                                    }
                                }
                            }
                            None => {
                                self.diag(
                                    "CCP0101",
                                    span,
                                    format!("invalid interpolation `{{{inner}}}` in f-string"),
                                );
                                all_const = false;
                            }
                        }
                        i = i + 1 + rel + 1;
                    }
                    None => {
                        self.diag("CCP0101", span, "unterminated interpolation in f-string".to_owned());
                        all_const = false;
                        break;
                    }
                }
            } else {
                let next = raw[i..].find('{').map(|p| i + p).unwrap_or(raw.len());
                out.push_str(&raw[i..next]);
                i = next;
            }
        }
        Typed {
            ty: Ty::Str,
            konst: if all_const {
                Some(ConstValue::Str(out))
            } else {
                None
            },
        }
    }

    // ---- 呼び出し ----

    fn check_call(&mut self, whole: &Expr, callee: &Expr, args: &[Arg], env: &mut Env) -> Typed {
        match &callee.kind {
            ExprKind::Ident(name) if name == "fixed" || name == "increment" => {
                for a in args {
                    self.check_expr(&a.value, env);
                }
                Typed::new(Ty::Seed)
            }
            ExprKind::Ident(name) => {
                if name == &self.current_decl && self.sigs.contains_key(name) {
                    self.diag(
                        "CCP0208",
                        callee.span,
                        format!("recursive call to `{name}` is not allowed in a graph"),
                    );
                }
                if self.sigs.contains_key(name) {
                    return self.check_user_call(name, args, whole.span, env);
                }
                if self.schema.get(name).is_some() {
                    return self.check_node_call(name, args, whole.span, env);
                }
                if env.lookup(name).is_some() {
                    self.diag("CCP0301", callee.span, format!("`{name}` is not callable"));
                } else {
                    self.diag(
                        "CCP0202",
                        callee.span,
                        format!("undefined node class or function `{name}`"),
                    );
                }
                for a in args {
                    self.check_expr(&a.value, env);
                }
                Typed::unknown()
            }
            ExprKind::Field { base, name: class, .. } => {
                if let ExprKind::Ident(alias) = &base.kind {
                    if env.lookup(alias).is_some() {
                        self.check_expr(callee, env);
                        self.diag("CCP0301", callee.span, "value is not callable".to_owned());
                        for a in args {
                            self.check_expr(&a.value, env);
                        }
                        return Typed::unknown();
                    }
                    if !self.aliases.contains_key(alias) {
                        self.diag(
                            "CCP0203",
                            base.span,
                            format!("undefined namespace `{alias}` (add a `use` declaration)"),
                        );
                    }
                    return self.check_node_call(class, args, whole.span, env);
                }
                self.check_expr(callee, env);
                self.diag("CCP0301", callee.span, "value is not callable".to_owned());
                for a in args {
                    self.check_expr(&a.value, env);
                }
                Typed::unknown()
            }
            _ => {
                self.check_expr(callee, env);
                self.diag("CCP0301", callee.span, "value is not callable".to_owned());
                for a in args {
                    self.check_expr(&a.value, env);
                }
                Typed::unknown()
            }
        }
    }

    fn check_user_call(&mut self, name: &str, args: &[Arg], call_span: Span, env: &mut Env) -> Typed {
        let sig = self.sigs.get(name).expect("sig exists").clone();
        let param_map: HashMap<&str, (&Ty, bool)> = sig
            .params
            .iter()
            .map(|(n, t, d)| (n.as_str(), (t, *d)))
            .collect();
        let mut seen: HashSet<String> = HashSet::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            let Some(an) = &arg.name else { continue };
            let name_span = arg.name_span.unwrap_or(arg.value.span);
            if !seen.insert(an.clone()) {
                self.diag("CCP0305", name_span, format!("duplicate argument `{an}`"));
                continue;
            }
            match param_map.get(an.as_str()) {
                Some((pty, _)) => self.check_assignable(
                    pty,
                    &typed,
                    arg.value.span,
                    "CCP0302",
                    &format!("argument `{an}` of `{name}`"),
                ),
                None => self.diag(
                    "CCP0304",
                    name_span,
                    format!("`{name}` has no parameter `{an}`"),
                ),
            }
        }
        for (pname, _, has_default) in &sig.params {
            if !has_default && !seen.contains(pname) {
                self.diag(
                    "CCP0303",
                    call_span,
                    format!("missing required argument `{pname}` for `{name}`"),
                );
            }
        }
        Typed::new(sig.ret)
    }

    fn check_node_call(&mut self, class: &str, args: &[Arg], call_span: Span, env: &mut Env) -> Typed {
        let Some(node) = self.schema.get(class) else {
            self.diag("CCP0202", call_span, format!("undefined node class `{class}`"));
            for a in args {
                self.check_expr(&a.value, env);
            }
            return Typed::unknown();
        };
        if node.deprecated {
            self.warn(
                "CCP0504",
                call_span,
                format!("node class `{class}` is deprecated"),
            );
        }
        if node.output_node {
            self.output_count += 1;
        }

        let spec_map: HashMap<&str, &InputSpec> = node
            .inputs_required
            .iter()
            .chain(node.inputs_optional.iter())
            .map(|s| (s.name.as_str(), s))
            .collect();

        let mut seen: HashSet<String> = HashSet::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            let Some(an) = &arg.name else { continue };
            let name_span = arg.name_span.unwrap_or(arg.value.span);
            if !seen.insert(an.clone()) {
                self.diag("CCP0305", name_span, format!("duplicate argument `{an}`"));
                continue;
            }
            match spec_map.get(an.as_str()) {
                Some(spec) => {
                    let spec = *spec;
                    self.check_arg_against_spec(class, spec, &typed, arg.value.span)
                }
                None => {
                    self.diag("CCP0304", name_span, format!("`{class}` has no input `{an}`"))
                }
            }
        }

        for req in &node.inputs_required {
            if !seen.contains(&req.name) {
                // autogrow は min が 0 のとき未指定でもよい (GLSLShader の floats 等)
                let autogrow_empty_ok = matches!(
                    &req.kind,
                    InputKind::Widget { spec, .. } if spec.autogrow.as_ref().is_some_and(|t| t.min == 0)
                );
                let has_default = matches!(&req.kind, InputKind::Widget { spec, .. } if spec.default.is_some());
                // socketless ウィジェットで表現できない既定 (CURVE 等) は
                // サーバ側既定に委ねるため必須扱いにしない。
                let socketless_unrepresentable = matches!(
                    &req.kind,
                    InputKind::Widget { spec, .. } if spec.socketless && spec.default.is_none()
                );
                if !has_default && !autogrow_empty_ok && !socketless_unrepresentable {
                    self.diag(
                        "CCP0303",
                        call_span,
                        format!("`{class}` is missing required input `{}`", req.name),
                    );
                }
            }
        }

        match node.outputs.len() {
            0 => Typed::new(Ty::Unit),
            1 => Typed::new(socket_ty(&node.outputs[0])),
            _ => Typed::new(Ty::Record(
                node.output_names
                    .iter()
                    .zip(node.outputs.iter())
                    .map(|(n, t)| (n.to_lowercase(), socket_ty(t)))
                    .collect(),
            )),
        }
    }

    fn check_arg_against_spec(&mut self, class: &str, spec: &InputSpec, typed: &Typed, span: Span) {
        match &spec.kind {
            InputKind::Socket { ty } => self.check_socket(class, &spec.name, ty, typed, span),
            InputKind::Widget { ty, spec: wspec } => {
                self.check_widget(class, &spec.name, ty, wspec, typed, span)
            }
            InputKind::Hidden => {}
        }
    }

    fn check_socket(&mut self, class: &str, input_name: &str, expected_raw: &str, typed: &Typed, span: Span) {
        let expected = socket_ty(expected_raw);
        let actual = typed.ty.unraw().clone();
        if actual.is_unknown() || expected.is_unknown() {
            return;
        }
        if matches!(expected, Ty::Any) {
            self.warn(
                "CCP0601",
                span,
                format!("connecting to `*` input `{input_name}` of `{class}` (runtime failure possible)"),
            );
            return;
        }
        let exp_name = match &expected {
            Ty::Socket(s) => Some(s.clone()),
            _ => None,
        };
        match &actual {
            Ty::Socket(s) if exp_name.as_deref() == Some(s.as_str()) => {}
            Ty::Any => {
                self.warn(
                    "CCP0601",
                    span,
                    format!("connecting `any` to `{class}.{input_name}`"),
                );
            }
            _ => {
                if let Some(k) = &typed.konst {
                    if matches!(
                        k,
                        ConstValue::Int(_)
                            | ConstValue::Float(_)
                            | ConstValue::Str(_)
                            | ConstValue::Bool(_)
                    ) {
                        self.warn(
                            "CCP0606",
                            span,
                            format!(
                                "cannot pass a literal to socket-only input `{input_name}` of `{class}` (api format cannot express this)"
                            ),
                        );
                        return;
                    }
                }
                self.diag(
                    "CCP0302",
                    span,
                    format!(
                        "type mismatch for `{class}.{input_name}`: expected `{expected}`, found `{}`",
                        typed.ty
                    ),
                );
            }
        }
    }

    fn check_widget(
        &mut self,
        class: &str,
        input_name: &str,
        expected: &SchemaTypeRef,
        wspec: &WidgetSpec,
        typed: &Typed,
        span: Span,
    ) {
        let raw = matches!(typed.ty, Ty::Raw(_));
        let actual = typed.ty.unraw().clone();
        if actual.is_unknown() {
            return;
        }
        let ctx = format!("`{class}.{input_name}`");

        // `COMFY_AUTOGROW_V3`: list<要素型> として検査する。
        // 定数リストなら長さ (min..=max) と各要素の型を検査する。
        if let Some(tpl) = &wspec.autogrow {
            let expected_elem = socket_ty(&tpl.element_ty);
            // 要素型の適合: PRIM 型の場合の射影。ソケット型は Ty::Socket。
            let elem_matches = |elem_ty: &Ty| -> bool {
                let e = elem_ty.unraw();
                if e == &expected_elem {
                    return true;
                }
                // FLOAT の autogrow は int 定数も許容する (0.5 は float、0 は int)
                if expected_elem == Ty::Socket("FLOAT".to_owned()) {
                    return matches!(e, Ty::Float | Ty::Int | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. });
                }
                if expected_elem == Ty::Socket("INT".to_owned()) {
                    return matches!(e, Ty::Int | Ty::RefinedInt { .. });
                }
                if expected_elem == Ty::Socket("BOOLEAN".to_owned()) {
                    return matches!(e, Ty::Bool);
                }
                if expected_elem == Ty::Socket("STRING".to_owned()) {
                    return matches!(e, Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. });
                }
                self.assignable_quiet(&expected_elem, e)
            };
            match (&actual, &typed.konst) {
                (Ty::List(elem_ty), Some(ConstValue::List(items))) => {
                    let len = items.len() as u32;
                    let elem_ok = elem_matches(elem_ty);
                    if !(tpl.min..=tpl.max).contains(&len) {
                        self.diag(
                            "CCP0307",
                            span,
                            format!(
                                "{ctx}: autogrow list length {len} is out of range {}..={}",
                                tpl.min, tpl.max
                            ),
                        );
                    }
                    if !elem_ok {
                        self.diag(
                            "CCP0302",
                            span,
                            format!(
                                "{ctx}: expects list<{expected_elem}>, found list<{elem_ty}>"
                            ),
                        );
                    }
                }
                (Ty::List(elem_ty), None) => {
                    if !elem_matches(elem_ty) {
                        self.diag(
                            "CCP0302",
                            span,
                            format!("{ctx}: expects list<{expected_elem}>, found list<{elem_ty}>"),
                        );
                    }
                }
                _ => {
                    self.diag(
                        "CCP0302",
                        span,
                        format!("{ctx}: expects list<{expected_elem}>, found `{actual}`"),
                    );
                }
            }
            return;
        }
        match expected {
            SchemaTypeRef::Int => {
                if matches!(actual, Ty::Seed) {
                    return;
                }
                let (smin, smax) = int_bounds(wspec);
                match (&actual, &typed.konst) {
                    (_, Some(ConstValue::Int(v))) => {
                        if !raw && out_of_range_i64(*v, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!("{ctx}: value `{v}` is out of range {smin:?}..={smax:?}"),
                            );
                        }
                    }
                    (_, Some(ConstValue::Float(_))) => {
                        self.diag("CCP0308", span, format!("{ctx} expects an integer, found a float literal"));
                    }
                    (Ty::Int, _) => {}
                    (Ty::RefinedInt { min, max }, _) => {
                        if !raw && !i64_subset(*min, *max, smin, smax) {
                            self.diag("CCP0307", span, format!("{ctx}: integer range is not within {smin:?}..={smax:?}"));
                        }
                    }
                    (Ty::Float | Ty::RefinedFloat { .. }, _) => {
                        self.diag("CCP0308", span, format!("{ctx} expects an integer, found `{actual}`"));
                    }
                    _ => self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected an integer, found `{actual}`"),
                    ),
                }
            }
            SchemaTypeRef::Float => {
                let (smin, smax) = float_bounds(wspec);
                match (&actual, &typed.konst) {
                    (_, Some(ConstValue::Float(v))) => {
                        if !raw && out_of_range_f64(*v, smin, smax) {
                            self.diag("CCP0307", span, format!("{ctx}: value `{v}` is out of range {smin:?}..={smax:?}"));
                        }
                    }
                    (_, Some(ConstValue::Int(v))) => {
                        if !raw && out_of_range_f64(*v as f64, smin, smax) {
                            self.diag("CCP0307", span, format!("{ctx}: value `{v}` is out of range {smin:?}..={smax:?}"));
                        }
                    }
                    (Ty::Float, _) => {}
                    (Ty::RefinedFloat { min, max }, _) => {
                        if !raw && !f64_subset(*min, *max, smin, smax) {
                            self.diag("CCP0307", span, format!("{ctx}: float range is not within {smin:?}..={smax:?}"));
                        }
                    }
                    (Ty::Int, _) => {}
                    (Ty::RefinedInt { min, max }, _) => {
                        let amin = min.map(|v| v as f64);
                        let amax = max.map(|v| v as f64);
                        if !raw && !f64_subset(amin, amax, smin, smax) {
                            self.diag("CCP0307", span, format!("{ctx}: integer range is not within {smin:?}..={smax:?}"));
                        }
                    }
                    _ => self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected a float, found `{actual}`"),
                    ),
                }
            }
            SchemaTypeRef::Str => {
                let ok = matches!(actual, Ty::Str | Ty::RefinedStr { .. });
                if !ok {
                    self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected a string, found `{actual}`"),
                    );
                }
            }
            SchemaTypeRef::RemoteCombo => {
                self.warn(
                    "CCP0505",
                    span,
                    format!("{ctx} is a dynamic (remote) combo; its value is not checked"),
                );
                let ok = matches!(actual, Ty::Str | Ty::RefinedStr { .. });
                if !ok {
                    self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected a string, found `{actual}`"),
                    );
                }
            }
            SchemaTypeRef::Bool => {
                if !matches!(actual, Ty::Bool) {
                    self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected a bool, found `{actual}`"),
                    );
                }
            }
            SchemaTypeRef::Enum { options } => {
                // 候補が空の COMBO はサーバ側で動的に決まる (CustomCombo の
                // choice、ファイル一覧が空のローダ等) ため値検査をスキップする。
                if options.is_empty() {
                    let ok = matches!(actual, Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. });
                    if !ok {
                        self.diag(
                            "CCP0302",
                            span,
                            format!("type mismatch for {ctx}: expected a string, found `{actual}`"),
                        );
                    }
                    return;
                }
                if let Some(ConstValue::Str(s)) = &typed.konst {
                    if !raw
                        && !options
                            .iter()
                            .any(|o| schema_const_to_graph(o) == ConstValue::Str(s.clone()))
                    {
                        self.diag(
                            "CCP0306",
                            span,
                            format!("{ctx} has no variant `{s}`"),
                        );
                    }
                    return;
                }
                match &actual {
                    Ty::Enum { options: ao } if same_options(ao, options) => {}
                    Ty::Str | Ty::RefinedStr { .. } => {
                        if !raw {
                            self.diag(
                                "CCP0302",
                                span,
                                format!("{ctx} expects an enum value, found a plain string (use Raw<...> to bypass)"),
                            );
                        }
                    }
                    _ => self.diag(
                        "CCP0302",
                        span,
                        format!("type mismatch for {ctx}: expected an enum value, found `{actual}`"),
                    ),
                }
            }
            SchemaTypeRef::Any => {}
        }
    }

    /// 代入可能性 (代入・戻り値・fn引数・パラメータ既定値共通)。
    fn check_assignable(
        &mut self,
        expected: &Ty,
        typed: &Typed,
        span: Span,
        code: &str,
        what: &str,
    ) {
        let exp = expected.unraw().clone();
        let act = typed.ty.unraw().clone();
        let raw = matches!(typed.ty, Ty::Raw(_));
        if exp.is_unknown() || act.is_unknown() {
            return;
        }
        if matches!(exp, Ty::Any) || matches!(act, Ty::Any) {
            return;
        }

        // 絞り込み型への定数の値域検査
        match (&exp, &typed.konst) {
            (Ty::RefinedInt { min, max }, Some(ConstValue::Int(v))) => {
                if out_of_range_i64(*v, *min, *max) {
                    self.diag("CCP0307", span, format!("{what}: value `{v}` is out of range {min:?}..={max:?}"));
                    return;
                }
            }
            (Ty::RefinedFloat { min, max }, Some(ConstValue::Float(v))) => {
                if out_of_range_f64(*v, *min, *max) {
                    self.diag("CCP0307", span, format!("{what}: value `{v}` is out of range {min:?}..={max:?}"));
                    return;
                }
            }
            (Ty::RefinedFloat { min, max }, Some(ConstValue::Int(v))) => {
                if out_of_range_f64(*v as f64, *min, *max) {
                    self.diag("CCP0307", span, format!("{what}: value `{v}` is out of range {min:?}..={max:?}"));
                    return;
                }
            }
            (Ty::RefinedStr { min_len, max_len }, Some(ConstValue::Str(s))) => {
                let len = s.chars().count();
                let lo_ok = min_len.is_none_or(|m| len >= m);
                let hi_ok = max_len.is_none_or(|m| len <= m);
                if !(lo_ok && hi_ok) {
                    self.diag("CCP0307", span, format!("{what}: string length {len} is out of range"));
                    return;
                }
            }
            _ => {}
        }

        if exp == act {
            return;
        }

        let ok = match (&exp, &act) {
            (Ty::Int, Ty::RefinedInt { .. }) => true,
            (Ty::RefinedInt { .. }, Ty::Int) => true,
            (Ty::RefinedInt { min: emin, max: emax }, Ty::RefinedInt { min: amin, max: amax }) => {
                i64_subset(*amin, *amax, *emin, *emax)
            }
            (Ty::Float, Ty::Int | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. } | Ty::Float) => true,
            (Ty::RefinedFloat { .. }, Ty::Int | Ty::RefinedInt { .. } | Ty::Float) => true,
            (Ty::RefinedFloat { min: emin, max: emax }, Ty::RefinedFloat { min: amin, max: amax }) => {
                f64_subset(*amin, *amax, *emin, *emax)
            }
            (Ty::Str, Ty::RefinedStr { .. }) => true,
            (Ty::Str, Ty::Enum { .. }) => true,
            (Ty::RefinedStr { .. }, Ty::Str | Ty::RefinedStr { .. }) => true,
            (Ty::List(e), Ty::List(a)) => {
                // 要素型の再帰検査は診断位置が同じになるため、構造一致のみで判定する
                e.unraw() == a.unraw() || self.assignable_quiet(e, a)
            }
            (Ty::Tuple(e), Ty::Tuple(a)) => {
                e.len() == a.len()
                    && e.iter().zip(a.iter()).all(|(x, y)| x.unraw() == y.unraw() || self.assignable_quiet(x, y))
            }
            (Ty::Record(e), Ty::Record(a)) => e.iter().all(|(n, et)| {
                a.iter()
                    .find(|(an, _)| an == n)
                    .is_some_and(|(_, at)| et.unraw() == at.unraw() || self.assignable_quiet(et, at))
            }),
            (Ty::Enum { options }, Ty::Enum { options: ao }) => same_options(options, ao),
            _ => false,
        };

        if ok {
            return;
        }

        // 列挙型への定数文字列のメンバー検査は専用コードにする
        if let Ty::Enum { options } = &exp {
            // 候補が空の Enum は動的候補として扱い、メンバー検査をスキップする。
            if options.is_empty() {
                let ok = matches!(act, Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. });
                if ok {
                    return;
                }
            }
            if let Some(ConstValue::Str(s)) = &typed.konst {
                if !raw
                    && !options
                        .iter()
                        .any(|o| schema_const_to_graph(o) == ConstValue::Str(s.clone()))
                {
                    self.diag("CCP0306", span, format!("{what}: `{s}` is not a valid variant"));
                    return;
                }
                if raw {
                    return;
                }
            }
        }

        if (matches!(exp, Ty::Int | Ty::RefinedInt { .. }))
            && matches!(act, Ty::Float | Ty::RefinedFloat { .. })
        {
            self.diag(
                "CCP0308",
                span,
                format!("{what}: expected an integer, found `{act}` (explicit conversion required)"),
            );
            return;
        }

        self.diag(
            code,
            span,
            format!("type mismatch for {what}: expected `{exp}`, found `{act}`"),
        );
    }

    fn assignable_quiet(&self, expected: &Ty, actual: &Ty) -> bool {
        // 構造的な再帰判定 (診断は出さない)。List/Tuple/Record の要素検査用。
        let exp = expected.unraw();
        let act = actual.unraw();
        if exp.is_unknown() || act.is_unknown() || exp == act {
            return true;
        }
        matches!(
            (exp, act),
            (Ty::Float, Ty::Int)
                | (Ty::Float, Ty::RefinedInt { .. })
                | (Ty::Float, Ty::RefinedFloat { .. })
                | (Ty::Int, Ty::RefinedInt { .. })
                | (Ty::Str, Ty::Enum { .. })
                | (Ty::Any, _)
                | (_, Ty::Any)
        )
    }
}

/// RefinedInt の否定 (符号反転で境界が入れ替わる)。
fn negated_refined_int(ty: &Ty) -> Ty {
    match ty {
        Ty::RefinedInt { min, max } => Ty::RefinedInt {
            min: max.map(|v| v.wrapping_neg()),
            max: min.map(|v| v.wrapping_neg()),
        },
        other => other.clone(),
    }
}

fn socket_ty(name: &str) -> Ty {
    if name == "*" {
        Ty::Any
    } else {
        Ty::Socket(name.to_uppercase())
    }
}

fn int_bounds(spec: &WidgetSpec) -> (Option<i64>, Option<i64>) {
    let range = spec.range.as_ref();
    (
        range.and_then(|r| r.min.as_ref()).and_then(schema_const_i64),
        range.and_then(|r| r.max.as_ref()).and_then(schema_const_i64),
    )
}

fn float_bounds(spec: &WidgetSpec) -> (Option<f64>, Option<f64>) {
    let range = spec.range.as_ref();
    (
        range.and_then(|r| r.min.as_ref()).and_then(schema_const_f64),
        range.and_then(|r| r.max.as_ref()).and_then(schema_const_f64),
    )
}

fn schema_const_i64(v: &SchemaConst) -> Option<i64> {
    match v {
        SchemaConst::Int(n) => Some(*n),
        SchemaConst::Float(f) => Some(*f as i64),
        _ => None,
    }
}

fn schema_const_f64(v: &SchemaConst) -> Option<f64> {
    match v {
        SchemaConst::Int(n) => Some(*n as f64),
        SchemaConst::Float(f) => Some(*f),
        _ => None,
    }
}

fn out_of_range_i64(v: i64, min: Option<i64>, max: Option<i64>) -> bool {
    min.is_some_and(|m| v < m) || max.is_some_and(|m| v > m)
}

fn out_of_range_f64(v: f64, min: Option<f64>, max: Option<f64>) -> bool {
    min.is_some_and(|m| v < m) || max.is_some_and(|m| v > m)
}

fn i64_subset(amin: Option<i64>, amax: Option<i64>, smin: Option<i64>, smax: Option<i64>) -> bool {
    let lo_ok = match (amin, smin) {
        (_, None) => true,
        (Some(a), Some(s)) => a >= s,
        (None, Some(_)) => false,
    };
    let hi_ok = match (amax, smax) {
        (_, None) => true,
        (Some(a), Some(s)) => a <= s,
        (None, Some(_)) => false,
    };
    lo_ok && hi_ok
}

fn f64_subset(amin: Option<f64>, amax: Option<f64>, smin: Option<f64>, smax: Option<f64>) -> bool {
    let lo_ok = match (amin, smin) {
        (_, None) => true,
        (Some(a), Some(s)) => a >= s,
        (None, Some(_)) => false,
    };
    let hi_ok = match (amax, smax) {
        (_, None) => true,
        (Some(a), Some(s)) => a <= s,
        (None, Some(_)) => false,
    };
    lo_ok && hi_ok
}

fn same_options(a: &[SchemaConst], b: &[SchemaConst]) -> bool {
    a.len() == b.len()
        && a.iter().all(|x| b.iter().any(|y| schema_const_to_graph(x) == schema_const_to_graph(y)))
}

fn is_int_ty(ty: &Ty) -> bool {
    matches!(ty, Ty::Int | Ty::RefinedInt { .. })
}

fn is_float_ty(ty: &Ty) -> bool {
    matches!(ty, Ty::Float | Ty::RefinedFloat { .. })
}

fn is_num_ty(ty: &Ty) -> bool {
    is_int_ty(ty) || is_float_ty(ty)
}

fn is_str_ty(ty: &Ty) -> bool {
    matches!(ty, Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. } | Ty::RemoteStr)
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

fn eval_arith(op: BinOp, l: &ConstValue, r: &ConstValue) -> Option<ConstValue> {
    match (l, r) {
        (ConstValue::Int(a), ConstValue::Int(b)) => {
            let v = match op {
                BinOp::Add => a.checked_add(*b),
                BinOp::Sub => a.checked_sub(*b),
                BinOp::Mul => a.checked_mul(*b),
                BinOp::Div => {
                    if *b == 0 {
                        None
                    } else {
                        a.checked_div(*b)
                    }
                }
                BinOp::Mod => {
                    if *b == 0 {
                        None
                    } else {
                        a.checked_rem(*b)
                    }
                }
                _ => None,
            };
            v.map(ConstValue::Int)
        }
        _ => {
            let a = const_f64(l)?;
            let b = const_f64(r)?;
            let v = match op {
                BinOp::Add => a + b,
                BinOp::Sub => a - b,
                BinOp::Mul => a * b,
                BinOp::Div => {
                    if b == 0.0 {
                        return None;
                    }
                    a / b
                }
                BinOp::Mod => {
                    if b == 0.0 {
                        return None;
                    }
                    a % b
                }
                _ => return None,
            };
            Some(ConstValue::Float(v))
        }
    }
}

fn eval_compare(op: BinOp, l: &ConstValue, r: &ConstValue) -> Option<bool> {
    let ord = compare_consts(l, r)?;
    Some(match op {
        BinOp::Eq => ord == std::cmp::Ordering::Equal,
        BinOp::Ne => ord != std::cmp::Ordering::Equal,
        BinOp::Lt => ord == std::cmp::Ordering::Less,
        BinOp::Le => ord != std::cmp::Ordering::Greater,
        BinOp::Gt => ord == std::cmp::Ordering::Greater,
        BinOp::Ge => ord != std::cmp::Ordering::Less,
        _ => return None,
    })
}

fn compare_consts(l: &ConstValue, r: &ConstValue) -> Option<std::cmp::Ordering> {
    match (l, r) {
        (ConstValue::Int(a), ConstValue::Int(b)) => Some(a.cmp(b)),
        (ConstValue::Str(a), ConstValue::Str(b)) => Some(a.cmp(b)),
        (ConstValue::Bool(a), ConstValue::Bool(b)) => Some(a.cmp(b)),
        (ConstValue::Float(a), ConstValue::Float(b)) => a.partial_cmp(b),
        _ => {
            let a = const_f64(l)?;
            let b = const_f64(r)?;
            a.partial_cmp(&b)
        }
    }
}

fn const_f64(v: &ConstValue) -> Option<f64> {
    match v {
        ConstValue::Int(n) => Some(*n as f64),
        ConstValue::Float(f) => Some(*f),
        _ => None,
    }
}

fn parse_inner_expr(inner: &str) -> Option<Expr> {
    let src = format!("fn __comfyc_fstring() {{ {inner} }}");
    let (file, _) = comfyc_syntax::parse_source(&src);
    for item in &file.items {
        if let Item::Decl(d) = item {
            if let Some(t) = &d.body.trailing {
                return Some((**t).clone());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn test_schema() -> SchemaSet {
        comfyc_schema::normalize_object_info(&json!({
            "CheckpointLoaderSimple": {
                "input": { "required": {
                    "ckpt_name": ["COMBO", {"options": ["v1-5-pruned-emaonly.safetensors", "sd_xl_base_1.0.safetensors"]}]
                }},
                "output": ["MODEL", "CLIP", "VAE"],
                "output_name": ["MODEL", "CLIP", "VAE"]
            },
            "CLIPTextEncode": {
                "input": { "required": {
                    "text": ["STRING", {"multiline": true, "default": ""}],
                    "clip": ["CLIP", {}]
                }},
                "output": ["CONDITIONING"],
                "output_name": ["CONDITIONING"]
            },
            "EmptyLatentImage": {
                "input": { "required": {
                    "width": ["INT", {"default": 512, "min": 16, "max": 16384}],
                    "height": ["INT", {"default": 512, "min": 16, "max": 16384}],
                    "batch_size": ["INT", {"default": 1, "min": 1, "max": 4096}]
                }},
                "output": ["LATENT"],
                "output_name": ["LATENT"]
            },
            "KSampler": {
                "input": { "required": {
                    "model": ["MODEL", {}],
                    "seed": ["INT", {"default": 0, "min": 0, "max": 18446744073709551615u64, "control_after_generate": true}],
                    "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
                    "cfg": ["FLOAT", {"default": 8.0, "min": 0.0, "max": 100.0, "step": 0.1}],
                    "sampler_name": [["euler", "heun", "dpmpp_2m"]],
                    "scheduler": ["COMBO", {"options": ["normal", "karras"]}],
                    "denoise": ["FLOAT", {"default": 1.0, "min": 0.0, "max": 1.0, "step": 0.01}],
                    "positive": ["CONDITIONING", {}],
                    "negative": ["CONDITIONING", {}],
                    "latent_image": ["LATENT", {}]
                }},
                "output": ["LATENT"],
                "output_name": ["LATENT"]
            },
            "LatentUpscaleBy": {
                "input": { "required": {
                    "samples": ["LATENT", {}],
                    "upscale_method": ["COMBO", {"options": ["nearest-exact", "bilinear"]}],
                    "scale_by": ["FLOAT", {"default": 1.0, "min": 0.01, "max": 8.0, "step": 0.01}]
                }},
                "output": ["LATENT"],
                "output_name": ["LATENT"]
            },
            "VAEDecode": {
                "input": { "required": {
                    "samples": ["LATENT", {}],
                    "vae": ["VAE", {}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            },
            "SaveImage": {
                "input": {
                    "required": { "images": ["IMAGE", {}] },
                    "optional": { "filename_prefix": ["STRING", {"default": "ComfyUI"}] }
                },
                "output": [],
                "output_name": [],
                "output_node": true
            }
        }))
    }

    const VALID: &str = r##"
use comfy.std as n

pub graph txt2img(prompt: str, seed: seed = random) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip)
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip)
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    let latent = n.KSampler(model = ckpt.model, positive = pos, negative = neg, latent_image = latent,
                        seed = seed, steps = 20, cfg = 8.0,
                        sampler_name = "euler", scheduler = "normal", denoise = 1.0)
    for scale in [1.5, 2.0] {
        let up = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = scale)
        n.SaveImage(images = n.VAEDecode(samples = up, vae = ckpt.vae), filename_prefix = f"x{scale}")
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "hires")
    image
}
"##;

    fn check(src: &str) -> Vec<Diagnostic> {
        let (file, parse_diags) = comfyc_syntax::parse_source(src);
        assert!(parse_diags.is_empty(), "test source must parse cleanly: {parse_diags:?}");
        check_file(&file, &test_schema())
    }

    fn assert_clean(src: &str) {
        let diags = check(src);
        assert!(diags.is_empty(), "expected no diagnostics, got {diags:?}");
    }

    fn assert_has(src: &str, code: &str) {
        let diags = check(src);
        assert!(
            diags.iter().any(|d| d.code == code),
            "expected {code}, got {diags:?}"
        );
    }

    #[test]
    fn valid_txt2img_is_clean() {
        assert_clean(VALID);
    }

    #[test]
    fn socket_mismatch_is_ccp0302() {
        let src = VALID.replace("clip = ckpt.clip", "clip = ckpt.model");
        assert_has(&src, "CCP0302");
    }

    #[test]
    fn unknown_input_is_ccp0304() {
        let src = VALID.replace("steps = 20", "steps_typo = 20");
        assert_has(&src, "CCP0304");
    }

    #[test]
    fn missing_required_is_ccp0303() {
        let src = VALID.replace(", latent_image = latent", "");
        assert_has(&src, "CCP0303");
    }

    #[test]
    fn const_out_of_range_is_ccp0307() {
        let src = VALID.replace("steps = 20", "steps = 0");
        assert_has(&src, "CCP0307");
    }

    #[test]
    fn invalid_enum_is_ccp0306() {
        let src = VALID.replace("sampler_name = \"euler\"", "sampler_name = \"bogus\"");
        assert_has(&src, "CCP0306");
    }

    #[test]
    fn undefined_variable_is_ccp0201() {
        let src = VALID.replace("text = prompt", "text = undefined_var");
        assert_has(&src, "CCP0201");
    }

    #[test]
    fn undefined_class_is_ccp0202() {
        let src = VALID.replace(
            "let latent = n.EmptyLatentImage",
            "let latent = n.NoSuchNode(width = 512, height = 512, batch_size = 1)\n    let latent = n.EmptyLatentImage",
        );
        assert_has(&src, "CCP0202");
    }

    #[test]
    fn return_mismatch_is_ccp0310() {
        let src = VALID.replace("-> Image", "-> LATENT");
        assert_has(&src, "CCP0310");
    }

    #[test]
    fn nonconst_if_condition_is_ccp0314() {
        let src = r##"
use comfy.std as n
pub graph g(flag: bool = true) -> Image {
    if flag {
        let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;
        assert_has(src, "CCP0314");
    }

    #[test]
    fn const_if_branch_definitions_are_visible() {
        let src = r##"
use comfy.std as n
pub graph g() -> Image {
    if 1 < 2 {
        let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;
        assert_clean(src);
    }

    #[test]
    fn nonconst_for_iterator_is_ccp0314() {
        let src = VALID.replace("for scale in [1.5, 2.0]", "for scale in prompt");
        assert_has(&src, "CCP0314");
    }

    #[test]
    fn nonconst_fstring_interpolation_is_ccp0314_at_check() {
        // 以前は check を通り compile (lower) で初めて CCP0314 になった。
        let src = VALID.replace("text = prompt", "text = f\"hi {prompt}\"");
        assert_has(&src, "CCP0314");
    }

    #[test]
    fn nonconst_binary_operands_are_ccp0314_at_check() {
        let src = VALID.replace("text = prompt", "text = prompt + \"x\"");
        assert_has(&src, "CCP0314");
    }

    #[test]
    fn nonconst_unary_operand_is_ccp0314_at_check() {
        let src = r##"
use comfy.std as n
pub graph g(width: int = 512) -> Image {
    let latent = n.EmptyLatentImage(width = -width, height = 512, batch_size = 1)
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "x")
    image
}
"##;
        assert_has(src, "CCP0314");
    }
}

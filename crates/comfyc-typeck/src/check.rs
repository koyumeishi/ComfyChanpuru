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

use comfyc_graph::{
    eval_binary_const, eval_math_const, eval_unary_const, format_color_int_value,
    format_color_value, math_builtin, ConstEvalError, ConstValue, COLOR_FORMATS, COLOR_INT_FORMATS,
    MATH_BUILTINS, MATH_LIBRARY_NAMESPACE,
};
use comfyc_schema::{
    ConstValue as SchemaConst, DynamicComboChoice, InputKind, InputSpec, SchemaSet,
    TypeRef as SchemaTypeRef, WidgetSpec,
};
use comfyc_syntax::ast::*;

use crate::{const_ty, fmt_const_float, schema_const_to_graph, ty_from_type_expr, Ty};

/// ファイル全体を型検査し、診断を位置順 (重複除去済み) で返す。
pub fn check_file(file: &File, schema: &SchemaSet) -> Vec<Diagnostic> {
    let mut checker = Checker {
        schema,
        aliases: HashMap::new(),
        sigs: HashMap::new(),
        decls: HashMap::new(),
        diags: Vec::new(),
        current_decl: String::new(),
        current_kind: DeclKind::Graph,
        output_count: 0,
        decl_has_output: HashMap::new(),
        bool_toggle_defaults: HashMap::new(),
        bool_toggle_missing: HashSet::new(),
        toggle_aliases: HashMap::new(),
        toggle_aliases_missing: HashSet::new(),
        allow_stack: Vec::new(),
    };

    // use エイリアス収集
    for item in &file.items {
        if let Item::Use(u) = item {
            checker.check_attrs(&u.attrs, "use");
            let alias = u
                .alias
                .clone()
                .or_else(|| u.path.last().cloned())
                .unwrap_or_default();
            if !alias.is_empty() {
                if checker.aliases.contains_key(&alias) {
                    checker.diag(
                        "CCP0206",
                        u.alias_span.unwrap_or(u.span),
                        format!("duplicate `use` alias `{alias}`"),
                    );
                }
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
                    .map(|p| {
                        (
                            p.name.clone(),
                            ty_from_type_expr(&p.ty),
                            p.default.is_some(),
                        )
                    })
                    .collect(),
                ret: d
                    .ret_ty
                    .as_ref()
                    .map(ty_from_type_expr)
                    .unwrap_or(Ty::Unknown),
            };
            if checker.sigs.contains_key(&d.name) {
                checker.diag(
                    "CCP0206",
                    d.name_span,
                    format!("duplicate definition of `{}`", d.name),
                );
            } else {
                checker.sigs.insert(d.name.clone(), sig);
                // 定数伝播 (fn 呼び出し越しの定数評価) のために本体を保持する。
                checker.decls.insert(d.name.clone(), d.clone());
            }
        }
    }

    // 出力ノードを含む宣言か (本体走査。宣言順に依存せず、呼び出し側の CCP0401 に使う)
    {
        let names: Vec<String> = checker.decls.keys().cloned().collect();
        for name in &names {
            let mut visited: HashSet<String> = HashSet::new();
            let has = decl_has_output(name, &checker.decls, schema, &mut visited);
            checker.decl_has_output.insert(name.clone(), has);
        }
    }

    // 再帰呼び出し (直接・相互) の検出: 呼び出しグラフの閉路に属する宣言を CCP0208。
    {
        let mut edges: HashMap<String, Vec<String>> = HashMap::new();
        for (name, decl) in &checker.decls {
            let mut calls = Vec::new();
            collect_calls_block(&decl.body, &mut calls);
            edges.insert(
                name.clone(),
                calls
                    .iter()
                    .filter_map(|c| match c {
                        CallRef::Bare(n) if checker.decls.contains_key(n) => Some(n.clone()),
                        _ => None,
                    })
                    .collect(),
            );
        }
        // 各宣言から到達できるかを各点について辿る (閉路判定)
        let mut cyclic_decls: Vec<(String, Span)> = Vec::new();
        for (name, decl) in checker.decls.iter() {
            let mut stack: Vec<String> = edges.get(name).cloned().unwrap_or_default();
            let mut seen: HashSet<String> = HashSet::new();
            let mut cyclic = false;
            while let Some(n) = stack.pop() {
                if n == *name {
                    cyclic = true;
                    break;
                }
                if seen.insert(n.clone()) {
                    stack.extend(edges.get(&n).cloned().unwrap_or_default());
                }
            }
            if cyclic {
                cyclic_decls.push((name.clone(), decl.name_span));
            }
        }
        for (name, span) in cyclic_decls {
            checker.diag(
                "CCP0208",
                span,
                format!("recursive call cycle involving `{name}` is not allowed"),
            );
        }
    }

    for item in &file.items {
        if let Item::Decl(d) = item {
            checker.check_decl(d);
        }
    }

    // ループ展開による重複診断を除く (同一コード・位置・文面)
    let mut seen: HashSet<(String, usize, usize, String)> = HashSet::new();
    checker
        .diags
        .retain(|d| seen.insert((d.code.clone(), d.span.start, d.span.end, d.message.clone())));
    checker.diags.sort_by_key(|d| d.span.start);
    checker.diags
}

/// 呼び出し参照 (本体走査用)。
#[allow(dead_code)]
enum CallRef {
    /// `name(...)` (ユーザー宣言または組込み)
    Bare(String),
    /// `alias.name(...)` (ノードクラスの可能性)
    Qualified(String),
}

fn collect_calls_expr(e: &Expr, out: &mut Vec<CallRef>) {
    match &e.kind {
        ExprKind::Call { callee, args } => {
            match &callee.kind {
                ExprKind::Ident(n) => out.push(CallRef::Bare(n.clone())),
                ExprKind::Field { base, name, .. } => {
                    out.push(CallRef::Qualified(name.clone()));
                    collect_calls_expr(base, out);
                }
                _ => collect_calls_expr(callee, out),
            }
            for a in args {
                collect_calls_expr(&a.value, out);
            }
        }
        ExprKind::Field { base, .. } => collect_calls_expr(base, out),
        ExprKind::List(items) => {
            for it in items {
                collect_calls_expr(it, out);
            }
        }
        ExprKind::Record(fields) => {
            for (_, _, value) in fields {
                collect_calls_expr(value, out);
            }
        }
        ExprKind::Range { start, end, .. } => {
            collect_calls_expr(start, out);
            collect_calls_expr(end, out);
        }
        ExprKind::Unary { expr, .. } => collect_calls_expr(expr, out),
        ExprKind::Binary { lhs, rhs, .. } => {
            collect_calls_expr(lhs, out);
            collect_calls_expr(rhs, out);
        }
        _ => {}
    }
}

fn collect_calls_block(b: &Block, out: &mut Vec<CallRef>) {
    for s in &b.stmts {
        match &s.kind {
            StmtKind::Let { value, .. } => collect_calls_expr(value, out),
            StmtKind::Expr(e) => collect_calls_expr(e, out),
            StmtKind::For { iter, body, .. } => {
                collect_calls_expr(iter, out);
                collect_calls_block(body, out);
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                collect_calls_expr(cond, out);
                collect_calls_block(then_block, out);
                if let Some(eb) = else_block {
                    collect_calls_block(eb, out);
                }
            }
        }
    }
    if let Some(t) = &b.trailing {
        collect_calls_expr(t, out);
    }
}

fn decl_has_output(
    name: &str,
    decls: &HashMap<String, Decl>,
    schema: &SchemaSet,
    visited: &mut HashSet<String>,
) -> bool {
    if visited.contains(name) {
        return false;
    }
    let Some(decl) = decls.get(name) else {
        return false;
    };
    visited.insert(name.to_owned());
    let found = block_has_output(&decl.body, decls, schema, visited);
    visited.remove(name);
    found
}

/// 出力ノードを含むか (字句走査。リテラル定数条件の死に枝・空の `for` 本体・
/// `@mute(if = true)` の文は数えない)。
fn block_has_output(
    b: &Block,
    decls: &HashMap<String, Decl>,
    schema: &SchemaSet,
    visited: &mut HashSet<String>,
) -> bool {
    b.stmts
        .iter()
        .any(|s| stmt_has_output(s, decls, schema, visited))
        || b.trailing
            .as_ref()
            .is_some_and(|e| expr_has_output(e, decls, schema, visited))
}

fn attr_if_bool(a: &Attr) -> Option<bool> {
    a.args.iter().find_map(|x| {
        if x.name.as_deref() == Some("if") {
            match &x.value.kind {
                ExprKind::Bool(v) => Some(*v),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn stmt_has_output(
    stmt: &Stmt,
    decls: &HashMap<String, Decl>,
    schema: &SchemaSet,
    visited: &mut HashSet<String>,
) -> bool {
    if stmt
        .attrs
        .iter()
        .any(|a| a.name == "mute" && attr_if_bool(a) == Some(true))
    {
        return false;
    }
    match &stmt.kind {
        StmtKind::Let { value, .. } => expr_has_output(value, decls, schema, visited),
        StmtKind::Expr(e) => expr_has_output(e, decls, schema, visited),
        StmtKind::For { iter, body, .. } => {
            if matches!(&iter.kind, ExprKind::List(items) if items.is_empty()) {
                false
            } else {
                block_has_output(body, decls, schema, visited)
            }
        }
        StmtKind::If {
            cond,
            then_block,
            else_block,
        } => match &cond.kind {
            ExprKind::Bool(true) => block_has_output(then_block, decls, schema, visited),
            ExprKind::Bool(false) => else_block
                .as_ref()
                .is_some_and(|eb| block_has_output(eb, decls, schema, visited)),
            _ => {
                block_has_output(then_block, decls, schema, visited)
                    || else_block
                        .as_ref()
                        .is_some_and(|eb| block_has_output(eb, decls, schema, visited))
            }
        },
    }
}

fn expr_has_output(
    e: &Expr,
    decls: &HashMap<String, Decl>,
    schema: &SchemaSet,
    visited: &mut HashSet<String>,
) -> bool {
    match &e.kind {
        ExprKind::Call { callee, args } => {
            let hit = match &callee.kind {
                ExprKind::Ident(n) => {
                    decls.contains_key(n) && decl_has_output(n, decls, schema, visited)
                }
                ExprKind::Field { base, name, .. } => {
                    (schema.get(name).is_some_and(|n| n.output_node)
                        && matches!(&base.kind, ExprKind::Ident(_)))
                        || expr_has_output(base, decls, schema, visited)
                }
                _ => expr_has_output(callee, decls, schema, visited),
            };
            hit || args
                .iter()
                .any(|a| expr_has_output(&a.value, decls, schema, visited))
        }
        ExprKind::Field { base, .. } => expr_has_output(base, decls, schema, visited),
        ExprKind::List(items) => items
            .iter()
            .any(|it| expr_has_output(it, decls, schema, visited)),
        ExprKind::Record(fields) => fields
            .iter()
            .any(|(_, _, value)| expr_has_output(value, decls, schema, visited)),
        ExprKind::Range { start, end, .. } => {
            expr_has_output(start, decls, schema, visited)
                || expr_has_output(end, decls, schema, visited)
        }
        ExprKind::Unary { expr, .. } => expr_has_output(expr, decls, schema, visited),
        ExprKind::Binary { lhs, rhs, .. } => {
            expr_has_output(lhs, decls, schema, visited)
                || expr_has_output(rhs, decls, schema, visited)
        }
        _ => false,
    }
}

/// `graph` パラメータに宣言できない型 (ソケット型・レコード・タプル) を
/// 入れ子含み (list / Unchecked の内側) で探す。
fn ty_contains_forbidden_param_ty(ty: &Ty) -> bool {
    match ty {
        Ty::Socket(_) | Ty::Record(_) | Ty::Tuple(_) => true,
        Ty::List(inner) | Ty::Raw(inner) => ty_contains_forbidden_param_ty(inner),
        _ => false,
    }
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
        Typed {
            ty,
            konst: Some(value),
        }
    }

    fn unknown() -> Self {
        Typed {
            ty: Ty::Unknown,
            konst: None,
        }
    }
}

/// ドット付き引数 (`size_mode.width`) として与えられた DYNAMICCOMBO サブ入力。
struct DynSubArg {
    /// 親入力名 (`size_mode`)。
    parent: String,
    /// 親名を除いた残り (`width`、`codec.encoding.crf`)。
    rest: String,
    /// 全名 (`size_mode.width`)。
    full: String,
    typed: Typed,
    name_span: Span,
    value_span: Span,
}

/// 色文字列か。定義はグラフ側の `parse_color_str` に一本化する
/// (`#rgb` / `#rrggbb` / `#rrggbbaa`、`0x...`、`rgb(...)` / `rgba(...)`)。
fn is_color_string(s: &str) -> bool {
    comfyc_graph::parse_color_str(s).is_some()
}

/// ファイル名の拡張子が `@ui(file, media = ...)` の媒体に合うか (既定値検証用)。
fn media_ext_matches(media: &str, filename: &str) -> bool {
    let base = filename.rsplit('/').next().unwrap_or(filename);
    let Some(ext) = base.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()) else {
        return false;
    };
    let exts: &[&str] = match media {
        "image" => &["png", "jpg", "jpeg", "webp", "gif", "bmp", "avif"],
        "audio" => &["wav", "mp3", "flac", "ogg", "m4a", "aac"],
        "video" => &["mp4", "webm", "mov", "mkv", "avi", "m4v"],
        _ => &[
            "png", "jpg", "jpeg", "webp", "gif", "bmp", "avif", "wav", "mp3", "flac", "ogg", "m4a",
            "aac", "mp4", "webm", "mov", "mkv", "avi", "m4v",
        ],
    };
    exts.contains(&ext.as_str())
}

/// 純粋式の抽象評価結果 (`fn` 呼び出しの定数伝播用)。
#[derive(Debug, Clone)]
enum PureEval {
    /// コンパイル時に確定する値まで評価できた。
    Value(ConstValue),
    /// 定数でも失敗でもない (ノード出力など実行時の値)。
    Runtime,
    /// 定数を要求する位置に実行時の値が当たった。
    Blocked,
    /// 定数評価そのものが失敗した (0 除算・オーバーフロー等)。
    Failed(ConstEvalError),
}

/// スコープ付き環境。代入は既存の束縛があればそちらを更新し、
/// 無ければ現在のスコープに作る (コンパイル時 `if` の枝の定義が
/// 外に漏れるのは定数条件の枝のみ — `check_stmt` 側で制御する)。
struct Env {
    scopes: Vec<HashMap<String, Typed>>,
}

impl Env {
    fn new() -> Self {
        Env {
            scopes: vec![HashMap::new()],
        }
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
    /// 宣言名 → 宣言本体 (`fn` 呼び出しの定数伝播に使う)。
    decls: HashMap<String, Decl>,
    diags: Vec<Diagnostic>,
    current_decl: String,
    current_kind: DeclKind,
    output_count: usize,
    /// 宣言ごとに出力ノードを含むか (呼び出し側の CCP0401 判定用、宣言順に依存しない)。
    decl_has_output: HashMap<String, bool>,
    /// 現在の `graph` 宣言の bool param のうち既定値 (bool 定数) を持つもの。
    /// `if` 条件のトグル判定用 (param 自体は定数として扱わない)。
    bool_toggle_defaults: HashMap<String, bool>,
    /// 既定値の無い bool param (トグル `if` では案内付き CCP0314)。
    bool_toggle_missing: HashSet<String>,
    /// bool param への `let` エイリアス (名前 → param 名、既定値あり)。
    toggle_aliases: HashMap<String, String>,
    /// 既定値の無い bool param への `let` エイリアス。
    toggle_aliases_missing: HashSet<String>,
    /// `@allow(...)` 抑制スタック (外側ほど下位)。診断コードの集合の列。
    /// 宣言・文の範囲で push/pop する (仕様 language §8)。
    allow_stack: Vec<Vec<String>>,
}

const UNROLL_LIMIT: usize = 256;

impl<'a> Checker<'a> {
    /// `@allow` スタックのいずれかがこのコードを抑制しているか。
    fn is_suppressed(&self, code: &str) -> bool {
        self.allow_stack
            .iter()
            .any(|layer| layer.iter().any(|c| c == code))
    }

    fn diag(&mut self, code: &str, span: Span, message: String) {
        if self.is_suppressed(code) {
            return;
        }
        self.diags.push(Diagnostic::error(code, span, message));
    }

    /// 位置引数の禁止 (CCP0106)。math ライブラリ関数と `fixed`/`increment` を除く
    /// すべての呼び出しで使う (呼び出し先が分かる型検査層で判定する)。
    fn diag_positional(&mut self, span: Span) {
        self.diag(
            "CCP0106",
            span,
            "positional arguments are not allowed; use name = value".to_owned(),
        );
    }

    fn warn(&mut self, code: &str, span: Span, message: String) {
        if self.is_suppressed(code) {
            return;
        }
        self.diags.push(Diagnostic {
            code: code.to_owned(),
            span,
            message,
            severity: Severity::Warning,
        });
    }

    // ---- 宣言 ----

    /// 現在検査中の宣言が `graph` なら true。
    ///
    /// `fn` 本体はテンプレートとして検査するため、パラメータへの定数要件
    /// (CCP0314) は宣言時点では出さない。具体的な定数性は呼び出し側で
    /// インライン展開時に決まる (呼び出し側の伝播は `check_user_call` 参照)。
    fn in_graph(&self) -> bool {
        self.current_kind == DeclKind::Graph
    }

    fn check_decl(&mut self, d: &Decl) {
        self.current_decl = d.name.clone();
        self.current_kind = d.kind;
        self.output_count = 0;
        self.bool_toggle_defaults.clear();
        self.bool_toggle_missing.clear();
        self.toggle_aliases.clear();
        self.toggle_aliases_missing.clear();
        self.check_attrs(&d.attrs, "decl");
        // `@allow` on decl: 宣言本体全体に抑制を効かせる。
        self.allow_stack.clear();
        self.allow_stack.push(Self::allow_codes(&d.attrs));
        let mut env = Env::new();

        for p in &d.params {
            self.check_attrs(&p.attrs, "param");
            self.validate_type_expr(&p.ty);
            let ty = ty_from_type_expr(&p.ty);
            if d.kind == DeclKind::Graph && ty_contains_forbidden_param_ty(&ty) {
                self.diag(
                    "CCP0315",
                    p.name_span,
                    format!("parameter `{}` cannot have socket type `{ty}`", p.name),
                );
            }
            self.validate_ui_hint(p, &ty);
            if env.contains_current(&p.name) {
                self.diag(
                    "CCP0206",
                    p.name_span,
                    format!("duplicate parameter `{}`", p.name),
                );
            }
            // 既定値式はこのパラメータ自身を参照できない (先行パラメータのみ)。
            let mut default_konst: Option<ConstValue> = None;
            if let Some(def) = &p.default {
                let typed = self.check_expr(def, &mut env);
                default_konst = typed.konst.clone();
                self.check_assignable(
                    &ty,
                    &typed,
                    def.span,
                    "CCP0302",
                    &format!("default value of parameter `{}`", p.name),
                );
                self.validate_ui_default(p, &ty, &typed);
            }
            // bool param は `if` トグル判定用に記録する (graph のみ)。
            if d.kind == DeclKind::Graph && matches!(ty.unraw(), Ty::Bool) {
                match &default_konst {
                    Some(ConstValue::Bool(b)) => {
                        self.bool_toggle_defaults.insert(p.name.clone(), *b);
                    }
                    _ => {
                        self.bool_toggle_missing.insert(p.name.clone());
                    }
                }
            }
            env.bind_current(&p.name, Typed::new(ty.clone()));
        }

        let trailing = self.check_block(&d.body, &mut env);

        if d.kind == DeclKind::Graph && self.output_count == 0 {
            self.diag(
                "CCP0401",
                d.name_span,
                format!(
                    "graph `{}` has no output node call (e.g. SaveImage)",
                    d.name
                ),
            );
        }

        if let Some(rt) = &d.ret_ty {
            self.validate_type_expr(rt);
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
        self.allow_stack.pop();
    }

    /// 属性の対象位置検証 (仕様 language §8 のレジストリ)。未知・誤配置は CCP0209。
    fn check_attrs(&mut self, attrs: &[Attr], target: &str) {
        for a in attrs {
            let ok = match target {
                "decl" => a.name == "allow",
                "stmt" => {
                    matches!(
                        a.name.as_str(),
                        "bypass" | "mute" | "no_cse" | "limit" | "allow"
                    )
                }
                "param" => a.name == "ui",
                _ => false,
            };
            if !ok {
                self.diag(
                    "CCP0209",
                    a.name_span,
                    format!("unknown or misplaced attribute `@{}` on {target}", a.name),
                );
                continue;
            }
            self.check_attr_args(a);
        }
    }

    /// 属性の引数検証 (`@ui` は CCP0317 側で検証するため対象外)。
    fn check_attr_args(&mut self, a: &Attr) {
        match a.name.as_str() {
            "bypass" | "mute" => {
                let ok = a.args.len() == 1 && matches!(&a.args[0].name, Some(n) if n == "if");
                if !ok {
                    self.diag(
                        "CCP0209",
                        a.name_span,
                        format!("`@{}` requires exactly one argument `if = ...`", a.name),
                    );
                }
            }
            "no_cse" => {
                if !a.args.is_empty() {
                    self.diag(
                        "CCP0209",
                        a.name_span,
                        "`@no_cse` takes no arguments".to_owned(),
                    );
                }
            }
            "limit" => {
                let ok = a.args.len() == 1
                    && matches!(&a.args[0].name, Some(n) if n == "unroll")
                    && int_literal_value(&a.args[0].value).is_some_and(|n| n >= 0);
                if !ok {
                    self.diag(
                        "CCP0209",
                        a.name_span,
                        "`@limit` requires one non-negative integer argument `unroll = N`"
                            .to_owned(),
                    );
                }
            }
            "allow" => {
                // `@allow(CCP0508, CCP0601)` 形式: 位置引数の診断コードのみ。
                let ok = !a.args.is_empty()
                    && a.args.iter().all(|arg| {
                        arg.name.is_none()
                            && match &arg.value.kind {
                                ExprKind::Ident(s) => is_diag_code(s),
                                ExprKind::Str(s) => is_diag_code(s),
                                _ => false,
                            }
                    });
                if !ok {
                    self.diag(
                        "CCP0209",
                        a.name_span,
                        "`@allow` requires one or more diagnostic codes (e.g. `@allow(CCP0508)`)"
                            .to_owned(),
                    );
                }
            }
            _ => {}
        }
    }

    /// `@allow` が列挙する診断コード一覧 (形式検証は check_attr_args 側)。
    fn allow_codes(attrs: &[Attr]) -> Vec<String> {
        let mut codes = Vec::new();
        for a in attrs {
            if a.name != "allow" {
                continue;
            }
            for arg in &a.args {
                let code = match &arg.value.kind {
                    ExprKind::Ident(s) => Some(s.clone()),
                    ExprKind::Str(s) => Some(s.clone()),
                    _ => None,
                };
                if let Some(c) = code {
                    if is_diag_code(&c) {
                        codes.push(c);
                    }
                }
            }
        }
        codes
    }

    /// `for` 文の展開上限 (`@limit(unroll = N)`、上限は 256 に丸める)。
    fn for_limit(&self, attrs: &[Attr]) -> usize {
        for a in attrs {
            if a.name == "limit" {
                if let Some(arg) = a.args.iter().find(|x| x.name.as_deref() == Some("unroll")) {
                    if let Some(n) = int_literal_value(&arg.value) {
                        if n >= 0 {
                            return (n as usize).min(UNROLL_LIMIT);
                        }
                    }
                }
            }
        }
        UNROLL_LIMIT
    }

    /// 型注釈の検証 (未知の型コンストラクタ・基底との組み合わせ違いは CCP0318)。
    fn validate_type_expr(&mut self, te: &TypeExpr) {
        match &te.kind {
            TypeKind::Name(name) => {
                if matches!(name.as_str(), "list" | "Unchecked") {
                    self.diag(
                        "CCP0318",
                        te.span,
                        format!("type constructor `{name}` requires a type argument"),
                    );
                }
            }
            TypeKind::Generic { base, arg } => {
                if !matches!(base.as_str(), "list" | "Unchecked") {
                    self.diag(
                        "CCP0318",
                        te.span,
                        format!("unknown type constructor `{base}`"),
                    );
                }
                self.validate_type_expr(arg);
            }
            TypeKind::Refined { base, refinement } => {
                let ok = match refinement {
                    Refinement::Range { .. } => matches!(base.as_str(), "int" | "float"),
                    Refinement::LenCmp { .. } => base == "str",
                };
                if !ok {
                    self.diag(
                        "CCP0318",
                        te.span,
                        format!("invalid refinement base `{base}`"),
                    );
                }
                // int の境界に浮動小数リテラルは暗黙に切り捨てない。
                if base == "int" {
                    if let Refinement::Range { min, max, .. } = refinement {
                        let float_bound = [min, max]
                            .iter()
                            .any(|b| matches!(b, Some(NumLit::Float(_))));
                        if float_bound {
                            self.diag(
                                "CCP0318",
                                te.span,
                                "integer literal bounds are required for `int<...>`".to_owned(),
                            );
                        }
                    }
                }
            }
            TypeKind::Tuple(items) => {
                for it in items {
                    self.validate_type_expr(it);
                }
            }
            TypeKind::Record(fields) => {
                let mut seen: HashSet<&str> = HashSet::new();
                for (n, nspan, fty) in fields {
                    if !seen.insert(n.as_str()) {
                        self.diag(
                            "CCP0206",
                            *nspan,
                            format!("duplicate field `{n}` in record type"),
                        );
                    }
                    self.validate_type_expr(fty);
                }
            }
        }
    }

    /// `@ui(...)` ヒントと宣言型の組み合わせ検証 (CCP0317、仕様 language §7.4)。
    fn validate_ui_hint(&mut self, p: &Param, ty: &Ty) {
        let ui_attrs: Vec<&Attr> = p.attrs.iter().filter(|a| a.name == "ui").collect();
        if ui_attrs.len() > 1 {
            self.diag(
                "CCP0317",
                ui_attrs[1].name_span,
                format!("duplicate `@ui` on parameter `{}`", p.name),
            );
            return;
        }
        let Some(attr) = ui_attrs.first().copied() else {
            return;
        };
        if self.current_kind != DeclKind::Graph {
            self.diag(
                "CCP0317",
                attr.name_span,
                "`@ui` is only allowed on graph parameters".to_owned(),
            );
            return;
        }
        // 1 番目の引数は位置付きの種別名でなければならない。
        let (kind, media) = self.ui_kind_and_media(p, attr);
        let Some(kind) = kind else { return };
        // `Unchecked` は剥がすが `DynamicEnum` は区別を保つ (`unraw()` は Str へ潰す)。
        let mut inner_buf = ty.clone();
        while matches!(inner_buf, Ty::Raw(_)) {
            inner_buf = inner_buf.unraw().clone();
        }
        let inner = &inner_buf;
        let expected = match kind.as_str() {
            "checkbox" | "toggle" => "bool",
            "slider" => "ranged int or float",
            "number" => "int or float",
            "text" => "str",
            "color" => "color",
            "color_chart" => "list<color>",
            "select" => "DynamicEnum",
            "file" => "DynamicEnum or str",
            "file_list" => "list<DynamicEnum> or list<str>",
            other => {
                self.diag(
                    "CCP0317",
                    attr.name_span,
                    format!("unknown ui kind `{other}`"),
                );
                return;
            }
        };
        let ok = match kind.as_str() {
            "checkbox" | "toggle" => matches!(inner, Ty::Bool),
            "slider" => matches!(
                inner,
                Ty::RefinedInt {
                    min: Some(_),
                    max: Some(_),
                    ..
                } | Ty::RefinedFloat {
                    min: Some(_),
                    max: Some(_),
                    ..
                }
            ),
            "number" => matches!(
                inner,
                Ty::Int | Ty::Float | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. }
            ),
            "text" => matches!(inner, Ty::Str | Ty::RefinedStr { .. }),
            "color" => matches!(inner, Ty::Color),
            "color_chart" => {
                matches!(inner, Ty::List(e) if matches!(e.unraw(), Ty::Color))
            }
            "select" => matches!(inner, Ty::DynamicEnum),
            "file" => matches!(inner, Ty::DynamicEnum | Ty::Str | Ty::RefinedStr { .. }),
            "file_list" => matches!(
                inner,
                Ty::List(e) if matches!(e.unraw(), Ty::DynamicEnum | Ty::Str | Ty::RefinedStr { .. })
            ),
            _ => false,
        };
        // `media` は file / file_list のときだけ意味を持つ。
        if media.is_some() && !matches!(kind.as_str(), "file" | "file_list") {
            self.diag(
                "CCP0317",
                attr.name_span,
                format!("`media` is only allowed with `@ui(file)` / `@ui(file_list)`, not `@ui({kind})`"),
            );
            return;
        }
        if !ok {
            self.diag(
                "CCP0317",
                attr.name_span,
                format!("`@ui({kind})` requires {expected}, found `{ty}`"),
            );
        }
    }

    /// `@ui` の種別名と `media` 値を取り出す (不正な形は CCP0317 を出す)。
    fn ui_kind_and_media(&mut self, p: &Param, attr: &Attr) -> (Option<String>, Option<String>) {
        let mut kind: Option<String> = None;
        let mut media: Option<String> = None;
        for (i, a) in attr.args.iter().enumerate() {
            match a.name.as_deref() {
                None => {
                    if i != 0 {
                        self.diag(
                            "CCP0317",
                            a.value.span,
                            format!(
                                "`@ui` on parameter `{}` has an unexpected positional argument",
                                p.name
                            ),
                        );
                        continue;
                    }
                    match &a.value.kind {
                        ExprKind::Ident(n) => kind = Some(n.clone()),
                        _ => self.diag(
                            "CCP0317",
                            a.value.span,
                            "`@ui` kind must be a name (e.g. `@ui(slider)`)".to_owned(),
                        ),
                    }
                }
                Some("media") => match &a.value.kind {
                    ExprKind::Str(s)
                        if matches!(s.as_str(), "image" | "audio" | "video" | "file") =>
                    {
                        media = Some(s.clone());
                    }
                    _ => self.diag(
                        "CCP0317",
                        a.value.span,
                        "`media` must be one of \"image\", \"audio\", \"video\", \"file\""
                            .to_owned(),
                    ),
                },
                Some(other) => self.diag(
                    "CCP0317",
                    a.value.span,
                    format!("`@ui` has no argument `{other}` (only `media`)"),
                ),
            }
        }
        if kind.is_none() && attr.args.is_empty() {
            self.diag(
                "CCP0317",
                attr.name_span,
                "`@ui` requires a kind (e.g. `@ui(slider)`)".to_owned(),
            );
        }
        (kind, media)
    }

    /// `@ui` ヒントに対する既定値の検証 (メディア拡張子)。
    /// 色の既定値は `check_assignable` が代入位置共通で検証する (CCP0317)。
    fn validate_ui_default(&mut self, p: &Param, _ty: &Ty, typed: &Typed) {
        let Some(konst) = &typed.konst else { return };
        let span = p.default.as_ref().map(|d| d.span).unwrap_or(p.ty.span);
        // ファイル系ヒントの拡張子。
        let ui = p.attrs.iter().find(|a| a.name == "ui");
        let Some(ui) = ui else { return };
        let mut media = "file";
        let mut kind = "";
        for a in &ui.args {
            match a.name.as_deref() {
                None => {
                    if let ExprKind::Ident(n) = &a.value.kind {
                        kind = match n.as_str() {
                            "file" => "file",
                            "file_list" => "file_list",
                            _ => "",
                        };
                    }
                }
                Some("media") => {
                    if let ExprKind::Str(s) = &a.value.kind {
                        media = match s.as_str() {
                            "image" => "image",
                            "audio" => "audio",
                            "video" => "video",
                            _ => "file",
                        };
                    }
                }
                _ => {}
            }
        }
        if kind.is_empty() {
            return;
        }
        let check_file = |s: &str, this: &mut Checker| {
            if !s.is_empty() && !media_ext_matches(media, s) {
                this.diag(
                    "CCP0317",
                    span,
                    format!(
                        "default of `@ui({kind})` parameter `{}` is not a {media} file: `{s}`",
                        p.name
                    ),
                );
            }
        };
        match (kind, konst) {
            ("file", ConstValue::Str(s)) => check_file(s, self),
            ("file_list", ConstValue::List(items)) => {
                for item in items {
                    if let ConstValue::Str(s) = item {
                        check_file(s, self);
                    }
                }
            }
            _ => {}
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

    /// `let` 束縛が bool トグル param へのエイリアスかどうかを追跡する。
    /// エイリアスは param そのものの写し (`let on = flag`) のみ。複合式の
    /// 束縛は実行時 bool 演算として別途診断される (lowering と同じ制限)。
    fn track_toggle_alias(&mut self, name: &str, value: &Expr, typed: &Typed) {
        self.toggle_aliases.remove(name);
        self.toggle_aliases_missing.remove(name);
        if let ExprKind::Ident(src) = &value.kind {
            if src != name {
                if let Some(param) = self.toggle_aliases.get(src).cloned() {
                    self.toggle_aliases.insert(name.to_owned(), param);
                    return;
                }
                if self.bool_toggle_defaults.contains_key(src) {
                    self.toggle_aliases.insert(name.to_owned(), src.clone());
                    return;
                }
                if self.toggle_aliases_missing.contains(src)
                    || self.bool_toggle_missing.contains(src)
                {
                    self.toggle_aliases_missing.insert(name.to_owned());
                    return;
                }
            }
            return;
        }
        // param 名への再束縛で定数でなくなった場合はトグル扱いを外す
        // (定数への再束縛は環境の konst が優先されるためそのままよい)。
        if typed.konst.is_none() {
            self.bool_toggle_defaults.remove(name);
            self.bool_toggle_missing.remove(name);
        }
    }

    /// `if` 条件が bool トグル param の論理式かどうかを判定する。
    /// 戻り値は (論理式か, 既定値の無い param 名一覧)。
    fn toggle_formula(&self, expr: &Expr, env: &Env, missing: &mut Vec<String>) -> bool {
        match &expr.kind {
            ExprKind::Bool(_) => true,
            ExprKind::Ident(name) => {
                let Some(typed) = env.lookup(name) else {
                    return false;
                };
                if matches!(typed.konst, Some(ConstValue::Bool(_))) {
                    return true;
                }
                if typed.konst.is_some() {
                    return false;
                }
                if self.toggle_aliases.contains_key(name)
                    || self.bool_toggle_defaults.contains_key(name)
                {
                    return true;
                }
                if self.toggle_aliases_missing.contains(name)
                    || self.bool_toggle_missing.contains(name)
                {
                    if !missing.contains(name) {
                        missing.push(name.clone());
                    }
                    return true;
                }
                false
            }
            ExprKind::Unary {
                op: UnOp::Not,
                expr: inner,
            } => self.toggle_formula(inner, env, missing),
            ExprKind::Binary { op, lhs, rhs }
                if matches!(op, BinOp::And | BinOp::Or | BinOp::Eq | BinOp::Ne) =>
            {
                let l = self.toggle_formula(lhs, env, missing);
                let r = self.toggle_formula(rhs, env, missing);
                l && r
            }
            _ => false,
        }
    }

    fn check_stmt(&mut self, stmt: &Stmt, env: &mut Env) {
        self.check_attrs(&stmt.attrs, "stmt");
        if stmt.attrs.iter().any(|a| a.name == "limit")
            && !matches!(stmt.kind, StmtKind::For { .. })
        {
            self.diag(
                "CCP0209",
                stmt.span,
                "`@limit` is only allowed on `for` statements".to_owned(),
            );
        }
        // `@bypass` / `@mute` はノード呼び出しの文 (let 束縛の呼び出しを含む) にのみ付く。
        if stmt
            .attrs
            .iter()
            .any(|a| matches!(a.name.as_str(), "bypass" | "mute"))
        {
            let is_node_call = match &stmt.kind {
                StmtKind::Expr(e) => matches!(e.kind, ExprKind::Call { .. }),
                StmtKind::Let { value, .. } => matches!(value.kind, ExprKind::Call { .. }),
                _ => false,
            };
            if !is_node_call {
                self.diag(
                    "CCP0209",
                    stmt.span,
                    "`@bypass` / `@mute` are only allowed on node call statements".to_owned(),
                );
            }
        }
        // `@allow` on stmt: この文 (入れ子を含む) の診断だけを抑制する。
        // 属性自体の検証 (上の check_attrs / 配置検証) は抑制対象にしない。
        self.allow_stack.push(Self::allow_codes(&stmt.attrs));
        match &stmt.kind {
            StmtKind::Let {
                name, ty, value, ..
            } => {
                let typed = self.check_expr(value, env);
                if matches!(typed.ty.unraw(), Ty::Unit) {
                    self.diag(
                        "CCP0311",
                        value.span,
                        format!("cannot bind the unit value of `{name}` (node has no outputs)"),
                    );
                }
                if let Some(t) = ty {
                    self.validate_type_expr(t);
                }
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
                    Typed {
                        ty: eff_ty,
                        konst: typed.konst.clone(),
                    },
                );
                self.track_toggle_alias(name, value, &typed);
            }
            StmtKind::Expr(e) => {
                self.check_expr(e, env);
            }
            StmtKind::For {
                var, iter, body, ..
            } => {
                let limit = self.for_limit(&stmt.attrs);
                let iter_typed = self.check_expr(iter, env);
                match &iter_typed.konst {
                    Some(ConstValue::List(items)) => {
                        if items.len() > limit {
                            self.diag(
                                "CCP0404",
                                iter.span,
                                format!("unroll limit exceeded ({} > {limit})", items.len()),
                            );
                        }
                        env.push_scope();
                        for item in items.iter().take(limit) {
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
                        if self.in_graph() {
                            self.diag(
                                "CCP0314",
                                iter.span,
                                "for iterator must be a compile-time constant list".to_owned(),
                            );
                        }
                        env.push_scope();
                        env.bind_current(var, Typed::unknown());
                        self.check_block(body, env);
                        env.pop_scope();
                    }
                }
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                let ct = self.check_expr(cond, env);
                if !matches!(ct.ty.unraw(), Ty::Bool | Ty::Unknown) {
                    self.diag(
                        "CCP0301",
                        cond.span,
                        format!("if condition must be bool, found `{}`", ct.ty),
                    );
                }
                let (then_visible, else_visible) = match &ct.konst {
                    Some(ConstValue::Bool(true)) => (true, false),
                    Some(ConstValue::Bool(false)) => (false, true),
                    _ => {
                        if ct.konst.is_none() && self.in_graph() {
                            // 既定値つき bool param の論理式は recipe トグルとして
                            // 許可する (コンパイルは既定値で決定的、generate で切替)。
                            let mut missing: Vec<String> = Vec::new();
                            let is_toggle = self.toggle_formula(cond, env, &mut missing);
                            if is_toggle && !missing.is_empty() {
                                self.diag(
                                    "CCP0314",
                                    cond.span,
                                    format!(
                                        "bool parameter {} used in an `if` condition needs a \
                                         default value: compile is deterministic on the declared \
                                         default, and the generate toggle switches recipe variants",
                                        missing
                                            .iter()
                                            .map(|n| format!("`{n}`"))
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    ),
                                );
                            } else if !is_toggle {
                                self.diag(
                                    "CCP0314",
                                    cond.span,
                                    "if condition must be a compile-time constant".to_owned(),
                                );
                            }
                        }
                        (false, false)
                    }
                };
                if then_visible {
                    self.check_block(then_block, env);
                } else {
                    // 採られない枝の中の出力ノードは根として数えない (仕様 §10)。
                    let saved_outputs = self.output_count;
                    env.push_scope();
                    self.check_block(then_block, env);
                    env.pop_scope();
                    if matches!(&ct.konst, Some(ConstValue::Bool(false))) {
                        self.output_count = saved_outputs;
                    }
                }
                if let Some(eb) = else_block {
                    if else_visible {
                        self.check_block(eb, env);
                    } else {
                        let saved_outputs = self.output_count;
                        env.push_scope();
                        self.check_block(eb, env);
                        env.pop_scope();
                        if matches!(&ct.konst, Some(ConstValue::Bool(true))) {
                            self.output_count = saved_outputs;
                        }
                    }
                }
            }
        }
        self.allow_stack.pop();
    }

    // ---- 式 ----

    fn check_expr(&mut self, expr: &Expr, env: &mut Env) -> Typed {
        match &expr.kind {
            ExprKind::Int(v) => Typed::constant(Ty::Int, ConstValue::Int(*v)),
            ExprKind::Float(v) => {
                if !v.is_finite() {
                    self.diag(
                        "CCP0316",
                        expr.span,
                        "floating-point literal is not finite".to_owned(),
                    );
                }
                Typed::constant(Ty::Float, ConstValue::Float(*v))
            }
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
            ExprKind::Field {
                base,
                name,
                name_span,
            } => {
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
                // 要素型は先頭の既知要素から決める。数値混在は float へ昇格し、
                // それ以外の異種要素は CCP0301 にする。
                let mut elem_ty = Ty::Unknown;
                for (idx, t) in tys.iter().enumerate() {
                    if t.is_unknown() {
                        continue;
                    }
                    if elem_ty.is_unknown() {
                        elem_ty = t.clone();
                        continue;
                    }
                    let cur = elem_ty.unraw().clone();
                    let u = t.unraw().clone();
                    if cur == u {
                        continue;
                    }
                    if is_num_ty(&cur) && is_num_ty(&u) {
                        if matches!(cur, Ty::Int) && is_float_ty(&u) {
                            elem_ty = Ty::Float;
                        }
                        continue;
                    }
                    if self.assignable_quiet(&cur, &u) || self.assignable_quiet(&u, &cur) {
                        continue;
                    }
                    self.diag(
                        "CCP0301",
                        elems[idx].span,
                        format!(
                            "list element has a different type than the first element (`{cur}` vs `{u}`)"
                        ),
                    );
                }
                Typed {
                    ty: Ty::List(Box::new(elem_ty)),
                    konst: if all_const {
                        Some(ConstValue::List(konst_items))
                    } else {
                        None
                    },
                }
            }
            ExprKind::Record(fields) => {
                // レコードリテラル: フィールド名順に型を集めて Ty::Record にする。
                let mut seen: HashSet<String> = HashSet::new();
                let mut tys: Vec<(String, Ty)> = Vec::new();
                for (name, name_span, value) in fields {
                    // 大文字小文字無視で重複を見る (フィールド参照と同じ規則)。
                    if !seen.insert(name.to_ascii_lowercase()) {
                        self.diag(
                            "CCP0206",
                            *name_span,
                            format!("duplicate field `{name}` in record literal"),
                        );
                    }
                    let t = self.check_expr(value, env);
                    tys.push((name.clone(), t.ty));
                }
                Typed::new(Ty::Record(tys))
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
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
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
                                let items: Vec<ConstValue> =
                                    (*lo..hi_eff).map(ConstValue::Int).collect();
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
                            if self.in_graph() {
                                self.diag(
                                    "CCP0314",
                                    expr.span,
                                    "range bounds must be compile-time constants".to_string(),
                                );
                            }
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
        // 単項 `-` は数値の実行時オペランド可 (math ノードへ低下)。
        // `!` はコンパイル時定数のみ。
        if op == UnOp::Not && t.konst.is_none() && !t.ty.is_unknown() && self.in_graph() {
            self.diag(
                "CCP0314",
                span,
                "operand of '!' must be a compile-time constant; runtime boolean \
                 operators are not supported"
                    .to_owned(),
            );
        }
        let ty = t.ty.unraw().clone();
        match op {
            UnOp::Neg => {
                let result_ty = match &ty {
                    Ty::Int | Ty::RefinedInt { .. } => negated_refined_int(&ty),
                    Ty::Float | Ty::RefinedFloat { .. } => negated_refined_float(&ty),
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
                    Some(c) => match eval_unary_const(op, c) {
                        Ok(v) => Some(v),
                        Err(e @ (ConstEvalError::Overflow | ConstEvalError::NonFiniteResult)) => {
                            self.diag(
                                "CCP0316",
                                span,
                                format!("constant arithmetic failed: {}", e.reason()),
                            );
                            None
                        }
                        Err(ConstEvalError::UnsupportedOperands)
                        | Err(ConstEvalError::DivisionByZero) => None,
                    },
                    None => None,
                };
                Typed {
                    ty: result_ty,
                    konst,
                }
            }
            UnOp::Not => match &ty {
                Ty::Bool => Typed {
                    ty: Ty::Bool,
                    konst: match &t.konst {
                        Some(c) => eval_unary_const(op, c).ok(),
                        None => None,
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

    /// 定数専用演算子 (比較・論理・文字列結合) の実行時オペランド診断 (CCP0314)。
    /// 数値四則演算 (`+ - * / %`) は実行時オペランド可のため呼ばない。
    /// `fn` 本体内では呼び出し側まで判定を遅らせる (`in_graph` 参照)。
    fn diag_const_only_op(&mut self, op: BinOp, span: Span) {
        if self.in_graph() {
            self.diag(
                "CCP0314",
                span,
                format!(
                    "operands of '{}' must be compile-time constants; this operator \
                     does not accept runtime values (params and node outputs) — only \
                     numeric arithmetic (+ - * / %) lowers to a math node for \
                     runtime values",
                    binop_str(op)
                ),
            );
        }
    }

    fn check_binary(&mut self, op: BinOp, l: Typed, r: Typed, span: Span) -> Typed {
        let lt = l.ty.unraw().clone();
        let rt = r.ty.unraw().clone();
        match op {
            BinOp::And | BinOp::Or => {
                let ok = |t: &Ty| matches!(t, Ty::Bool | Ty::Unknown);
                if !(ok(&lt) && ok(&rt)) {
                    self.diag(
                        "CCP0301",
                        span,
                        format!(
                            "operands of '{}' must be bool, found `{}` and `{}`",
                            binop_str(op),
                            l.ty,
                            r.ty
                        ),
                    );
                } else if l.konst.is_none() || r.konst.is_none() {
                    self.diag_const_only_op(op, span);
                }
                let konst = match (&l.konst, &r.konst) {
                    (Some(a), Some(b)) => eval_binary_const(op, a, b).ok(),
                    _ => None,
                };
                Typed {
                    ty: Ty::Bool,
                    konst,
                }
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                // オペランドの比較可能性: 順序比較は数値同士か文字列同士、
                // 等価比較は同じ族 (数値/文字列/真理値) か同一ソケット型に限る。
                let fam = |t: &Ty| -> u8 {
                    match t {
                        Ty::Int | Ty::Float | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. } => 1,
                        Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. } => 2,
                        Ty::Bool => 3,
                        _ => 4,
                    }
                };
                let known = !lt.is_unknown() && !rt.is_unknown();
                let comparable = if !known {
                    true
                } else if matches!(op, BinOp::Eq | BinOp::Ne) {
                    fam(&lt) == fam(&rt) && (fam(&lt) < 4 || lt == rt)
                } else {
                    (fam(&lt) == 1 && fam(&rt) == 1) || (fam(&lt) == 2 && fam(&rt) == 2)
                };
                if !comparable {
                    self.diag(
                        "CCP0301",
                        span,
                        format!(
                            "operands of '{}' are not comparable: `{}` and `{}`",
                            binop_str(op),
                            l.ty,
                            r.ty
                        ),
                    );
                }
                if l.konst.is_none() || r.konst.is_none() {
                    self.diag_const_only_op(op, span);
                }
                let konst = match (&l.konst, &r.konst) {
                    (Some(a), Some(b)) => eval_binary_const(op, a, b).ok(),
                    _ => None,
                };
                Typed {
                    ty: Ty::Bool,
                    konst,
                }
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                if lt.is_unknown() || rt.is_unknown() {
                    return Typed::unknown();
                }
                if matches!(op, BinOp::Add) && is_str_ty(&lt) && is_str_ty(&rt) {
                    // 文字列結合はコンパイル時定数同士のみ (実行時文字列演算は無い)。
                    if l.konst.is_none() || r.konst.is_none() {
                        self.diag_const_only_op(op, span);
                    }
                    let konst = match (&l.konst, &r.konst) {
                        (Some(a), Some(b)) => eval_binary_const(op, a, b).ok(),
                        _ => None,
                    };
                    return Typed { ty: Ty::Str, konst };
                }
                if is_num_ty(&lt) && is_num_ty(&rt) {
                    // 数値四則演算は実行時オペランド可 (低下時に math ノード化)。
                    // ただし定数 0 での除算・剰余は実行時でも常に失敗するので診断する。
                    if matches!(op, BinOp::Div | BinOp::Mod)
                        && matches!(
                            r.konst,
                            Some(ConstValue::Int(0)) | Some(ConstValue::Float(0.0))
                        )
                    {
                        self.diag(
                            "CCP0316",
                            span,
                            "constant arithmetic failed: division by zero in constant arithmetic"
                                .to_owned(),
                        );
                    }
                    let result_ty = if is_float_ty(&lt) || is_float_ty(&rt) {
                        Ty::Float
                    } else {
                        Ty::Int
                    };
                    let konst = match (&l.konst, &r.konst) {
                        (Some(a), Some(b)) => match eval_binary_const(op, a, b) {
                            Ok(v) => Some(v),
                            Err(
                                e @ (ConstEvalError::DivisionByZero
                                | ConstEvalError::Overflow
                                | ConstEvalError::NonFiniteResult),
                            ) => {
                                self.diag(
                                    "CCP0316",
                                    span,
                                    format!("constant arithmetic failed: {}", e.reason()),
                                );
                                None
                            }
                            Err(ConstEvalError::UnsupportedOperands) => None,
                        },
                        _ => None,
                    };
                    return Typed {
                        ty: result_ty,
                        konst,
                    };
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
                                        if !nonconst_diag_done && self.in_graph() {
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
                        self.diag(
                            "CCP0101",
                            span,
                            "unterminated interpolation in f-string".to_owned(),
                        );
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
        // リテラル波括弧のプレースホルダ (parser の `\u{7b}` / `\u{7d}` 退避) を戻す。
        let out = out.replace('\u{E000}', "{").replace('\u{E001}', "}");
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
                // 組込み seed 構築子: 引数はちょうど 1 個のコンパイル時整数 (仕様 §5.4)。
                if args.len() != 1 {
                    self.diag(
                        "CCP0314",
                        whole.span,
                        format!("`{name}(...)` requires exactly one argument"),
                    );
                }
                for a in args {
                    let t = self.check_expr(&a.value, env);
                    if a.name.is_some() {
                        self.diag(
                            "CCP0106",
                            a.value.span,
                            format!("`{name}` takes a positional argument (e.g. `{name}(42)`)"),
                        );
                    }
                    if !matches!(t.konst, Some(ConstValue::Int(_))) {
                        self.diag(
                            "CCP0314",
                            a.value.span,
                            format!("`{name}(...)` requires a compile-time integer"),
                        );
                    }
                }
                Typed::new(Ty::Seed)
            }
            ExprKind::Ident(name) => {
                // 再帰閉路は宣言単位で CCP0208 を出す (check_file の閉路検出)。
                if self.sigs.contains_key(name) {
                    return self.check_user_call(name, args, whole.span, env);
                }
                if self.schema.get(name).is_some() {
                    // ノード呼び出しは `alias.Class` 修飾形のみ (仕様 §6.1)。
                    self.diag(
                        "CCP0203",
                        callee.span,
                        format!(
                            "node class `{name}` must be qualified (e.g. `n.{name}` with a `use` alias)"
                        ),
                    );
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
            ExprKind::Field {
                base, name: class, ..
            } => {
                // 色値の `.to_str(fmt = ...)` / `.to_int(fmt = ...)` は出力形式を
                // chanpuru 側で決める唯一の変換点。形式名は定数文字列でなければならない。
                if class == "to_str" || class == "to_int" {
                    let is_int = class == "to_int";
                    let bt = self.check_expr(base, env);
                    let is_color = matches!(bt.ty.unraw(), Ty::Color);
                    if !is_color {
                        self.diag(
                            "CCP0313",
                            callee.span,
                            format!("`{}` has no method `{class}` (only color values do)", bt.ty),
                        );
                        for a in args {
                            self.check_expr(&a.value, env);
                        }
                        return Typed::unknown();
                    }
                    let mut fmt: &str = if is_int { "rgb24" } else { "hex" };
                    let mut seen_fmt = false;
                    for a in args {
                        match a.name.as_deref() {
                            Some("fmt") => {
                                if seen_fmt {
                                    self.diag(
                                        "CCP0305",
                                        a.value.span,
                                        "duplicate argument `fmt`".to_owned(),
                                    );
                                    continue;
                                }
                                seen_fmt = true;
                                let at = self.check_expr(&a.value, env);
                                let valid = match &at.konst {
                                    Some(ConstValue::Str(s)) => {
                                        if is_int {
                                            COLOR_INT_FORMATS.contains(&s.as_str())
                                        } else {
                                            COLOR_FORMATS.contains(&s.as_str())
                                        }
                                    }
                                    _ => false,
                                };
                                match (&at.konst, valid) {
                                    (Some(ConstValue::Str(s)), true) => {
                                        fmt = match s.as_str() {
                                            "hex" => "hex",
                                            "hex_alpha" => "hex_alpha",
                                            "0x" => "0x",
                                            "0x_alpha" => "0x_alpha",
                                            "rgb" => "rgb",
                                            "rgba" => "rgba",
                                            "hsv" => "hsv",
                                            "hsva" => "hsva",
                                            "rgb24" => "rgb24",
                                            "rgba32" => "rgba32",
                                            _ => "argb32",
                                        };
                                    }
                                    _ => self.diag(
                                        "CCP0317",
                                        a.value.span,
                                        format!(
                                            "color format must be a constant one of {}",
                                            if is_int {
                                                COLOR_INT_FORMATS.join(", ")
                                            } else {
                                                COLOR_FORMATS.join(", ")
                                            }
                                        ),
                                    ),
                                }
                            }
                            Some(other) => self.diag(
                                "CCP0317",
                                a.value.span,
                                format!("`{class}` has no argument `{other}` (only `fmt`)"),
                            ),
                            None => self.diag(
                                "CCP0106",
                                a.value.span,
                                format!("`{class}` arguments must be named (`fmt = \"...\"`)"),
                            ),
                        }
                    }
                    let konst = match &bt.konst {
                        Some(ConstValue::Str(s)) => {
                            if is_int {
                                format_color_int_value(s, fmt).map(ConstValue::Int)
                            } else {
                                format_color_value(s, fmt).map(ConstValue::Str)
                            }
                        }
                        _ => None,
                    };
                    return Typed {
                        ty: if is_int { Ty::Int } else { Ty::Str },
                        konst,
                    };
                }
                // `.get()` は存在しない (恒等ラッパーは v2 で廃止。値はそのまま使う)。
                if class == "get" {
                    let bt = self.check_expr(base, env);
                    for a in args {
                        self.check_expr(&a.value, env);
                    }
                    self.diag(
                        "CCP0313",
                        callee.span,
                        format!("`{}` has no method `get`", bt.ty),
                    );
                    return Typed::unknown();
                }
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
                    if self.aliases.get(alias).map(String::as_str) == Some(MATH_LIBRARY_NAMESPACE) {
                        return self.check_math_call(class, args, whole.span, env);
                    }
                    // `comfy.*` でない名前空間はユーザー モジュール。単一ファイル
                    // モード (LSP / Web の単一バッファ) では読み込めないため、
                    // ファイルベースのコンパイルを案内する (仕様 §11)。
                    // CLI の複数ファイルコンパイルではモジュール解決時に
                    // 書き換え済みのため、この分岐には来ない。
                    if let Some(path) = self.aliases.get(alias) {
                        if path.as_str() != "comfy" && !path.starts_with("comfy.") {
                            self.diag(
                                "CCP0204",
                                callee.span,
                                format!(
                                    "module `{path}` cannot be loaded in single-file mode: \
                                     compile from files with `comfyc check` / `comfyc compile` \
                                     (multi-file projects are loaded from disk)"
                                ),
                            );
                            for a in args {
                                self.check_expr(&a.value, env);
                            }
                            return Typed::unknown();
                        }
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

    fn check_user_call(
        &mut self,
        name: &str,
        args: &[Arg],
        call_span: Span,
        env: &mut Env,
    ) -> Typed {
        // 呼び出し先が本体で出力ノードを呼ぶなら、呼び出し側の根として数える (仕様 §10)。
        if self.decl_has_output.get(name).copied().unwrap_or(false) {
            self.output_count += 1;
        }
        let sig = self.sigs.get(name).expect("sig exists").clone();
        let param_map: HashMap<&str, (&Ty, bool)> = sig
            .params
            .iter()
            .map(|(n, t, d)| (n.as_str(), (t, *d)))
            .collect();
        let mut seen: HashSet<String> = HashSet::new();
        let mut arg_typed: HashMap<String, Typed> = HashMap::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            let Some(an) = &arg.name else {
                self.diag_positional(arg.value.span);
                continue;
            };
            arg_typed.entry(an.clone()).or_insert_with(|| typed.clone());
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
        // 定数伝播: 本体が純粋な定数式なら、引数の定数性から結果の定数を求める。
        // 定数を要求する位置で実行時にしか決まらない値に当たったら CCP0314、
        // 定数評価そのものが失敗したら CCP0316 を呼び出し側に出す。
        // (ノード呼び出しを含む本体は Runtime となり、従来通り型のみ返す。)
        match self.eval_user_call_const(name, &arg_typed, 0) {
            PureEval::Value(v) => {
                let ty = if sig.ret.is_unknown() {
                    const_ty(&v)
                } else {
                    sig.ret.clone()
                };
                return Typed::constant(ty, v);
            }
            PureEval::Blocked => {
                self.diag(
                    "CCP0314",
                    call_span,
                    format!(
                        "call to `{name}` requires compile-time constant arguments: a \
                         parameter is used in a compile-time-only expression (arithmetic, \
                         range, f-string, or branch) in `{name}`; pass a literal or \
                         let-bound constant, or use a ComfyUI math node (e.g. \
                         `n.ComfyMathExpression`) for runtime values"
                    ),
                );
            }
            PureEval::Failed(e) => {
                self.diag(
                    "CCP0316",
                    call_span,
                    format!(
                        "constant evaluation in call to `{name}` failed: {}",
                        e.reason()
                    ),
                );
            }
            PureEval::Runtime => {}
        }
        Typed::new(sig.ret)
    }

    /// `comfy.math` 名前空間の組み込み関数 (`math.add` 等) の型検査。
    ///
    /// 引数は数値プリミティブのみ。全引数が定数なら共有評価器で折り込み、
    /// 実行時値を含む場合は結果型だけを決める (実ノード生成は低下層)。
    fn check_math_call(
        &mut self,
        name: &str,
        args: &[Arg],
        call_span: Span,
        env: &mut Env,
    ) -> Typed {
        let Some(builtin) = math_builtin(name) else {
            for a in args {
                self.check_expr(&a.value, env);
            }
            let available: Vec<&str> = MATH_BUILTINS.iter().map(|b| b.name).collect();
            self.diag(
                "CCP0202",
                call_span,
                format!(
                    "`{MATH_LIBRARY_NAMESPACE}` has no function `{name}` (available: {})",
                    available.join(", ")
                ),
            );
            return Typed::unknown();
        };
        let expected_params: &[&str] = if builtin.unary { &["a"] } else { &["a", "b"] };
        let mut seen: HashSet<String> = HashSet::new();
        let mut operands: HashMap<String, (Typed, Span)> = HashMap::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            // math 関数は位置引数を許す: 未指定のパラメータへ順に割り当てる。
            let an_owned: String = match &arg.name {
                Some(n) => n.clone(),
                None => match expected_params.iter().find(|p| !seen.contains(**p)) {
                    Some(p) => (*p).to_owned(),
                    None => {
                        self.diag(
                            "CCP0106",
                            arg.value.span,
                            format!("too many positional arguments for `math.{name}`"),
                        );
                        continue;
                    }
                },
            };
            let an: &String = &an_owned;
            let name_span = arg.name_span.unwrap_or(arg.value.span);
            if !seen.insert(an.clone()) {
                self.diag("CCP0305", name_span, format!("duplicate argument `{an}`"));
                continue;
            }
            if expected_params.contains(&an.as_str()) {
                operands.insert(an.clone(), (typed, arg.value.span));
            } else {
                self.diag(
                    "CCP0304",
                    name_span,
                    format!("`math.{name}` has no parameter `{an}`"),
                );
            }
        }
        for p in expected_params {
            if !seen.contains(*p) {
                self.diag(
                    "CCP0303",
                    call_span,
                    format!("missing required argument `{p}` for `math.{name}`"),
                );
            }
        }
        // オペランド型の検査と戻り値型の決定。
        let mut all_numeric = true;
        let mut any_float = false;
        let mut any_unknown = false;
        for p in expected_params {
            let Some((typed, span)) = operands.get(*p) else {
                all_numeric = false;
                continue;
            };
            let ut = typed.ty.unraw().clone();
            if ut.is_unknown() {
                any_unknown = true;
                continue;
            }
            if !is_num_ty(&ut) {
                self.diag(
                    "CCP0301",
                    *span,
                    format!(
                        "operands of `math.{name}` must be numeric, found `{}`",
                        typed.ty
                    ),
                );
                all_numeric = false;
                continue;
            }
            if is_float_ty(&ut) {
                any_float = true;
            }
        }
        if any_unknown || !all_numeric {
            return Typed::unknown();
        }
        let result_ty = if any_float { Ty::Float } else { Ty::Int };
        // 定数同士なら折り込む (失敗は CCP0316)。
        let konst_values: Option<Vec<ConstValue>> = expected_params
            .iter()
            .map(|p| operands.get(*p).and_then(|(t, _)| t.konst.clone()))
            .collect();
        if let Some(values) = konst_values {
            return match eval_math_const(&builtin, &values) {
                Ok(v) => Typed::constant(result_ty, v),
                Err(
                    e @ (ConstEvalError::DivisionByZero
                    | ConstEvalError::Overflow
                    | ConstEvalError::NonFiniteResult),
                ) => {
                    self.diag(
                        "CCP0316",
                        call_span,
                        format!("constant arithmetic failed: {}", e.reason()),
                    );
                    Typed::new(result_ty)
                }
                Err(ConstEvalError::UnsupportedOperands) => Typed::new(result_ty),
            };
        }
        Typed::new(result_ty)
    }

    /// `fn` 呼び出しの定数評価: 引数の定数性を本体に代入して純粋式として評価する。
    fn eval_user_call_const(
        &self,
        name: &str,
        arg_typed: &HashMap<String, Typed>,
        depth: usize,
    ) -> PureEval {
        let Some(decl) = self.decls.get(name) else {
            return PureEval::Runtime;
        };
        let mut env: HashMap<String, PureEval> = HashMap::new();
        for p in &decl.params {
            let outcome = match arg_typed.get(&p.name) {
                Some(t) => match &t.konst {
                    Some(v) => PureEval::Value(v.clone()),
                    None => PureEval::Runtime,
                },
                None => match &p.default {
                    Some(def) => self.eval_pure(def, &env, depth),
                    None => PureEval::Runtime,
                },
            };
            env.insert(p.name.clone(), outcome);
        }
        self.eval_block_pure(&decl.body, &mut env, depth)
    }

    fn eval_block_pure(
        &self,
        block: &Block,
        env: &mut HashMap<String, PureEval>,
        depth: usize,
    ) -> PureEval {
        for stmt in &block.stmts {
            match &stmt.kind {
                StmtKind::Let { name, value, .. } => {
                    let outcome = self.eval_pure(value, env, depth);
                    match outcome {
                        PureEval::Failed(_) | PureEval::Blocked => return outcome,
                        other => {
                            env.insert(name.clone(), other);
                        }
                    }
                }
                StmtKind::Expr(e) => {
                    let outcome = self.eval_pure(e, env, depth);
                    if matches!(outcome, PureEval::Failed(_) | PureEval::Blocked) {
                        return outcome;
                    }
                }
                StmtKind::For {
                    var, iter, body, ..
                } => {
                    let iter_outcome = self.eval_pure(iter, env, depth);
                    match iter_outcome {
                        PureEval::Failed(_) | PureEval::Blocked => return iter_outcome,
                        PureEval::Runtime => return PureEval::Blocked,
                        PureEval::Value(ConstValue::List(items)) => {
                            if items.len() > UNROLL_LIMIT {
                                return PureEval::Runtime;
                            }
                            for item in items {
                                env.insert(var.clone(), PureEval::Value(item));
                                let outcome = self.eval_block_pure(body, env, depth);
                                if matches!(outcome, PureEval::Failed(_) | PureEval::Blocked) {
                                    return outcome;
                                }
                            }
                        }
                        PureEval::Value(_) => return PureEval::Runtime,
                    }
                }
                StmtKind::If {
                    cond,
                    then_block,
                    else_block,
                } => match self.eval_pure(cond, env, depth) {
                    PureEval::Failed(e) => return PureEval::Failed(e),
                    PureEval::Blocked => return PureEval::Blocked,
                    PureEval::Runtime => return PureEval::Blocked,
                    PureEval::Value(ConstValue::Bool(true)) => {
                        return self.eval_block_pure(then_block, env, depth)
                    }
                    PureEval::Value(ConstValue::Bool(false)) => {
                        return match else_block {
                            Some(b) => self.eval_block_pure(b, env, depth),
                            None => PureEval::Runtime,
                        }
                    }
                    PureEval::Value(_) => return PureEval::Runtime,
                },
            }
        }
        match &block.trailing {
            Some(e) => self.eval_pure(e, env, depth),
            None => PureEval::Runtime,
        }
    }

    /// 純粋式 (副作用のない式) を抽象評価する。
    ///
    /// - `Value`: コンパイル時に確定する値まで評価できた
    /// - `Blocked`: 定数を要求する演算子に実行時の値が当たった
    /// - `Failed`: 定数評価そのものが失敗した (0 除算・オーバーフロー等)
    /// - `Runtime`: 定数でも失敗でもない (ノード出力など実行時の値)
    fn eval_pure(&self, expr: &Expr, env: &HashMap<String, PureEval>, depth: usize) -> PureEval {
        match &expr.kind {
            ExprKind::Int(v) => PureEval::Value(ConstValue::Int(*v)),
            ExprKind::Float(v) => {
                if v.is_finite() {
                    PureEval::Value(ConstValue::Float(*v))
                } else {
                    PureEval::Failed(ConstEvalError::NonFiniteResult)
                }
            }
            ExprKind::Str(s) => PureEval::Value(ConstValue::Str(s.clone())),
            ExprKind::Bool(b) => PureEval::Value(ConstValue::Bool(*b)),
            ExprKind::Ident(name) => env.get(name).cloned().unwrap_or(PureEval::Runtime),
            ExprKind::List(elems) => {
                let mut items = Vec::new();
                let mut runtime = false;
                for e in elems {
                    match self.eval_pure(e, env, depth) {
                        PureEval::Value(v) => items.push(v),
                        PureEval::Runtime => runtime = true,
                        other => return other,
                    }
                }
                if runtime {
                    PureEval::Runtime
                } else {
                    PureEval::Value(ConstValue::List(items))
                }
            }
            ExprKind::Record(fields) => {
                // レコードは ConstValue に表現が無いため、フィールドが全て定数でも
                // ランタイム値として扱う (Blocked / Failed は伝播させる)。
                for (_, _, value) in fields {
                    match self.eval_pure(value, env, depth) {
                        PureEval::Value(_) | PureEval::Runtime => {}
                        other => return other,
                    }
                }
                PureEval::Runtime
            }
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let lo = self.eval_pure(start, env, depth);
                let hi = self.eval_pure(end, env, depth);
                match (lo, hi) {
                    (PureEval::Failed(e), _) => PureEval::Failed(e),
                    (_, PureEval::Failed(e)) => PureEval::Failed(e),
                    (PureEval::Blocked, _) | (_, PureEval::Blocked) => PureEval::Blocked,
                    (PureEval::Runtime, _) | (_, PureEval::Runtime) => PureEval::Blocked,
                    (
                        PureEval::Value(ConstValue::Int(lo)),
                        PureEval::Value(ConstValue::Int(hi)),
                    ) => {
                        let hi_eff = if *inclusive {
                            hi.checked_add(1)
                        } else {
                            Some(hi)
                        };
                        match hi_eff {
                            Some(hi_eff)
                                if hi_eff
                                    .checked_sub(lo)
                                    .is_some_and(|n| (0..=UNROLL_LIMIT as i64).contains(&n)) =>
                            {
                                PureEval::Value(ConstValue::List(
                                    (lo..hi_eff).map(ConstValue::Int).collect(),
                                ))
                            }
                            _ => PureEval::Runtime,
                        }
                    }
                    _ => PureEval::Runtime,
                }
            }
            ExprKind::Unary { op, expr: inner } => {
                match self.eval_pure(inner, env, depth) {
                    PureEval::Value(v) => match eval_unary_const(*op, &v) {
                        Ok(cv) => PureEval::Value(cv),
                        Err(ConstEvalError::UnsupportedOperands) => PureEval::Runtime,
                        Err(e) => PureEval::Failed(e),
                    },
                    // `-` は実行時可、 `!` は定数専用。
                    PureEval::Runtime => match op {
                        UnOp::Neg => PureEval::Runtime,
                        UnOp::Not => PureEval::Blocked,
                    },
                    other => other,
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let l = self.eval_pure(lhs, env, depth);
                let r = self.eval_pure(rhs, env, depth);
                match (l, r) {
                    (PureEval::Value(a), PureEval::Value(b)) => {
                        match eval_binary_const(*op, &a, &b) {
                            Ok(v) => PureEval::Value(v),
                            Err(ConstEvalError::UnsupportedOperands) => PureEval::Runtime,
                            Err(e) => PureEval::Failed(e),
                        }
                    }
                    (PureEval::Failed(e), _) => PureEval::Failed(e),
                    (_, PureEval::Failed(e)) => PureEval::Failed(e),
                    (PureEval::Blocked, _) | (_, PureEval::Blocked) => PureEval::Blocked,
                    // 数値四則演算は実行時オペランド可。比較・論理は定数専用。
                    _ => match op {
                        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                            PureEval::Runtime
                        }
                        _ => PureEval::Blocked,
                    },
                }
            }
            ExprKind::FString(raw) => self.eval_fstring_pure(raw, env, depth),
            ExprKind::Field { base, .. } => match self.eval_pure(base, env, depth) {
                PureEval::Failed(e) => PureEval::Failed(e),
                PureEval::Blocked => PureEval::Blocked,
                _ => PureEval::Runtime,
            },
            ExprKind::Call { callee, args } => {
                // ユーザー定義 fn なら本体を評価する。それ以外 (ノード呼び出し等) は
                // 実行時の値だが、引数側の Blocked/Failed は伝播させる。
                if let ExprKind::Ident(fname) = &callee.kind {
                    if self.decls.contains_key(fname) && depth < 32 {
                        return self.eval_pure_user_call(fname, args, env, depth);
                    }
                }
                // math ライブラリ関数: 定数オペランドなら折り込み、実行時値なら Runtime。
                if let ExprKind::Field {
                    base, name: fname, ..
                } = &callee.kind
                {
                    // 色値の `.to_str(fmt = ...)` / `.to_int(fmt = ...)` は定数なら折り込む。
                    if fname == "to_str" || fname == "to_int" {
                        let is_int = fname == "to_int";
                        return match self.eval_pure(base, env, depth) {
                            PureEval::Value(ConstValue::Str(s)) => {
                                let fmt = args
                                    .iter()
                                    .find(|a| a.name.as_deref() == Some("fmt"))
                                    .and_then(|a| match self.eval_pure(&a.value, env, depth) {
                                        PureEval::Value(ConstValue::Str(f)) => Some(f),
                                        _ => None,
                                    })
                                    .unwrap_or_else(|| {
                                        if is_int {
                                            "rgb24".to_owned()
                                        } else {
                                            "hex".to_owned()
                                        }
                                    });
                                if is_int {
                                    match format_color_int_value(&s, &fmt) {
                                        Some(out) => PureEval::Value(ConstValue::Int(out)),
                                        None => PureEval::Blocked,
                                    }
                                } else {
                                    match format_color_value(&s, &fmt) {
                                        Some(out) => PureEval::Value(ConstValue::Str(out)),
                                        None => PureEval::Blocked,
                                    }
                                }
                            }
                            other => other,
                        };
                    }
                    if let ExprKind::Ident(alias) = &base.kind {
                        if self.aliases.get(alias).map(String::as_str)
                            == Some(MATH_LIBRARY_NAMESPACE)
                        {
                            if let Some(builtin) = math_builtin(fname) {
                                let params: &[&str] =
                                    if builtin.unary { &["a"] } else { &["a", "b"] };
                                // 位置引数は未指定パラメータへ順に割り当てる (型検査と同規則)。
                                let mut assigned: HashMap<&str, PureEval> = HashMap::new();
                                for a in args {
                                    let target = match &a.name {
                                        Some(n) => {
                                            params.iter().find(|p| **p == n.as_str()).copied()
                                        }
                                        None => params
                                            .iter()
                                            .find(|p| !assigned.contains_key(**p))
                                            .copied(),
                                    };
                                    let Some(p) = target else { continue };
                                    if assigned.contains_key(p) {
                                        continue;
                                    }
                                    let outcome = self.eval_pure(&a.value, env, depth);
                                    match outcome {
                                        PureEval::Failed(_) | PureEval::Blocked => return outcome,
                                        other => {
                                            assigned.insert(p, other);
                                        }
                                    }
                                }
                                let mut values = Vec::new();
                                let mut runtime = false;
                                for p in params {
                                    match assigned.get(p) {
                                        Some(PureEval::Value(v)) => values.push(v.clone()),
                                        _ => runtime = true,
                                    }
                                }
                                if runtime {
                                    return PureEval::Runtime;
                                }
                                return match eval_math_const(&builtin, &values) {
                                    Ok(v) => PureEval::Value(v),
                                    Err(ConstEvalError::UnsupportedOperands) => PureEval::Runtime,
                                    Err(e) => PureEval::Failed(e),
                                };
                            }
                        }
                    }
                }
                let mut blocked = false;
                for a in args {
                    match self.eval_pure(&a.value, env, depth) {
                        PureEval::Failed(e) => return PureEval::Failed(e),
                        PureEval::Blocked => blocked = true,
                        _ => {}
                    }
                }
                if blocked {
                    PureEval::Blocked
                } else {
                    PureEval::Runtime
                }
            }
        }
    }

    fn eval_pure_user_call(
        &self,
        name: &str,
        args: &[Arg],
        env: &HashMap<String, PureEval>,
        depth: usize,
    ) -> PureEval {
        let Some(decl) = self.decls.get(name) else {
            return PureEval::Runtime;
        };
        let mut callee_env: HashMap<String, PureEval> = HashMap::new();
        for p in &decl.params {
            let found = args
                .iter()
                .find(|a| a.name.as_deref() == Some(p.name.as_str()));
            let outcome = match found {
                Some(a) => self.eval_pure(&a.value, env, depth),
                None => match &p.default {
                    Some(def) => self.eval_pure(def, &callee_env, depth),
                    None => PureEval::Runtime,
                },
            };
            match outcome {
                PureEval::Failed(_) | PureEval::Blocked => return outcome,
                other => {
                    callee_env.insert(p.name.clone(), other);
                }
            }
        }
        self.eval_block_pure(&decl.body, &mut callee_env, depth + 1)
    }

    fn eval_fstring_pure(
        &self,
        raw: &str,
        env: &HashMap<String, PureEval>,
        depth: usize,
    ) -> PureEval {
        let mut out = String::new();
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            if bytes[i] == b'{' {
                match raw[i + 1..].find('}') {
                    Some(rel) => {
                        let inner = raw[i + 1..i + 1 + rel].trim();
                        match parse_inner_expr(inner) {
                            Some(e) => match self.eval_pure(&e, env, depth) {
                                PureEval::Value(ConstValue::Str(s)) => out.push_str(&s),
                                PureEval::Value(ConstValue::Int(n)) => out.push_str(&n.to_string()),
                                PureEval::Value(ConstValue::Float(f)) => {
                                    out.push_str(&fmt_const_float(f))
                                }
                                PureEval::Value(ConstValue::Bool(b)) => {
                                    out.push_str(if b { "true" } else { "false" })
                                }
                                PureEval::Value(_) => return PureEval::Runtime,
                                PureEval::Runtime => return PureEval::Blocked,
                                other => return other,
                            },
                            None => return PureEval::Runtime,
                        }
                        i = i + 1 + rel + 1;
                    }
                    None => return PureEval::Runtime,
                }
            } else {
                let next = raw[i..].find('{').map(|p| i + p).unwrap_or(raw.len());
                out.push_str(&raw[i..next]);
                i = next;
            }
        }
        PureEval::Value(ConstValue::Str(out))
    }

    fn check_node_call(
        &mut self,
        class: &str,
        args: &[Arg],
        call_span: Span,
        env: &mut Env,
    ) -> Typed {
        let Some(node) = self.schema.get(class) else {
            self.diag(
                "CCP0202",
                call_span,
                format!("undefined node class `{class}`"),
            );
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
        // MATCHTYPE 出力の型追随用に、名前付き引数の型を記録する。
        let mut arg_tys: HashMap<String, Ty> = HashMap::new();
        // DYNAMICCOMBO 親引数とドット付きサブ入力は、キー値が揃ってから
        // 条件付きで検査するため後段に回す。
        let mut dyn_parents: Vec<(String, Span, Typed)> = Vec::new();
        let mut dyn_subs: Vec<DynSubArg> = Vec::new();
        let mut dyn_group_subs: Vec<DynSubArg> = Vec::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            let Some(an) = &arg.name else {
                self.diag_positional(arg.value.span);
                continue;
            };
            let name_span = arg.name_span.unwrap_or(arg.value.span);
            if !seen.insert(an.clone()) {
                self.diag("CCP0305", name_span, format!("duplicate argument `{an}`"));
                continue;
            }
            arg_tys.insert(an.clone(), typed.ty.clone());
            match spec_map.get(an.as_str()) {
                Some(spec) => {
                    let spec = *spec;
                    if matches!(&spec.kind, InputKind::Widget { spec: w, .. } if w.dynamic_group.is_some())
                    {
                        // DYNAMICGROUP は単一値では書けない (`<group>.<index>.<field>` 形式)。
                        self.diag(
                            "CCP0511",
                            name_span,
                            format!(
                                "`{class}.{an}` is a dynamic group; write its rows as `{an}.0.<field> = ...` instead of a single value"
                            ),
                        );
                    } else {
                        self.check_arg_against_spec(class, spec, &typed, arg.value.span);
                        if matches!(&spec.kind, InputKind::Widget { spec: w, .. } if w.dynamic_choices.is_some())
                        {
                            dyn_parents.push((an.clone(), name_span, typed.clone()));
                        }
                    }
                }
                None => {
                    // ドット付きサブ入力 (`size_mode.width`): 親が DYNAMICCOMBO の場合と、
                    // DYNAMICGROUP の行フィールド (`loras.0.strength`) の場合のみ受理する。
                    let mut handled = false;
                    if let Some((head, rest)) = an.split_once('.') {
                        if let Some(parent) = spec_map.get(head) {
                            let is_dyn = matches!(&parent.kind, InputKind::Widget { spec: w, .. } if w.dynamic_choices.is_some());
                            let is_group = matches!(&parent.kind, InputKind::Widget { spec: w, .. } if w.dynamic_group.is_some());
                            if is_dyn || is_group {
                                let sub = DynSubArg {
                                    parent: head.to_owned(),
                                    rest: rest.to_owned(),
                                    full: an.clone(),
                                    typed: typed.clone(),
                                    name_span,
                                    value_span: arg.value.span,
                                };
                                if is_group {
                                    dyn_group_subs.push(sub);
                                } else {
                                    dyn_subs.push(sub);
                                }
                                handled = true;
                            }
                        }
                    }
                    if !handled {
                        self.diag(
                            "CCP0304",
                            name_span,
                            format!("`{class}` has no input `{an}`"),
                        )
                    }
                }
            }
        }

        for (pname, pspan, ptyped) in &dyn_parents {
            let pspec = spec_map[pname.as_str()];
            let subs: Vec<&DynSubArg> = dyn_subs.iter().filter(|s| &s.parent == pname).collect();
            self.check_dynamiccombo_parent(class, pspec, pname, *pspan, ptyped, &subs);
        }

        {
            let mut group_parents: Vec<&str> = Vec::new();
            for s in &dyn_group_subs {
                if !group_parents.contains(&s.parent.as_str()) {
                    group_parents.push(s.parent.as_str());
                }
            }
            for pname in group_parents {
                let pspec = spec_map[pname];
                let subs: Vec<&DynSubArg> = dyn_group_subs
                    .iter()
                    .filter(|s| s.parent == pname)
                    .collect();
                self.check_dynamicgroup_parent(class, pspec, pname, call_span, &subs);
            }
        }

        for req in &node.inputs_required {
            if !seen.contains(&req.name) {
                // autogrow は min が 0 のとき未指定でもよい (GLSLShader の floats 等)
                let autogrow_empty_ok = matches!(
                    &req.kind,
                    InputKind::Widget { spec, .. } if spec.autogrow.as_ref().is_some_and(|t| t.min == 0)
                );
                let has_default =
                    matches!(&req.kind, InputKind::Widget { spec, .. } if spec.default.is_some());
                // socketless ウィジェットで表現できない既定 (CURVE 等) は
                // サーバ側既定に委ねるため必須扱いにしない。
                let socketless_unrepresentable = matches!(
                    &req.kind,
                    InputKind::Widget { spec, .. } if spec.socketless && spec.default.is_none()
                );
                // DYNAMICGROUP: 行が1つでも書かれていれば充足とし (行数・必須フィールドは
                // 専用検査で見る)、min=0 なら行なしでもよい。
                let group_ok = match &req.kind {
                    InputKind::Widget { spec, .. } => match &spec.dynamic_group {
                        Some(tpl) => {
                            tpl.min == 0
                                || dyn_group_subs.iter().any(|s| s.parent == req.name)
                        }
                        None => false,
                    },
                    _ => false,
                };
                if !has_default && !autogrow_empty_ok && !socketless_unrepresentable && !group_ok {
                    self.diag(
                        "CCP0303",
                        call_span,
                        format!("`{class}` is missing required input `{}`", req.name),
                    );
                }
            }
        }

        // COMFY_MATCHTYPE_V3 出力は連携入力の接続型に従う。
        // 複数入力が連携する場合は接続型が一意なときだけ追随し、曖昧なら any。
        let out_ty = |idx: usize, raw: &str| -> Ty {
            if let Some((_, input_names)) =
                node.matchtype_outputs.iter().find(|(i, _)| *i == idx)
            {
                let mut found: Option<Ty> = None;
                for input_name in input_names {
                    if let Some(t) = arg_tys.get(input_name) {
                        let t = t.unraw().clone();
                        if t.is_unknown() || matches!(t, Ty::Any) {
                            continue;
                        }
                        match &found {
                            None => found = Some(t),
                            Some(prev) if *prev == t => {}
                            Some(_) => return Ty::Any,
                        }
                    }
                }
                return found.unwrap_or(Ty::Any);
            }
            socket_ty(raw)
        };
        match node.outputs.len() {
            0 => Typed::new(Ty::Unit),
            1 => Typed::new(out_ty(0, &node.outputs[0])),
            _ => Typed::new(Ty::Record(
                node.output_names
                    .iter()
                    .zip(node.outputs.iter())
                    .enumerate()
                    .map(|(i, (n, t))| (n.to_lowercase(), out_ty(i, t)))
                    .collect(),
            )),
        }
    }

    /// DYNAMICCOMBO 親引数に対するサブ入力の条件付き検査。
    ///
    /// キーが定数なら選択中の選択肢について必須・型・範囲を検査し、
    /// 既定値の無い必須サブ入力の欠落を CCP0508 にする (サーバは欠落を弾く)。
    /// `@allow(CCP0508)` で意図的に握り潰して compile を通すことができる。
    /// キーが非定数なら型は和集合で検査し、検証不能である旨を CCP0509 警告にする。
    fn check_dynamiccombo_parent(
        &mut self,
        class: &str,
        parent_spec: &InputSpec,
        parent_name: &str,
        parent_span: Span,
        parent_typed: &Typed,
        subs: &[&DynSubArg],
    ) {
        let wspec = match &parent_spec.kind {
            InputKind::Widget { spec, .. } => spec,
            _ => return,
        };
        let Some(choices) = &wspec.dynamic_choices else {
            return;
        };
        let provided: HashMap<&str, &DynSubArg> =
            subs.iter().map(|s| (s.rest.as_str(), *s)).collect();
        match &parent_typed.konst {
            Some(ConstValue::Str(key)) => {
                let Some(choice) = wspec.dynamic_choice(key) else {
                    return; // 候補外キーは CCP0306 済み
                };
                let mut consumed: HashSet<String> = HashSet::new();
                self.dyn_check_level(
                    class,
                    parent_name,
                    "",
                    choices,
                    choice,
                    &provided,
                    &mut consumed,
                    parent_span,
                );
            }
            _ => {
                if !subs.is_empty() {
                    self.warn(
                        "CCP0509",
                        parent_span,
                        format!(
                            "sub-inputs of `{class}.{parent_name}` cannot be checked because the variant key is not a constant"
                        ),
                    );
                }
                for s in subs {
                    self.dyn_union_check_entry(class, s, "", choices);
                }
            }
        }
    }

    /// DYNAMICGROUP の行フィールド (`<group>.<index>.<field>`) の検査。
    ///
    /// 形式不正・未知フィールドは CCP0304、行数範囲外・必須フィールド欠落は CCP0511。
    /// 必須フィールドは既定値があれば省略可能 (emit で補完される。サーバは
    /// 既定値を注入しないため、既定値なしの必須フィールドは明示が必要)。
    fn check_dynamicgroup_parent(
        &mut self,
        class: &str,
        parent_spec: &InputSpec,
        parent_name: &str,
        call_span: Span,
        subs: &[&DynSubArg],
    ) {
        let tpl = match &parent_spec.kind {
            InputKind::Widget { spec, .. } => match &spec.dynamic_group {
                Some(t) => t,
                None => return,
            },
            _ => return,
        };
        let mut rows: std::collections::BTreeMap<u32, Vec<&DynSubArg>> =
            std::collections::BTreeMap::new();
        for s in subs {
            let mut segs = s.rest.splitn(2, '.');
            let idx_s = segs.next().unwrap_or("");
            let field_name = segs.next();
            let index_ok = !idx_s.is_empty()
                && idx_s.chars().all(|c| c.is_ascii_digit())
                && !(idx_s.len() > 1 && idx_s.starts_with('0'));
            let resolved = (|| -> Option<(u32, &comfyc_schema::DynamicComboSubInput)> {
                if !index_ok {
                    return None;
                }
                let idx: u32 = idx_s.parse().ok()?;
                let fname = field_name?;
                if fname.contains('.') {
                    return None;
                }
                let field = tpl.fields.iter().find(|f| f.name == fname)?;
                Some((idx, field))
            })();
            let Some((idx, field)) = resolved else {
                self.diag(
                    "CCP0304",
                    s.name_span,
                    format!("`{class}` has no input `{}`", s.full),
                );
                continue;
            };
            if idx >= tpl.max {
                self.diag(
                    "CCP0511",
                    s.name_span,
                    format!(
                        "`{}`: dynamic group index {idx} exceeds the maximum of {} row(s)",
                        s.full, tpl.max
                    ),
                );
                continue;
            }
            let tmp = InputSpec {
                name: s.full.clone(),
                kind: field.kind.clone(),
            };
            self.check_arg_against_spec(class, &tmp, &s.typed, s.value_span);
            rows.entry(idx).or_default().push(s);
        }
        if (rows.len() as u32) < tpl.min {
            self.diag(
                "CCP0511",
                call_span,
                format!(
                    "`{class}.{parent_name}` dynamic group needs at least {} row(s), got {}",
                    tpl.min,
                    rows.len()
                ),
            );
        }
        for (idx, entries) in &rows {
            for f in &tpl.fields {
                if f.required
                    && !dyn_kind_has_default(&f.kind)
                    && !dyn_kind_socketless_skip(&f.kind)
                    && !entries
                        .iter()
                        .any(|e| e.rest.rsplit('.').next() == Some(f.name.as_str()))
                {
                    self.diag(
                        "CCP0511",
                        call_span,
                        format!(
                            "`{class}.{parent_name}.{idx}.{}`: required field of dynamic group row {idx} is missing (or suppress with `@allow(CCP0511)`)",
                            f.name
                        ),
                    );
                }
            }
        }
    }

    /// 選択中の選択肢 1 段分の検査 (入れ子 DYNAMICCOMBO へ再帰する)。
    #[allow(clippy::too_many_arguments)]
    fn dyn_check_level(
        &mut self,
        class: &str,
        parent_name: &str,
        prefix_rest: &str,
        level_choices: &[DynamicComboChoice],
        choice: &DynamicComboChoice,
        provided: &HashMap<&str, &DynSubArg>,
        consumed: &mut HashSet<String>,
        missing_span: Span,
    ) {
        let join = |seg: &str| -> String {
            if prefix_rest.is_empty() {
                seg.to_owned()
            } else {
                format!("{prefix_rest}.{seg}")
            }
        };
        for sub in &choice.inputs {
            let sub_rest = join(&sub.name);
            let nested_choices = match &sub.kind {
                InputKind::Widget { spec, .. } => spec.dynamic_choices.as_ref(),
                _ => None,
            };
            match provided.get(sub_rest.as_str()).copied() {
                Some(entry) => {
                    consumed.insert(sub_rest.clone());
                    let tmp = InputSpec {
                        name: entry.full.clone(),
                        kind: sub.kind.clone(),
                    };
                    self.check_arg_against_spec(class, &tmp, &entry.typed, entry.value_span);
                    if let Some(nested) = nested_choices {
                        match &entry.typed.konst {
                            Some(ConstValue::Str(k2)) => {
                                let nested_spec = match &sub.kind {
                                    InputKind::Widget { spec, .. } => Some(spec),
                                    _ => None,
                                };
                                match nested_spec.and_then(|w| w.dynamic_choice(k2)) {
                                    Some(nc) => self.dyn_check_level(
                                        class,
                                        parent_name,
                                        &sub_rest,
                                        nested,
                                        nc,
                                        provided,
                                        consumed,
                                        entry.name_span,
                                    ),
                                    None => {
                                        // 不正キー (CCP0306 済み): 深部は黙って消費する。
                                        let deep_prefix = format!("{sub_rest}.");
                                        for r in provided.keys() {
                                            if r.starts_with(&deep_prefix) {
                                                consumed.insert((*r).to_owned());
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {
                                let deep_prefix = format!("{sub_rest}.");
                                let deeper: Vec<&DynSubArg> = provided
                                    .values()
                                    .filter(|s| s.rest.starts_with(&deep_prefix))
                                    .copied()
                                    .collect();
                                if !deeper.is_empty() {
                                    self.warn(
                                        "CCP0509",
                                        entry.name_span,
                                        format!(
                                            "sub-inputs under `{class}.{}` cannot be checked because the variant key is not a constant",
                                            entry.full
                                        ),
                                    );
                                    for d in deeper {
                                        consumed.insert(d.rest.clone());
                                        self.dyn_union_check_entry(class, d, &sub_rest, nested);
                                    }
                                }
                            }
                        }
                    }
                }
                None => {
                    if sub.required
                        && !dyn_kind_has_default(&sub.kind)
                        && !dyn_kind_socketless_skip(&sub.kind)
                    {
                        // 入れ子 DYNAMICCOMBO 自体に既定キーがある場合は
                        // その選択肢の必須サブ入力を検査する (emit が既定キーを補う)。
                        let mut handled = false;
                        if let (Some(nested), InputKind::Widget { spec: w, .. }) =
                            (nested_choices, &sub.kind)
                        {
                            if let Some(SchemaConst::Str(dflt_key)) = &w.default {
                                if let Some(nc) = w.dynamic_choice(dflt_key) {
                                    self.dyn_check_level(
                                        class,
                                        parent_name,
                                        &sub_rest,
                                        nested,
                                        nc,
                                        provided,
                                        consumed,
                                        missing_span,
                                    );
                                    handled = true;
                                }
                            }
                        }
                        if !handled {
                            let full_missing = format!("{parent_name}.{sub_rest}");
                            self.diag(
                                "CCP0508",
                                missing_span,
                                format!(
                                    "`{class}.{full_missing}`: required sub-input of variant `{}` is missing (write `{full_missing} = ...`, or suppress with `@allow(CCP0508)`)",
                                    choice.key
                                ),
                            );
                        }
                    }
                }
            }
        }
        // 未消費の残エントリ (このレベル配下): 存在しないサブ入力か、選択中ではない
        // 選択肢のサブ入力かを区別して診断する。
        for (rest, entry) in provided.iter() {
            if consumed.contains(*rest) {
                continue;
            }
            let rel = if prefix_rest.is_empty() {
                *rest
            } else {
                match rest
                    .strip_prefix(prefix_rest)
                    .and_then(|r| r.strip_prefix('.'))
                {
                    Some(r) => r,
                    None => continue,
                }
            };
            let first = rel.split('.').next().unwrap_or("");
            if choice.inputs.iter().any(|s| s.name == first) {
                self.diag(
                    "CCP0304",
                    entry.name_span,
                    format!("`{class}` has no input `{}`", entry.full),
                );
            } else if level_choices
                .iter()
                .any(|c| c.inputs.iter().any(|s| s.name == first))
            {
                self.diag(
                    "CCP0510",
                    entry.name_span,
                    format!(
                        "`{class}.{}` is not an input of variant `{}`",
                        entry.full, choice.key
                    ),
                );
            } else {
                self.diag(
                    "CCP0304",
                    entry.name_span,
                    format!("`{class}` has no input `{}`", entry.full),
                );
            }
            consumed.insert((*rest).to_owned());
        }
    }

    /// 和集合モードで 1 エントリを検査する (キーが非定数のレベル用)。
    /// `base_rest` 配下の相対パスを `choices` の和集合で辿る。
    fn dyn_union_check_entry(
        &mut self,
        class: &str,
        entry: &DynSubArg,
        base_rest: &str,
        choices: &[DynamicComboChoice],
    ) {
        let rel = if base_rest.is_empty() {
            entry.rest.as_str()
        } else {
            match entry
                .rest
                .strip_prefix(base_rest)
                .and_then(|r| r.strip_prefix('.'))
            {
                Some(r) => r,
                None => return,
            }
        };
        let segs: Vec<&str> = rel.split('.').collect();
        let mut cur_choices = choices;
        for (i, seg) in segs.iter().enumerate() {
            let sub = cur_choices
                .iter()
                .flat_map(|c| c.inputs.iter())
                .find(|s| s.name == *seg);
            let Some(sub) = sub else {
                self.diag(
                    "CCP0304",
                    entry.name_span,
                    format!("`{class}` has no input `{}`", entry.full),
                );
                return;
            };
            if i + 1 == segs.len() {
                let tmp = InputSpec {
                    name: entry.full.clone(),
                    kind: sub.kind.clone(),
                };
                self.check_arg_against_spec(class, &tmp, &entry.typed, entry.value_span);
                return;
            }
            match &sub.kind {
                InputKind::Widget { spec, .. } => match &spec.dynamic_choices {
                    Some(nested) => cur_choices = nested,
                    None => {
                        self.diag(
                            "CCP0304",
                            entry.name_span,
                            format!("`{class}` has no input `{}`", entry.full),
                        );
                        return;
                    }
                },
                _ => {
                    self.diag(
                        "CCP0304",
                        entry.name_span,
                        format!("`{class}` has no input `{}`", entry.full),
                    );
                    return;
                }
            }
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

    fn check_socket(
        &mut self,
        class: &str,
        input_name: &str,
        expected_raw: &str,
        typed: &Typed,
        span: Span,
    ) {
        let expected = socket_ty(expected_raw);
        let actual = typed.ty.unraw().clone();
        if actual.is_unknown() || expected.is_unknown() {
            return;
        }
        if matches!(expected, Ty::Any) {
            // MATCHTYPE テンプレート由来の `*` (ComfySwitchNode 等) は
            // 設計上あらゆる型を受けるため警告しない。
            let is_matchtype_any = self.schema.get(class).is_some_and(|ns| {
                ns.matchtype_outputs
                    .iter()
                    .any(|(_, names)| names.iter().any(|n| n == input_name))
            });
            if !is_matchtype_any {
                self.warn(
                    "CCP0601",
                    span,
                    format!("connecting to `*` input `{input_name}` of `{class}` (runtime failure possible)"),
                );
            }
            return;
        }
        // forceInput のプリミティブソケット (INT/FLOAT/STRING/BOOLEAN):
        // 実行時のプリミティブ値なら受け付ける。リテラル定数は従来通り警告。
        if matches!(expected, Ty::Int | Ty::Float | Ty::Str | Ty::Bool) {
            let ok = match (&expected, &actual) {
                (Ty::Int, Ty::Int | Ty::RefinedInt { .. } | Ty::Seed) => true,
                (
                    Ty::Float,
                    Ty::Int | Ty::Float | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. },
                ) => true,
                (Ty::Str, Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. } | Ty::RemoteStr) => {
                    true
                }
                (Ty::Bool, Ty::Bool) => true,
                _ => false,
            };
            if ok && typed.konst.is_none() {
                return;
            }
            if ok {
                self.warn(
                    "CCP0606",
                    span,
                    format!(
                        "cannot pass a literal to socket-only input `{input_name}` of `{class}` (api format cannot express this)"
                    ),
                );
                return;
            }
            self.diag(
                "CCP0302",
                span,
                format!(
                    "type mismatch for `{class}.{input_name}`: expected `{expected}`, found `{}`",
                    typed.ty
                ),
            );
            return;
        }
        let exp_name = match &expected {
            Ty::Socket(s) => Some(s.clone()),
            _ => None,
        };
        match &actual {
            Ty::Socket(s) if exp_name.as_deref() == Some(s.as_str()) => {}
            // multi-type ソケット (`IMAGE,MASK` 等) への単一型の接続。
            Ty::Socket(s)
                if exp_name.as_ref().is_some_and(|e| {
                    e.contains(',')
                        && e.split(',')
                            .map(str::trim)
                            .any(|p| p.eq_ignore_ascii_case(s))
                }) => {}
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
        let raw = typed.ty.is_raw_like();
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
                if expected_elem == Ty::Float {
                    return matches!(
                        e,
                        Ty::Float | Ty::Int | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. }
                    );
                }
                if expected_elem == Ty::Int {
                    return matches!(e, Ty::Int | Ty::RefinedInt { .. });
                }
                if expected_elem == Ty::Bool {
                    return matches!(e, Ty::Bool);
                }
                if expected_elem == Ty::Str {
                    return matches!(
                        e,
                        Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. } | Ty::Color
                    );
                }
                if matches!(&expected_elem, Ty::Socket(s) if s == "COLOR") && matches!(e, Ty::Color)
                {
                    return true;
                }
                // マルチ型要素 (`"FLOAT,INT,BOOLEAN"` 等) は各プリミティブ型で受ける。
                if let Ty::Socket(s) = &expected_elem {
                    if s.contains(',') {
                        return s.split(',').any(|p| {
                            let pt = socket_ty(p.trim());
                            match (&pt, e) {
                                (
                                    Ty::Float,
                                    Ty::Int
                                    | Ty::Float
                                    | Ty::RefinedInt { .. }
                                    | Ty::RefinedFloat { .. },
                                ) => true,
                                (Ty::Int, Ty::Int | Ty::RefinedInt { .. }) => true,
                                (Ty::Bool, Ty::Bool) => true,
                                (Ty::Str, Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. }) => {
                                    true
                                }
                                _ => pt == *e,
                            }
                        });
                    }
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
                            format!("{ctx}: expects list<{expected_elem}>, found list<{elem_ty}>"),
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
                        self.diag(
                            "CCP0308",
                            span,
                            format!("{ctx} expects an integer, found a float literal"),
                        );
                    }
                    (Ty::Int, _) => {}
                    (Ty::RefinedInt { min, max }, _) => {
                        if !raw && !i64_subset(*min, *max, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!("{ctx}: integer range is not within {smin:?}..={smax:?}"),
                            );
                        }
                    }
                    (Ty::Float | Ty::RefinedFloat { .. }, _) => {
                        self.diag(
                            "CCP0308",
                            span,
                            format!("{ctx} expects an integer, found `{actual}`"),
                        );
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
                            self.diag(
                                "CCP0307",
                                span,
                                format!("{ctx}: value `{v}` is out of range {smin:?}..={smax:?}"),
                            );
                        }
                    }
                    (_, Some(ConstValue::Int(v))) => {
                        if !raw && out_of_range_f64(*v as f64, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!("{ctx}: value `{v}` is out of range {smin:?}..={smax:?}"),
                            );
                        }
                    }
                    (Ty::Float, _) => {}
                    (Ty::RefinedFloat { min, max, .. }, _) => {
                        if !raw && !f64_subset(*min, *max, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!("{ctx}: float range is not within {smin:?}..={smax:?}"),
                            );
                        }
                    }
                    (Ty::Int, _) => {}
                    (Ty::RefinedInt { min, max }, _) => {
                        let amin = min.map(|v| v as f64);
                        let amax = max.map(|v| v as f64);
                        if !raw && !f64_subset(amin, amax, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!("{ctx}: integer range is not within {smin:?}..={smax:?}"),
                            );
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
                        self.diag("CCP0306", span, format!("{ctx} has no variant `{s}`"));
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
                                format!("{ctx} expects an enum value, found a plain string (use DynamicEnum for a graph argument, or Unchecked<str> to bypass)"),
                            );
                        }
                    }
                    _ => self.diag(
                        "CCP0302",
                        span,
                        format!(
                            "type mismatch for {ctx}: expected an enum value, found `{actual}`"
                        ),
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
        let raw = typed.ty.is_raw_like();
        if exp.is_unknown() || act.is_unknown() {
            return;
        }
        if matches!(exp, Ty::Any) || matches!(act, Ty::Any) {
            return;
        }

        // 絞り込み型への定数の値域検査 (範囲内ならそのまま受理する)
        match (&exp, &typed.konst) {
            (Ty::RefinedInt { min, max }, Some(ConstValue::Int(v))) => {
                if out_of_range_i64(*v, *min, *max) {
                    self.diag(
                        "CCP0307",
                        span,
                        format!("{what}: value `{v}` is out of range {min:?}..={max:?}"),
                    );
                    return;
                }
                return;
            }
            (
                Ty::RefinedFloat {
                    min,
                    max,
                    max_exclusive,
                },
                Some(ConstValue::Float(v)),
            ) => {
                let at_excl_hi = *max_exclusive && max.is_some_and(|m| *v == m);
                if out_of_range_f64(*v, *min, *max) || at_excl_hi {
                    self.diag(
                        "CCP0307",
                        span,
                        format!("{what}: value `{v}` is out of range {min:?}..={max:?}"),
                    );
                    return;
                }
                return;
            }
            (
                Ty::RefinedFloat {
                    min,
                    max,
                    max_exclusive,
                },
                Some(ConstValue::Int(v)),
            ) => {
                let at_excl_hi = *max_exclusive && max.is_some_and(|m| *v as f64 == m);
                if out_of_range_f64(*v as f64, *min, *max) || at_excl_hi {
                    self.diag(
                        "CCP0307",
                        span,
                        format!("{what}: value `{v}` is out of range {min:?}..={max:?}"),
                    );
                    return;
                }
                return;
            }
            (Ty::RefinedStr { min_len, max_len }, Some(ConstValue::Str(s))) => {
                let len = s.chars().count();
                let lo_ok = min_len.is_none_or(|m| len >= m);
                let hi_ok = max_len.is_none_or(|m| len <= m);
                if !(lo_ok && hi_ok) {
                    self.diag(
                        "CCP0307",
                        span,
                        format!("{what}: string length {len} is out of range"),
                    );
                    return;
                }
                return;
            }
            _ => {}
        }

        // 色型への代入は色としてパース可能な定数文字列に限る (仕様 §3.4 / §7.3)。
        // 代入位置共通 (パラメータ既定値・let 注釈・引数) で CCP0317 を出す。
        if matches!(exp, Ty::Color) && matches!(act, Ty::Str) {
            if let Some(ConstValue::Str(s)) = &typed.konst {
                if is_color_string(s) {
                    return;
                }
                self.diag(
                    "CCP0317",
                    span,
                    format!("{what}: value `{s}` is not a color"),
                );
                return;
            }
        }
        if let (Ty::List(e), Ty::List(a)) = (&exp, &act) {
            if matches!(e.unraw(), Ty::Color) && matches!(a.unraw(), Ty::Str) {
                if let Some(ConstValue::List(items)) = &typed.konst {
                    if items
                        .iter()
                        .all(|v| matches!(v, ConstValue::Str(s) if is_color_string(s)))
                    {
                        return;
                    }
                    self.diag(
                        "CCP0317",
                        span,
                        format!("{what}: list elements must all be color strings"),
                    );
                    return;
                }
            }
        }

        if exp == act {
            return;
        }

        let ok = match (&exp, &act) {
            (Ty::Int, Ty::RefinedInt { .. }) => true,
            // 定数でない平たい int/float/str から絞り込み型への代入は不可 (証明できない)。
            (
                Ty::RefinedInt {
                    min: emin,
                    max: emax,
                },
                Ty::RefinedInt {
                    min: amin,
                    max: amax,
                },
            ) => i64_subset(*amin, *amax, *emin, *emax),
            (Ty::Float, Ty::Int | Ty::RefinedInt { .. } | Ty::RefinedFloat { .. } | Ty::Float) => {
                true
            }
            (
                Ty::RefinedFloat {
                    min: emin,
                    max: emax,
                    max_exclusive: eexcl,
                },
                Ty::RefinedInt {
                    min: amin,
                    max: amax,
                },
            ) => refined_float_subset(
                amin.map(|v| v as f64),
                amax.map(|v| v as f64),
                false,
                *emin,
                *emax,
                *eexcl,
            ),
            (
                Ty::RefinedFloat {
                    min: emin,
                    max: emax,
                    max_exclusive: eexcl,
                },
                Ty::RefinedFloat {
                    min: amin,
                    max: amax,
                    max_exclusive: aexcl,
                },
            ) => refined_float_subset(*amin, *amax, *aexcl, *emin, *emax, *eexcl),
            (Ty::Str, Ty::RefinedStr { .. }) => true,
            (Ty::Str, Ty::Enum { .. }) => true,
            (
                Ty::RefinedStr {
                    min_len: emin,
                    max_len: emax,
                },
                Ty::RefinedStr {
                    min_len: amin,
                    max_len: amax,
                },
            ) => {
                let lo_ok = match (amin, emin) {
                    (_, None) => true,
                    (Some(a), Some(e)) => a >= e,
                    (None, Some(_)) => false,
                };
                let hi_ok = match (amax, emax) {
                    (_, None) => true,
                    (Some(a), Some(e)) => a <= e,
                    (None, Some(_)) => false,
                };
                lo_ok && hi_ok
            }
            (Ty::List(e), Ty::List(a)) => {
                // 要素型の再帰検査は診断位置が同じになるため、構造一致のみで判定する
                e.unraw() == a.unraw() || self.assignable_quiet(e, a)
            }
            (Ty::Tuple(e), Ty::Tuple(a)) => {
                e.len() == a.len()
                    && e.iter()
                        .zip(a.iter())
                        .all(|(x, y)| x.unraw() == y.unraw() || self.assignable_quiet(x, y))
            }
            (Ty::Record(e), Ty::Record(a)) => e.iter().all(|(n, et)| {
                a.iter()
                    .find(|(an, _)| an.eq_ignore_ascii_case(n))
                    .is_some_and(|(_, at)| {
                        et.unraw() == at.unraw() || self.assignable_quiet(et, at)
                    })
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
                    self.diag(
                        "CCP0306",
                        span,
                        format!("{what}: `{s}` is not a valid variant"),
                    );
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
                format!(
                    "{what}: expected an integer, found `{act}` (explicit conversion required)"
                ),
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
                // 色リテラルは文字列として書くため、list<str> への list<color> の要素は互換とする
                // (逆向き str -> color は定数リストの要素検査でのみ許可し、
                //  実行時の str 変数からは color へ変換しない。直接代入も禁止のまま)。
                | (Ty::Str, Ty::Color)
                | (Ty::Any, _)
                | (_, Ty::Any)
        )
    }
}

/// RefinedFloat の否定 (符号反転で境界が入れ替わる。排他下限は型に保持できず包括側へ丸める)。
fn negated_refined_float(ty: &Ty) -> Ty {
    match ty {
        Ty::RefinedFloat { min, max, .. } => Ty::RefinedFloat {
            min: max.map(|v| -v),
            max: min.map(|v| -v),
            max_exclusive: false,
        },
        other => other.clone(),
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

/// 整数リテラル (単項 `-` 含む) ならその値。属性引数の検証用。
/// widget に既定値があるか (サブ入力の欠落を許容するかどうかの判定用)。
fn dyn_kind_has_default(kind: &InputKind) -> bool {
    matches!(kind, InputKind::Widget { spec, .. } if spec.default.is_some())
}

/// 表現できない既定を持つ socketless widget か (必須扱いを免除する)。
fn dyn_kind_socketless_skip(kind: &InputKind) -> bool {
    matches!(kind, InputKind::Widget { spec, .. } if spec.socketless && spec.default.is_none())
}

/// 診断コード (`CCP` + 4桁) か。
fn is_diag_code(s: &str) -> bool {
    s.len() == 7 && s.starts_with("CCP") && s[3..].chars().all(|c| c.is_ascii_digit())
}

fn int_literal_value(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::Int(n) => Some(*n),
        ExprKind::Unary {
            op: UnOp::Neg,
            expr,
        } => match &expr.kind {
            ExprKind::Int(n) => n.checked_neg(),
            _ => None,
        },
        _ => None,
    }
}

fn socket_ty(name: &str) -> Ty {
    // プリミティブ名の出力 (`INT`/`FLOAT`/`STRING`/`BOOLEAN`、例: PrimitiveInt や
    // ComfyMathExpression の出力) は言語のプリミティブ型として扱う。
    // これらはウィジェットへそのまま繋げられ、runtime 値として定数式には入らない。
    match name {
        "*" => Ty::Any,
        "INT" => Ty::Int,
        "FLOAT" => Ty::Float,
        "STRING" => Ty::Str,
        "BOOLEAN" => Ty::Bool,
        other => Ty::Socket(other.to_uppercase()),
    }
}

fn int_bounds(spec: &WidgetSpec) -> (Option<i64>, Option<i64>) {
    let range = spec.range.as_ref();
    (
        range
            .and_then(|r| r.min.as_ref())
            .and_then(schema_const_i64),
        range
            .and_then(|r| r.max.as_ref())
            .and_then(schema_const_i64),
    )
}

fn float_bounds(spec: &WidgetSpec) -> (Option<f64>, Option<f64>) {
    let range = spec.range.as_ref();
    (
        range
            .and_then(|r| r.min.as_ref())
            .and_then(schema_const_f64),
        range
            .and_then(|r| r.max.as_ref())
            .and_then(schema_const_f64),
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

/// 絞り込み float の包含判定 (排他上限を考慮する)。
fn refined_float_subset(
    amin: Option<f64>,
    amax: Option<f64>,
    amax_exclusive: bool,
    smin: Option<f64>,
    smax: Option<f64>,
    smax_exclusive: bool,
) -> bool {
    let lo_ok = match (amin, smin) {
        (_, None) => true,
        (Some(a), Some(s)) => a >= s,
        (None, Some(_)) => false,
    };
    let hi_ok = match (amax, smax) {
        (_, None) => true,
        (Some(a), Some(s)) => {
            if smax_exclusive {
                a < s || (a == s && amax_exclusive)
            } else {
                a <= s
            }
        }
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
        && a.iter().all(|x| {
            b.iter()
                .any(|y| schema_const_to_graph(x) == schema_const_to_graph(y))
        })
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
    matches!(
        ty,
        Ty::Str | Ty::RefinedStr { .. } | Ty::Enum { .. } | Ty::RemoteStr
    )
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
            },
            "ComfyMathExpression": {
                "input": { "required": {
                    "expression": ["STRING", {"default": "a + b"}],
                    "values": ["COMFY_AUTOGROW_V3", {"template": {
                        "input": {"required": {}, "optional": {"value": ["FLOAT,INT,BOOLEAN", {}]}},
                        "names": ["a", "b"], "min": 1
                    }}]
                }},
                "output": ["FLOAT", "INT", "BOOLEAN"],
                "output_name": ["FLOAT", "INT", "BOOL"]
            },
            "Shader": {
                "input": { "required": {
                    "fragment_shader": ["STRING", {"default": "void main(){}", "multiline": true}],
                    "size_mode": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                        {"key": "from_input", "inputs": {"required": {}}},
                        {"key": "custom", "inputs": {"required": {
                            "width": ["INT", {"default": 512, "min": 1, "max": 16384}],
                            "height": ["INT", {"default": 512, "min": 1, "max": 16384}]
                        }}}
                    ]}],
                    "images": ["COMFY_AUTOGROW_V3", {"template": {
                        "input": {"required": {"image": ["IMAGE", {}]}},
                        "prefix": "image", "min": 1, "max": 5
                    }}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            },
            "LoadImage": {
                "input": { "required": {
                    "image": [["test.png", "x.png"], {"image_upload": true}]
                }},
                "output": ["IMAGE", "MASK"],
                "output_name": ["IMAGE", "MASK"]
            },
            "ImageBlur": {
                "input": { "required": {
                    "image": ["COMFY_MATCHTYPE_V3", {"template": {"template_id": "input_type", "allowed_types": "IMAGE,MASK"}}],
                    "blur_radius": ["FLOAT", {"default": 5.0}]
                }},
                "output": ["COMFY_MATCHTYPE_V3"],
                "output_name": ["blurred"],
                "output_matchtypes": ["input_type"]
            },
            "Switchy": {
                "input": {
                    "required": { "switch": ["BOOLEAN", {"default": true}] },
                    "optional": {
                        "on_true": ["COMFY_MATCHTYPE_V3", {"template": {"template_id": "switch", "allowed_types": "*"}}],
                        "on_false": ["COMFY_MATCHTYPE_V3", {"template": {"template_id": "switch", "allowed_types": "*"}}]
                    }
                },
                "output": ["COMFY_MATCHTYPE_V3"],
                "output_name": ["output"],
                "output_matchtypes": ["switch"]
            },
            "LoraLoader": {
                "input": { "required": {
                    "model": ["MODEL", {}],
                    "loras": ["COMFY_DYNAMICGROUP_V3", {"template": {"required": {
                        "lora_name": ["COMBO", {"options": ["a.safetensors"]}],
                        "strength": ["FLOAT", {"default": 1.0, "min": -100.0, "max": 100.0}],
                        "enabled": ["BOOLEAN", {"default": true}]
                    }}, "min": 1, "max": 20}]
                }},
                "output": ["MODEL"],
                "output_name": ["MODEL"]
            },
            "Extender": {
                "input": { "required": {
                    "model": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                        {"key": "a", "inputs": {"required": {
                            "prompt": ["STRING", {"default": ""}],
                            "video": ["VIDEO", {}]
                        }}},
                        {"key": "b", "inputs": {"required": {}}}
                    ]}]
                }},
                "output": ["IMAGE"],
                "output_name": ["IMAGE"]
            }
        }))
    }

    const VALID: &str = r#"use comfy.std as n;

pub graph txt2img(prompt: str, seed: seed = random) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = 20,
        cfg = 8.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    for scale in [1.5, 2.0] {
        let up = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = scale);
        n.SaveImage(
            images = n.VAEDecode(samples = up, vae = ckpt.vae),
            filename_prefix = f"x{scale}",
        );
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "hires");
    image
}
"#;

    fn check(src: &str) -> Vec<Diagnostic> {
        let (file, parse_diags) = comfyc_syntax::parse_source(src);
        assert!(
            parse_diags.is_empty(),
            "test source must parse cleanly: {parse_diags:?}"
        );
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
    fn fn_record_literal_multi_return_is_clean() {
        // fn の複数戻り値: レコード型注釈 + レコードリテラル + フィールドアクセス。
        let src = r#"use comfy.std as n;

pub fn pair(f: DynamicEnum) -> {image: IMAGE, path: str} {
    let r = n.LoadImage(image = f);
    {image: r.image, path: f}
}

pub graph g(p: DynamicEnum = "test.png") -> Image {
    let loaded = pair(f = p);
    n.SaveImage(images = loaded.image, filename_prefix = "x");
    loaded.image
}
"#;
        assert_clean(src);
    }

    #[test]
    fn record_literal_duplicate_field_is_ccp0206() {
        let src = r#"use comfy.std as n;

pub fn pair(f: DynamicEnum) -> {image: IMAGE, image2: IMAGE} {
    let r = n.LoadImage(image = f);
    {image: r.image, IMAGE: r.image}
}

pub graph g(p: DynamicEnum = "test.png") -> Image {
    pair(f = p).image
}
"#;
        assert_has(src, "CCP0206");
    }

    #[test]
    fn record_literal_unknown_field_is_ccp0313() {
        let src = r#"use comfy.std as n;

pub fn pair(f: DynamicEnum) -> {image: IMAGE, path: str} {
    let r = n.LoadImage(image = f);
    {image: r.image, path: f}
}

pub graph g(p: DynamicEnum = "test.png") -> Image {
    pair(f = p).nope
}
"#;
        assert_has(src, "CCP0313");
    }

    #[test]
    fn user_module_import_in_single_file_mode_is_ccp0204() {
        // `comfy.*` でない名前空間はユーザー モジュール (仕様 §11)。
        // 単一ファイル検査 (LSP / Web) では読み込めず、案内付きで落とす。
        // ファイルベースのコンパイル (comfyc-project) では解決済みに書き換わる。
        let src = "use comfy.std as n;\nuse mylib.ops as ops;\npub graph g() -> Image {\n    ops.scale_by(img = n.LoadImage(image = \"test.png\"))\n}\n";
        assert_has(src, "CCP0204");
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
        let src = VALID.replace("latent_image = latent,\n        ", "");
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

    fn dyn_src(body: &str) -> String {
        format!(
            "use comfy.std as n;\npub graph g() -> Image {{\n    let img = n.LoadImage(image = \"x.png\");\n{body}\n    img.image\n}}\n"
        )
    }

    #[test]
    fn dynamiccombo_custom_with_subs_is_clean() {
        // width は明示、height は既定値補完に任せる (CCP0508 にならない)。
        let src = dyn_src(
            "    let out = n.Shader(size_mode = \"custom\", size_mode.width = 640, images = [img.image]);\n    n.SaveImage(images = out);",
        );
        assert_clean(&src);
    }

    #[test]
    fn dynamiccombo_sub_of_other_variant_is_ccp0510() {
        let src = dyn_src(
            "    let out = n.Shader(size_mode = \"from_input\", size_mode.width = 640, images = [img.image]);\n    n.SaveImage(images = out);",
        );
        assert_has(&src, "CCP0510");
    }

    #[test]
    fn dynamiccombo_unknown_sub_is_ccp0304() {
        let src = dyn_src(
            "    let out = n.Shader(size_mode = \"custom\", size_mode.widthh = 640, images = [img.image]);\n    n.SaveImage(images = out);",
        );
        assert_has(&src, "CCP0304");
    }

    #[test]
    fn dynamiccombo_sub_type_mismatch_is_ccp0302() {
        let src = dyn_src(
            "    let out = n.Shader(size_mode = \"custom\", size_mode.width = \"wide\", images = [img.image]);\n    n.SaveImage(images = out);",
        );
        assert_has(&src, "CCP0302");
    }

    #[test]
    fn dynamiccombo_missing_required_socket_sub_is_ccp0508() {
        let src = dyn_src(
            "    let out = n.Extender(model = \"a\", model.prompt = \"hi\");\n    n.SaveImage(images = out);",
        );
        assert_has(&src, "CCP0508");
    }

    #[test]
    fn allow_annotation_suppresses_ccp0508_on_stmt() {
        // 明示的に @allow を付けた場合は警告相当として握り潰し compile 可能にする。
        let src = dyn_src(
            "    @allow(CCP0508)\n    let out = n.Extender(model = \"a\", model.prompt = \"hi\");\n    n.SaveImage(images = out);",
        );
        let diags = check(&src);
        assert!(
            !diags.iter().any(|d| d.code == "CCP0508"),
            "CCP0508 must be suppressed, got {diags:?}"
        );
    }

    #[test]
    fn allow_annotation_on_decl_suppresses_in_body() {
        let src = "use comfy.std as n;\n@allow(CCP0508)\npub graph g() -> Image {\n    let out = n.Extender(model = \"a\");\n    n.SaveImage(images = out);\n    out\n}\n";
        let diags = check(src);
        assert!(
            !diags.iter().any(|d| d.code == "CCP0508"),
            "decl-level @allow must suppress, got {diags:?}"
        );
    }

    #[test]
    fn allow_with_invalid_code_is_ccp0209() {
        let src = dyn_src(
            "    @allow(bogus)\n    let out = n.Extender(model = \"a\");\n    n.SaveImage(images = out);",
        );
        assert_has(&src, "CCP0209");
    }

    #[test]
    fn allow_on_param_is_ccp0209() {
        let src = "use comfy.std as n;\npub graph g(@allow(CCP0508) mode: DynamicEnum) -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    img.image\n}\n";
        assert_has(src, "CCP0209");
    }

    #[test]
    fn matchtype_output_follows_image_input() {
        let src = dyn_src(
            "    let out = n.ImageBlur(image = img.image);\n    n.SaveImage(images = out);",
        );
        assert_clean(&src);
    }

    #[test]
    fn matchtype_output_follows_mask_input() {
        // MASK を入れると出力も MASK になり、IMAGE 宛ては型エラーになる。
        let src = dyn_src(
            "    let out = n.ImageBlur(image = img.mask);\n    n.SaveImage(images = out);",
        );
        assert_has(&src, "CCP0302");
    }

    #[test]
    fn matchtype_input_rejects_unlisted_type() {
        let src = "use comfy.std as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let out = n.ImageBlur(image = ckpt.model);\n    out\n}\n";
        assert_has(src, "CCP0302");
    }

    #[test]
    fn matchtype_switch_output_follows_selected_input() {
        let src = dyn_src(
            "    let out = n.Switchy(switch = true, on_true = img.image);\n    n.SaveImage(images = out);",
        );
        assert_clean(&src);
    }

    #[test]
    fn dynamicgroup_rows_clean_and_defaults_fillable() {
        // strength/enabled は既定値があるため省略可 (emit で補完)。
        let src = "use comfy.std as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras.0.lora_name = \"a.safetensors\", loras.1.lora_name = \"a.safetensors\", loras.1.strength = 0.5);\n    let out = n.VAEDecode(samples = n.EmptyLatentImage(width = 64, height = 64, batch_size = 1), vae = ckpt.vae);\n    n.SaveImage(images = out);\n    out\n}\n";
        assert_clean(src);
    }

    #[test]
    fn dynamicgroup_missing_required_field_is_ccp0511() {
        let src = "use comfy.std as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras.0.strength = 0.5);\n    let out = n.VAEDecode(samples = n.EmptyLatentImage(width = 64, height = 64, batch_size = 1), vae = ckpt.vae);\n    out\n}\n";
        assert_has(src, "CCP0511");
    }

    #[test]
    fn dynamicgroup_no_rows_is_ccp0303() {
        let src = "use comfy.std as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model);\n    m\n}\n";
        // min=1 のため必須扱い (戻り値型の不一致は別途出る可能性があるため CCP0303 の有無だけ見る)
        assert_has(src, "CCP0303");
    }

    #[test]
    fn dynamicgroup_plain_value_is_ccp0511() {
        let src = "use comfy.std as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras = 1);\n    m\n}\n";
        assert_has(src, "CCP0511");
    }

    #[test]
    fn dynamicgroup_bad_index_and_field_are_ccp0304() {
        let src = "use comfy.std as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras.01.lora_name = \"a.safetensors\", loras.0.bogus = 1);\n    m\n}\n";
        assert_has(src, "CCP0304");
    }

    #[test]
    fn dynamicgroup_index_overflow_is_ccp0511() {
        let src = "use comfy.std as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras.20.lora_name = \"a.safetensors\");\n    m\n}\n";
        assert_has(src, "CCP0511");
    }

    #[test]
    fn dynamicgroup_field_type_mismatch_is_ccp0302() {
        let src = "use comfy.std as n;\npub graph g() -> Image {\n    let ckpt = n.CheckpointLoaderSimple(ckpt_name = \"v1-5-pruned-emaonly.safetensors\");\n    let m = n.LoraLoader(model = ckpt.model, loras.0.lora_name = \"a.safetensors\", loras.0.strength = \"x\");\n    m\n}\n";
        assert_has(src, "CCP0302");
    }

    #[test]
    fn dynamiccombo_nonconst_key_with_subs_warns_ccp0509() {
        let src = "use comfy.std as n;\npub graph g(mode: DynamicEnum) -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    let out = n.Shader(size_mode = mode, size_mode.width = 640, images = [img.image]);\n    n.SaveImage(images = out);\n    out\n}\n";
        assert_has(src, "CCP0509");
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
            "let latent = n.NoSuchNode(width = 512, height = 512, batch_size = 1);\n    let latent = n.EmptyLatentImage",
        );
        assert_has(&src, "CCP0202");
    }

    #[test]
    fn return_mismatch_is_ccp0310() {
        let src = VALID.replace("-> Image", "-> LATENT");
        assert_has(&src, "CCP0310");
    }

    #[test]
    fn bool_param_if_with_default_is_toggle_not_ccp0314() {
        // 既定値つき bool param の `if` はトグルとして許可される。
        // ただし枝内の新規束縛はバリアントによって存在しないため漏れない
        // (この例では枝の後の `latent` 参照が CCP0201 になる)。
        let src = r#"use comfy.std as n;

pub graph g(flag: bool = true) -> Image {
    if flag {
        let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        let diags = check(src);
        assert!(
            !diags.iter().any(|d| d.code == "CCP0314"),
            "toggle if must not be CCP0314: {diags:?}"
        );
        assert_has(src, "CCP0201");
    }

    #[test]
    fn bool_param_toggle_if_clean_when_rebinding_outer_name() {
        // 外側の名前の再束縛は従来通り可視 (典型的なトグル分岐の形)。
        let src = r#"use comfy.std as n;

pub graph g(flag: bool = true) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    if flag {
        let latent = n.EmptyLatentImage(width = 768, height = 768, batch_size = 1);
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        assert_clean(src);
    }

    #[test]
    fn bool_param_if_without_default_is_ccp0314_with_guidance() {
        let src = r#"use comfy.std as n;

pub graph g(flag: bool) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    if flag {
        let latent = n.EmptyLatentImage(width = 768, height = 768, batch_size = 1);
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        let diags = check(src);
        assert!(
            diags
                .iter()
                .any(|d| d.code == "CCP0314" && d.message.contains("needs a default value")),
            "missing-default toggle must guide to a default: {diags:?}"
        );
    }

    #[test]
    fn nonconst_if_condition_is_ccp0314() {
        // bool param 以外の非定数条件 (文字列 param) は従来通り CCP0314。
        let src = r#"use comfy.std as n;

pub graph g(prompt: str) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    if prompt {
        let latent = n.EmptyLatentImage(width = 768, height = 768, batch_size = 1);
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        assert_has(src, "CCP0314");
    }

    #[test]
    fn const_if_branch_definitions_are_visible() {
        let src = r#"use comfy.std as n;

pub graph g() -> Image {
    if 1 < 2 {
        let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    }
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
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
    fn runtime_neg_is_allowed_but_not_is_ccp0314() {
        // 単項 `-` は数値の実行時オペランド可 (math ノードへ低下)。
        let src = r#"use comfy.std as n;

pub graph g(width: int = 512) -> Image {
    let latent = n.EmptyLatentImage(width = -width, height = 512, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        assert_clean(src);
        // `!` はコンパイル時定数のみ。
        let src_not = r#"use comfy.std as n;

pub graph g(flag: bool = true) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    if !flag {
        let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        assert_has(src_not, "CCP0314");
    }

    #[test]
    fn const_arithmetic_folds_and_range_is_checked_on_result() {
        // 折り込み後の値で widget レンジ検査をする (20000 > steps.max=10000)。
        let src = VALID.replace("steps = 20", "steps = 10000 * 2");
        assert_has(&src, "CCP0307");
        // 範囲内の定数式は素通りする。
        let src = VALID.replace("steps = 20", "steps = 10 * 2");
        assert_clean(&src);
        // let 束縛した定数も被演算子にできる。
        let src = VALID.replace(
            "let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)",
            "let base = 256;\n    let latent = n.EmptyLatentImage(width = base * 2 + 512 / 2, height = (512 + 256) * 2 - 512, batch_size = 1)",
        );
        assert_clean(&src);
    }

    #[test]
    fn runtime_param_operand_arithmetic_is_allowed() {
        // graph 引数は実行時値として四則演算できる (math ノードへ低下)。
        let src = VALID
            .replace("for scale in [1.5, 2.0]", "for scale in [1.5, 2.0]")
            .replace("width = 512, height = 512", "width = 512 * w, height = 512")
            .replace(
                "pub graph txt2img(prompt: str, seed: seed = random)",
                "pub graph txt2img(prompt: str, w: int = 1, seed: seed = random)",
            );
        assert_clean(&src);
    }

    #[test]
    fn runtime_arithmetic_in_const_contexts_is_ccp0314() {
        // コンパイル時文脈 (for 反復回数・範囲・if 条件・f-string 補間) では
        // 実行時演算の結果は使えない。
        let for_src = r#"use comfy.std as n;

pub graph g(width: int = 512) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = width * 2, height = 512, batch_size = 1);
    for i in 0 .. (width * 2) {
        n.SaveImage(images = n.VAEDecode(samples = latent, vae = ckpt.vae), filename_prefix = "x");
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        assert_has(for_src, "CCP0314");
        let if_src = r#"use comfy.std as n;

pub graph g(width: int = 512) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    if width * 2 > 0 {
        let extra = n.VAEDecode(samples = latent, vae = ckpt.vae);
    }
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        assert_has(if_src, "CCP0314");
        // f-string 補間も定数必須。
        assert_has(
            &VALID
                .replace("text = prompt", "text = f\"w{width * 2}\"")
                .replace(
                    "pub graph txt2img(prompt: str, seed: seed = random)",
                    "pub graph txt2img(prompt: str, width: int = 512, seed: seed = random)",
                ),
            "CCP0314",
        );
        // 実行時比較も定数専用 (if 条件に限らず比較式自体が CCP0314)。
        assert_has(
            &if_src.replace("if width * 2 > 0", "if width > 0"),
            "CCP0314",
        );
        // 定数 0 での実行時除算は CCP0316 (常に失敗する)。
        assert_has(
            &VALID
                .replace("width = 512, height = 512", "width = w / 0, height = 512")
                .replace(
                    "pub graph txt2img(prompt: str, seed: seed = random)",
                    "pub graph txt2img(prompt: str, w: int = 1, seed: seed = random)",
                ),
            "CCP0316",
        );
    }

    #[test]
    fn const_arithmetic_div_zero_overflow_nonfinite_are_ccp0316() {
        assert_has(&VALID.replace("width = 512", "width = 512 / 0"), "CCP0316");
        assert_has(&VALID.replace("width = 512", "width = 512 % 0"), "CCP0316");
        assert_has(&VALID.replace("cfg = 8.0", "cfg = 1.0 / 0.0"), "CCP0316");
        assert_has(
            &VALID.replace("width = 512", "width = 9999999999 * 9999999999"),
            "CCP0316",
        );
        assert_has(&VALID.replace("cfg = 8.0", "cfg = 1e308 * 10.0"), "CCP0316");
        // 単項の -i64::MIN もオーバーフロー。
        assert_has(
            &VALID.replace("width = 512", "width = -(-9223372036854775807 - 1)"),
            "CCP0316",
        );
    }

    #[test]
    fn fn_const_arithmetic_propagates_to_callers() {
        let src = r#"use comfy.std as n;

fn doubled(x: int) -> int {
    x * 2
}

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = "cat", clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = doubled(x = 512), height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = 43,
        steps = 20,
        cfg = 8.0,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        assert_clean(src);
        // 伝播した定数で widget レンジ検査も効く (40000 > steps.max=10000)。
        assert_has(
            &src.replace("steps = 20", "steps = doubled(x = 20000)"),
            "CCP0307",
        );
        // 本体内で定数に当たった式をさらに定数文脈 (f-string) で使う例。
        assert_clean(&src.replace(
            "filename_prefix = \"x\"",
            "filename_prefix = f\"w{doubled(x = 256)}\"",
        ));
    }

    #[test]
    fn fn_arithmetic_with_runtime_arg_is_allowed() {
        let src = r#"use comfy.std as n;

fn doubled(x: int) -> int {
    x * 2
}

pub graph g(width: int = 512) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = doubled(x = width), height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        // 実行時引数でも `x * 2` は math ノード化されるためエラーにならない。
        assert_clean(src);
    }

    #[test]
    fn prim_socket_outputs_link_to_widgets_and_runtime_arith() {
        // ComfyMathExpression の INT 出力は int ウィジェットへ繋げられる (実行時値)。
        let src = r#"use comfy.std as n;

pub graph g(width: int = 512) -> Image {
    let wide = n.ComfyMathExpression(expression = "a * 2", values = [width]);
    let latent = n.EmptyLatentImage(width = wide.int, height = 512, batch_size = 1);
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        assert_clean(src);
        // 実行時値同士の四則演算もできる (math ノード化される)。
        assert_clean(&src.replace("width = wide.int", "width = wide.int * 2"));
    }

    #[test]
    fn range_bound_arithmetic_without_parens_is_clean() {
        // `1..2 * 2` は `1..(2 * 2)` と解釈される (範囲が最弱に結合)。
        // (下限 1: `scale_by` のレンジ 0.01..=8.0 に収めるため)
        let src = VALID.replace("for scale in [1.5, 2.0]", "for scale in 1..2 * 2");
        assert_clean(&src);
    }

    const MATH_GRAPH: &str = r#"use comfy.std as n;
use comfy.math as math;

pub graph g(width: int = 512, seed: seed = random) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = "cat", clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = math.add(a = width, b = 768), height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = math.div(a = 40, b = 2),
        cfg = math.add(a = 7.5, b = 0.5),
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;

    #[test]
    fn math_library_runtime_and_const_operands_are_clean() {
        // 実行時引数 (width) と定数 (40/2, 7.5+0.5) の混在で診断なし。
        assert_clean(MATH_GRAPH);
        // 定数折り込み後の値でレンジ検査が効く (20000 * 2 > steps.max=10000)。
        assert_has(
            &MATH_GRAPH.replace("math.div(a = 40, b = 2)", "math.mul(a = 20000, b = 2)"),
            "CCP0307",
        );
    }

    #[test]
    fn math_library_errors() {
        // 未知の関数
        assert_has(
            &MATH_GRAPH.replace(
                "math.add(a = width, b = 768)",
                "math.pow(a = width, b = 768)",
            ),
            "CCP0202",
        );
        // 引数不足
        assert_has(
            &MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.add(a = width)"),
            "CCP0303",
        );
        // 未知の引数名
        assert_has(
            &MATH_GRAPH.replace(
                "math.add(a = width, b = 768)",
                "math.add(a = width, c = 768)",
            ),
            "CCP0304",
        );
        // 非数値オペランド
        assert_has(
            &MATH_GRAPH.replace(
                "math.add(a = width, b = 768)",
                "math.add(a = \"w\", b = 768)",
            ),
            "CCP0301",
        );
        // seed は数値オペランドにできない
        assert_has(
            &MATH_GRAPH.replace(
                "math.add(a = width, b = 768)",
                "math.add(a = seed, b = 768)",
            ),
            "CCP0301",
        );
        // 定数 0 除算は CCP0316
        assert_has(
            &MATH_GRAPH.replace("math.div(a = 40, b = 2)", "math.div(a = 40, b = 0)"),
            "CCP0316",
        );
    }

    #[test]
    fn math_positional_arguments_are_allowed() {
        // math 関数は位置引数可 (キーワードとの混在も可)。
        assert_clean(&MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.add(width, 768)"));
        assert_clean(&MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.mul(256, b = 4)"));
        // 余分な位置引数は CCP0106。
        assert_has(
            &MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.add(width, 768, 1)"),
            "CCP0106",
        );
        // 位置引数と同名キーワードの重複は CCP0305。
        assert_has(
            &MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.add(width, a = 768)"),
            "CCP0305",
        );
        // neg の位置引数も可 (単項演算子 `-width` ではなくライブラリ関数を使う)。
        assert_clean(&MATH_GRAPH.replace("math.add(a = width, b = 768)", "math.neg(width)"));
    }

    #[test]
    fn node_and_user_positional_arguments_are_ccp0106() {
        // ノード呼び出しの位置引数は従来通り禁止。
        assert_has(&VALID.replace("steps = 20", "20"), "CCP0106");
        // ユーザー fn 呼び出しも禁止。
        let src = r#"use comfy.std as n;

fn doubled(x: int) -> int {
    x * 2
}

pub graph g() -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let latent = n.EmptyLatentImage(width = doubled(512), height = 512, batch_size = 1);
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;
        assert_has(src, "CCP0106");
        // fixed(n) の位置引数は従来の組み込みとして許される。
        assert_clean(&VALID.replace("seed: seed = random", "seed: seed = fixed(42)"));
    }

    #[test]
    fn math_inside_fn_propagates_const_to_callers() {
        let src = MATH_GRAPH.replace(
            "let latent = n.EmptyLatentImage(width = math.add(a = width, b = 768), height = 512, batch_size = 1)",
            "let latent = n.EmptyLatentImage(width = doubled(x = 256), height = 512, batch_size = 1)",
        );
        let src = format!(
            "use comfy.std as n;\nuse comfy.math as math;\nfn doubled(x: int) -> int {{\n    math.mul(a = x, b = 2)\n}}\n{}",
            src.splitn(3, '\n').nth(2).unwrap_or("")
        );
        assert_clean(&src);
        // 伝播した定数で widget レンジ検査が効く。
        assert_has(
            &src.replace(
                "steps = math.div(a = 40, b = 2)",
                "steps = doubled(x = 20000)",
            ),
            "CCP0307",
        );
    }

    const DYNAMIC_ENUM_GRAPH: &str = r#"use comfy.std as n;

pub graph g(
    ckpt: DynamicEnum = "not-in-list.safetensors",
    sampler: DynamicEnum = "bogus_sampler",
    prompt: str = "cat",
    seed: seed = random,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = ckpt);
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = "blurry", clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = 20,
        cfg = 8.0,
        sampler_name = sampler,
        scheduler = "normal",
        denoise = 1.0,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "x");
    image
}
"#;

    #[test]
    fn dynamic_enum_param_bypasses_candidate_checks() {
        // 候補に無い値でも DynamicEnum なら enum widget へ接続できる。
        assert_clean(DYNAMIC_ENUM_GRAPH);
        // 通常の str パラメータでは CCP0302 になる (対照)。
        assert_has(
            &DYNAMIC_ENUM_GRAPH.replace("ckpt: DynamicEnum", "ckpt: str"),
            "CCP0302",
        );
        // DynamicEnum を数値 widget へ渡すと依然として型不一致。
        assert_has(
            &DYNAMIC_ENUM_GRAPH
                .replace("width = 512, height = 512", "width = sampler, height = 512"),
            "CCP0302",
        );
        // DynamicEnum は STRING widget へも普通の文字列として渡せる。
        assert_clean(&DYNAMIC_ENUM_GRAPH.replace("text = prompt", "text = sampler"));
    }

    #[test]
    fn unchecked_bypasses_widget_range() {
        let mk = |ty: &str| {
            VALID.replace(
                "let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)",
                &format!(
                    "let steps: {ty} = 0;\n    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1)"
                ),
            )
            .replace("steps = 20", "steps = steps")
        };
        // Unchecked<int> で範囲外リテラルが通る。
        assert_clean(&mk("Unchecked<int>"));
        // 旧名 Raw<int> は CCP0318 (未知の型コンストラクタ)。
        assert_has(&mk("Raw<int>"), "CCP0318");
        // 注釈なしでは CCP0307 (widget min=1)。
        assert_has(&VALID.replace("steps = 20", "steps = 0"), "CCP0307");
    }

    const WIDGET_SIG: &str = "pub graph txt2img(prompt: str, seed: seed = random) -> Image {";

    #[test]
    fn ui_hints_and_color_type_are_plain_values() {
        // `@ui(slider)` は範囲付き int の宣言型のままで使える (型は提示情報を含まない)。
        let src = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, @ui(slider) steps_w: int<1..=50> = 20, @ui(number) cfg_w: float = 8.0) -> Image {",
            )
            .replace("steps = 20", "steps = steps_w")
            .replace("cfg = 8.0", "cfg = cfg_w");
        assert_clean(&src);
        // `@ui(file, media = "image")` の DynamicEnum は enum widget へ接続できる。
        let src = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, @ui(file, media = \"image\") img_w: DynamicEnum = \"photo.png\") -> Image {",
            )
            .replace(
                "ckpt_name = \"v1-5-pruned-emaonly.safetensors\"",
                "ckpt_name = img_w",
            );
        assert_clean(&src);
        // color / list<color> / bool の正しい宣言・既定値は通る。
        let src = VALID.replace(
            WIDGET_SIG,
            "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#ff0000\", @ui(color_chart) pal: list<color> = [\"#ff0000\", \"rgb(0, 0, 255)\"], flag: bool = true) -> Image {",
        );
        assert_clean(&src);
        // 色値は `.to_str(fmt = ...)` で文字列化してから渡す (直接渡しは型不一致)。
        let src = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#ff0000\") -> Image {",
            )
            .replace("text = prompt", "text = tint.to_str(fmt = \"0x\")");
        assert_clean(&src);
        let direct = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#ff0000\") -> Image {",
            )
            .replace("text = prompt", "text = tint");
        assert_has(&direct, "CCP0302");
        // 未知の形式名は CCP0317。
        let bad_fmt = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#ff0000\") -> Image {",
            )
            .replace("text = prompt", "text = tint.to_str(fmt = \"banana\")");
        assert_has(&bad_fmt, "CCP0317");
        // `@ui(select)` / `@ui(text)` / `@ui(color)` / `@ui(file_list)` の肯定形。
        let src = VALID.replace(
            WIDGET_SIG,
            "pub graph txt2img(prompt: str, seed: seed = random, @ui(select) sel: DynamicEnum = \"euler\", @ui(text) note: str = \"hi\", @ui(color) tint2: color = \"#00ff00\", @ui(file_list, media = \"image\") imgs: list<DynamicEnum> = [\"a.png\"]) -> Image {",
        );
        assert_clean(&src);
        // `.to_int(fmt = ...)` は int として INT widget へ接続できる。
        let src = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#2266ff\") -> Image {",
            )
            .replace("seed = seed", "seed = tint.to_int(fmt = \"rgba32\")");
        assert_clean(&src);
        // 定数色の `.to_int()` は定数へ折り込まれる (既定値 rgb24、0x28 = 40)。
        assert_clean(
            &VALID
                .replace("let pos =", "let c: color = \"#000028\";\n    let pos =")
                .replace("steps = 20", "steps = c.to_int()"),
        );
        // 未知の整数形式は CCP0317、位置引数は CCP0106、重複 fmt は CCP0305。
        let bad_int_fmt = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#2266ff\") -> Image {",
            )
            .replace("seed = seed", "seed = tint.to_int(fmt = \"banana\")");
        assert_has(&bad_int_fmt, "CCP0317");
        let pos_int = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#2266ff\") -> Image {",
            )
            .replace("seed = seed", "seed = tint.to_int(\"rgb24\")");
        assert_has(&pos_int, "CCP0106");
        let dup_int = VALID
            .replace(
                WIDGET_SIG,
                "pub graph txt2img(prompt: str, seed: seed = random, tint: color = \"#2266ff\") -> Image {",
            )
            .replace("seed = seed", "seed = tint.to_int(fmt = \"rgb24\", fmt = \"rgba32\")");
        assert_has(&dup_int, "CCP0305");
    }

    #[test]
    fn ui_hint_mismatches_are_ccp0317() {
        let with_param = |decl: &str| {
            VALID.replace(
                WIDGET_SIG,
                &format!("pub graph txt2img(prompt: str, seed: seed = random, {decl}) -> Image {{"),
            )
        };
        // ヒント種別と宣言型の不一致
        assert_has(&with_param("@ui(checkbox) bad: str = \"x\""), "CCP0317");
        assert_has(&with_param("@ui(toggle) bad: str = \"x\""), "CCP0317");
        // `@ui(toggle)` の肯定形 (bool のスイッチ表示)。
        assert_clean(&with_param("@ui(toggle) tg: bool = true"));
        assert_has(&with_param("@ui(slider) bad: str = \"x\""), "CCP0317");
        // slider には範囲が要る
        assert_has(&with_param("@ui(slider) lv: float = 0.5"), "CCP0317");
        // 未知の種別
        assert_has(&with_param("@ui(bogus) lv: bool = true"), "CCP0317");
        // 色でない既定値
        assert_has(&with_param("tint: color = \"banana\""), "CCP0317");
        assert_has(
            &with_param("pal: list<color> = [\"#ff0000\", \"banana\"]"),
            "CCP0317",
        );
        // 拡張子が媒体と合わない既定値
        assert_has(
            &with_param("@ui(file, media = \"image\") img_w: DynamicEnum = \"song.mp3\""),
            "CCP0317",
        );
        assert_has(
            &with_param("@ui(file, media = \"audio\") snd_w: DynamicEnum = \"pic.png\""),
            "CCP0317",
        );
        // `.get()` は存在しない (CCP0313)
        assert_has(
            &VALID.replace("steps = 20", "steps = prompt.get()"),
            "CCP0313",
        );
        // `@ui(text)` は DynamicEnum を受けない (select との区別)
        assert_has(
            &with_param("@ui(text) sel: DynamicEnum = \"euler\""),
            "CCP0317",
        );
        // `let` 注釈の list<color> でも色でない要素は CCP0317
        assert_has(
            &VALID.replace(
                "let pos =",
                "let pal2: list<color> = [\"banana\"];\n    let pos =",
            ),
            "CCP0317",
        );
    }

    #[test]
    fn v2_registry_and_call_diagnostics() {
        // 未知の属性は CCP0209
        assert_has(
            &VALID.replace("let pos =", "@bogus\n    let pos ="),
            "CCP0209",
        );
        // `@bypass` に `if` が無い形は CCP0209
        assert_has(
            &VALID.replace("let pos =", "@bypass\n    let pos ="),
            "CCP0209",
        );
        // `@limit` は宣言ではなく `for` 文に付く (宣言形は CCP0209)
        assert_has(
            &VALID.replace("let pos =", "@limit(unroll = 4)\n    let pos ="),
            "CCP0209",
        );
        // `@limit(unroll = 1)` の `for` は 2 要素で CCP0404
        assert_has(
            &VALID.replace(
                "for scale in [1.5, 2.0] {",
                "@limit(unroll = 1)\n    for scale in [1.5, 2.0] {",
            ),
            "CCP0404",
        );
        // 裸のノード呼び出しは CCP0203 (修飾必須)
        assert_has(
            &VALID.replace("n.CheckpointLoaderSimple", "CheckpointLoaderSimple"),
            "CCP0203",
        );
        // 平たい int パラメータから絞り込み型注釈への代入は弾く (CCP0301)
        assert_has(
            &VALID
                .replace(
                    "pub graph txt2img(prompt: str, seed: seed = random)",
                    "pub graph txt2img(prompt: str, seed: seed = random, nsteps: int = 20)",
                )
                .replace(
                    "let latent = n.KSampler(",
                    "let bounded: int<1..=50> = nsteps;\n    let latent = n.KSampler(",
                )
                .replace("steps = 20", "steps = bounded"),
            "CCP0301",
        );
        // ただし平たい int パラメータを直接 widget 入力へ渡すのは従来通り可
        let direct = VALID.replace(
            "pub graph txt2img(prompt: str, seed: seed = random)",
            "pub graph txt2img(prompt: str, seed: seed = random, nsteps: int = 20)",
        );
        let direct = direct.replace("steps = 20", "steps = nsteps");
        assert_clean(&direct);
        // f-string のリテラル波括弧 `\u{7b}` が補間と誤認されない
        assert_clean(&VALID.replace("f\"x{scale}\"", "f\"x\\u{7b}scale\\u{7d}\""));
        // Unit の束縛は CCP0311
        assert_has(
            &VALID.replace(
                "let pos =",
                "let u = n.SaveImage(images = latent, filename_prefix = \"z\");\n    let pos =",
            ),
            "CCP0311",
        );
    }
}

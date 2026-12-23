//! 宣言・文・式の型検査と定数評価。
//!
//! 方針 (01 §3 / §5):
//! - すべての式は「型 + 定数値 (あれば)」のペアで伝播する
//! - ノード呼び出しはスキーマ (required/optional) と照合する
//! - widget への定数はレンジ・列挙値も検査する (CCP0306 / CCP0307)
//! - `seed` 型は INT widget への代入を許可する
//! - `if` (文・式とも) はコンパイル時定数条件のみ。すべてのブロックは
//!   字句スコープであり、`let` は枝の外に漏れず外側の束縛も更新しない
//!   (条件に応じた値は `if` 式で受け渡す。仕様 language §4)
//! - `for` は定数リストを要素ごとに本体検査する (上限 256、CCP0404)

use std::collections::{HashMap, HashSet};

use comfyc_graph::{
    eval_binary_const, eval_math_const, eval_string_const, eval_unary_const,
    format_color_int_value, format_color_value, math_builtin, string_builtin, string_mode_options,
    string_param_default, string_param_is_list, valid_widget_plugin_id, ConstEvalError, ConstValue,
    StringRet, COLOR_FORMATS, COLOR_INT_FORMATS, MATH_BUILTINS, MATH_LIBRARY_NAMESPACE,
    STRING_BUILTINS, STRING_LIBRARY_NAMESPACE,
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
        color_params: HashSet::new(),
        color_formats: HashMap::new(),
        color_aliases: HashMap::new(),
        allow_stack: Vec::new(),
        consts: Vec::new(),
    };

    // use エイリアス収集
    for item in &file.items {
        if let Item::Use(u) = item {
            checker.check_attrs(&u.attrs, "use");
            // `comfy.*` は予約された組込み名前空間 (nodes のみ)。
            // typo (`comfy.nonexistent_nodes`) を黙って通さない。
            // 裸の予約名 (`math` / `string`) も組み込み名前空間で、
            // ユーザー モジュール名には使えない。
            if u.path.len() >= 2 && u.path[0] == "comfy" {
                let known = &["comfy.nodes"];
                let joined = u.path.join(".");
                if !known.contains(&joined.as_str()) {
                    checker.diag(
                        "CCP0203",
                        u.alias_span.unwrap_or(u.span),
                        format!(
                            "unknown builtin namespace `{joined}`{} (available: comfy.nodes)",
                            suggestion_suffix(&joined, known)
                        ),
                    );
                }
            } else if u.path.len() >= 2
                && (u.path[0] == MATH_LIBRARY_NAMESPACE || u.path[0] == STRING_LIBRARY_NAMESPACE)
            {
                let joined = u.path.join(".");
                let bare = [u.path[0].as_str()];
                checker.diag(
                    "CCP0203",
                    u.alias_span.unwrap_or(u.span),
                    format!(
                        "unknown builtin namespace `{joined}`{} (available: {}, {})",
                        suggestion_suffix(&joined, &bare),
                        MATH_LIBRARY_NAMESPACE,
                        STRING_LIBRARY_NAMESPACE
                    ),
                );
            }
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

    // `const` 宣言を宣言順に評価する (後続の const と宣言本体から参照できる)。
    // 初期化式はコンパイル時定数でなければならない (CCP0314)。
    for item in &file.items {
        if let Item::Const(c) = item {
            checker.current_decl = c.name.clone();
            checker.check_attrs(&c.attrs, "const");
            let dup = checker.consts.iter().any(|(n, _)| n == &c.name)
                || checker.sigs.contains_key(&c.name)
                || checker.aliases.contains_key(&c.name);
            if dup {
                checker.diag(
                    "CCP0206",
                    c.name_span,
                    format!("duplicate definition of `{}`", c.name),
                );
                continue;
            }
            let mut env = Env::new();
            for (n, t) in &checker.consts {
                env.bind_current(n, t.clone(), c.name_span, "constant", false, false);
            }
            checker.allow_stack.push(Checker::allow_codes(&c.attrs));
            let typed = checker.check_expr(&c.value, &mut env);
            checker.allow_stack.pop();
            if typed.konst.is_none() && !matches!(typed.ty.unraw(), Ty::Unknown) {
                checker.diag(
                    "CCP0314",
                    c.value.span,
                    format!(
                        "const `{}` must be initialized with a compile-time constant",
                        c.name
                    ),
                );
            }
            if let Some(t) = &c.ty {
                checker.validate_type_expr(t);
            }
            let declared = c.ty.as_ref().map(ty_from_type_expr);
            if let Some(dt) = &declared {
                checker.check_assignable(
                    dt,
                    &typed,
                    c.value.span,
                    "CCP0301",
                    &format!("constant `{}`", c.name),
                );
            }
            let eff_ty = declared.unwrap_or_else(|| typed.ty.clone());
            checker.consts.push((
                c.name.clone(),
                Typed {
                    ty: eff_ty,
                    konst: typed.konst.clone(),
                },
            ));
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

/// `comfy.nodes.<Class>` の完全修飾 callee から `<Class>` を取り出す (issue #12)。
fn builtin_node_class_of(callee: &Expr) -> Option<&str> {
    let ExprKind::Field {
        base, name: class, ..
    } = &callee.kind
    else {
        return None;
    };
    let ExprKind::Field {
        base: root,
        name: segment,
        ..
    } = &base.kind
    else {
        return None;
    };
    let ExprKind::Ident(root_name) = &root.kind else {
        return None;
    };
    (root_name == "comfy" && segment == "nodes").then_some(class.as_str())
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
        ExprKind::Index { base, index } => {
            collect_calls_expr(base, out);
            collect_calls_expr(index, out);
        }
        ExprKind::List(items) | ExprKind::Tuple(items) => {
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
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => {
            collect_calls_expr(cond, out);
            collect_calls_block(then_block, out);
            collect_calls_block(else_block, out);
        }
        _ => {}
    }
}

fn collect_calls_block(b: &Block, out: &mut Vec<CallRef>) {
    for s in &b.stmts {
        match &s.kind {
            StmtKind::Let { value, .. } => collect_calls_expr(value, out),
            StmtKind::Assign { value, .. } => collect_calls_expr(value, out),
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
        StmtKind::Assign { value, .. } => expr_has_output(value, decls, schema, visited),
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
        ExprKind::Index { base, index } => {
            expr_has_output(base, decls, schema, visited)
                || expr_has_output(index, decls, schema, visited)
        }
        ExprKind::List(items) | ExprKind::Tuple(items) => items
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
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => match &cond.kind {
            ExprKind::Bool(true) => block_has_output(then_block, decls, schema, visited),
            ExprKind::Bool(false) => block_has_output(else_block, decls, schema, visited),
            _ => {
                expr_has_output(cond, decls, schema, visited)
                    || block_has_output(then_block, decls, schema, visited)
                    || block_has_output(else_block, decls, schema, visited)
            }
        },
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

/// `if` 条件の分類 (文・式共通)。
#[derive(Debug, Clone, Copy, PartialEq)]
enum IfCond {
    /// コンパイル時定数条件 (値で枝が確定する)。
    Const(bool),
    /// 既定値つき bool param の論理式 (recipe トグル。バリアントごとに枝が変わる)。
    Toggle,
    /// 実行時条件 (`fn` テンプレートや診断済みの定数でない式)。
    Runtime,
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
    /// autogrow 展開が可能か (リテラル / 呼び出し / 定数リスト)。
    expandable: bool,
}

/// autogrow 入力へ渡せる値か。低下層は list リテラル (実行時要素可) と
/// 定数リストのみを展開できるため、型検査でも同じ境界で診断する
/// (実行時 `list<T>` パラメータ等は長さがコンパイル時に決まらない)。
fn autogrow_expandable(expr: &Expr, typed: &Typed) -> bool {
    typed.konst.is_some() || matches!(expr.kind, ExprKind::List(_) | ExprKind::Call { .. })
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

/// 1 つの束縛 (未使用警告 CCP0403 用の使用追跡つき)。
struct Binding {
    name: String,
    typed: Typed,
    span: Span,
    /// メッセージ用分類 ("graph parameter" / "parameter" / "variable")。
    what: &'static str,
    /// 未使用警告の対象か (`for` 変数は対象外)。
    report: bool,
    used: bool,
    /// `let mut` 束縛か (代入文の対象になれる)。
    mutable: bool,
}

/// スコープ付き環境 (字句スコープ。仕様 language §4)。
/// `let` は常に現在のブロックに束縛する: 外側の同名束縛はシャドーイングされ、
/// ブロックを抜けると消える (外側を変更したり外に漏れたりはしない)。
/// 条件に応じた値の差し替えは `if` 式で書く。
struct Env {
    scopes: Vec<HashMap<String, Binding>>,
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

    /// スコープを捨て、消える束縛を返す (未使用判定用)。
    fn pop_scope(&mut self) -> Vec<Binding> {
        self.scopes
            .pop()
            .map(|s| s.into_values().collect())
            .unwrap_or_default()
    }

    /// 残りすべてのスコープを捨てる (宣言終了時の未使用判定用)。
    fn finish(&mut self) -> Vec<Binding> {
        let mut out = Vec::new();
        while let Some(scope) = self.scopes.pop() {
            out.extend(scope.into_values());
        }
        out
    }

    fn lookup(&mut self, name: &str) -> Option<Typed> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(b) = scope.get_mut(name) {
                b.used = true;
                return Some(b.typed.clone());
            }
        }
        None
    }

    /// 現在可視の束縛名一覧 (「did you mean」候補用)。
    fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for scope in self.scopes.iter().rev() {
            for name in scope.keys() {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
        }
        out
    }

    /// 現在のブロックに束縛する (外側の同名はシャドーイングされるだけで
    /// 更新されない)。同一ブロック内の再束縛はそのブロックの束縛を置き換える。
    /// 置き換わった旧束縛を返す (未使用でも呼び出し側で警告は出さない)。
    fn bind(
        &mut self,
        name: &str,
        value: Typed,
        span: Span,
        what: &'static str,
        report: bool,
        mutable: bool,
    ) -> Option<Binding> {
        self.bind_current(name, value, span, what, report, mutable)
    }

    /// 現在のスコープに束縛する。置き換わった旧束縛を返す。
    fn bind_current(
        &mut self,
        name: &str,
        value: Typed,
        span: Span,
        what: &'static str,
        report: bool,
        mutable: bool,
    ) -> Option<Binding> {
        let scope = self.scopes.last_mut()?;
        scope.insert(
            name.to_owned(),
            Binding {
                name: name.to_owned(),
                typed: value,
                span,
                what,
                report,
                used: false,
                mutable,
            },
        )
    }

    /// 可視の束縛を参照する (使用として数えない)。代入検査用。
    fn peek(&self, name: &str) -> Option<(Ty, bool)> {
        for scope in self.scopes.iter().rev() {
            if let Some(b) = scope.get(name) {
                return Some((b.typed.ty.clone(), b.mutable));
            }
        }
        None
    }

    /// `let mut` 束縛へ代入する (最も近い可視束縛を更新する)。
    /// 宣言位置や使用済みフラグは保持する。見つからなければ false。
    fn assign(&mut self, name: &str, value: Typed) -> bool {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(b) = scope.get_mut(name) {
                b.typed = value;
                return true;
            }
        }
        false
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
    /// 現在の `graph` 宣言の `color` param 名 (形式競合の型検査用)。
    color_params: HashSet<String>,
    /// color param 名 → 確定した出力形式 (`.to_str` / `int:` 付き `.to_int`)。
    /// 同一 param への異なる形式の使用は CCP0317 (低下層と一致させる)。
    color_formats: HashMap<String, String>,
    /// color param への `let` エイリアス (名前 → param 名)。
    color_aliases: HashMap<String, String>,
    /// `@allow(...)` 抑制スタック (外側ほど下位)。診断コードの集合の列。
    /// 宣言・文の範囲で push/pop する (仕様 language §8)。
    allow_stack: Vec<Vec<String>>,
    /// ファイルスコープの `const` 宣言 (宣言順)。各宣言の環境の基底に束縛され、
    /// パラメータ・ローカル `let` でシャドーイングできる (仕様 language §4)。
    consts: Vec<(String, Typed)>,
}

const UNROLL_LIMIT: usize = 256;

/// ブロック (入れ子になった式の枝を含む) で代入される名前を集める。
/// 純粋評価で `let mut` への代入だけを外側環境へ伝播するために使う。
fn assigned_names_block(block: &Block, out: &mut HashSet<String>) {
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Assign { name, value, .. } => {
                out.insert(name.clone());
                assigned_names_expr(value, out);
            }
            StmtKind::Let { value, .. } => assigned_names_expr(value, out),
            StmtKind::Expr(e) => assigned_names_expr(e, out),
            StmtKind::For { iter, body, .. } => {
                assigned_names_expr(iter, out);
                assigned_names_block(body, out);
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                assigned_names_expr(cond, out);
                assigned_names_block(then_block, out);
                if let Some(b) = else_block {
                    assigned_names_block(b, out);
                }
            }
        }
    }
    if let Some(t) = &block.trailing {
        assigned_names_expr(t, out);
    }
}

fn assigned_names_expr(expr: &Expr, out: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => {
            assigned_names_expr(cond, out);
            assigned_names_block(then_block, out);
            assigned_names_block(else_block, out);
        }
        ExprKind::Call { callee, args } => {
            assigned_names_expr(callee, out);
            for a in args {
                assigned_names_expr(&a.value, out);
            }
        }
        ExprKind::Field { base, .. } => assigned_names_expr(base, out),
        ExprKind::List(items) | ExprKind::Tuple(items) => {
            for it in items {
                assigned_names_expr(it, out);
            }
        }
        ExprKind::Record(fields) => {
            for (_, _, v) in fields {
                assigned_names_expr(v, out);
            }
        }
        ExprKind::Index { base, index } => {
            assigned_names_expr(base, out);
            assigned_names_expr(index, out);
        }
        ExprKind::Range { start, end, .. } => {
            assigned_names_expr(start, out);
            assigned_names_expr(end, out);
        }
        ExprKind::Unary { expr: inner, .. } => assigned_names_expr(inner, out),
        ExprKind::Binary { lhs, rhs, .. } => {
            assigned_names_expr(lhs, out);
            assigned_names_expr(rhs, out);
        }
        _ => {}
    }
}

/// `from` のうち代入された名前の値だけを `into` へ移す。
fn commit_assigned(
    from: &HashMap<String, PureEval>,
    assigned: &HashSet<String>,
    into: &mut HashMap<String, PureEval>,
) {
    for name in assigned {
        if let Some(v) = from.get(name) {
            into.insert(name.clone(), v.clone());
        }
    }
}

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
        // 同一診断の重複 (回復経路の二重発行など) は 1 件に畳む。
        let d = Diagnostic::error(code, span, message);
        if !self.diags.contains(&d) {
            self.diags.push(d);
        }
    }

    /// 未使用の束縛への警告 (CCP0403)。`_` 始まりは黙示の意図として許す。
    fn warn_unused_binding(&mut self, b: &Binding) {
        if !b.report || b.used || b.name.starts_with('_') {
            return;
        }
        self.warn(
            "CCP0403",
            b.span,
            format!("{} `{}` is never used", b.what, b.name),
        );
    }

    /// 捨てられる束縛群への未使用警告。
    fn warn_unused_bindings(&mut self, bindings: Vec<Binding>) {
        for b in &bindings {
            self.warn_unused_binding(b);
        }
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
        let d = Diagnostic {
            code: code.to_owned(),
            span,
            message,
            severity: Severity::Warning,
        };
        if !self.diags.contains(&d) {
            self.diags.push(d);
        }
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
        self.color_params.clear();
        self.color_formats.clear();
        self.color_aliases.clear();
        self.check_attrs(&d.attrs, "decl");
        // `@allow` on decl: 宣言本体全体に抑制を効かせる。
        self.allow_stack.clear();
        self.allow_stack.push(Self::allow_codes(&d.attrs));
        let mut env = Env::new();
        // ファイルスコープの `const` を基底に束縛する (同名のパラメータで
        // シャドーイングできる)。未使用警告は出さない。
        for (n, t) in &self.consts {
            env.bind_current(n, t.clone(), d.name_span, "constant", false, false);
        }
        let mut seen_params: HashSet<String> = HashSet::new();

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
            if !seen_params.insert(p.name.clone()) {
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
            // color param は出力形式の競合検査用に記録する (graph のみ)。
            if d.kind == DeclKind::Graph && matches!(ty.unraw(), Ty::Color) {
                self.color_params.insert(p.name.clone());
            }
            env.bind_current(
                &p.name,
                Typed::new(ty.clone()),
                p.name_span,
                if d.kind == DeclKind::Graph {
                    "graph parameter"
                } else {
                    "parameter"
                },
                true,
                false,
            );
        }

        let trailing = self.check_block(&d.body, &mut env);
        // 宣言スコープに残った束縛の未使用警告 (CCP0403)。
        let remaining = env.finish();
        self.warn_unused_bindings(remaining);

        if d.kind == DeclKind::Graph && self.output_count == 0 {
            // 戻り値が IMAGE/AUDIO (またはその list) でシンク用 Preview ノードが
            // スキーマにある場合は、低下時に自動でシンクを合成するため診断しない
            // (SaveImage の冗長呼び出しを不要にする)。
            fn sinkable_ty(ty: &Ty, schema: &SchemaSet) -> bool {
                match ty.unraw() {
                    Ty::Socket(name) if name == "IMAGE" => schema.get("PreviewImage").is_some(),
                    Ty::Socket(name) if name == "AUDIO" => schema.get("PreviewAudio").is_some(),
                    Ty::List(inner) => sinkable_ty(inner, schema),
                    Ty::Tuple(elems) => elems.iter().any(|t| sinkable_ty(t, schema)),
                    Ty::Record(fields) => fields.iter().any(|(_, t)| sinkable_ty(t, schema)),
                    _ => false,
                }
            }
            let auto_sink = match &trailing {
                Some((typed, _)) => sinkable_ty(&typed.ty, self.schema),
                None => false,
            };
            if !auto_sink {
                self.diag(
                    "CCP0401",
                    d.name_span,
                    format!(
                        "graph `{}` has no output node call (e.g. SaveImage) — call a sink node, or return an IMAGE/AUDIO value (auto-previewed)",
                        d.name
                    ),
                );
            }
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
                "decl" | "const" => a.name == "allow",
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
        let (kind, media, named) = self.ui_kind_and_media(p, attr);
        let Some(kind) = kind else { return };
        // `@ui(custom, plugin = "<id>", ...)` (10-custom-widgets.md §6):
        // 宣言型への制限は無く (graph パラメータに宣言できる型なら可)、
        // 検証するのは plugin id と option の定数性だけである。
        if kind == "custom" {
            match named.iter().find(|(n, _)| n == "plugin") {
                Some((_, v)) => {
                    let ok = matches!(&v.kind, ExprKind::Str(s) if valid_widget_plugin_id(s));
                    if !ok {
                        self.diag(
                            "CCP0317",
                            v.span,
                            "`@ui(custom)` plugin must be a string id matching `[a-z0-9][a-z0-9_-]{0,63}` (e.g. `plugin = \"xy-curve\"`)"
                                .to_owned(),
                        );
                    }
                }
                None => self.diag(
                    "CCP0317",
                    attr.name_span,
                    "`@ui(custom)` requires `plugin = \"<id>\"` (a generate-page widget plugin, see docs/en/agent/design/10-custom-widgets.md)"
                        .to_owned(),
                ),
            }
            for (name, value) in &named {
                if name != "plugin" && !Self::ui_option_is_literal(value) {
                    self.diag(
                        "CCP0317",
                        value.span,
                        format!(
                            "`@ui(custom)` option `{name}` must be a constant literal (string / number / bool / list / record), found a non-constant expression"
                        ),
                    );
                }
            }
            return;
        }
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
            "text" | "textarea" => "str",
            "color" => "color",
            "color_chart" => "list<color>",
            "select" | "radio" => "DynamicEnum",
            "tags" => "list<str> or list<DynamicEnum>",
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
            "text" | "textarea" => matches!(inner, Ty::Str | Ty::RefinedStr { .. }),
            "color" => matches!(inner, Ty::Color),
            "color_chart" => {
                matches!(inner, Ty::List(e) if matches!(e.unraw(), Ty::Color))
            }
            "select" | "radio" => matches!(inner, Ty::DynamicEnum),
            "tags" => matches!(
                inner,
                Ty::List(e)
                    if matches!(e.unraw(), Ty::Str | Ty::RefinedStr { .. } | Ty::DynamicEnum)
            ),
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

    /// `@ui` の種別名と `media` 値、名前付き引数を取り出す (不正な形は CCP0317 を出す)。
    ///
    /// 名前付き引数の扱いは種別で変わる: `custom` ではすべて plugin への
    /// option として返し (検証は呼び出し側)、それ以外は `media` のみを受け付ける。
    fn ui_kind_and_media(
        &mut self,
        p: &Param,
        attr: &Attr,
    ) -> (Option<String>, Option<String>, Vec<(String, Expr)>) {
        let mut kind: Option<String> = None;
        for (i, a) in attr.args.iter().enumerate() {
            if a.name.is_some() {
                continue;
            }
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
        let is_custom = kind.as_deref() == Some("custom");
        let mut media: Option<String> = None;
        let mut named: Vec<(String, Expr)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for a in &attr.args {
            let Some(name) = a.name.as_deref() else {
                continue;
            };
            if !seen.insert(name.to_owned()) {
                self.diag(
                    "CCP0317",
                    a.value.span,
                    format!("duplicate `@ui` argument `{name}`"),
                );
                continue;
            }
            if is_custom {
                named.push((name.to_owned(), a.value.clone()));
                continue;
            }
            match name {
                "media" => match &a.value.kind {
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
                other => self.diag(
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
        (kind, media, named)
    }

    /// `@ui(custom)` の option として書ける定数リテラルか
    /// (comfyc-graph の `ui_option_value` への変換範囲と揃える)。
    fn ui_option_is_literal(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Int(_) | ExprKind::Str(_) | ExprKind::Bool(_) => true,
            ExprKind::Float(v) => v.is_finite(),
            ExprKind::Ident(n) => n == "true" || n == "false",
            ExprKind::List(items) => items.iter().all(Self::ui_option_is_literal),
            ExprKind::Record(fields) => {
                let mut seen: HashSet<&str> = HashSet::new();
                fields.iter().all(|(name, _, value)| {
                    seen.insert(name.as_str()) && Self::ui_option_is_literal(value)
                })
            }
            ExprKind::Unary {
                op: UnOp::Neg,
                expr: inner,
            } => matches!(&inner.kind, ExprKind::Int(_) | ExprKind::Float(_)),
            _ => false,
        }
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

    /// `let` 束縛が color param へのエイリアスかどうかを追跡する
    /// (`.to_str` / `.to_int` の形式競合を型検査で検出するため)。
    fn track_color_alias(&mut self, name: &str, value: &Expr) {
        self.color_aliases.remove(name);
        if let ExprKind::Ident(src) = &value.kind {
            if src != name {
                if let Some(root) = self.color_aliases.get(src).cloned() {
                    self.color_aliases.insert(name.to_owned(), root);
                    return;
                }
                if self.color_params.contains(src) {
                    self.color_aliases.insert(name.to_owned(), src.clone());
                }
            }
            return;
        }
        // param 名への再束縛 (エイリアスでない) では元の color param ではなくなる。
        self.color_params.remove(name);
    }

    /// `if` 条件が bool トグル param の論理式かどうかを判定する。
    /// 戻り値は (論理式か, 既定値の無い param 名一覧)。
    fn toggle_formula(&self, expr: &Expr, env: &mut Env, missing: &mut Vec<String>) -> bool {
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

    /// `if` 条件の分類 (文・式共通)。
    fn check_if_cond(&mut self, cond: &Expr, env: &mut Env) -> IfCond {
        // bool トグル param の論理式 (仕様 §5.2) は、条件検査中に
        // 二項/単項演算子が出す定数要求 (CCP0314) を取り消す。
        // 判定は式の形で先に行い、条件側の診断だけを巻き戻す。
        let mut pre_missing: Vec<String> = Vec::new();
        let is_toggle_pre = self.in_graph() && self.toggle_formula(cond, env, &mut pre_missing);
        let diag_mark = self.diags.len();
        let ct = self.check_expr(cond, env);
        if is_toggle_pre {
            self.diags.truncate(diag_mark);
        }
        if !matches!(ct.ty.unraw(), Ty::Bool | Ty::Unknown) {
            self.diag(
                "CCP0301",
                cond.span,
                format!("if condition must be bool, found `{}`", ct.ty),
            );
        }
        match &ct.konst {
            Some(ConstValue::Bool(b)) => IfCond::Const(*b),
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
                    if is_toggle {
                        return IfCond::Toggle;
                    }
                }
                IfCond::Runtime
            }
        }
    }

    /// 2 つの型を統一する (`if` 式の両枝・リスト結合の要素など)。
    /// 数値は昇格し、`any` は他方に寄せ、それ以外は CCP0301 (`what` は文脈の説明)。
    fn unify_tys(&mut self, a: &Ty, b: &Ty, span: Span, what: &str) -> Ty {
        if a == b {
            return a.clone();
        }
        let (a, b) = (a.unraw().clone(), b.unraw().clone());
        if a == b {
            return a;
        }
        if a.is_unknown() || b.is_unknown() {
            return Ty::Unknown;
        }
        if matches!(a, Ty::Any) {
            return b;
        }
        if matches!(b, Ty::Any) {
            return a;
        }
        let num_float = |t: &Ty| match t {
            Ty::Int | Ty::RefinedInt { .. } => Some(false),
            Ty::Float | Ty::RefinedFloat { .. } => Some(true),
            _ => None,
        };
        if let (Some(af), Some(bf)) = (num_float(&a), num_float(&b)) {
            return if af || bf { Ty::Float } else { Ty::Int };
        }
        if matches!(
            (&a, &b),
            (Ty::Enum { .. }, Ty::Str) | (Ty::Str, Ty::Enum { .. })
        ) {
            return Ty::Str;
        }
        self.diag("CCP0301", span, format!("{what}: `{a}` and `{b}`"));
        a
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
                name,
                name_span,
                ty,
                value,
                mutable,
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
                // 旧束縛の未使用警告は再束縛時点では出さない (同一ブロックの
                // 逐次パイプラインでは中間の値が未使用になり得るため、判定は
                // スコープ終了時 (pop / finish) の最終状態で行う)。
                let _replaced = env.bind(
                    name,
                    Typed {
                        ty: eff_ty,
                        konst: typed.konst.clone(),
                    },
                    *name_span,
                    "variable",
                    true,
                    *mutable,
                );
                self.track_toggle_alias(name, value, &typed);
                self.track_color_alias(name, value);
            }
            StmtKind::Assign {
                name,
                name_span,
                value,
            } => {
                // 右辺を先に評価する (旧い値を参照できる)。
                let typed = self.check_expr(value, env);
                match env.peek(name) {
                    None => {
                        self.diag(
                            "CCP0107",
                            *name_span,
                            format!(
                                "cannot assign to undefined variable `{name}`; \
                                 declare it first with `let mut {name} = ...`"
                            ),
                        );
                    }
                    Some((_, false)) => {
                        self.diag(
                            "CCP0107",
                            *name_span,
                            format!(
                                "cannot assign to `{name}`: binding is not mutable \
                                 (declare it with `let mut {name} = ...` to allow assignment)"
                            ),
                        );
                    }
                    Some((binding_ty, true)) => {
                        if matches!(typed.ty.unraw(), Ty::Unit) {
                            self.diag(
                                "CCP0311",
                                value.span,
                                format!(
                                    "cannot assign the unit value to `{name}` (node has no outputs)"
                                ),
                            );
                        }
                        self.check_assignable(
                            &binding_ty,
                            &typed,
                            value.span,
                            "CCP0301",
                            &format!("assignment to `{name}`"),
                        );
                        env.assign(
                            name,
                            Typed {
                                ty: binding_ty,
                                konst: typed.konst.clone(),
                            },
                        );
                    }
                }
                self.track_toggle_alias(name, value, &typed);
                self.track_color_alias(name, value);
            }
            StmtKind::Expr(e) => {
                self.check_expr(e, env);
            }
            StmtKind::For {
                var,
                var_span,
                iter,
                body,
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
                        // 反復ごとに新しいスコープ (本体の `let` は反復をまたがない)
                        for item in items.iter().take(limit) {
                            env.push_scope();
                            env.bind_current(
                                var,
                                Typed {
                                    ty: const_ty(item),
                                    konst: Some(item.clone()),
                                },
                                *var_span,
                                "variable",
                                false,
                                false,
                            );
                            self.check_block(body, env);
                            let dead = env.pop_scope();
                            self.warn_unused_bindings(dead);
                        }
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
                        env.bind_current(
                            var,
                            Typed::unknown(),
                            *var_span,
                            "variable",
                            false,
                            false,
                        );
                        self.check_block(body, env);
                        let dead = env.pop_scope();
                        self.warn_unused_bindings(dead);
                    }
                }
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                // 枝は字句スコープ: 内側の `let` は外側を更新せず外に漏れない
                // (条件に応じた値は `if` 式で受け渡す。仕様 language §4)。
                let class = self.check_if_cond(cond, env);
                {
                    let saved_outputs = self.output_count;
                    env.push_scope();
                    self.check_block(then_block, env);
                    let dead = env.pop_scope();
                    self.warn_unused_bindings(dead);
                    // 定数条件で採られない枝の出力ノードは根として数えない (仕様 §10)。
                    if matches!(class, IfCond::Const(false)) {
                        self.output_count = saved_outputs;
                    }
                }
                if let Some(eb) = else_block {
                    let saved_outputs = self.output_count;
                    env.push_scope();
                    self.check_block(eb, env);
                    let dead = env.pop_scope();
                    self.warn_unused_bindings(dead);
                    if matches!(class, IfCond::Const(true)) {
                        self.output_count = saved_outputs;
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
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => {
                // 枝は字句スコープ。末尾式が値になる (無い枝は単位型)。
                let class = self.check_if_cond(cond, env);
                let saved_outputs = self.output_count;
                env.push_scope();
                let then_ret = self.check_block(then_block, env);
                let dead = env.pop_scope();
                self.warn_unused_bindings(dead);
                if matches!(class, IfCond::Const(false)) {
                    self.output_count = saved_outputs;
                }
                let then_typed = then_ret
                    .map(|(t, _)| t)
                    .unwrap_or_else(|| Typed::new(Ty::Unit));
                let saved_outputs = self.output_count;
                env.push_scope();
                let else_ret = self.check_block(else_block, env);
                let dead = env.pop_scope();
                self.warn_unused_bindings(dead);
                if matches!(class, IfCond::Const(true)) {
                    self.output_count = saved_outputs;
                }
                let else_typed = else_ret
                    .map(|(t, _)| t)
                    .unwrap_or_else(|| Typed::new(Ty::Unit));
                match class {
                    // 定数条件は採られる枝だけが実在する (型も定数もそちら)。
                    IfCond::Const(true) => then_typed,
                    IfCond::Const(false) => else_typed,
                    // トグル・実行時条件は両枝が実在し得るため型を統一する。
                    _ => {
                        let ty = self.unify_tys(
                            &then_typed.ty,
                            &else_typed.ty,
                            expr.span,
                            "if expression branches must have the same type (each branch must end with a value expression)",
                        );
                        Typed::new(ty)
                    }
                }
            }
            ExprKind::Ident(name) => {
                if let Some(t) = env.lookup(name) {
                    return t;
                }
                if name == "random" {
                    return Typed::new(Ty::Seed);
                }
                let visible = env.names();
                let cands: Vec<&str> = visible.iter().map(String::as_str).collect();
                self.diag(
                    "CCP0201",
                    expr.span,
                    format!(
                        "undefined variable `{name}`{}",
                        suggestion_suffix(name, &cands)
                    ),
                );
                Typed::unknown()
            }
            ExprKind::Field {
                base,
                name,
                name_span,
            } => {
                let bt = self.check_expr(base, env);
                match bt.ty.unraw().clone() {
                    Ty::Tuple(elems) => {
                        if name == "len" {
                            return Typed::constant(Ty::Int, ConstValue::Int(elems.len() as i64));
                        }
                        // tuple の位置アクセス `.0` / `.1` (Rust 流)。
                        match name.parse::<usize>() {
                            Ok(pos) if pos < elems.len() => Typed::new(elems[pos].clone()),
                            _ => {
                                self.diag(
                                    "CCP0313",
                                    *name_span,
                                    format!(
                                        "tuple has no element `{name}` (length {})",
                                        elems.len()
                                    ),
                                );
                                Typed::unknown()
                            }
                        }
                    }
                    Ty::Record(fields) => {
                        // 数値フィールドは宣言順の位置アクセス (`.0` = 先頭フィールド)。
                        if let Ok(pos) = name.parse::<usize>() {
                            return match fields.get(pos) {
                                Some((_, fty)) => Typed::new(fty.clone()),
                                None => {
                                    self.diag(
                                        "CCP0313",
                                        *name_span,
                                        format!(
                                            "record has no field `{name}` ({} fields)",
                                            fields.len()
                                        ),
                                    );
                                    Typed::unknown()
                                }
                            };
                        }
                        match fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                            Some((_, fty)) => Typed::new(fty.clone()),
                            None => {
                                let available: Vec<&str> =
                                    fields.iter().map(|(n, _)| n.as_str()).collect();
                                self.diag(
                                    "CCP0313",
                                    *name_span,
                                    format!(
                                        "`{}` has no field `{name}`{} (available: {})",
                                        bt.ty,
                                        suggestion_suffix(name, &available),
                                        available.join(", ")
                                    ),
                                );
                                Typed::unknown()
                            }
                        }
                    }
                    Ty::List(_) if name == "len" => {
                        // リスト長: 定数リストとリテラル (要素は実行時値でも長さは確定) のみ。
                        let konst_len = match &bt.konst {
                            Some(ConstValue::List(items)) => Some(items.len()),
                            _ => match &base.kind {
                                ExprKind::List(elems) => Some(elems.len()),
                                _ => None,
                            },
                        };
                        match konst_len {
                            Some(n) => Typed::constant(Ty::Int, ConstValue::Int(n as i64)),
                            None => {
                                self.diag(
                                    "CCP0314",
                                    *name_span,
                                    "`.len` requires a compile-time constant list or string \
                                     (a runtime list parameter has no compile-time length)"
                                        .to_owned(),
                                );
                                Typed::new(Ty::Int)
                            }
                        }
                    }
                    Ty::Str | Ty::RefinedStr { .. } if name == "len" => match &bt.konst {
                        Some(ConstValue::Str(s)) => {
                            Typed::constant(Ty::Int, ConstValue::Int(s.chars().count() as i64))
                        }
                        _ => {
                            self.diag(
                                "CCP0314",
                                *name_span,
                                "`.len` requires a compile-time constant list or string \
                                     (a runtime value has no compile-time length)"
                                    .to_owned(),
                            );
                            Typed::new(Ty::Int)
                        }
                    },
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
            ExprKind::Tuple(elems) => {
                let tys: Vec<Ty> = elems.iter().map(|e| self.check_expr(e, env).ty).collect();
                Typed::new(Ty::Tuple(tys))
            }
            ExprKind::Index { base, index } => {
                let bt = self.check_expr(base, env);
                let it = self.check_expr(index, env);
                let idx_const = match &it.konst {
                    Some(ConstValue::Int(i)) => Some(*i),
                    _ => None,
                };
                if idx_const.is_none() && !matches!(it.ty.unraw(), Ty::Unknown) {
                    self.diag(
                        "CCP0314",
                        index.span,
                        "list/tuple index must be a constant integer".to_owned(),
                    );
                    return Typed::unknown();
                }
                match bt.ty.unraw().clone() {
                    Ty::List(inner) => {
                        if let Some(i) = idx_const {
                            if i < 0 {
                                self.diag(
                                    "CCP0313",
                                    index.span,
                                    format!("list index {i} is out of range"),
                                );
                                return Typed::unknown();
                            }
                            if let Some(ConstValue::List(items)) = &bt.konst {
                                if (i as usize) >= items.len() {
                                    self.diag(
                                        "CCP0313",
                                        index.span,
                                        format!(
                                            "list index {i} is out of range (length {})",
                                            items.len()
                                        ),
                                    );
                                    return Typed::unknown();
                                }
                                return Typed::constant(
                                    (*inner).clone(),
                                    items[i as usize].clone(),
                                );
                            }
                        }
                        Typed::new(*inner)
                    }
                    Ty::Tuple(elems) => match idx_const {
                        Some(i) if i >= 0 && (i as usize) < elems.len() => {
                            Typed::new(elems[i as usize].clone())
                        }
                        Some(i) => {
                            self.diag(
                                "CCP0313",
                                index.span,
                                format!("tuple index {i} is out of range (length {})", elems.len()),
                            );
                            Typed::unknown()
                        }
                        None => Typed::unknown(),
                    },
                    Ty::Unknown => Typed::unknown(),
                    other => {
                        self.diag(
                            "CCP0313",
                            index.span,
                            format!("`{other}` is not indexable (expected list or tuple)"),
                        );
                        Typed::unknown()
                    }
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
                        // 逆範囲 (`5..2` 等) は展開上限超過ではなく開始>終了として報告する。
                        if hi_eff.is_some_and(|he| *lo > he || (*inclusive && *lo == he)) {
                            self.diag(
                                "CCP0316",
                                expr.span,
                                format!("reversed range: start `{lo}` is greater than end `{hi}`"),
                            );
                            return Typed {
                                ty: Ty::List(Box::new(Ty::Int)),
                                konst: None,
                            };
                        }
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
                        Err(
                            e @ (ConstEvalError::Overflow
                            | ConstEvalError::NonFiniteResult
                            | ConstEvalError::ResultTooLarge),
                        ) => {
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
                if matches!(op, BinOp::Add) {
                    if let (Ty::List(le), Ty::List(re)) = (&lt, &rt) {
                        // リスト結合 (`acc + [elem]` の累積に使う)。
                        let elem =
                            self.unify_tys(le, re, span, "list concatenation element types differ");
                        let konst = match (&l.konst, &r.konst) {
                            (Some(a), Some(b)) => eval_binary_const(op, a, b).ok(),
                            _ => None,
                        };
                        return Typed {
                            ty: Ty::List(Box::new(elem)),
                            konst,
                        };
                    }
                }
                if matches!(op, BinOp::Add) && is_str_ty(&lt) && is_str_ty(&rt) {
                    // 文字列結合: 定数同士は折り込み、実行時値同士は
                    // StringConcatenate ノードへ低下する (数値演算と同じ扱い)。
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
                                | ConstEvalError::NonFiniteResult
                                | ConstEvalError::ResultTooLarge),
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
                    let mut cands: Vec<&str> =
                        self.schema.nodes.keys().map(String::as_str).collect();
                    cands.extend(self.sigs.keys().map(String::as_str));
                    self.diag(
                        "CCP0202",
                        callee.span,
                        format!(
                            "undefined node class or function `{name}`{}",
                            suggestion_suffix(name, &cands)
                        ),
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
                // `comfy.nodes.<Class>(...)` の完全修飾呼び出し (issue #12)。
                // `use comfy.nodes as n;` のエイリアス経由だけでなく、組み込み
                // 名前空間の完全パスからもノードクラスを参照できるようにする。
                if let Some(class) = builtin_node_class_of(callee) {
                    return self.check_node_call(class, args, whole.span, env);
                }
                // 色値の `.to_str(fmt = ...)` / `.to_int(fmt = ...)` は出力形式を
                // chanpuru 側で決める唯一の変換点。形式名は定数文字列でなければならない。
                // 数値・seed には引数なしの `.to_int()` / `.to_float()` / `.to_str()`
                // 変換メソッドもある (check_conversion_call 参照)。
                if class == "to_str" || class == "to_int" || class == "to_float" {
                    let is_int = class == "to_int";
                    let bt = self.check_expr(base, env);
                    let is_color = matches!(bt.ty.unraw(), Ty::Color);
                    if !is_color {
                        let recv = bt.ty.unraw().clone();
                        let convertible = matches!(
                            recv,
                            Ty::Int
                                | Ty::RefinedInt { .. }
                                | Ty::Float
                                | Ty::RefinedFloat { .. }
                                | Ty::Seed
                        );
                        if convertible {
                            return self.check_conversion_call(class, args, &bt, base.span, env);
                        }
                        self.diag(
                            "CCP0313",
                            callee.span,
                            format!("`{}` has no method `{class}`", bt.ty),
                        );
                        for a in args {
                            self.check_expr(&a.value, env);
                        }
                        return Typed::unknown();
                    }
                    if class == "to_float" {
                        self.diag(
                            "CCP0313",
                            callee.span,
                            format!("`{}` has no method `to_float`", bt.ty),
                        );
                        for a in args {
                            self.check_expr(&a.value, env);
                        }
                        return Typed::unknown();
                    }
                    let mut fmt: &str = if is_int { "rgb24" } else { "hex" };
                    let mut fmt_ok = true;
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
                                    _ => {
                                        fmt_ok = false;
                                        self.diag(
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
                                        )
                                    }
                                }
                            }
                            Some(other) => {
                                fmt_ok = false;
                                self.diag(
                                    "CCP0317",
                                    a.value.span,
                                    format!("`{class}` has no argument `{other}` (only `fmt`)"),
                                )
                            }
                            None => {
                                fmt_ok = false;
                                self.diag(
                                    "CCP0106",
                                    a.value.span,
                                    format!("`{class}` arguments must be named (`fmt = \"...\"`)"),
                                )
                            }
                        }
                    }
                    // color param の形式記録と競合検査 (低下層 CCP0317 と一致させ、
                    // `check` 時点で落とせるようにする)。
                    if fmt_ok {
                        if let ExprKind::Ident(bname) = &base.kind {
                            let root = self.color_aliases.get(bname).cloned().or_else(|| {
                                self.color_params.contains(bname).then(|| bname.clone())
                            });
                            if let Some(root) = root {
                                let stored = if is_int {
                                    format!("int:{fmt}")
                                } else {
                                    fmt.to_owned()
                                };
                                match self.color_formats.get(&root) {
                                    Some(existing) if *existing != stored => {
                                        let existing = existing.clone();
                                        self.diag(
                                            "CCP0317",
                                            whole.span,
                                            format!(
                                                "color parameter `{root}` used with conflicting formats `{existing}` and `{stored}`"
                                            ),
                                        )
                                    }
                                    Some(_) => {}
                                    None => {
                                        self.color_formats.insert(root, stored);
                                    }
                                }
                            }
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
                        let cands: Vec<&str> = self.aliases.keys().map(String::as_str).collect();
                        self.diag(
                            "CCP0203",
                            base.span,
                            format!(
                                "undefined namespace `{alias}`{} (add a `use` declaration)",
                                suggestion_suffix(alias, &cands)
                            ),
                        );
                    }
                    if self.aliases.get(alias).map(String::as_str) == Some(MATH_LIBRARY_NAMESPACE) {
                        return self.check_math_call(class, args, whole.span, env);
                    }
                    if self.aliases.get(alias).map(String::as_str) == Some(STRING_LIBRARY_NAMESPACE)
                    {
                        return self.check_string_call(class, args, whole.span, env);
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

    /// 数値・seed の変換メソッド (`.to_int()` / `.to_float()` / `.to_str()`)。
    /// 定数は折り込む。実行時の int↔float 変換は ComfyMathExpression の
    /// 結果スロット選択として低下する。実行時数値→文字列の変換ノードは
    /// コアに無いため、定数でない `.to_str()` は CCP0314 にする。
    fn check_conversion_call(
        &mut self,
        class: &str,
        args: &[Arg],
        bt: &Typed,
        base_span: Span,
        env: &mut Env,
    ) -> Typed {
        for a in args {
            self.check_expr(&a.value, env);
            self.diag(
                "CCP0106",
                a.value.span,
                format!("`{class}` is a zero-argument conversion method"),
            );
        }
        let recv = bt.ty.unraw().clone();
        let is_int_recv = matches!(recv, Ty::Int | Ty::RefinedInt { .. });
        let is_float_recv = matches!(recv, Ty::Float | Ty::RefinedFloat { .. });
        let is_seed_recv = matches!(recv, Ty::Seed);
        match class {
            "to_int" => {
                if is_int_recv {
                    return Typed {
                        ty: Ty::Int,
                        konst: bt.konst.clone(),
                    };
                }
                if is_float_recv {
                    return match &bt.konst {
                        Some(ConstValue::Float(f)) => {
                            if f.is_finite()
                                && *f >= -9223372036854775808.0
                                && *f < 9223372036854775808.0
                            {
                                Typed::constant(Ty::Int, ConstValue::Int(*f as i64))
                            } else {
                                self.diag(
                                    "CCP0316",
                                    base_span,
                                    "float-to-int conversion is out of range".to_owned(),
                                );
                                Typed::new(Ty::Int)
                            }
                        }
                        _ => Typed::new(Ty::Int),
                    };
                }
                // seed -> int (fixed/increment は低下時に定数化される)。
                debug_assert!(is_seed_recv);
                Typed::new(Ty::Int)
            }
            "to_float" => {
                if is_float_recv {
                    return Typed {
                        ty: Ty::Float,
                        konst: bt.konst.clone(),
                    };
                }
                debug_assert!(is_int_recv);
                match &bt.konst {
                    Some(ConstValue::Int(n)) => {
                        Typed::constant(Ty::Float, ConstValue::Float(*n as f64))
                    }
                    _ => Typed::new(Ty::Float),
                }
            }
            _ => {
                // to_str
                debug_assert!(is_int_recv || is_float_recv || is_seed_recv);
                match &bt.konst {
                    Some(ConstValue::Int(n)) => {
                        Typed::constant(Ty::Str, ConstValue::Str(n.to_string()))
                    }
                    Some(ConstValue::Float(f)) => {
                        Typed::constant(Ty::Str, ConstValue::Str(fmt_const_float(*f)))
                    }
                    _ => {
                        self.diag(
                            "CCP0314",
                            base_span,
                            format!(
                                "runtime `{recv}` to string conversion is not supported \
                                 (no string conversion node in ComfyUI core); \
                                 use a compile-time constant"
                            ),
                        );
                        Typed::new(Ty::Str)
                    }
                }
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
        let mut has_positional = false;
        let mut arg_typed: HashMap<String, Typed> = HashMap::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            let Some(an) = &arg.name else {
                has_positional = true;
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
                None => {
                    let cands: Vec<&str> = param_map.keys().copied().collect();
                    self.diag(
                        "CCP0304",
                        name_span,
                        format!(
                            "`{name}` has no parameter `{an}`{}",
                            suggestion_suffix(an, &cands)
                        ),
                    )
                }
            }
        }
        // 位置引数がある呼び出しでは必須欠落を重ねない (CCP0106 が原因)。
        for (pname, _, has_default) in &sig.params {
            if !has_default && !has_positional && !seen.contains(pname) {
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
                // fn テンプレート検査中 (引数が抽象パラメータ) は確定診断しない。
                // 具体的な graph からの呼び出しで初めて CCP0314 になる
                // (低下層の診断と一致させる)。
                if self.in_graph() {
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

    /// `math` 名前空間の組み込み関数 (`math.add` 等) の型検査。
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
        let expected_params: &[&str] = builtin.params;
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
                    format!(
                        "`math.{name}` has no parameter `{an}`{}",
                        suggestion_suffix(an, expected_params)
                    ),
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
            if builtin.kind.int_only_operands() && is_float_ty(&ut) {
                self.diag(
                    "CCP0308",
                    *span,
                    format!("`math.{name}` operands must be int, found `{}`", typed.ty),
                );
                all_numeric = false;
            }
        }
        if any_unknown || !all_numeric {
            return Typed::unknown();
        }
        let result_ty = if builtin.kind.result_is_float(any_float) {
            Ty::Float
        } else {
            Ty::Int
        };
        // 定数同士なら折り込む (失敗は CCP0316)。
        let konst_values: Option<Vec<ConstValue>> = expected_params
            .iter()
            .map(|p| operands.get(*p).and_then(|(t, _)| t.konst.clone()))
            .collect();
        if konst_values.is_none() && builtin.kind.const_only() {
            self.diag(
                "CCP0314",
                call_span,
                format!("`math.{name}` requires constant operands (it has no runtime lowering)"),
            );
            return Typed::new(result_ty);
        }
        if let Some(values) = konst_values {
            return match eval_math_const(&builtin, &values) {
                Ok(v) => Typed::constant(result_ty, v),
                Err(
                    e @ (ConstEvalError::DivisionByZero
                    | ConstEvalError::Overflow
                    | ConstEvalError::NonFiniteResult
                    | ConstEvalError::ResultTooLarge),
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

    /// `string` 名前空間の組み込み関数 (`string.trim` 等) の型検査。
    ///
    /// 引数型は定義表 (`STRING_BUILTINS`) から決める。全引数が定数なら
    /// 共有評価器で折り込み、折り込めないもの (正規表現系・書式指定付き
    /// format 等) は実行時ノードへ低下させる前提で結果型だけを決める。
    /// `format`/`join` の `values` は長さがコンパイル時に決まる必要があるため
    /// リストリテラルを要求する (CCP0314)。
    fn check_string_call(
        &mut self,
        name: &str,
        args: &[Arg],
        call_span: Span,
        env: &mut Env,
    ) -> Typed {
        let Some(builtin) = string_builtin(name) else {
            for a in args {
                self.check_expr(&a.value, env);
            }
            let available: Vec<&str> = STRING_BUILTINS.iter().map(|b| b.name).collect();
            self.diag(
                "CCP0202",
                call_span,
                format!(
                    "`{STRING_LIBRARY_NAMESPACE}` has no function `{name}` (available: {})",
                    available.join(", ")
                ),
            );
            return Typed::unknown();
        };
        let expected_params: &[&str] = builtin.params;
        let mut seen: HashSet<String> = HashSet::new();
        // (型付き値, 値の span, リストリテラルか)
        let mut operands: HashMap<String, (Typed, Span, bool)> = HashMap::new();
        for arg in args {
            let typed = self.check_expr(&arg.value, env);
            // 組み込み関数は位置引数を許す: 未指定のパラメータへ順に割り当てる。
            let an_owned: String = match &arg.name {
                Some(n) => n.clone(),
                None => match expected_params.iter().find(|p| !seen.contains(**p)) {
                    Some(p) => (*p).to_owned(),
                    None => {
                        self.diag(
                            "CCP0106",
                            arg.value.span,
                            format!("too many positional arguments for `string.{name}`"),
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
                let is_list_lit = matches!(arg.value.kind, ExprKind::List(_));
                operands.insert(an.clone(), (typed, arg.value.span, is_list_lit));
            } else {
                self.diag(
                    "CCP0304",
                    name_span,
                    format!(
                        "`string.{name}` has no parameter `{an}`{}",
                        suggestion_suffix(an, expected_params)
                    ),
                );
            }
        }
        // 既定値で補完し、必須引数の欠落を診断する。
        for p in expected_params {
            if !seen.contains(*p) {
                match string_param_default(builtin.kind, p) {
                    Some(def) => {
                        let ty = match &def {
                            ConstValue::Int(_) => Ty::Int,
                            ConstValue::Float(_) => Ty::Float,
                            ConstValue::Str(_) => Ty::Str,
                            ConstValue::Bool(_) => Ty::Bool,
                            ConstValue::List(_) => Ty::List(Box::new(Ty::Str)),
                        };
                        operands
                            .insert((*p).to_owned(), (Typed::constant(ty, def), call_span, true));
                    }
                    None => {
                        self.diag(
                            "CCP0303",
                            call_span,
                            format!("missing required argument `{p}` for `string.{name}`"),
                        );
                    }
                }
            }
        }
        // パラメータごとの型検査。
        let mut all_typed = true;
        let mut any_unknown = false;
        for p in expected_params {
            let Some((typed, span, is_list_lit)) = operands.get(*p) else {
                all_typed = false;
                continue;
            };
            let ut = typed.ty.unraw().clone();
            if ut.is_unknown() {
                any_unknown = true;
                continue;
            }
            let span = *span;
            if string_param_is_list(builtin.kind, p) {
                if !is_list_lit {
                    self.diag(
                        "CCP0314",
                        span,
                        format!(
                            "`string.{name}` argument `{p}` must be a list literal \
                             (its length must be known at compile time)"
                        ),
                    );
                    all_typed = false;
                    continue;
                }
                let elem_ok = match &ut {
                    Ty::List(e) => is_str_ty(e.unraw()),
                    _ => false,
                };
                if !elem_ok {
                    self.diag(
                        "CCP0301",
                        span,
                        format!(
                            "`string.{name}` argument `{p}` must be list<str>, found `{}`",
                            typed.ty
                        ),
                    );
                    all_typed = false;
                }
                continue;
            }
            let int_param = matches!(
                (builtin.kind, *p),
                (comfyc_graph::StringKind::Substring, "start" | "end")
                    | (comfyc_graph::StringKind::RegexExtract, "group_index")
                    | (comfyc_graph::StringKind::RegexReplace, "count")
            );
            let bool_param = *p == "case_sensitive"
                || *p == "case_insensitive"
                || *p == "multiline"
                || *p == "dotall";
            let ok = if int_param {
                is_int_ty(&ut)
            } else if bool_param {
                matches!(ut, Ty::Bool)
            } else {
                is_str_ty(&ut)
            };
            if !ok {
                self.diag(
                    "CCP0301",
                    span,
                    format!(
                        "`string.{name}` argument `{p}` has wrong type: `{}`",
                        typed.ty
                    ),
                );
                all_typed = false;
                continue;
            }
            // mode は定数なら語彙を検証する。
            if *p == "mode" {
                if let (Some(opts), Some(ConstValue::Str(v))) =
                    (string_mode_options(builtin.kind), &typed.konst)
                {
                    if !opts.contains(&v.as_str()) {
                        self.diag(
                            "CCP0306",
                            span,
                            format!(
                                "`string.{name}` mode `{v}` is not one of: {}",
                                opts.join(", ")
                            ),
                        );
                        all_typed = false;
                    }
                }
            }
        }
        let ret_ty = match builtin.ret {
            StringRet::Str => Ty::Str,
            StringRet::Int => Ty::Int,
            StringRet::Bool => Ty::Bool,
        };
        if any_unknown || !all_typed {
            return Typed::unknown();
        }
        // 定数同士なら折り込む (失敗は CCP0316)。
        let konst_values: Option<Vec<ConstValue>> = expected_params
            .iter()
            .map(|p| operands.get(*p).and_then(|(t, _, _)| t.konst.clone()))
            .collect();
        if let Some(values) = konst_values {
            return match eval_string_const(builtin.kind, &values) {
                Some(Ok(v)) => Typed::constant(ret_ty, v),
                Some(Err(
                    e @ (ConstEvalError::DivisionByZero
                    | ConstEvalError::Overflow
                    | ConstEvalError::NonFiniteResult),
                )) => {
                    self.diag(
                        "CCP0316",
                        call_span,
                        format!("constant evaluation failed: {}", e.reason()),
                    );
                    Typed::new(ret_ty)
                }
                _ => Typed::new(ret_ty),
            };
        }
        Typed::new(ret_ty)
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
        // ファイルスコープの `const` は本体から参照できる (パラメータで上書きされる)。
        for (n, t) in &self.consts {
            if let Some(v) = &t.konst {
                env.insert(n.clone(), PureEval::Value(v.clone()));
            }
        }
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
                StmtKind::Assign { name, value, .. } => {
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
                            // 反復ごとに新しい環境 (本体の `let` は反復間・外へ
                            // 漏れない)。`let mut` への代入だけは外側へ伝播する。
                            let assigned = {
                                let mut s = HashSet::new();
                                assigned_names_block(body, &mut s);
                                s
                            };
                            let mut saved_env = env.clone();
                            for item in items {
                                let mut iter_env = saved_env.clone();
                                iter_env.insert(var.clone(), PureEval::Value(item));
                                let outcome = self.eval_block_pure(body, &mut iter_env, depth);
                                if matches!(outcome, PureEval::Failed(_) | PureEval::Blocked) {
                                    return outcome;
                                }
                                commit_assigned(&iter_env, &assigned, &mut saved_env);
                            }
                            *env = saved_env;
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
                    // 枝は字句スコープ: コピーした環境で評価する (枝の `let` は
                    // 持ち出さない)。`let mut` への代入だけは外側へ伝播する。
                    PureEval::Value(ConstValue::Bool(true)) => {
                        let mut branch_env = env.clone();
                        let outcome = self.eval_block_pure(then_block, &mut branch_env, depth);
                        if matches!(outcome, PureEval::Failed(_) | PureEval::Blocked) {
                            return outcome;
                        }
                        let assigned = {
                            let mut s = HashSet::new();
                            assigned_names_block(then_block, &mut s);
                            s
                        };
                        commit_assigned(&branch_env, &assigned, env);
                    }
                    PureEval::Value(ConstValue::Bool(false)) => {
                        if let Some(b) = else_block {
                            let mut branch_env = env.clone();
                            let outcome = self.eval_block_pure(b, &mut branch_env, depth);
                            if matches!(outcome, PureEval::Failed(_) | PureEval::Blocked) {
                                return outcome;
                            }
                            let assigned = {
                                let mut s = HashSet::new();
                                assigned_names_block(b, &mut s);
                                s
                            };
                            commit_assigned(&branch_env, &assigned, env);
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
            ExprKind::Tuple(elems) => {
                // タプルも ConstValue に表現が無いため Record と同じ扱い。
                for e in elems {
                    match self.eval_pure(e, env, depth) {
                        PureEval::Value(_) | PureEval::Runtime => {}
                        other => return other,
                    }
                }
                PureEval::Runtime
            }
            ExprKind::Index { base, index } => {
                let b = self.eval_pure(base, env, depth);
                let i = self.eval_pure(index, env, depth);
                match (b, i) {
                    (
                        PureEval::Value(ConstValue::List(items)),
                        PureEval::Value(ConstValue::Int(n)),
                    ) => {
                        if n >= 0 {
                            match items.get(n as usize) {
                                Some(v) => PureEval::Value(v.clone()),
                                None => PureEval::Runtime,
                            }
                        } else {
                            PureEval::Runtime
                        }
                    }
                    (PureEval::Failed(e), _) => PureEval::Failed(e),
                    (_, PureEval::Failed(e)) => PureEval::Failed(e),
                    (PureEval::Blocked, _) | (_, PureEval::Blocked) => PureEval::Blocked,
                    _ => PureEval::Runtime,
                }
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
                    // 文字列/真理値/リストの定数を含む演算は実行時化できない
                    // (文字列結合などの定数専用演算を fn テンプレート越しに
                    // 検出するため。数値定数 + 実行時値は Runtime のまま)。
                    // 文字列結合 (`+`) の実行時オペランドは StringConcatenate へ低下する。
                    (PureEval::Value(ConstValue::Str(_)), PureEval::Runtime)
                    | (PureEval::Runtime, PureEval::Value(ConstValue::Str(_)))
                        if *op == BinOp::Add =>
                    {
                        PureEval::Runtime
                    }
                    (PureEval::Value(ConstValue::Str(_)), _)
                    | (_, PureEval::Value(ConstValue::Str(_)))
                    | (PureEval::Value(ConstValue::Bool(_)), _)
                    | (_, PureEval::Value(ConstValue::Bool(_)))
                    | (PureEval::Value(ConstValue::List(_)), _)
                    | (_, PureEval::Value(ConstValue::List(_))) => PureEval::Blocked,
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
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => match self.eval_pure(cond, env, depth) {
                PureEval::Failed(e) => PureEval::Failed(e),
                PureEval::Blocked => PureEval::Blocked,
                PureEval::Runtime => PureEval::Runtime,
                PureEval::Value(ConstValue::Bool(b)) => {
                    let block = if b { then_block } else { else_block };
                    let mut branch_env = env.clone();
                    self.eval_block_pure(block, &mut branch_env, depth)
                }
                PureEval::Value(_) => PureEval::Runtime,
            },
            ExprKind::Field { base, name, .. } => match self.eval_pure(base, env, depth) {
                PureEval::Value(ConstValue::List(items)) if name == "len" => {
                    PureEval::Value(ConstValue::Int(items.len() as i64))
                }
                PureEval::Value(ConstValue::Str(s)) if name == "len" => {
                    PureEval::Value(ConstValue::Int(s.chars().count() as i64))
                }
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
                    // 色値の `.to_str(fmt = ...)` / `.to_int(fmt = ...)` と
                    // 数値の `.to_int()` / `.to_float()` / `.to_str()` は定数なら折り込む。
                    if fname == "to_str" || fname == "to_int" || fname == "to_float" {
                        let is_int = fname == "to_int";
                        return match self.eval_pure(base, env, depth) {
                            PureEval::Value(ConstValue::Int(n)) => {
                                if fname == "to_str" {
                                    PureEval::Value(ConstValue::Str(n.to_string()))
                                } else if fname == "to_float" {
                                    PureEval::Value(ConstValue::Float(n as f64))
                                } else {
                                    PureEval::Value(ConstValue::Int(n))
                                }
                            }
                            PureEval::Value(ConstValue::Float(f)) => {
                                if fname == "to_str" {
                                    PureEval::Value(ConstValue::Str(fmt_const_float(f)))
                                } else if is_int {
                                    if f.is_finite()
                                        && f >= -9223372036854775808.0
                                        && f < 9223372036854775808.0
                                    {
                                        PureEval::Value(ConstValue::Int(f as i64))
                                    } else if f.is_finite() {
                                        PureEval::Failed(ConstEvalError::Overflow)
                                    } else {
                                        PureEval::Failed(ConstEvalError::NonFiniteResult)
                                    }
                                } else {
                                    PureEval::Value(ConstValue::Float(f))
                                }
                            }
                            PureEval::Value(ConstValue::Str(_s)) if fname == "to_float" => {
                                PureEval::Blocked
                            }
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
                                let params: &[&str] = builtin.params;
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
                        if self.aliases.get(alias).map(String::as_str)
                            == Some(STRING_LIBRARY_NAMESPACE)
                        {
                            if let Some(builtin) = string_builtin(fname) {
                                let params: &[&str] = builtin.params;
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
                                        _ => match string_param_default(builtin.kind, p) {
                                            Some(def) => values.push(def),
                                            None => runtime = true,
                                        },
                                    }
                                }
                                if runtime {
                                    return PureEval::Runtime;
                                }
                                return match eval_string_const(builtin.kind, &values) {
                                    Some(Ok(v)) => PureEval::Value(v),
                                    Some(Err(ConstEvalError::UnsupportedOperands)) => {
                                        PureEval::Runtime
                                    }
                                    Some(Err(e)) => PureEval::Failed(e),
                                    None => PureEval::Runtime,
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
        for (n, t) in &self.consts {
            if let Some(v) = &t.konst {
                callee_env.insert(n.clone(), PureEval::Value(v.clone()));
            }
        }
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
            let cands: Vec<&str> = self.schema.nodes.keys().map(String::as_str).collect();
            self.diag(
                "CCP0202",
                call_span,
                format!(
                    "undefined node class `{class}`{}",
                    suggestion_suffix(class, &cands)
                ),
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
        let mut has_positional = false;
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
                has_positional = true;
                self.diag_positional(arg.value.span);
                continue;
            };
            let name_span = arg.name_span.unwrap_or(arg.value.span);
            if !seen.insert(an.clone()) {
                self.diag("CCP0305", name_span, format!("duplicate argument `{an}`"));
                continue;
            }
            arg_tys.insert(an.clone(), typed.ty.clone());
            let expandable = autogrow_expandable(&arg.value, &typed);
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
                        self.check_arg_against_spec(
                            class,
                            spec,
                            &typed,
                            arg.value.span,
                            expandable,
                        );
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
                                    expandable,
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
                        let cands: Vec<&str> = spec_map.keys().copied().collect();
                        self.diag(
                            "CCP0304",
                            name_span,
                            format!(
                                "`{class}` has no input `{an}`{}",
                                suggestion_suffix(an, &cands)
                            ),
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
            // 位置引数がある呼び出しでは必須欠落を重ねない (CCP0106 が原因)。
            if !seen.contains(&req.name) && !has_positional {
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
                            tpl.min == 0 || dyn_group_subs.iter().any(|s| s.parent == req.name)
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
            if let Some((_, input_names)) = node.matchtype_outputs.iter().find(|(i, _)| *i == idx) {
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
            self.check_arg_against_spec(class, &tmp, &s.typed, s.value_span, s.expandable);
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
                    self.check_arg_against_spec(
                        class,
                        &tmp,
                        &entry.typed,
                        entry.value_span,
                        entry.expandable,
                    );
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
                self.check_arg_against_spec(
                    class,
                    &tmp,
                    &entry.typed,
                    entry.value_span,
                    entry.expandable,
                );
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

    fn check_arg_against_spec(
        &mut self,
        class: &str,
        spec: &InputSpec,
        typed: &Typed,
        span: Span,
        expandable: bool,
    ) {
        match &spec.kind {
            InputKind::Socket { ty } => self.check_socket(class, &spec.name, ty, typed, span),
            InputKind::Widget { ty, spec: wspec } => {
                self.check_widget(class, &spec.name, ty, wspec, typed, span, expandable)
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
        expandable: bool,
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
                    // 展開できない実行時リストは低下層でも落ちるため、
                    // `check` 時点で同じ CCP0314 を出して一致させる。
                    if !expandable {
                        self.diag(
                            "CCP0314",
                            span,
                            format!(
                                "{ctx}: autogrow input expects a list literal or a compile-time constant list; a runtime list value (e.g. a list parameter) cannot be expanded because its length is unknown at compile time"
                            ),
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
                                format!(
                                    "{ctx}: value `{v}` is out of range {}",
                                    fmt_range_i64(smin, smax)
                                ),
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
                                format!(
                                    "{ctx}: integer range is not within {}",
                                    fmt_range_i64(smin, smax)
                                ),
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
                                format!(
                                    "{ctx}: value `{v}` is out of range {}",
                                    fmt_range_f64(smin, smax, false)
                                ),
                            );
                        }
                    }
                    (_, Some(ConstValue::Int(v))) => {
                        if !raw && out_of_range_f64(*v as f64, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!(
                                    "{ctx}: value `{v}` is out of range {}",
                                    fmt_range_f64(smin, smax, false)
                                ),
                            );
                        }
                    }
                    (Ty::Float, _) => {}
                    (Ty::RefinedFloat { min, max, .. }, _) => {
                        if !raw && !f64_subset(*min, *max, smin, smax) {
                            self.diag(
                                "CCP0307",
                                span,
                                format!(
                                    "{ctx}: float range is not within {}",
                                    fmt_range_f64(smin, smax, false)
                                ),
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
                                format!(
                                    "{ctx}: integer range is not within {}",
                                    fmt_range_f64(smin, smax, false)
                                ),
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
                        self.diag(
                            "CCP0306",
                            span,
                            format!(
                                "{ctx} has no variant `{s}`{}",
                                enum_variant_suffix(s, options)
                            ),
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
                        format!(
                            "{what}: value `{v}` is out of range {}",
                            fmt_range_i64(*min, *max)
                        ),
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
                        format!(
                            "{what}: value `{v}` is out of range {}",
                            fmt_range_f64(*min, *max, *max_exclusive)
                        ),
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
                        format!(
                            "{what}: value `{v}` is out of range {}",
                            fmt_range_f64(*min, *max, *max_exclusive)
                        ),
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
                        format!(
                            "{what}: `{s}` is not a valid variant{}",
                            enum_variant_suffix(s, options)
                        ),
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

/// 診断文用の範囲表示 (`16..=16384`、`-1..`、`..=5`、両端なしは `..`)。
/// 従来の `Some(16)..=Some(16384)` という Rust Debug 漏れを出さない。
fn fmt_range_i64(min: Option<i64>, max: Option<i64>) -> String {
    match (min, max) {
        (Some(a), Some(b)) => format!("{a}..={b}"),
        (Some(a), None) => format!("{a}.."),
        (None, Some(b)) => format!("..={b}"),
        (None, None) => "..".to_owned(),
    }
}

/// 診断文用の浮動小数範囲表示 (`0.0..=1.0`、排他上限は `0.0..<1.0`)。
fn fmt_range_f64(min: Option<f64>, max: Option<f64>, max_exclusive: bool) -> String {
    let sep = if max_exclusive { "..<" } else { "..=" };
    match (min, max) {
        (Some(a), Some(b)) => format!("{}{sep}{}", fmt_const_float(a), fmt_const_float(b)),
        (Some(a), None) => format!("{}..", fmt_const_float(a)),
        (None, Some(b)) => format!(
            "{sep}{}",
            fmt_const_float(b),
            sep = if max_exclusive { "..<" } else { "..=" }
        ),
        (None, None) => "..".to_owned(),
    }
}

/// Damerau–Levenshtein (最適文字列アライメント) 距離。大文字小文字は無視する。
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().map(|c| c.to_ascii_lowercase()).collect();
    let b: Vec<char> = b.chars().map(|c| c.to_ascii_lowercase()).collect();
    let (n, m) = (a.len(), b.len());
    if n == 0 {
        return m;
    }
    if m == 0 {
        return n;
    }
    let mut d: Vec<Vec<usize>> = (0..=n)
        .map(|i| {
            (0..=m)
                .map(|j| {
                    if i == 0 {
                        j
                    } else if j == 0 {
                        i
                    } else {
                        0
                    }
                })
                .collect()
        })
        .collect();
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[n][m]
}

/// 名前に近い候補があれば「did you mean」用に最良の 1 件を返す。
/// 接頭辞一致 (大小無視) は距離 0 扱い、距離の閾値は長さ比例。
fn did_you_mean<'a>(name: &str, candidates: &[&'a str]) -> Option<&'a str> {
    let lower = name.to_ascii_lowercase();
    let max_dist = (name.chars().count() / 3).max(2);
    let mut best: Option<(usize, &str)> = None;
    for &cand in candidates {
        let cl = cand.to_ascii_lowercase();
        let dist = if cl.starts_with(&lower) || lower.starts_with(&cl) {
            0
        } else {
            edit_distance(name, cand)
        };
        if dist > max_dist {
            continue;
        }
        let take = match best {
            None => true,
            Some((bd, bc)) => dist < bd || (dist == bd && cand < bc),
        };
        if take {
            best = Some((dist, cand));
        }
    }
    best.map(|(_, c)| c)
}

/// 「; did you mean `X`?」接尾辞 (候補が無ければ空)。
fn suggestion_suffix(name: &str, candidates: &[&str]) -> String {
    match did_you_mean(name, candidates) {
        Some(c) => format!("; did you mean `{c}`?"),
        None => String::new(),
    }
}

/// 列挙値エラー用: 近い候補 + (候補が少ないときは一覧、多いときは総数)。
fn enum_variant_suffix(value: &str, options: &[SchemaConst]) -> String {
    let strs: Vec<&str> = options
        .iter()
        .filter_map(|o| match o {
            SchemaConst::Str(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    let mut out = suggestion_suffix(value, &strs);
    if !strs.is_empty() && strs.len() <= 8 {
        out += &format!(" (available: {})", strs.join(", "));
    } else if !strs.is_empty() && out.is_empty() {
        out += &format!(" ({} variants)", strs.len());
    }
    out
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
mod tests;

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
//!
//! モジュール構成:
//! - [`types`]: 内部データ型・字句スコープ環境 (`Env`)・`Checker` 状態
//! - [`analysis`]: AST の静的解析 (呼び出し収集・出力有無・代入名前)
//! - [`diag`]: 診断送出と `@allow` 抑制 / 未使用束縛の警告
//! - [`decl`] / [`ui`]: 宣言・属性・型式 / `@ui` ヒント・既定値・トグル/color エイリアス
//! - [`stmt`] / [`expr`]: 文・`if` 条件 / 式・演算・f-string
//! - [`call`] / [`builtins`]: 呼び出し・ユーザー宣言 / math・string ライブラリ
//! - [`pure`]: 定数伝播のための純粋式抽象評価
//! - [`node`] / [`spec`]: ノード呼び出し・DYNAMICCOMBO/GROUP / スキーマ入力照合
//! - [`assignable`] / [`util`]: 代入可能性と型の部分集合判定 / 小さな共通ヘルパ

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

use crate::{const_ty, fmt_const_float, schema_const_to_graph, Ty};

mod analysis;
mod assignable;
mod builtins;
mod call;
mod decl;
mod diag;
mod expr;
mod node;
mod pure;
mod spec;
mod stmt;
mod types;
mod ui;
mod util;

use analysis::*;
use types::*;
use util::*;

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
        param_defaults: HashMap::new(),
        const_param_mode: false,
        bool_toggle_defaults: HashMap::new(),
        bool_toggle_missing: HashSet::new(),
        toggle_aliases: HashMap::new(),
        toggle_aliases_missing: HashSet::new(),
        color_params: HashSet::new(),
        color_formats: HashMap::new(),
        color_aliases: HashMap::new(),
        allow_stack: Vec::new(),
        consts: Vec::new(),
        enum_types: HashMap::new(),
    };

    // 名前付き enum 型の収集 (issue #49。宣言シグネチャより先に解決できるようにする)。
    for item in &file.items {
        if let Item::Enum(e) = item {
            checker.check_attrs(&e.attrs, "enum");
            if checker.enum_types.contains_key(&e.name) {
                checker.diag(
                    "CCP0206",
                    e.name_span,
                    format!("duplicate definition of enum `{}`", e.name),
                );
                continue;
            }
            let mut seen: HashSet<&str> = HashSet::new();
            for (variant, vspan) in &e.variants {
                if !seen.insert(variant.as_str()) {
                    checker.diag(
                        "CCP0206",
                        *vspan,
                        format!("duplicate variant `{variant}` in enum `{}`", e.name),
                    );
                }
            }
            checker.enum_types.insert(
                e.name.clone(),
                e.variants.iter().map(|(v, _)| v.clone()).collect(),
            );
        }
    }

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
                            checker.resolve_ty(&p.ty),
                            p.default.is_some(),
                        )
                    })
                    .collect(),
                ret: d
                    .ret_ty
                    .as_ref()
                    .map(|rt| checker.resolve_ty(rt))
                    .unwrap_or(Ty::Unknown),
            };
            if checker.sigs.contains_key(&d.name) || checker.enum_types.contains_key(&d.name) {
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
                || checker.enum_types.contains_key(&c.name)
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
            let declared = c.ty.as_ref().map(|t| checker.resolve_ty(t));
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

#[cfg(test)]
mod tests;

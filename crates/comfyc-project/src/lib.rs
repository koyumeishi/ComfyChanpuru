//! ファイルベースのプロジェクト読み込み: 複数ファイル (モジュール) と共有ライブラリ。
//!
//! 言語仕様 (`docs/spec/language.md` §11):
//! - `use a.b.c as x;` のうち `comfy.*` でないパスは **ユーザー モジュール** を指す。
//!   ドット区切りはファイルパスへ写像され、`.chanpuru` ファイルへ解決される
//!   (探索順: 取り込み元ファイルのディレクトリ → エントリファイルのディレクトリ →
//!   `--lib-path` / `$COMFYC_LIB_PATH` のディレクトリ。各々に `<path>.chanpuru` と
//!   `<path>/mod.chanpuru` の2候補を当てる)。
//! - 他モジュールから呼べるのは `pub` 宣言のみ (`pub fn` / `pub graph`)。
//!   同一ファイル内からの呼び出しは従来どおり `pub` の有無を問わない。
//! - エントリファイルが最初のグラフ宣言の所属ファイルになる。
//!
//! 実装上の注意: 本クレートは読み込んだ全モジュールを1つの合成 `File` へ
//! マージして返す (他モジュール宣言のリネームと修飾呼び出しの書き換え、
//! 取り込み元ごとの Span シフト)。型検査 (`comfyc-typeck`) と低下
//! (`comfyc-graph`) は従来の単一 `File` API のまま使え、ノード id も
//! エントリのグラフ名基準で従来と一致する。診断の Span はファイルごとに
//! シフトされるため、表示側は [`Project::locate`] で元のファイルへ戻す。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use comfyc_syntax::ast::*;
use comfyc_syntax::Diagnostic;

/// 読み込んだ1ファイル分の情報。
#[derive(Debug, Clone)]
pub struct SourceFile {
    /// 表示用パス (解決に使った候補パス。絶対とは限らない)。
    pub path: PathBuf,
    /// モジュールキー (ドット区切り。エントリは空文字列)。
    pub module: String,
    /// ファイル全文。
    pub text: String,
    /// パース済み AST (リネーム前の元 AST)。
    pub ast: File,
    /// このファイルのパース診断。
    pub parse_diags: Vec<Diagnostic>,
    /// 合成 File におけるこのファイルの Span 基底オフセット。
    pub base: usize,
}

/// ファイル帰属つき診断 (Span は元のファイル基準)。
#[derive(Debug, Clone, PartialEq)]
pub struct FileDiagnostic {
    pub file_index: usize,
    pub diag: Diagnostic,
}

/// 読み込み済みプロジェクト全体。
#[derive(Debug)]
pub struct Project {
    pub files: Vec<SourceFile>,
    /// 型検査・低下に渡す合成 AST (エントリの項目が先頭)。
    pub merged: File,
    /// パース診断 + モジュール解決の診断 (ファイル帰属つき)。
    pub diagnostics: Vec<FileDiagnostic>,
    /// ファイルごとの宣言名リネーム表 (元名 → 合成名)。
    renames: Vec<HashMap<String, String>>,
}

/// エントリ読み込みの失敗 (CLI の終了コード 2 に対応)。
#[derive(Debug)]
pub enum LoadError {
    Io { path: PathBuf, error: String },
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Io { path, error } => write!(f, "cannot read {}: {error}", path.display()),
        }
    }
}

impl std::error::Error for LoadError {}

/// 組み込み名前空間 (`comfy.std` / `comfy.math` 等) のパスか。
/// `comfy.*` 配下は予約されており、ユーザー モジュール名には使えない。
pub fn is_builtin_namespace(path: &[String]) -> bool {
    path.first().is_some_and(|s| s == "comfy")
}

/// 組み込み名前空間のパスの文字列判定 (`comfy.math` 等)。
pub fn is_builtin_path_str(path: &str) -> bool {
    path == "comfy" || path.starts_with("comfy.")
}

impl Project {
    /// エントリファイル (常に files[0])。
    pub fn entry(&self) -> &SourceFile {
        &self.files[0]
    }

    /// 合成 Span を (ファイル番号, 元ファイル基準の Span) へ戻す。
    pub fn locate(&self, span: Span) -> (usize, Span) {
        let mut idx = 0;
        for (i, f) in self.files.iter().enumerate() {
            if span.start >= f.base {
                idx = i;
            }
        }
        let base = self.files[idx].base;
        let start = span.start.saturating_sub(base);
        let end = span.end.saturating_sub(base).max(start);
        (idx, Span::new(start, end))
    }

    /// 元の宣言名 (ファイル番号 + 名前) の合成名を返す。
    pub fn merged_decl_name(&self, file_index: usize, name: &str) -> Option<String> {
        self.renames.get(file_index)?.get(name).cloned()
    }

    /// グラフ宣言を探す (ファイル順 = エントリ優先、宣言順)。
    /// `name` 省略時は最初に見つかった `graph` 宣言。
    /// 戻り値は (ファイル番号, 元の宣言名)。
    pub fn find_graph(&self, name: Option<&str>) -> Option<(usize, String)> {
        for (i, f) in self.files.iter().enumerate() {
            for item in &f.ast.items {
                if let Item::Decl(d) = item {
                    if d.kind == DeclKind::Graph && name.is_none_or(|n| n == d.name) {
                        return Some((i, d.name.clone()));
                    }
                }
            }
        }
        None
    }

    /// 診断全体 (パース + ローダ) にエラーがあるか。
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.diag.severity == Severity::Error)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum AliasKind {
    /// 組み込み名前空間 (`comfy.std` 等)。マージ時にエイリアス衝突を解消する。
    Builtin,
    /// ユーザー モジュール (ファイル番号)。
    Module(usize),
    /// 解決できなかったモジュール (CCP0204 診断済み)。
    Missing,
}

/// モジュールパスを候補ファイルパスへ写像する (探索順は呼び出し側が roots で与える)。
fn module_candidates(roots: &[PathBuf], segments: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        let mut direct = root.clone();
        for seg in segments {
            direct.push(seg);
        }
        let mut direct_file = direct.clone();
        direct_file.set_extension("chanpuru");
        out.push(direct_file);
        let mut mod_file = direct.clone();
        mod_file.push("mod.chanpuru");
        out.push(mod_file);
    }
    out
}

/// エントリファイルを起点に依存モジュールを再帰的に読み込み、合成 File を作る。
///
/// `lib_paths` は追加の探索ルート (`--lib-path` と `$COMFYC_LIB_PATH`)。
/// エントリ自体の読み込み失敗だけが `Err` で、モジュール未発見・`pub` 違反などは
/// [`Project::diagnostics`] に診断として集まる (コンパイルエラーとして扱う)。
pub fn load_project(entry: &Path, lib_paths: &[PathBuf]) -> Result<Project, LoadError> {
    let entry_text = std::fs::read_to_string(entry).map_err(|e| LoadError::Io {
        path: entry.to_path_buf(),
        error: e.to_string(),
    })?;
    Ok(load_project_inner(
        entry.to_path_buf(),
        entry_text,
        lib_paths,
    ))
}

/// エントリのテキストをメモリから読み込む版 (LSP / Web エディタ用)。
///
/// `entry_path` は仮想パスであり、依存モジュールの探索ルート
/// (取り込み元ディレクトリ) と診断表示に使われる。実在するファイルの
/// パスを渡せば、バッファ未保存の編集を含めても同一ファイル判定 (正規化) が効く。
/// 依存モジュールは `entry_path` のディレクトリ周辺の実ファイルから読まれる。
pub fn load_project_from_source(
    entry_path: PathBuf,
    entry_text: String,
    lib_paths: &[PathBuf],
) -> Project {
    load_project_inner(entry_path, entry_text, lib_paths)
}

fn load_project_inner(entry_path: PathBuf, entry_text: String, lib_paths: &[PathBuf]) -> Project {
    let entry = &entry_path;
    let entry_dir = entry
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let (entry_ast, entry_parse_diags) = comfyc_syntax::parse_source(&entry_text);
    let mut files: Vec<SourceFile> = vec![SourceFile {
        path: entry.to_path_buf(),
        module: String::new(),
        text: entry_text,
        ast: entry_ast,
        parse_diags: entry_parse_diags,
        base: 0,
    }];

    let mut diagnostics: Vec<FileDiagnostic> = Vec::new();
    let mut by_canonical: HashMap<PathBuf, usize> = HashMap::new();
    let entry_canonical = canonical_or_self(entry);
    by_canonical.insert(entry_canonical, 0);

    // ファイルごとのエイリアス解決結果 (元エイリアス → 種類)。
    let mut alias_maps: Vec<HashMap<String, AliasKind>> = vec![HashMap::new()];

    let mut idx = 0;
    while idx < files.len() {
        let importer_path = files[idx].path.clone();
        let importer_dir = importer_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let mut roots: Vec<PathBuf> = Vec::new();
        for r in [&importer_dir, &entry_dir] {
            if !roots.contains(r) {
                roots.push(r.clone());
            }
        }
        for r in lib_paths {
            if !roots.contains(r) {
                roots.push(r.clone());
            }
        }

        let items = files[idx].ast.items.clone();
        let mut alias_map: HashMap<String, AliasKind> = HashMap::new();
        for item in &items {
            let Item::Use(u) = item else { continue };
            for a in &u.attrs {
                diagnostics.push(FileDiagnostic {
                    file_index: idx,
                    diag: Diagnostic::error(
                        "CCP0209",
                        a.name_span,
                        format!("unknown or misplaced attribute `@{}` on use", a.name),
                    ),
                });
            }
            let alias = u
                .alias
                .clone()
                .or_else(|| u.path.last().cloned())
                .unwrap_or_default();
            if alias.is_empty() {
                continue;
            }
            if alias_map.contains_key(&alias) {
                diagnostics.push(FileDiagnostic {
                    file_index: idx,
                    diag: Diagnostic::error(
                        "CCP0206",
                        u.alias_span.unwrap_or(u.span),
                        format!("duplicate `use` alias `{alias}`"),
                    ),
                });
                continue;
            }
            if is_builtin_namespace(&u.path) {
                alias_map.insert(alias, AliasKind::Builtin);
                continue;
            }
            // ユーザー モジュール: ファイルへ解決する。
            let dotted = u.path.join(".");
            let candidates = module_candidates(&roots, &u.path);
            let found = candidates.iter().find(|c| c.is_file()).cloned();
            let Some(candidate) = found else {
                diagnostics.push(FileDiagnostic {
                    file_index: idx,
                    diag: Diagnostic::error(
                        "CCP0204",
                        u.alias_span.unwrap_or(u.span),
                        format!(
                            "module `{dotted}` not found: no `{}.chanpuru` under {} \
                             (searched relative to the importing file, the entry file, \
                             and --lib-path directories)",
                            u.path.last().cloned().unwrap_or_default(),
                            importer_path.display()
                        ),
                    ),
                });
                alias_map.insert(alias, AliasKind::Missing);
                continue;
            };
            let canonical = canonical_or_self(&candidate);
            if let Some(&existing) = by_canonical.get(&canonical) {
                alias_map.insert(alias, AliasKind::Module(existing));
                continue;
            }
            match std::fs::read_to_string(&candidate) {
                Ok(text) => {
                    let (ast, parse_diags) = comfyc_syntax::parse_source(&text);
                    let new_index = files.len();
                    by_canonical.insert(canonical, new_index);
                    files.push(SourceFile {
                        path: candidate,
                        module: dotted,
                        text,
                        ast,
                        parse_diags,
                        base: 0,
                    });
                    alias_maps.push(HashMap::new());
                    alias_map.insert(alias, AliasKind::Module(new_index));
                }
                Err(e) => {
                    diagnostics.push(FileDiagnostic {
                        file_index: idx,
                        diag: Diagnostic::error(
                            "CCP0204",
                            u.alias_span.unwrap_or(u.span),
                            format!("cannot read module file {}: {e}", candidate.display()),
                        ),
                    });
                    alias_map.insert(alias, AliasKind::Missing);
                }
            }
        }
        alias_maps[idx] = alias_map;
        idx += 1;
    }

    // パース診断をファイル帰属つきで先頭へ集める。
    for (i, f) in files.iter().enumerate() {
        for d in &f.parse_diags {
            diagnostics.push(FileDiagnostic {
                file_index: i,
                diag: d.clone(),
            });
        }
    }

    // ---- リネーム表 (エントリは恒等、依存モジュールは一意名) ----
    let mut taken: HashSet<String> = HashSet::new();
    for item in &files[0].ast.items {
        if let Item::Decl(d) = item {
            taken.insert(d.name.clone());
        }
    }
    let mut renames: Vec<HashMap<String, String>> = Vec::with_capacity(files.len());
    renames.push(
        files[0]
            .ast
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Decl(d) => Some((d.name.clone(), d.name.clone())),
                _ => None,
            })
            .collect(),
    );
    for f in files.iter().skip(1) {
        let prefix = format!("__{}__", f.module.replace('.', "_"));
        let mut map: HashMap<String, String> = HashMap::new();
        for item in &f.ast.items {
            let Item::Decl(d) = item else { continue };
            if map.contains_key(&d.name) {
                continue;
            }
            let mut candidate = format!("{prefix}{}", d.name);
            let mut n = 2;
            while taken.contains(&candidate) {
                candidate = format!("{prefix}{}_{n}", d.name);
                n += 1;
            }
            taken.insert(candidate.clone());
            map.insert(d.name.clone(), candidate);
        }
        renames.push(map);
    }

    // ---- エクスポート表 (名前 → (pub か, 合成名)) ----
    let exports: Vec<HashMap<String, (bool, String)>> = files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut m: HashMap<String, (bool, String)> = HashMap::new();
            for item in &f.ast.items {
                if let Item::Decl(d) = item {
                    m.entry(d.name.clone()).or_insert_with(|| {
                        (
                            d.public,
                            renames[i]
                                .get(&d.name)
                                .cloned()
                                .unwrap_or_else(|| d.name.clone()),
                        )
                    });
                }
            }
            m
        })
        .collect();

    // ---- Span 基底 (ファイル順にテキスト長 + 区切りで積む) ----
    let mut base = 0usize;
    for f in files.iter_mut() {
        f.base = base;
        base += f.text.len() + 1;
    }

    // ---- マージ ----
    let module_keys: Vec<String> = files.iter().map(|f| f.module.clone()).collect();
    let mut merged_items: Vec<Item> = Vec::new();
    // 組み込みエイリアス (合成名 → パス文字列) で衝突を解消する。
    let mut merged_builtin_aliases: HashMap<String, String> = HashMap::new();
    // 同一 (合成エイリアス, パス) の組み込み use は合成へ1件だけ載せる
    // (各ファイルが `use comfy.std as n;` と書くため。重複させると
    // 型検査側が CCP0206 (重複エイリアス) を出してしまう)。
    let mut emitted_builtin: HashSet<(String, String)> = HashSet::new();

    for i in 0..files.len() {
        let file_base = files[i].base;
        let alias_map = &alias_maps[i];

        // このファイルの組み込みエイリアスの合成名を決める (元名 → 合成名)。
        let mut builtin_remap: HashMap<String, String> = HashMap::new();
        for item in &files[i].ast.items.clone() {
            let Item::Use(u) = item else { continue };
            if !is_builtin_namespace(&u.path) {
                continue;
            }
            let orig = u
                .alias
                .clone()
                .or_else(|| u.path.last().cloned())
                .unwrap_or_default();
            if orig.is_empty() || builtin_remap.contains_key(&orig) {
                continue;
            }
            let path_str = u.path.join(".");
            let merged_alias = match merged_builtin_aliases.get(&orig) {
                Some(existing) if *existing == path_str => orig.clone(),
                Some(_) => {
                    let mut fresh = format!("__m{i}_{orig}");
                    while merged_builtin_aliases.contains_key(&fresh) {
                        fresh.push('_');
                    }
                    fresh
                }
                None => orig.clone(),
            };
            merged_builtin_aliases.insert(merged_alias.clone(), path_str);
            builtin_remap.insert(orig, merged_alias);
        }

        let mut ctx = RewriteCtx {
            file_index: i,
            renames: &renames[i],
            alias_map,
            builtin_remap: &builtin_remap,
            exports: &exports,
            module_keys: &module_keys,
            diagnostics: &mut diagnostics,
        };

        for item in files[i].ast.items.clone() {
            match item {
                Item::Use(u) => {
                    if !is_builtin_namespace(&u.path) {
                        continue; // ユーザー モジュールの use は合成へ載せない
                    }
                    let mut u = u;
                    let orig = u
                        .alias
                        .clone()
                        .or_else(|| u.path.last().cloned())
                        .unwrap_or_default();
                    let merged_alias = builtin_remap
                        .get(&orig)
                        .cloned()
                        .unwrap_or_else(|| orig.clone());
                    if !emitted_builtin.insert((merged_alias.clone(), u.path.join("."))) {
                        continue;
                    }
                    if merged_alias != orig {
                        u.alias = Some(merged_alias);
                    }
                    shift_use(&mut u, file_base);
                    merged_items.push(Item::Use(u));
                }
                Item::Decl(mut d) => {
                    if let Some(renamed) = renames[i].get(&d.name).cloned() {
                        d.name = renamed;
                    }
                    ctx.rewrite_decl(&mut d);
                    shift_decl(&mut d, file_base);
                    merged_items.push(Item::Decl(d));
                }
            }
        }
    }

    Project {
        files,
        merged: File {
            items: merged_items,
        },
        diagnostics,
        renames,
    }
}

fn canonical_or_self(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

// ---------------------------------------------------------------------------
// 書き換え (修飾呼び出し → 裸呼び出し、組み込みエイリアス付け替え)
// ---------------------------------------------------------------------------

struct RewriteCtx<'a> {
    file_index: usize,
    renames: &'a HashMap<String, String>,
    alias_map: &'a HashMap<String, AliasKind>,
    builtin_remap: &'a HashMap<String, String>,
    exports: &'a [HashMap<String, (bool, String)>],
    module_keys: &'a [String],
    diagnostics: &'a mut Vec<FileDiagnostic>,
}

enum CallAction {
    /// 何もしない (通常の再帰でよい)。
    None,
    /// 組み込みエイリアスを付け替えた。
    BuiltinAlias(String),
    /// モジュール宣言への裸呼び出しへ書き換えた。
    BareCall(String),
}

impl<'a> RewriteCtx<'a> {
    fn diag(&mut self, code: &str, span: Span, message: String) {
        self.diagnostics.push(FileDiagnostic {
            file_index: self.file_index,
            diag: Diagnostic::error(code, span, message),
        });
    }

    /// 呼び出し callee の書き換え要否を判定する。
    /// 色メソッド (`to_str` / `to_int`) はエイリアス名と衝突しても
    /// レシーバ側のメソッドとして優先されるため対象外にする。
    fn classify_qualified_call(&mut self, callee: &Expr) -> CallAction {
        // 裸呼び出し: 同一ファイルの宣言への呼び出しはリネーム表で付け替える
        // (組込み `fixed` / `increment` は型検査側で優先されるため除く)。
        if let ExprKind::Ident(name) = &callee.kind {
            if name != "fixed" && name != "increment" {
                if let Some(renamed) = self.renames.get(name) {
                    return CallAction::BareCall(renamed.clone());
                }
            }
            return CallAction::None;
        }
        let ExprKind::Field {
            base,
            name,
            name_span,
        } = &callee.kind
        else {
            return CallAction::None;
        };
        if name == "to_str" || name == "to_int" {
            return CallAction::None;
        }
        let ExprKind::Ident(alias) = &base.kind else {
            return CallAction::None;
        };
        match self.alias_map.get(alias).cloned() {
            None => CallAction::None,
            Some(AliasKind::Builtin) => match self.builtin_remap.get(alias) {
                Some(merged) => CallAction::BuiltinAlias(merged.clone()),
                None => CallAction::None,
            },
            Some(AliasKind::Missing) => CallAction::None, // CCP0204 診断済み
            Some(AliasKind::Module(target)) => {
                let key = self.module_keys.get(target).cloned().unwrap_or_default();
                match self.exports[target].get(name.as_str()) {
                    Some((public, renamed)) if *public || target == self.file_index => {
                        CallAction::BareCall(renamed.clone())
                    }
                    Some((_, _)) => {
                        self.diag(
                            "CCP0205",
                            *name_span,
                            format!(
                                "`{name}` is not public in module `{key}`: \
                                 add `pub` to export it for reuse from other files"
                            ),
                        );
                        CallAction::None
                    }
                    None => {
                        let available: Vec<String> = self.exports[target]
                            .iter()
                            .filter(|(_, (p, _))| *p)
                            .map(|(n, _)| n.clone())
                            .collect();
                        let mut available = available;
                        available.sort();
                        self.diag(
                            "CCP0202",
                            *name_span,
                            format!(
                                "module `{key}` has no declaration `{name}` (available pub: {})",
                                if available.is_empty() {
                                    "none".to_string()
                                } else {
                                    available.join(", ")
                                }
                            ),
                        );
                        CallAction::None
                    }
                }
            }
        }
    }

    fn rewrite_expr(&mut self, e: &mut Expr) {
        match &mut e.kind {
            ExprKind::Call { callee, args } => {
                // 修飾呼び出しの分類 (借用競合を避けるため先に決める)。
                let action = self.classify_qualified_call(callee);
                match action {
                    CallAction::BareCall(name) => {
                        let span = callee.span;
                        **callee = Expr {
                            span,
                            kind: ExprKind::Ident(name),
                        };
                    }
                    CallAction::BuiltinAlias(merged) => {
                        if let ExprKind::Field { base, .. } = &mut callee.kind {
                            if let ExprKind::Ident(alias) = &mut base.kind {
                                *alias = merged;
                            }
                        }
                    }
                    CallAction::None => {
                        self.rewrite_expr(callee);
                    }
                }
                for a in args.iter_mut() {
                    self.rewrite_expr(&mut a.value);
                }
            }
            ExprKind::Record(fields) => {
                for (_, _, value) in fields.iter_mut() {
                    self.rewrite_expr(value);
                }
            }
            ExprKind::Ident(_) => {
                // 変数参照は書き換えない (裸呼び出しは Call 分岐で処理する)。
            }
            ExprKind::Field { base, .. } => self.rewrite_expr(base),
            ExprKind::List(items) => {
                for it in items.iter_mut() {
                    self.rewrite_expr(it);
                }
            }
            ExprKind::Range { start, end, .. } => {
                self.rewrite_expr(start);
                self.rewrite_expr(end);
            }
            ExprKind::Unary { expr, .. } => self.rewrite_expr(expr),
            ExprKind::Binary { lhs, rhs, .. } => {
                self.rewrite_expr(lhs);
                self.rewrite_expr(rhs);
            }
            _ => {}
        }
    }

    fn rewrite_block(&mut self, b: &mut Block) {
        for s in b.stmts.iter_mut() {
            self.rewrite_stmt(s);
        }
        if let Some(t) = &mut b.trailing {
            self.rewrite_expr(t);
        }
    }

    fn rewrite_stmt(&mut self, s: &mut Stmt) {
        for a in s.attrs.iter_mut() {
            self.rewrite_attrs(a);
        }
        match &mut s.kind {
            StmtKind::Let { value, .. } => self.rewrite_expr(value),
            StmtKind::Expr(e) => self.rewrite_expr(e),
            StmtKind::For { iter, body, .. } => {
                self.rewrite_expr(iter);
                self.rewrite_block(body);
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                self.rewrite_expr(cond);
                self.rewrite_block(then_block);
                if let Some(eb) = else_block {
                    self.rewrite_block(eb);
                }
            }
        }
    }

    fn rewrite_attrs(&mut self, a: &mut Attr) {
        for arg in a.args.iter_mut() {
            self.rewrite_expr(&mut arg.value);
        }
    }

    fn rewrite_decl(&mut self, d: &mut Decl) {
        for a in d.attrs.iter_mut() {
            self.rewrite_attrs(a);
        }
        for p in d.params.iter_mut() {
            for a in p.attrs.iter_mut() {
                self.rewrite_attrs(a);
            }
            if let Some(def) = &mut p.default {
                self.rewrite_expr(def);
            }
        }
        self.rewrite_block(&mut d.body);
    }
}

// ---------------------------------------------------------------------------
// Span シフト (合成 File 用: ファイルごとに基底をずらす)
// ---------------------------------------------------------------------------

fn shift(span: &mut Span, base: usize) {
    span.start += base;
    span.end += base;
}

fn shift_type(t: &mut TypeExpr, base: usize) {
    shift(&mut t.span, base);
    match &mut t.kind {
        TypeKind::Name(_) => {}
        TypeKind::Generic { arg, .. } => shift_type(arg, base),
        TypeKind::Refined { .. } => {}
        TypeKind::Tuple(items) => {
            for it in items.iter_mut() {
                shift_type(it, base);
            }
        }
        TypeKind::Record(fields) => {
            for (_, nspan, fty) in fields.iter_mut() {
                shift(nspan, base);
                shift_type(fty, base);
            }
        }
    }
}

fn shift_expr(e: &mut Expr, base: usize) {
    shift(&mut e.span, base);
    match &mut e.kind {
        ExprKind::Field {
            base: b, name_span, ..
        } => {
            shift_expr(b, base);
            shift(name_span, base);
        }
        ExprKind::Call { callee, args } => {
            shift_expr(callee, base);
            for a in args.iter_mut() {
                if let Some(ns) = &mut a.name_span {
                    shift(ns, base);
                }
                shift_expr(&mut a.value, base);
            }
        }
        ExprKind::List(items) => {
            for it in items.iter_mut() {
                shift_expr(it, base);
            }
        }
        ExprKind::Record(fields) => {
            for (_, name_span, value) in fields.iter_mut() {
                shift(name_span, base);
                shift_expr(value, base);
            }
        }
        ExprKind::Range { start, end, .. } => {
            shift_expr(start, base);
            shift_expr(end, base);
        }
        ExprKind::Unary { expr, .. } => shift_expr(expr, base),
        ExprKind::Binary { lhs, rhs, .. } => {
            shift_expr(lhs, base);
            shift_expr(rhs, base);
        }
        _ => {}
    }
}

fn shift_attrs(attrs: &mut [Attr], base: usize) {
    for a in attrs.iter_mut() {
        shift(&mut a.name_span, base);
        for arg in a.args.iter_mut() {
            if let Some(ns) = &mut arg.name_span {
                shift(ns, base);
            }
            shift_expr(&mut arg.value, base);
        }
    }
}

fn shift_block(b: &mut Block, base: usize) {
    for s in b.stmts.iter_mut() {
        shift(&mut s.span, base);
        shift_attrs(&mut s.attrs, base);
        match &mut s.kind {
            StmtKind::Let {
                name_span,
                ty,
                value,
                ..
            } => {
                shift(name_span, base);
                if let Some(t) = ty {
                    shift_type(t, base);
                }
                shift_expr(value, base);
            }
            StmtKind::Expr(e) => shift_expr(e, base),
            StmtKind::For {
                var_span,
                iter,
                body,
                ..
            } => {
                shift(var_span, base);
                shift_expr(iter, base);
                shift_block(body, base);
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                shift_expr(cond, base);
                shift_block(then_block, base);
                if let Some(eb) = else_block {
                    shift_block(eb, base);
                }
            }
        }
    }
    if let Some(t) = &mut b.trailing {
        shift_expr(t, base);
    }
}

fn shift_decl(d: &mut Decl, base: usize) {
    shift(&mut d.span, base);
    shift(&mut d.name_span, base);
    shift_attrs(&mut d.attrs, base);
    for p in d.params.iter_mut() {
        shift(&mut p.span, base);
        shift(&mut p.name_span, base);
        shift_attrs(&mut p.attrs, base);
        shift_type(&mut p.ty, base);
        if let Some(def) = &mut p.default {
            shift_expr(def, base);
        }
    }
    if let Some(rt) = &mut d.ret_ty {
        shift_type(rt, base);
    }
    shift_block(&mut d.body, base);
}

fn shift_use(u: &mut UseDecl, base: usize) {
    shift(&mut u.span, base);
    if let Some(s) = &mut u.alias_span {
        shift(s, base);
    }
    shift_attrs(&mut u.attrs, base);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("comfyc-project-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write(dir: &Path, rel: &str, content: &str) -> PathBuf {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        let mut f = std::fs::File::create(&path).expect("create file");
        f.write_all(content.as_bytes()).expect("write file");
        path
    }

    fn codes(project: &Project) -> Vec<String> {
        project
            .diagnostics
            .iter()
            .map(|d| d.diag.code.clone())
            .collect()
    }

    fn decl_names(project: &Project) -> Vec<String> {
        project
            .merged
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Decl(d) => Some(d.name.clone()),
                _ => None,
            })
            .collect()
    }

    const IMAGE_OPS: &str = r#"use comfy.std as n;
fn clamp_factor(f: float) -> float {
    f
}
pub fn scale_by(img: Image, factor: float) -> Image {
    let f = clamp_factor(f = factor);
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = f)
}
"#;

    #[test]
    fn sibling_and_transitive_imports_merge() {
        let dir = test_dir("transitive");
        write(&dir, "image_ops.chanpuru", IMAGE_OPS);
        write(
            &dir,
            "pipeline.chanpuru",
            "use comfy.std as n;\nuse image_ops as ops;\npub fn go(img: Image) -> Image {\n    ops.scale_by(img = img, factor = 2.0)\n}\n",
        );
        let entry = write(
            &dir,
            "app.chanpuru",
            "use comfy.std as n;\nuse pipeline as pipe;\npub graph app() -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    pipe.go(img = img.image)\n}\n",
        );
        let project = load_project(&entry, &[]).expect("load project");
        assert_eq!(project.files.len(), 3, "files: {:?}", codes(&project));
        assert!(
            project.diagnostics.is_empty(),
            "diags: {:?}",
            project.diagnostics
        );
        let names = decl_names(&project);
        // エントリは恒等名、ライブラリ側はモジュール接頭辞つきリネーム。
        assert!(names.contains(&"app".to_string()), "{names:?}");
        assert!(names.iter().any(|n| n.ends_with("scale_by")), "{names:?}");
        assert!(
            names.iter().any(|n| n.ends_with("clamp_factor")),
            "{names:?}"
        );
        assert!(names.iter().any(|n| n.ends_with("go")), "{names:?}");
        // ユーザー モジュールの use は合成に載らない。
        for item in &project.merged.items {
            if let Item::Use(u) = item {
                assert!(
                    is_builtin_namespace(&u.path),
                    "user use leaked: {:?}",
                    u.path
                );
            }
        }
        // find_graph はエントリを優先する。
        assert_eq!(project.find_graph(None), Some((0, "app".to_string())));
    }

    #[test]
    fn missing_module_is_ccp0204() {
        let dir = test_dir("missing");
        let entry = write(
            &dir,
            "app.chanpuru",
            "use comfy.std as n;\nuse nope as nope;\npub graph app() -> Image {\n    n.LoadImage(image = \"x.png\")\n}\n",
        );
        let project = load_project(&entry, &[]).expect("load project");
        let cs = codes(&project);
        assert!(cs.contains(&"CCP0204".to_string()), "{cs:?}");
        assert_eq!(project.diagnostics[0].file_index, 0);
    }

    #[test]
    fn private_access_is_ccp0205_and_missing_export_is_ccp0202() {
        let dir = test_dir("visibility");
        write(&dir, "lib.chanpuru", IMAGE_OPS);
        let entry = write(
            &dir,
            "app.chanpuru",
            "use comfy.std as n;\nuse lib as lib;\npub graph app() -> Image {\n    let img = n.LoadImage(image = \"x.png\");\n    lib.clamp_factor(f = 1.0);\n    lib.no_such(f = 1.0)\n}\n",
        );
        let project = load_project(&entry, &[]).expect("load project");
        let cs = codes(&project);
        assert!(cs.contains(&"CCP0205".to_string()), "{cs:?}");
        assert!(cs.contains(&"CCP0202".to_string()), "{cs:?}");
        let msg = project
            .diagnostics
            .iter()
            .find(|d| d.diag.code == "CCP0202")
            .map(|d| d.diag.message.clone())
            .unwrap_or_default();
        assert!(msg.contains("scale_by"), "available pub listed: {msg}");
    }

    #[test]
    fn lib_path_resolution() {
        let dir = test_dir("libpath");
        let libroot = dir.join("shared");
        write(
            &libroot,
            "shared_ops.chanpuru",
            "pub fn answer() -> int {\n    42\n}\n",
        );
        let entry = write(
            &dir,
            "app.chanpuru",
            "use shared_ops as ops;\npub graph app() -> int {\n    ops.answer()\n}\n",
        );
        // lib-path 無しでは解決できない。
        let proj = load_project(&entry, &[]).expect("load project");
        let cs = codes(&proj);
        assert!(cs.contains(&"CCP0204".to_string()), "{cs:?}");
        // lib-path を渡すと解決する。
        let proj = load_project(&entry, &[libroot]).expect("load project");
        assert!(proj.diagnostics.is_empty(), "diags: {:?}", proj.diagnostics);
        assert_eq!(proj.files.len(), 2);
    }

    #[test]
    fn same_named_decls_in_two_libs_do_not_collide() {
        let dir = test_dir("collision");
        write(
            &dir,
            "a.chanpuru",
            "pub fn helper(x: int) -> int {\n    x\n}\n",
        );
        write(
            &dir,
            "b.chanpuru",
            "pub fn helper(x: int) -> int {\n    x + 1\n}\n",
        );
        let entry = write(
            &dir,
            "app.chanpuru",
            "use a as a;\nuse b as b;\npub fn both() -> int {\n    a.helper(x = 1)\n}\nfn unused() -> int {\n    b.helper(x = 2)\n}\n",
        );
        let project = load_project(&entry, &[]).expect("load project");
        assert!(
            project.diagnostics.is_empty(),
            "diags: {:?}",
            project.diagnostics
        );
        let names = decl_names(&project);
        let helpers: Vec<&String> = names.iter().filter(|n| n.contains("helper")).collect();
        assert_eq!(helpers.len(), 2, "{names:?}");
        assert_ne!(helpers[0], helpers[1]);
    }

    #[test]
    fn load_from_source_resolves_disk_siblings() {
        // LSP / Web 用: エントリはバッファ中のテキスト。仮想パスは実在しない名前でもよいが、
        // 依存モジュールはそのディレクトリの実ファイルから読まれる。
        let dir = test_dir("from-source");
        write(&dir, "image_ops.chanpuru", IMAGE_OPS);
        let entry_text = "use comfy.std as n;\nuse image_ops as ops;\npub graph app() -> Image {\n    ops.scale_by(img = n.LoadImage(image = \"x.png\"), factor = 2.0)\n}\n".to_string();
        let project =
            load_project_from_source(dir.join("virtual_main.chanpuru"), entry_text.clone(), &[]);
        assert_eq!(project.files.len(), 2, "diags: {:?}", project.diagnostics);
        assert!(
            project.diagnostics.is_empty(),
            "diags: {:?}",
            project.diagnostics
        );
        assert_eq!(project.entry().text, entry_text);
        assert_eq!(project.entry().path, dir.join("virtual_main.chanpuru"));
        assert_eq!(project.files[1].module, "image_ops");
    }

    #[test]
    fn locate_maps_shifted_spans_back() {
        let dir = test_dir("locate");
        write(&dir, "lib.chanpuru", IMAGE_OPS);
        let entry = write(
            &dir,
            "app.chanpuru",
            "use lib as lib;\npub fn f() -> int {\n    lib.scale_by(img = n_image(), factor = 1.0)\n}\nfn n_image() -> Image {\n    1\n}\n",
        );
        let project = load_project(&entry, &[]).expect("load project");
        // lib 側宣言の name_span を locate すると lib ファイル基準になる。
        let lib_decl = project
            .merged
            .items
            .iter()
            .find_map(|i| match i {
                Item::Decl(d) if d.name.ends_with("scale_by") => Some(d),
                _ => None,
            })
            .expect("merged scale_by");
        let (idx, local) = project.locate(lib_decl.name_span);
        assert_eq!(idx, 1);
        let lib_text = &project.files[1].text;
        assert_eq!(&lib_text[local.start..local.end], "scale_by");
    }
}

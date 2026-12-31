//! ファイルベースのプロジェクト読み込み: 複数ファイル (モジュール) と共有ライブラリ。
//!
//! 言語仕様 (`docs/en/reference/language.md` §11):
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

/// 組み込み名前空間 (`comfy.nodes` / `math` / `string`) のパスか。
/// `comfy.*` 配下と裸の予約名 (`math` / `string`) は予約されており、
/// ユーザー モジュール名には使えない。
pub fn is_builtin_namespace(path: &[String]) -> bool {
    path.first().is_some_and(|s| s == "comfy")
        || (path.len() == 1 && matches!(path[0].as_str(), "math" | "string"))
}

/// 組み込み名前空間のパスの文字列判定 (`comfy.nodes` / `math` 等)。
pub fn is_builtin_path_str(path: &str) -> bool {
    path == "comfy" || path.starts_with("comfy.") || path == "math" || path == "string"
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
    /// 組み込み名前空間 (`comfy.nodes` 等)。マージ時にエイリアス衝突を解消する。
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

    let mut diagnostics: Vec<FileDiagnostic> = Vec::new();
    let (mut entry_ast, entry_parse_diags) = comfyc_syntax::parse_source(&entry_text);
    resolve_includes(&mut entry_ast, entry, 0, &mut diagnostics);
    let mut files: Vec<SourceFile> = vec![SourceFile {
        path: entry.to_path_buf(),
        module: String::new(),
        text: entry_text,
        ast: entry_ast,
        parse_diags: entry_parse_diags,
        base: 0,
    }];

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
                    let (mut ast, parse_diags) = comfyc_syntax::parse_source(&text);
                    let new_index = files.len();
                    resolve_includes(&mut ast, &candidate, new_index, &mut diagnostics);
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
        match item {
            Item::Decl(d) => {
                taken.insert(d.name.clone());
            }
            Item::Const(c) => {
                taken.insert(c.name.clone());
            }
            Item::Enum(e) => {
                taken.insert(e.name.clone());
            }
            Item::Use(_) => {}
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
                Item::Const(c) => Some((c.name.clone(), c.name.clone())),
                Item::Enum(e) => Some((e.name.clone(), e.name.clone())),
                Item::Use(_) => None,
            })
            .collect(),
    );
    for f in files.iter().skip(1) {
        let prefix = format!("__{}__", f.module.replace('.', "_"));
        let mut map: HashMap<String, String> = HashMap::new();
        for item in &f.ast.items {
            let name = match item {
                Item::Decl(d) => &d.name,
                Item::Const(c) => &c.name,
                Item::Enum(e) => &e.name,
                Item::Use(_) => continue,
            };
            if map.contains_key(name) {
                continue;
            }
            let mut candidate = format!("{prefix}{name}");
            let mut n = 2;
            while taken.contains(&candidate) {
                candidate = format!("{prefix}{name}_{n}");
                n += 1;
            }
            taken.insert(candidate.clone());
            map.insert(name.clone(), candidate);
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
                let (name, public) = match item {
                    Item::Decl(d) => (&d.name, d.public),
                    Item::Const(c) => (&c.name, c.public),
                    Item::Enum(e) => (&e.name, e.public),
                    Item::Use(_) => continue,
                };
                m.entry(name.clone()).or_insert_with(|| {
                    (
                        public,
                        renames[i]
                            .get(name)
                            .cloned()
                            .unwrap_or_else(|| name.clone()),
                    )
                });
            }
            m
        })
        .collect();

    // ---- const エクスポート表 (修飾参照 `mod.NAME` の書き換え用) ----
    let const_exports: Vec<HashMap<String, (bool, String)>> = files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut m: HashMap<String, (bool, String)> = HashMap::new();
            for item in &f.ast.items {
                if let Item::Const(c) = item {
                    m.entry(c.name.clone()).or_insert_with(|| {
                        (
                            c.public,
                            renames[i]
                                .get(&c.name)
                                .cloned()
                                .unwrap_or_else(|| c.name.clone()),
                        )
                    });
                }
            }
            m
        })
        .collect();

    // enum エクスポート表 (修飾バリアント参照 `mod.Enum.Variant` の書き換え用)。
    let enum_exports: Vec<HashMap<String, (bool, String)>> = files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut m: HashMap<String, (bool, String)> = HashMap::new();
            for item in &f.ast.items {
                if let Item::Enum(e) = item {
                    m.entry(e.name.clone()).or_insert_with(|| {
                        (
                            e.public,
                            renames[i]
                                .get(&e.name)
                                .cloned()
                                .unwrap_or_else(|| e.name.clone()),
                        )
                    });
                }
            }
            m
        })
        .collect();

    // 同一ファイルの enum 名 → 合成名 (型名・バリアント参照の書き換え用)。
    let enum_renames: Vec<HashMap<String, String>> = files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut m: HashMap<String, String> = HashMap::new();
            for item in &f.ast.items {
                if let Item::Enum(e) = item {
                    if let Some(renamed) = renames[i].get(&e.name) {
                        m.insert(e.name.clone(), renamed.clone());
                    }
                }
            }
            m
        })
        .collect();

    // 同一ファイルの `const` 名 → 合成名 (裸参照の書き換え用。宣言も含む renames とは別に持つ)
    let const_renames: Vec<HashMap<String, String>> = files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut m: HashMap<String, String> = HashMap::new();
            for item in &f.ast.items {
                if let Item::Const(c) = item {
                    m.entry(c.name.clone()).or_insert_with(|| {
                        renames[i]
                            .get(&c.name)
                            .cloned()
                            .unwrap_or_else(|| c.name.clone())
                    });
                }
            }
            m
        })
        .collect();

    // ---- モジュール依存順 (依存先が先、エントリが最後) ----
    // 宣言・fn は前方参照できるが `const` は宣言順に評価されるため、
    // 他モジュールの `pub const` を初期化式に使えるよう順序を決める。
    let module_order = {
        fn visit(
            i: usize,
            alias_maps: &[HashMap<String, AliasKind>],
            state: &mut [u8],
            order: &mut Vec<usize>,
        ) {
            if state[i] != 0 {
                return;
            }
            state[i] = 1;
            for kind in alias_maps[i].values() {
                if let AliasKind::Module(target) = *kind {
                    visit(target, alias_maps, state, order);
                }
            }
            state[i] = 2;
            order.push(i);
        }
        let mut order = Vec::with_capacity(files.len());
        let mut state = vec![0u8; files.len()];
        for i in 0..files.len() {
            visit(i, &alias_maps, &mut state, &mut order);
        }
        order
    };
    let mut module_rank = vec![0usize; files.len()];
    for (rank, &i) in module_order.iter().enumerate() {
        module_rank[i] = rank;
    }
    let const_owner: HashMap<&str, usize> = const_exports
        .iter()
        .enumerate()
        .flat_map(|(i, m)| m.values().map(move |(_, mangled)| (mangled.as_str(), i)))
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
    // (各ファイルが `use comfy.nodes as n;` と書くため。重複させると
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
            const_exports: &const_exports,
            enum_exports: &enum_exports,
            enum_renames: &enum_renames[i],
            const_renames: &const_renames[i],
            shadow: Vec::new(),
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
                Item::Const(mut c) => {
                    if let Some(renamed) = renames[i].get(&c.name).cloned() {
                        c.name = renamed;
                    }
                    if let Some(t) = &mut c.ty {
                        ctx.rewrite_type(t);
                    }
                    ctx.rewrite_expr(&mut c.value);
                    shift_const(&mut c, file_base);
                    merged_items.push(Item::Const(c));
                }
                Item::Enum(mut e) => {
                    if let Some(renamed) = renames[i].get(&e.name).cloned() {
                        e.name = renamed;
                    }
                    for a in e.attrs.iter_mut() {
                        ctx.rewrite_attrs(a);
                    }
                    shift_enum(&mut e, file_base);
                    merged_items.push(Item::Enum(e));
                }
            }
        }
    }

    // `const` 宣言だけモジュール依存順へ差し替える (各ファイル内の宣言順は維持)。
    // これでエントリの `const X = lib.BASE;` やチェーンしたモジュール間の
    // `pub const` 参照も、宣言順評価のまま解決できる。
    let const_slots: Vec<usize> = merged_items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| matches!(item, Item::Const(_)).then_some(i))
        .collect();
    let mut const_items: Vec<Item> = const_slots
        .iter()
        .map(|&i| merged_items[i].clone())
        .collect();
    const_items.sort_by_key(|item| match item {
        Item::Const(c) => module_rank[const_owner.get(c.name.as_str()).copied().unwrap_or(0)],
        _ => 0,
    });
    for (slot, item) in const_slots.into_iter().zip(const_items) {
        merged_items[slot] = item;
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

/// `include_str("...")` (issue #62) の埋め込み上限サイズ。
const INCLUDE_STR_MAX_BYTES: u64 = 1 << 20;

/// `include_str("<relative path>")` 呼び出しを、取り込み元 `.chanpuru` ファイルの
/// ディレクトリ基準で解決したテキストの文字列リテラルへ置き換える。
///
/// パスは相対パスのみとし、正規化後に取り込み元ディレクトリ配下へ収まる場合だけ読む
/// (`..` で上位へ抜けるパスや絶対パスは拒否する)。失敗は CCP0204 として診断し、
/// 空文字列へ置き換えて後段の診断を抑える。元のソーステキストは保持されるため、
/// 診断位置は元のファイル基準のままである。
fn resolve_includes(
    file: &mut File,
    file_path: &Path,
    file_index: usize,
    diagnostics: &mut Vec<FileDiagnostic>,
) {
    let dir = file_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut ctx = IncludeCtx {
        dir: canonical_or_self(&dir),
        file_index,
        diagnostics,
    };
    for item in &mut file.items {
        match item {
            Item::Use(u) => ctx.walk_attrs(&mut u.attrs),
            Item::Const(c) => {
                ctx.walk_attrs(&mut c.attrs);
                ctx.walk_expr(&mut c.value);
            }
            Item::Decl(d) => {
                ctx.walk_attrs(&mut d.attrs);
                for p in &mut d.params {
                    ctx.walk_attrs(&mut p.attrs);
                    if let Some(def) = &mut p.default {
                        ctx.walk_expr(def);
                    }
                }
                ctx.walk_block(&mut d.body);
            }
            Item::Enum(_) => {}
        }
    }
}

struct IncludeCtx<'a> {
    /// 取り込み元ファイルのディレクトリ (正規化済み)。
    dir: PathBuf,
    file_index: usize,
    diagnostics: &'a mut Vec<FileDiagnostic>,
}

impl<'a> IncludeCtx<'a> {
    fn diag(&mut self, span: Span, message: String) {
        self.diagnostics.push(FileDiagnostic {
            file_index: self.file_index,
            diag: Diagnostic::error("CCP0204", span, message),
        });
    }

    fn walk_attrs(&mut self, attrs: &mut [Attr]) {
        for a in attrs.iter_mut() {
            for arg in a.args.iter_mut() {
                self.walk_expr(&mut arg.value);
            }
        }
    }

    fn walk_block(&mut self, b: &mut Block) {
        for s in &mut b.stmts {
            self.walk_attrs(&mut s.attrs);
            match &mut s.kind {
                StmtKind::Let { value, .. } | StmtKind::Assign { value, .. } => {
                    self.walk_expr(value)
                }
                StmtKind::Expr(e) => self.walk_expr(e),
                StmtKind::For { iter, body, .. } => {
                    self.walk_expr(iter);
                    self.walk_block(body);
                }
                StmtKind::If {
                    cond,
                    then_block,
                    else_block,
                } => {
                    self.walk_expr(cond);
                    self.walk_block(then_block);
                    if let Some(eb) = else_block {
                        self.walk_block(eb);
                    }
                }
            }
        }
        if let Some(t) = &mut b.trailing {
            self.walk_expr(t);
        }
    }

    fn walk_expr(&mut self, e: &mut Expr) {
        if let ExprKind::Call { callee, args } = &e.kind {
            if matches!(&callee.kind, ExprKind::Ident(name) if name == "include_str") {
                let span = e.span;
                let text = self.include_str_text(args, span);
                e.kind = ExprKind::Str(text);
                return;
            }
        }
        match &mut e.kind {
            ExprKind::Call { callee, args } => {
                self.walk_expr(callee);
                for a in args.iter_mut() {
                    self.walk_expr(&mut a.value);
                }
            }
            ExprKind::Field { base, .. } => self.walk_expr(base),
            ExprKind::List(items) | ExprKind::Tuple(items) => {
                for it in items.iter_mut() {
                    self.walk_expr(it);
                }
            }
            ExprKind::Index { base, index } => {
                self.walk_expr(base);
                self.walk_expr(index);
            }
            ExprKind::Record(fields) => {
                for (_, _, value) in fields.iter_mut() {
                    self.walk_expr(value);
                }
            }
            ExprKind::Range { start, end, .. } => {
                self.walk_expr(start);
                self.walk_expr(end);
            }
            ExprKind::Unary { expr, .. } => self.walk_expr(expr),
            ExprKind::Binary { lhs, rhs, .. } => {
                self.walk_expr(lhs);
                self.walk_expr(rhs);
            }
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => {
                self.walk_expr(cond);
                self.walk_block(then_block);
                self.walk_block(else_block);
            }
            _ => {}
        }
    }

    fn include_str_text(&mut self, args: &[Arg], span: Span) -> String {
        let rel = match args {
            [arg] if arg.name.is_none() => match &arg.value.kind {
                ExprKind::Str(s) => s.clone(),
                _ => {
                    self.diag(
                        span,
                        "`include_str` requires a single string literal path (e.g. `include_str(\"prompts/base.txt\")`)".to_owned(),
                    );
                    return String::new();
                }
            },
            _ => {
                self.diag(
                    span,
                    "`include_str` requires exactly one positional string literal path".to_owned(),
                );
                return String::new();
            }
        };
        let rel_path = Path::new(&rel);
        if rel.is_empty() || rel_path.is_absolute() {
            self.diag(
                span,
                format!("`include_str` path `{rel}` must be a non-empty relative path"),
            );
            return String::new();
        }
        let candidate = self.dir.join(rel_path);
        let canonical = match std::fs::canonicalize(&candidate) {
            Ok(p) => p,
            Err(_) => {
                self.diag(
                    span,
                    format!(
                        "`include_str` file `{rel}` not found (resolved relative to the `.chanpuru` file's directory)"
                    ),
                );
                return String::new();
            }
        };
        if !canonical.starts_with(&self.dir) {
            self.diag(
                span,
                format!("`include_str` path `{rel}` escapes the `.chanpuru` file's directory"),
            );
            return String::new();
        }
        match std::fs::metadata(&canonical) {
            Ok(meta) if meta.len() > INCLUDE_STR_MAX_BYTES => {
                self.diag(
                    span,
                    format!(
                        "`include_str` file `{rel}` is too large ({} bytes; limit is {INCLUDE_STR_MAX_BYTES})",
                        meta.len()
                    ),
                );
                return String::new();
            }
            Ok(_) => {}
            Err(e) => {
                self.diag(span, format!("cannot read `include_str` file `{rel}`: {e}"));
                return String::new();
            }
        }
        match std::fs::read_to_string(&canonical) {
            Ok(text) => text,
            Err(e) => {
                self.diag(
                    span,
                    format!("cannot read `include_str` file `{rel}` as UTF-8 text: {e}"),
                );
                String::new()
            }
        }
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
    const_exports: &'a [HashMap<String, (bool, String)>],
    enum_exports: &'a [HashMap<String, (bool, String)>],
    /// 同一ファイルの enum 名 → 合成名。
    enum_renames: &'a HashMap<String, String>,
    /// 同一ファイルの `const` 名 → 合成名。
    const_renames: &'a HashMap<String, String>,
    /// 字句スコープでシャドーイング中の名前 (const 参照の書き換えを止める)。
    shadow: Vec<HashSet<String>>,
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

    fn shadowed(&self, name: &str) -> bool {
        self.shadow.iter().any(|s| s.contains(name))
    }

    /// 型式中の enum 名を合成名へ付け替える (型は名前空間が変数と別なので影の対象外)。
    fn rewrite_type(&mut self, t: &mut TypeExpr) {
        match &mut t.kind {
            TypeKind::Name(n) => {
                if let Some(renamed) = self.enum_renames.get(n).cloned() {
                    *n = renamed;
                }
            }
            TypeKind::Generic { arg, .. } => self.rewrite_type(arg),
            TypeKind::Tuple(items) => {
                for it in items.iter_mut() {
                    self.rewrite_type(it);
                }
            }
            TypeKind::Record(fields) => {
                for (_, _, fty) in fields.iter_mut() {
                    self.rewrite_type(fty);
                }
            }
            _ => {}
        }
    }

    fn rewrite_expr(&mut self, e: &mut Expr) {
        // 修飾 enum バリアント参照 `mod.Enum.Variant` → 合成名のバリアント参照へ。
        let nested_enum: Option<(usize, Option<(bool, String)>, Span, String, Span, String)> =
            match &e.kind {
                ExprKind::Field {
                    base: inner,
                    name: variant,
                    name_span,
                } => match &inner.kind {
                    ExprKind::Field {
                        base: b2,
                        name: enum_name,
                        ..
                    } => match &b2.kind {
                        ExprKind::Ident(alias) if !self.shadowed(alias) => {
                            match self.alias_map.get(alias).cloned() {
                                Some(AliasKind::Module(target)) => Some((
                                    target,
                                    self.enum_exports[target]
                                        .get(enum_name.as_str())
                                        .map(|(public, renamed)| (*public, renamed.clone())),
                                    inner.span,
                                    enum_name.clone(),
                                    *name_span,
                                    variant.clone(),
                                )),
                                _ => None,
                            }
                        }
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            };
        if let Some((target, found, inner_span, enum_name, variant_span, variant)) = nested_enum {
            let key = self.module_keys.get(target).cloned().unwrap_or_default();
            match found {
                Some((public, renamed)) if public || target == self.file_index => {
                    e.kind = ExprKind::Field {
                        base: Box::new(Expr {
                            span: inner_span,
                            kind: ExprKind::Ident(renamed),
                        }),
                        name: variant,
                        name_span: variant_span,
                    };
                    return;
                }
                Some(_) => {
                    self.diag(
                        "CCP0205",
                        variant_span,
                        format!(
                            "enum `{enum_name}` is not public in module `{key}`: add `pub` to export it for reuse from other files"
                        ),
                    );
                    return;
                }
                None => {
                    self.diag(
                        "CCP0202",
                        variant_span,
                        format!("module `{key}` has no enum `{enum_name}`"),
                    );
                    return;
                }
            }
        }
        // 修飾 const 参照 `mod.NAME` → 合成名の裸参照へ (match の借用前に判定する)。
        let qualified: Option<(usize, Option<(bool, String)>, Span, String)> = match &e.kind {
            ExprKind::Field {
                base,
                name,
                name_span,
            } => match &base.kind {
                ExprKind::Ident(alias) if !self.shadowed(alias) => {
                    match self.alias_map.get(alias).cloned() {
                        Some(AliasKind::Module(target)) => Some((
                            target,
                            self.const_exports[target]
                                .get(name.as_str())
                                .map(|(public, renamed)| (*public, renamed.clone())),
                            *name_span,
                            name.clone(),
                        )),
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        };
        if let Some((target, found, name_span, name)) = qualified {
            match found {
                Some((public, renamed)) => {
                    if public || target == self.file_index {
                        e.kind = ExprKind::Ident(renamed);
                        return;
                    }
                    let key = self.module_keys.get(target).cloned().unwrap_or_default();
                    self.diag(
                        "CCP0205",
                        name_span,
                        format!(
                            "`{name}` is not public in module `{key}`: \
                             add `pub` to export it for reuse from other files"
                        ),
                    );
                    return;
                }
                None => {
                    // 関数名など定数以外の宣言なら型検査に任せる。
                    if self.exports[target].contains_key(&name) {
                        return;
                    }
                    let key = self.module_keys.get(target).cloned().unwrap_or_default();
                    let mut available: Vec<String> = self.const_exports[target]
                        .iter()
                        .filter(|(_, (p, _))| *p)
                        .map(|(n, _)| n.clone())
                        .collect();
                    available.sort();
                    self.diag(
                        "CCP0202",
                        name_span,
                        format!(
                            "module `{key}` has no constant `{name}`{}",
                            if available.is_empty() {
                                " (no pub const)".to_string()
                            } else {
                                format!(" (available pub const: {})", available.join(", "))
                            }
                        ),
                    );
                    return;
                }
            }
        }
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
            ExprKind::Ident(name) => {
                // 同一ファイルの `const` 参照は合成名へ付け替える。
                // 字句スコープでシャドーイングされている名前は対象外。
                // (裸呼び出しは Call 分岐で処理する)
                if !self.shadowed(name) {
                    if let Some(renamed) = self.const_renames.get(name).cloned() {
                        *name = renamed;
                    } else if let Some(renamed) = self.enum_renames.get(name).cloned() {
                        *name = renamed;
                    }
                }
            }
            ExprKind::Field { base, .. } => self.rewrite_expr(base),
            ExprKind::Tuple(items) => {
                for it in items.iter_mut() {
                    self.rewrite_expr(it);
                }
            }
            ExprKind::Index { base, index } => {
                self.rewrite_expr(base);
                self.rewrite_expr(index);
            }
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => {
                self.rewrite_expr(cond);
                self.rewrite_block(then_block);
                self.rewrite_block(else_block);
            }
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
        self.shadow.push(HashSet::new());
        for s in b.stmts.iter_mut() {
            self.rewrite_stmt(s);
        }
        if let Some(t) = &mut b.trailing {
            self.rewrite_expr(t);
        }
        self.shadow.pop();
    }

    fn rewrite_stmt(&mut self, s: &mut Stmt) {
        for a in s.attrs.iter_mut() {
            self.rewrite_attrs(a);
        }
        match &mut s.kind {
            StmtKind::Let {
                name, value, ty, ..
            } => {
                if let Some(t) = ty {
                    self.rewrite_type(t);
                }
                self.rewrite_expr(value);
                // 右辺の評価後に束縛する (右辺は旧い同名を参照する)
                if let Some(top) = self.shadow.last_mut() {
                    top.insert(name.clone());
                }
            }
            StmtKind::Assign { value, .. } => self.rewrite_expr(value),
            StmtKind::Expr(e) => self.rewrite_expr(e),
            StmtKind::For {
                var, iter, body, ..
            } => {
                self.rewrite_expr(iter);
                let mut scope = HashSet::new();
                scope.insert(var.clone());
                self.shadow.push(scope);
                self.rewrite_block(body);
                self.shadow.pop();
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
        self.shadow.push(HashSet::new());
        for p in d.params.iter_mut() {
            for a in p.attrs.iter_mut() {
                self.rewrite_attrs(a);
            }
            self.rewrite_type(&mut p.ty);
            if let Some(def) = &mut p.default {
                self.rewrite_expr(def);
            }
            if let Some(top) = self.shadow.last_mut() {
                top.insert(p.name.clone());
            }
        }
        if let Some(rt) = &mut d.ret_ty {
            self.rewrite_type(rt);
        }
        self.rewrite_block(&mut d.body);
        self.shadow.pop();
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
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => {
            shift_expr(cond, base);
            shift_block(then_block, base);
            shift_block(else_block, base);
        }
        _ => {}
    }
}

fn shift_const(c: &mut comfyc_syntax::ast::ConstDecl, base: usize) {
    shift(&mut c.span, base);
    shift(&mut c.name_span, base);
    shift_attrs(&mut c.attrs, base);
    if let Some(t) = &mut c.ty {
        shift_type(t, base);
    }
    shift_expr(&mut c.value, base);
}

fn shift_enum(e: &mut comfyc_syntax::ast::EnumDecl, base: usize) {
    shift(&mut e.span, base);
    shift(&mut e.name_span, base);
    shift_attrs(&mut e.attrs, base);
    for (_, vspan) in e.variants.iter_mut() {
        shift(vspan, base);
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
            StmtKind::Assign {
                name_span, value, ..
            } => {
                shift(name_span, base);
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
mod tests;

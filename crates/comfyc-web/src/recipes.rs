use super::*;
use crate::compile::{compile_source, current_schema, ProjectContext};
use crate::generate_api::media_kind_of_filename;
use crate::http::{content_type_for, percent_decode, percent_encode, respond_json};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::PathBuf;
use tiny_http::{Header, Request, Response};

// ---------------------------------------------------------------------------
// API: generate の Recipe ツリー (ディレクトリ管理)
// ---------------------------------------------------------------------------
//
// Recipe は `--recipe-dir` / `$COMFYC_RECIPE_DIR` の各探索ルート配下を
// 再帰走査して見つける。`*.chanpuru` を直下に持つディレクトリが置き場で、
// その相対パスがツリーの階層 (カテゴリ) になり、各 `*.chanpuru` が1 Recipe
// (エントリはそのファイルの最初の `pub graph`)。置き場の `README.md` が
// その階層の説明、`presets/<stem>-<label>.<ext>` (preview 任意) +
// `<stem>-<label>.values.json` のペアが bundled preset になる (issue #40)。
// Recipe の正本は `.chanpuru` のみで、descriptor は既定値 compile から導く。
// Recipe の id は相対パス + stem を `/` でつないだもの (例: `image/sdxl/txt2img`)。

pub(crate) fn handle_recipes_list(request: Request, state: &State) {
    let recipes = discover_recipes(state);
    respond_json(
        request,
        200,
        json!({
            "recipes": recipes,
            "recipeDirs": crate::dirs_snapshot(state)
                .recipe_dirs
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>(),
        }),
    );
}

/// 現在の recipe 探索ルート (固定 recipes ディレクトリ等) の複写。
fn recipe_roots(state: &State) -> Vec<PathBuf> {
    crate::dirs_snapshot(state).recipe_dirs
}

/// `/api/generate/recipes/<recipeId>` (descriptor) と
/// `/api/generate/recipes/<recipeId>/presets/<filename>` (bundled preset の preview media) の振り分け。
/// recipeId は URL エンコードされて届く (`/` を含むため、まず全体をデコードする)。
pub(crate) fn handle_recipe_subpath(request: Request, state: &State, rest: &str) {
    let rest = percent_decode(rest);
    let segs: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() >= 2 && segs[segs.len() - 2] == "presets" {
        let recipe_id = segs[..segs.len() - 2].join("/");
        let filename = segs[segs.len() - 1];
        handle_recipe_preset(request, state, &recipe_id, filename);
    } else if !segs.is_empty() {
        let recipe_id = segs.join("/");
        handle_recipe_get(request, state, &recipe_id);
    } else {
        respond_json(request, 404, json!({"error": "recipe subpath not found"}));
    }
}

pub(crate) fn handle_recipe_get(request: Request, state: &State, recipe_id: &str) {
    let segs: Vec<&str> = recipe_id.split('/').collect();
    let Some(stem) = segs.last().and_then(|s| sanitize_recipe_segment(s)) else {
        respond_json(request, 400, json!({"error": "invalid recipe id"}));
        return;
    };
    let container_rel = segs[..segs.len().saturating_sub(1)].join("/");
    let Some(recipe_dir) = find_recipe_dir(state, &container_rel) else {
        respond_json(request, 404, json!({"error": "recipe not found"}));
        return;
    };
    let Some(schema) = current_schema(state) else {
        respond_json(
            request,
            400,
            json!({"error": "no node schema loaded (use Sync nodes or pass --schema)"}),
        );
        return;
    };
    let lib_paths = recipe_lib_paths(state);
    match compile_recipe_entry_descriptor(&recipe_dir, &stem, &schema, &lib_paths) {
        Ok((name, descriptor)) => respond_json(
            request,
            200,
            json!({
                "id": recipe_id,
                "name": name,
                "stem": stem,
                "recipe": descriptor,
                "descriptor": descriptor,
            }),
        ),
        Err(e) => respond_json(request, 400, json!({"error": e})),
    }
}

pub(crate) fn handle_recipe_preset(
    request: Request,
    state: &State,
    recipe_id: &str,
    filename: &str,
) {
    // ベース名だけ受け付ける (パストラバーサル防止)。拡張子はメディアのみ。
    let base = filename.rsplit(['/', '\\']).next().unwrap_or("");
    if base.is_empty()
        || base == ".."
        || !matches!(
            media_kind_of_filename(base),
            Some("image" | "video" | "audio")
        )
    {
        respond_json(request, 400, json!({"error": "invalid preset filename"}));
        return;
    }
    let container_rel = recipe_id
        .rsplit_once('/')
        .map(|(dir, _)| dir.to_owned())
        .unwrap_or_default();
    let Some(recipe_dir) = find_recipe_dir(state, &container_rel) else {
        respond_json(request, 404, json!({"error": "recipe not found"}));
        return;
    };
    let path = recipe_dir.join("presets").join(base);
    let Ok(bytes) = std::fs::read(&path) else {
        respond_json(request, 404, json!({"error": "preset not found"}));
        return;
    };
    if bytes.len() > 64 * 1024 * 1024 {
        respond_json(request, 413, json!({"error": "preset too large"}));
        return;
    }
    let header =
        Header::from_bytes(&b"Content-Type"[..], content_type_for(base).as_bytes()).unwrap();
    let close = Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap();
    let resp = Response::from_data(bytes)
        .with_header(header)
        .with_header(close)
        .with_chunked_threshold(usize::MAX);
    let _ = request.respond(resp);
}

/// Recipe パス要素の検証 (単一セグメント・`.`/`..` 禁止)。
pub(crate) fn sanitize_recipe_segment(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s == "." || s == ".." || s.contains('/') || s.contains('\\') {
        return None;
    }
    Some(s.to_owned())
}

/// 探索ルートからの相対パス (空 = ルート直下) で Recipe の置き場ディレクトリを探す。
pub(crate) fn find_recipe_dir(state: &State, container_rel: &str) -> Option<PathBuf> {
    let mut rel = PathBuf::new();
    if !container_rel.is_empty() {
        for seg in container_rel.split('/') {
            rel.push(sanitize_recipe_segment(seg)?);
        }
    }
    for root in &recipe_roots(state) {
        let candidate = root.join(&rel);
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn recipe_lib_paths(state: &State) -> Vec<PathBuf> {
    state.project.lock().unwrap().lib_paths.clone()
}

/// コンパイル済み Recipe のキャッシュ (キー = エントリ+依存ファイル群+スキーマの指紋)。
/// 一覧探索のたびに全件コンパイルするとレシピ数に比例して遅くなるため、
/// 内容が変わらないエントリは再利用する。件数超過時は全消し。
fn recipe_compile_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, (String, Value)>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, (String, Value)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn recipe_entry_cache_key(
    recipe_dir: &std::path::Path,
    stem: &str,
    schema: &comfyc_schema::SchemaSet,
    lib_paths: &[PathBuf],
) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let entry_path = recipe_dir.join(format!("{stem}.chanpuru"));
    let meta = std::fs::metadata(&entry_path).ok()?;
    let mut dirs: Vec<&std::path::Path> = vec![recipe_dir];
    for d in lib_paths {
        dirs.push(d.as_path());
    }
    let files_fp = crate::compile::project_files_fingerprint(&dirs)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    entry_path.to_string_lossy().hash(&mut hasher);
    meta.len().hash(&mut hasher);
    files_fp.hash(&mut hasher);
    schema.fingerprint().hash(&mut hasher);
    Some(format!("{:016x}", hasher.finish()))
}

/// Recipe の置き場にある1エントリ (`.chanpuru`) をコンパイルして Recipe JSON にする。
/// モジュール解決は置き場ディレクトリ内 (と lib-path) を見る。
pub(crate) fn compile_recipe_entry(
    recipe_dir: &std::path::Path,
    stem: &str,
    schema: &comfyc_schema::SchemaSet,
    lib_paths: &[PathBuf],
) -> Result<(String, Value), String> {
    let cache_key = recipe_entry_cache_key(recipe_dir, stem, schema, lib_paths);
    if let Some(key) = &cache_key {
        if let Ok(cache) = recipe_compile_cache().lock() {
            if let Some(hit) = cache.get(key) {
                return Ok(hit.clone());
            }
        }
    }
    let filename = format!("{stem}.chanpuru");
    let entry_path = recipe_dir.join(&filename);
    let text = std::fs::read_to_string(&entry_path)
        .map_err(|e| format!("cannot read {}: {e}", entry_path.display()))?;
    let ctx = ProjectContext {
        dir: Some(recipe_dir.to_path_buf()),
        lib_paths: lib_paths.to_vec(),
        filename: Some(filename),
    };
    let ok = compile_source(&text, schema, None, false, true, &ctx).map_err(|diags| {
        diags
            .first()
            .map(|d| format!("{}: {}", d.code, d.message))
            .unwrap_or_else(|| "compile failed".to_owned())
    })?;
    let recipe = ok
        .recipe
        .ok_or_else(|| "recipe emit produced nothing".to_owned())?;
    let result = (ok.graph_name, recipe);
    if let Some(key) = &cache_key {
        if let Ok(mut cache) = recipe_compile_cache().lock() {
            if cache.len() > 256 {
                cache.clear();
            }
            cache.insert(key.clone(), result.clone());
        }
    }
    Ok(result)
}

/// descriptor 用の指紋キャッシュ (既定値 compile は決定的なので継続)。
fn recipe_descriptor_cache() -> &'static Mutex<std::collections::HashMap<String, (String, Value)>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, (String, Value)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// Recipe 置き場の1エントリを既定値で compile し、descriptor を返す (issue #40)。
pub(crate) fn compile_recipe_entry_descriptor(
    recipe_dir: &std::path::Path,
    stem: &str,
    schema: &comfyc_schema::SchemaSet,
    lib_paths: &[PathBuf],
) -> Result<(String, Value), String> {
    let cache_key = recipe_entry_cache_key(recipe_dir, stem, schema, lib_paths);
    if let Some(key) = &cache_key {
        if let Ok(cache) = recipe_descriptor_cache().lock() {
            if let Some(hit) = cache.get(key) {
                return Ok(hit.clone());
            }
        }
    }
    let filename = format!("{stem}.chanpuru");
    let text = std::fs::read_to_string(recipe_dir.join(&filename))
        .map_err(|e| format!("cannot read {}: {e}", recipe_dir.join(&filename).display()))?;
    let ctx = ProjectContext {
        dir: Some(recipe_dir.to_path_buf()),
        lib_paths: lib_paths.to_vec(),
        filename: Some(filename),
    };
    let (name, descriptor) =
        crate::compile::compile_source_descriptor(&text, schema, &ctx).map_err(|diags| {
            diags
                .first()
                .map(|d| format!("{}: {}", d.code, d.message))
                .unwrap_or_else(|| "compile failed".to_owned())
        })?;
    let result = (name, descriptor);
    if let Some(key) = &cache_key {
        if let Ok(mut cache) = recipe_descriptor_cache().lock() {
            if cache.len() > 256 {
                cache.clear();
            }
            cache.insert(key.clone(), result.clone());
        }
    }
    Ok(result)
}

/// 値つき再 compile の結果 (issue #40)。
pub(crate) struct CompiledValues {
    pub(crate) prompt: Value,
    pub(crate) descriptor: Value,
    pub(crate) warnings: Vec<Value>,
}

/// Recipe の `.chanpuru` を入力値で既定値を置換して compile する (issue #40)。
/// キャッシュは使わない (値ごとに構造が変わり得るため)。
/// seed の `control: "randomize"` 相当 (既定値なし seed param) はサーバが採番する。
pub(crate) fn compile_recipe_entry_with_values(
    recipe_dir: &std::path::Path,
    stem: &str,
    schema: &comfyc_schema::SchemaSet,
    lib_paths: &[PathBuf],
    values: &comfyc_graph::lower::ParamValues,
) -> Result<CompiledValues, Vec<Value>> {
    use crate::compile::{diag_json, prepare_diags};
    use crate::jobs::random_seed;

    let filename = format!("{stem}.chanpuru");
    let entry_path = recipe_dir.join(&filename);
    let text = std::fs::read_to_string(&entry_path).map_err(|e| {
        vec![json!({"code": "CCP0000", "message": format!("cannot read {}: {e}", entry_path.display())})]
    })?;
    let project =
        comfyc_project::load_project_from_source(entry_path, text.clone(), lib_paths);
    if project.has_errors() {
        let diags: Vec<Value> = project
            .diagnostics
            .iter()
            .map(|d| {
                let text = project
                    .files
                    .get(d.file_index)
                    .map(|f| f.text.as_str())
                    .unwrap_or("");
                diag_json(&d.diag, text)
            })
            .collect();
        return Err(diags);
    }
    let merged = project.merged.clone();
    let type_diags = prepare_diags(comfyc_typeck::check_file(&merged, schema));
    if type_diags.iter().any(|d| d.severity == comfyc_syntax::Severity::Error) {
        return Err(type_diags.iter().map(|d| diag_json(d, &text)).collect());
    }

    // 既定値なし seed param は実行ごとにサーバが採番して値として渡す (設計書 13 §6)。
    let mut values = values.clone();
    for item in &merged.items {
        let comfyc_syntax::ast::Item::Decl(decl) = item else {
            continue;
        };
        if decl.kind != comfyc_syntax::ast::DeclKind::Graph {
            continue;
        }
        for p in &decl.params {
            if !values.contains_key(&p.name)
                && p.default.is_none()
                && matches!(&p.ty.kind, comfyc_syntax::ast::TypeKind::Name(n) if n.eq_ignore_ascii_case("seed"))
            {
                values.insert(p.name.clone(), json!(random_seed()));
            }
        }
    }

    let (graph, lower_diags) =
        comfyc_graph::lower::lower_file_with_values(&merged, schema, None, &values);
    let lower_diags = prepare_diags(lower_diags);
    if lower_diags.iter().any(|d| d.severity == comfyc_syntax::Severity::Error) {
        return Err(lower_diags.iter().map(|d| diag_json(d, &text)).collect());
    }
    let Some(graph) = graph else {
        return Err(lower_diags.iter().map(|d| diag_json(d, &text)).collect());
    };
    let graph_name = merged
        .items
        .iter()
        .find_map(|i| match i {
            comfyc_syntax::ast::Item::Decl(d)
                if d.kind == comfyc_syntax::ast::DeclKind::Graph =>
            {
                Some(d.name.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| stem.to_owned());
    let prompt = comfyc_emit::to_prompt_json_with_schema(&graph, Some(schema))
        .map_err(|e| vec![json!({"code": "CCP0000", "message": format!("emit failed: {e}")})])?;
    let descriptor = comfyc_emit::to_descriptor(&graph, schema, &graph_name)
        .map_err(|e| vec![json!({"code": "CCP0000", "message": format!("descriptor emit failed: {e}")})])?;
    let warnings = lower_diags.iter().map(|d| diag_json(d, &text)).collect();
    Ok(CompiledValues {
        prompt,
        descriptor,
        warnings,
    })
}

/// 探索ルート配下を再帰走査し、見つけた全 Recipe を一覧用 JSON にする。
/// コンパイルできない Recipe は `error` つきで残し、一覧全体を落とさない。
/// 同じ id が複数ルートで見つかった場合は先勝ち。
pub(crate) fn discover_recipes(state: &State) -> Vec<Value> {
    let schema = current_schema(state);
    let lib_paths = recipe_lib_paths(state);
    let mut recipes: Vec<Value> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut seen_roots: Vec<PathBuf> = Vec::new();
    for root in &recipe_roots(state) {
        if seen_roots.contains(root) {
            continue;
        }
        seen_roots.push(root.clone());
        let mut containers: Vec<(Vec<String>, PathBuf)> = Vec::new();
        collect_recipe_containers(root, Vec::new(), &mut containers);
        containers.sort();
        for (segs, dir) in containers {
            recipes.extend(discover_recipe_dir(
                &dir,
                &segs,
                schema.as_deref(),
                &lib_paths,
                &mut seen_ids,
            ));
        }
    }
    recipes.sort_by(|a, b| {
        a.get("id")
            .and_then(Value::as_str)
            .cmp(&b.get("id").and_then(Value::as_str))
    });
    recipes
}

/// `*.chanpuru` を直下に持つディレクトリを Recipe の置き場として集める。
/// `presets` と隠しディレクトリは辿らず、深さは8階層までに制限する。
pub(crate) fn collect_recipe_containers(
    dir: &std::path::Path,
    segs: Vec<String>,
    out: &mut Vec<(Vec<String>, PathBuf)>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs: Vec<PathBuf> = Vec::new();
    let mut has_chanpuru = false;
    for e in entries.filter_map(|e| e.ok()) {
        let p = e.path();
        if p.is_file()
            && p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("chanpuru"))
        {
            has_chanpuru = true;
        } else if p.is_dir() {
            subdirs.push(p);
        }
    }
    if has_chanpuru {
        out.push((segs.clone(), dir.to_path_buf()));
    }
    if segs.len() >= 8 {
        return;
    }
    subdirs.sort();
    for sub in subdirs {
        let Some(name) = sub.file_name().map(|s| s.to_string_lossy().into_owned()) else {
            continue;
        };
        if name == "presets" || name.starts_with('.') || name == "target" {
            continue;
        }
        let mut child = segs.clone();
        child.push(name);
        collect_recipe_containers(&sub, child, out);
    }
}

pub(crate) fn discover_recipe_dir(
    recipe_dir: &std::path::Path,
    path_segs: &[String],
    schema: Option<&comfyc_schema::SchemaSet>,
    lib_paths: &[PathBuf],
    seen_ids: &mut HashSet<String>,
) -> Vec<Value> {
    // README: 説明文 (先頭段落) と全文 (UI 表示用に上限つき)。
    let readme = std::fs::read_to_string(recipe_dir.join("README.md"))
        .ok()
        .map(|t| truncate_chars(&t, 32_768))
        .unwrap_or_default();
    let dir_description = readme_summary(&readme);

    // 直下の *.chanpuru が Recipe (名前順)。
    let mut entry_files: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(recipe_dir) {
        for e in entries.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_file()
                && p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("chanpuru"))
            {
                entry_files.push(p);
            }
        }
    }
    entry_files.sort();

    let mut recipes: Vec<Value> = Vec::new();
    for entry in &entry_files {
        let stem = entry
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let entry_name = entry
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let recipe_id = {
            let mut parts = path_segs.to_vec();
            parts.push(stem.clone());
            parts.join("/")
        };
        if !seen_ids.insert(recipe_id.clone()) {
            continue;
        }
        let presets = recipe_entry_presets(recipe_dir, &recipe_id, &stem);
        let (name, prof_desc, param_count, error) = match schema {
            None => (
                stem.clone(),
                String::new(),
                0,
                Some("no node schema loaded".to_owned()),
            ),
            Some(schema) => match compile_recipe_entry_descriptor(recipe_dir, &stem, schema, lib_paths) {
                Ok((graph_name, descriptor)) => {
                    let param_count = descriptor
                        .get("params")
                        .and_then(Value::as_array)
                        .map(|a| a.len())
                        .unwrap_or(0);
                    let meta_name = descriptor
                        .pointer("/meta/name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let meta_desc = descriptor
                        .pointer("/meta/description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    (
                        if meta_name.is_empty() {
                            graph_name
                        } else {
                            meta_name
                        },
                        meta_desc,
                        param_count,
                        None,
                    )
                }
                Err(e) => (stem.clone(), String::new(), 0, Some(e)),
            },
        };
        recipes.push(json!({
            "id": recipe_id,
            "path": path_segs,
            "stem": stem,
            "name": name,
            "entry": entry_name,
            "description": prof_desc,
            "dirDescription": dir_description,
            "readme": readme,
            "paramCount": param_count,
            "presets": presets,
            "error": error,
        }));
    }

    recipes
}

/// `presets/<stem>-<label>` のペア (preview media + values.json) を集める。
/// preview だけ／values だけでも1件として数える (values のみは名前つきプリセット)。
pub(crate) fn recipe_entry_presets(
    recipe_dir: &std::path::Path,
    recipe_id: &str,
    stem: &str,
) -> Vec<Value> {
    let presets_dir = recipe_dir.join("presets");
    let Ok(entries) = std::fs::read_dir(&presets_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();

    // ベース名 (画像の stem / values.json を剥がした名前) ごとにまとめる。
    let mut bases: Vec<(String, Option<String>, Option<String>)> = Vec::new();
    let mut push_base = |base: &str, image: Option<String>, values_file: Option<String>| {
        if let Some(slot) = bases.iter_mut().find(|(b, _, _)| b == base) {
            if slot.1.is_none() {
                slot.1 = image;
            }
            if slot.2.is_none() {
                slot.2 = values_file;
            }
        } else {
            bases.push((base.to_owned(), image, values_file));
        }
    };
    for name in &names {
        if let Some(base) = name.strip_suffix(".values.json") {
            push_base(base, None, Some(name.clone()));
        } else if path_is_media(name) {
            let base = name
                .rsplit_once('.')
                .map(|(b, _)| b.to_owned())
                .unwrap_or_else(|| name.clone());
            push_base(&base, Some(name.clone()), None);
        }
    }

    let mut out: Vec<Value> = Vec::new();
    for (base, image, values_file) in bases {
        // `<stem>-<label>` または `<stem>` そのものだけをこの Recipe の例にする。
        if base != stem && !base.strip_prefix(stem).is_some_and(|r| r.starts_with('-')) {
            continue;
        }
        let values = match &values_file {
            Some(f) => std::fs::read_to_string(presets_dir.join(f))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok()),
            None => None,
        };
        let image_url = image.as_ref().map(|f| {
            format!(
                "/api/generate/recipes/{}/presets/{}",
                percent_encode(recipe_id),
                percent_encode(f)
            )
        });
        out.push(json!({
            "name": base,
            "image": image,
            "imageUrl": image_url,
            "hasValues": values.is_some(),
            "values": values,
        }));
    }
    out.sort_by(|a, b| {
        a.get("name")
            .and_then(Value::as_str)
            .cmp(&b.get("name").and_then(Value::as_str))
    });
    out
}

pub(crate) fn path_is_media(name: &str) -> bool {
    media_kind_of_filename(name).is_some()
}

/// README の先頭段落 (見出し行を除く) を要約にする。
pub(crate) fn readme_summary(readme: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for line in readme.lines() {
        let t = line.trim();
        if t.is_empty() {
            if !parts.is_empty() {
                break;
            }
            continue;
        }
        if t.starts_with('#') {
            continue;
        }
        parts.push(t.to_owned());
    }
    parts.join(" ")
}

pub(crate) fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    s.chars().take(max).collect()
}

pub(crate) fn upload_extension_ok(filename: &str) -> bool {
    media_kind_of_filename(filename).is_some()
}

// ---------------------------------------------------------------------------
// API: ユーザー定義ウィジェットの plugin JS (10-custom-widgets.md §4)
// ---------------------------------------------------------------------------
//
// plugin は Recipe 探索ルート直下または Recipe 置き場直下の
// `widgets/<id>.js` sidecar ファイル。id の形式は言語側と共有する
// `comfyc_graph::valid_widget_plugin_id` が単一の源泉で、パス要素は受け付けない。

/// plugin JS のサイズ上限 (1 MiB)。超えるファイルは配信しない。
pub(crate) const MAX_WIDGET_SCRIPT_BYTES: usize = 1024 * 1024;

/// id を検証して正規化する (前後空白の除去のみ。形式が違うものは None)。
pub(crate) fn sanitize_widget_id(s: &str) -> Option<String> {
    let s = s.trim();
    if comfyc_graph::valid_widget_plugin_id(s) {
        Some(s.to_owned())
    } else {
        None
    }
}

/// plugin を探すディレクトリ列 (探索順)。
/// 各ルートについてルート直下の `widgets/`、次に配下の Recipe 置き場
/// (走査順) の `widgets/`。最初に見つかった物が使われる。
fn widget_search_dirs(state: &State) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut seen_roots: Vec<PathBuf> = Vec::new();
    for root in &recipe_roots(state) {
        if seen_roots.contains(root) {
            continue;
        }
        seen_roots.push(root.clone());
        dirs.push(root.join("widgets"));
        let mut containers: Vec<(Vec<String>, PathBuf)> = Vec::new();
        collect_recipe_containers(root, Vec::new(), &mut containers);
        containers.sort();
        for (_, dir) in containers {
            dirs.push(dir.join("widgets"));
        }
    }
    dirs
}

/// id に対応する plugin ファイルを探す (無ければ None)。
pub(crate) fn find_widget_script(state: &State, id: &str) -> Option<PathBuf> {
    let id = sanitize_widget_id(id)?;
    for dir in widget_search_dirs(state) {
        let p = dir.join(format!("{id}.js"));
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// 配信可能な plugin id の一覧 (ソート・重複排除済み)。
pub(crate) fn discover_widget_ids(state: &State) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for dir in widget_search_dirs(state) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.filter_map(|e| e.ok()) {
            let p = e.path();
            if !p.is_file() || !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("js")) {
                continue;
            }
            if let Some(stem) = p.file_stem().map(|s| s.to_string_lossy().into_owned()) {
                if let Some(id) = sanitize_widget_id(&stem) {
                    ids.push(id);
                }
            }
        }
    }
    ids.sort();
    ids.dedup();
    ids
}

/// `GET /api/generate/widgets` — plugin id の一覧 (探索順の発見結果)。
pub(crate) fn handle_widget_list(request: Request, state: &State) {
    respond_json(
        request,
        200,
        json!({ "widgets": discover_widget_ids(state) }),
    );
}

/// `GET /api/generate/widgets/<id>.js` — plugin スクリプト本体を配信する。
pub(crate) fn handle_widget_script(request: Request, state: &State, rest: &str) {
    let decoded = percent_decode(rest);
    let Some(stem) = decoded.strip_suffix(".js") else {
        respond_json(
            request,
            400,
            json!({"error": "widget script must be <id>.js"}),
        );
        return;
    };
    let Some(id) = sanitize_widget_id(stem) else {
        respond_json(request, 400, json!({"error": "invalid widget id"}));
        return;
    };
    let Some(path) = find_widget_script(state, &id) else {
        respond_json(request, 404, json!({"error": "widget not found"}));
        return;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        respond_json(request, 404, json!({"error": "widget not found"}));
        return;
    };
    if bytes.len() > MAX_WIDGET_SCRIPT_BYTES {
        respond_json(request, 413, json!({"error": "widget script too large"}));
        return;
    }
    // js として配信し、スニッフィングとキャッシュを抑える (開発中の差し替えを即時反映)。
    let headers: Vec<Header> = [
        ("Content-Type", "text/javascript; charset=utf-8"),
        ("X-Content-Type-Options", "nosniff"),
        ("Cache-Control", "no-store"),
        ("Connection", "close"),
    ]
    .iter()
    .map(|(k, v)| Header::from_bytes(&k[..], v.as_bytes()).unwrap())
    .collect();
    let mut resp = Response::from_data(bytes).with_chunked_threshold(usize::MAX);
    for h in headers {
        resp = resp.with_header(h);
    }
    let _ = request.respond(resp);
}

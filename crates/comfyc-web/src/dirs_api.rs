use super::*;
use crate::generate_api::media_kind_of_filename;
use crate::http::{read_json, respond_json, valid_server_url, MAX_UPLOAD_BYTES};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tiny_http::Request;

// ---------------------------------------------------------------------------
// API: 固定ディレクトリ (表示・変更・open) と入力アセット/出力保存
// ---------------------------------------------------------------------------
//
// 方針 (docs/en/human/deployment.md):
// - すべてのディレクトリは `comfyc-dirs` が一元解決する
//   (引数 > 環境変数 > config.json > OS 標準の既定)。
// - 変更は config.json へ保存され、次回起動時も効く。環境変数/引数で
//   明示指定された項目はそちらが常に優先されるため、Settings での変更は
//   環境変数指定時には上書きされない (応答の `sources` で確認できる)。
// - open-directory は種別ホワイトリストのみ受け付ける (任意パスを開かない)。

/// `GET /api/dirs` — 固定ディレクトリ一式と解決元、制限モードの状態。
pub(crate) fn handle_get_dirs(request: Request, state: &State) {
    respond_json(request, 200, dirs_json(state));
}

fn dirs_json(state: &State) -> Value {
    let dirs = dirs_snapshot(state);
    let settings = state.project.lock().unwrap();
    let mut v = dirs.to_json();
    v["projectDir"] = json!(settings.dir.as_ref().map(|p| p.display().to_string()));
    v["libPaths"] = json!(settings
        .lib_paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>());
    v["restrictFs"] = json!(state.restrict_fs);
    v["mxcActive"] = json!(std::env::var("COMFYC_MXC_ACTIVE").is_ok_and(|x| x == "1"));
    v["envVars"] = json!({
        "userDir": comfyc_dirs::ENV_USER_DIR,
        "dataDir": comfyc_dirs::ENV_DATA_DIR,
        "projectsDir": comfyc_dirs::ENV_PROJECT_DIR,
        "libDir": comfyc_dirs::ENV_LIB_DIR,
        "recipesDir": comfyc_dirs::ENV_RECIPES_DIR,
        "inputsDir": comfyc_dirs::ENV_INPUTS_DIR,
        "outputsDir": comfyc_dirs::ENV_OUTPUTS_DIR,
    });
    v
}

/// `POST /api/dirs` — Body: `{inputsDir?, outputsDir?, libDir?, recipesDir?}`。
/// 空文字列で config の指定を消し (既定へ戻る)、文字列でその場所へ変更する。
/// 変更は config.json へ保存され、即時適用される (dataDir だけはストアを
/// 開き直す必要があるため再起動時に効かせるものとして不可)。
pub(crate) fn handle_post_dirs(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    if parsed.get("dataDir").is_some() {
        respond_json(
            request,
            400,
            json!({"error": "dataDir cannot be changed at runtime because the generate store is already open; set COMFYC_WEB_DATA_DIR / --data-dir or config `dataDir` and restart"}),
        );
        return;
    }
    let Some(user_dir) = user_dir_snapshot(state) else {
        respond_json(
            request,
            400,
            json!({"error": "no user directory resolved; pass --inputs-dir/--outputs-dir/--lib-dir or COMFYC_*_DIR at startup instead"}),
        );
        return;
    };
    // (JSON キー, config キー)
    const KEYS: [(&str, &str); 4] = [
        ("inputsDir", "inputsDir"),
        ("outputsDir", "outputsDir"),
        ("libDir", "libDir"),
        ("recipesDir", "recipesDir"),
    ];
    let mut updates: Vec<(&str, Option<String>)> = Vec::new();
    for (json_key, cfg_key) in KEYS {
        if let Some(v) = parsed.get(json_key) {
            match v.as_str() {
                Some(s) => {
                    let t = s.trim();
                    if t.is_empty() {
                        updates.push((cfg_key, None));
                    } else {
                        updates.push((cfg_key, Some(t.to_owned())));
                    }
                }
                None => {
                    respond_json(
                        request,
                        400,
                        json!({"error": format!("{json_key} must be a string")} ),
                    );
                    return;
                }
            }
        }
    }
    if updates.is_empty() {
        respond_json(request, 200, dirs_json(state));
        return;
    }
    // 制限モード時は、新しい保存先が「現在のポリシー内」にあることだけを
    // 許可する。チェック無しだと設定自体でポリシーを自己拡張できてしまう
    // (B4: /api/dirs 経由の restrict-fs バイパス)。判定は適用前の
    // 現在のポリシーに対して行い、ポリシー外は 403 で何も変更しない。
    if state.restrict_fs {
        let policy = current_policy(state);
        for (cfg_key, new_val) in &updates {
            let Some(val) = new_val else { continue };
            let p = PathBuf::from(val);
            let check = if *cfg_key == "libDir" {
                policy.check_read(&p)
            } else {
                policy.check_write(&p)
            };
            if let Err(e) = check {
                respond_json(
                    request,
                    403,
                    json!({"error": format!("access policy denied relocating {cfg_key}: {e}")}),
                );
                return;
            }
        }
    }
    comfyc_dirs::update_config(&user_dir, &updates);
    // 解決し直す (環境変数/引数が勝っていればそちらが維持される)。
    // 現在のメモリ上の値を overrides として引き継ぐと config 変更が
    // 吸収されてしまうため、設定ファイルから読み直す形にする:
    // ここでは「config に書いた値」をそのまま参照値として適用し、
    // 解決元が Arg/Env の項目は元値を保持する。
    {
        let mut dirs = state.dirs.lock().unwrap();
        let cfg = comfyc_dirs::read_config(&user_dir);
        let base_user_dir = dirs.user_dir.clone();
        fn apply(
            slot: &mut PathBuf,
            source: &mut std::collections::HashMap<String, comfyc_dirs::DirSource>,
            key: &str,
            cfg_key: &str,
            cfg: &Value,
            base_user_dir: &Option<PathBuf>,
        ) {
            let current_src = source
                .get(key)
                .copied()
                .unwrap_or(comfyc_dirs::DirSource::Default);
            if matches!(
                current_src,
                comfyc_dirs::DirSource::Arg | comfyc_dirs::DirSource::Env
            ) {
                return;
            }
            match cfg.get(cfg_key).and_then(Value::as_str) {
                Some(s) if !s.trim().is_empty() => {
                    *slot = PathBuf::from(s.trim());
                    source.insert(key.to_owned(), comfyc_dirs::DirSource::Config);
                }
                _ => {
                    if let Some(u) = base_user_dir {
                        let sub = match key {
                            "inputsDir" => "inputs",
                            "outputsDir" => "outputs",
                            "libDir" => "lib",
                            _ => "recipes",
                        };
                        *slot = u.join(sub);
                        source.insert(key.to_owned(), comfyc_dirs::DirSource::Default);
                    }
                }
            }
        }
        let old_lib = dirs.lib_dir.clone();
        let comfyc_dirs::Dirs {
            inputs_dir: slot_inputs,
            outputs_dir: slot_outputs,
            lib_dir: slot_lib,
            recipes_dir: slot_recipes,
            sources: slot_sources,
            recipe_dirs: slot_recipe_dirs,
            ..
        } = &mut *dirs;
        apply(
            slot_inputs,
            slot_sources,
            "inputsDir",
            "inputsDir",
            &cfg,
            &base_user_dir,
        );
        apply(
            slot_outputs,
            slot_sources,
            "outputsDir",
            "outputsDir",
            &cfg,
            &base_user_dir,
        );
        apply(
            slot_lib,
            slot_sources,
            "libDir",
            "libDir",
            &cfg,
            &base_user_dir,
        );
        apply(
            slot_recipes,
            slot_sources,
            "recipesDir",
            "recipesDir",
            &cfg,
            &base_user_dir,
        );
        // recipe 探索ルート: 明示指定がなければ固定 recipes を先頭に差し替える。
        if !state.recipe_dirs_explicit {
            let mut roots = vec![slot_recipes.clone()];
            let bundled = PathBuf::from("recipes");
            if bundled.is_dir() {
                roots.push(bundled);
            }
            *slot_recipe_dirs = roots;
        }
        let new_lib = slot_lib.clone();
        drop(dirs);
        // lib 探索パス側にも追随させる (旧 lib dir の登録を差し替え)。
        if old_lib != new_lib {
            let mut settings = state.project.lock().unwrap();
            for p in settings.lib_paths.iter_mut() {
                if *p == old_lib {
                    *p = new_lib.clone();
                }
            }
        }
    }
    let dirs = dirs_snapshot(state);
    dirs.ensure_all();
    respond_json(request, 200, dirs_json(state));
}

/// `GET /api/open-directory?kind=<種別>` — サーバホスト上でディレクトリを開く。
/// 種別はホワイトリストのみ (`user|data|projects|lib|recipes|inputs|outputs|project`)。
/// コンテナ内では GUI が無いため実質無効だが、パスは応答に返す。
pub(crate) fn handle_open_directory(request: Request, query: &str, state: &State) {
    let params = query_params(query);
    let kind = params.get("kind").map(|s| s.as_str()).unwrap_or("");
    if !comfyc_dirs::DIR_KINDS.contains(&kind) {
        respond_json(
            request,
            400,
            json!({"error": format!("unknown kind `{kind}` (expected one of {})", comfyc_dirs::DIR_KINDS.join(", "))}),
        );
        return;
    }
    let dirs = dirs_snapshot(state);
    let path = if kind == "project" {
        state
            .project
            .lock()
            .unwrap()
            .dir
            .clone()
            .unwrap_or_else(|| dirs.projects_dir.clone())
    } else {
        match dirs.kind_path(kind) {
            Some(p) => p,
            None => {
                respond_json(
                    request,
                    400,
                    json!({"error": format!("directory `{kind}` is not resolved on this host")}),
                );
                return;
            }
        }
    };
    if let Err(e) = check_read_allowed(state, &path) {
        respond_json(request, 403, json!({"error": e}));
        return;
    }
    match comfyc_dirs::open_directory(&path) {
        Ok(()) => respond_json(
            request,
            200,
            json!({"opened": path.display().to_string(), "kind": kind}),
        ),
        Err(e) => respond_json(
            request,
            400,
            json!({"error": e, "path": path.display().to_string()}),
        ),
    }
}

/// `GET /api/generate/input-assets` — 固定 inputs ディレクトリ内の
/// アセット一覧 (よく使う画像等を generate のファイル投入に使えるようにする)。
pub(crate) fn handle_input_assets(request: Request, state: &State) {
    let dirs = dirs_snapshot(state);
    let root = dirs.inputs_dir.clone();
    let mut assets: Vec<Value> = Vec::new();
    if root.is_dir() {
        let root_norm = comfyc_dirs::normalize_path(&root);
        let mut stack: Vec<(PathBuf, usize)> = vec![(root.clone(), 0)];
        let mut visited: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
        while let Some((dir, depth)) = stack.pop() {
            if !visited.insert(comfyc_dirs::normalize_path(&dir)) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    if depth < 3 {
                        stack.push((p, depth + 1));
                    }
                } else if let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) {
                    if media_kind_of_filename(&name).is_some() {
                        // 領域外 (symlink 等) は一覧から外す。
                        if !comfyc_dirs::is_within(&p, &root_norm) {
                            continue;
                        }
                        let rel = p
                            .strip_prefix(&root)
                            .unwrap_or(&p)
                            .to_string_lossy()
                            .replace('\\', "/");
                        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        assets.push(json!({"name": rel, "size": size}));
                    }
                }
                if assets.len() >= 500 {
                    break;
                }
            }
        }
    }
    assets.sort_by(|a, b| {
        a.get("name")
            .and_then(Value::as_str)
            .cmp(&b.get("name").and_then(Value::as_str))
    });
    respond_json(
        request,
        200,
        json!({"inputsDir": root.display().to_string(), "assets": assets}),
    );
}

/// `POST /api/generate/upload-asset` — Body: `{server, name, persist?}`。
/// 固定 inputs ディレクトリ内のファイルを読み、ComfyUI へアップロードする。
/// `name` は inputsDir からの相対パスのみ受け付ける (領域外は拒否)。
pub(crate) fn handle_upload_asset(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let server_raw = parsed.get("server").and_then(Value::as_str).unwrap_or("");
    let Some(server) = valid_server_url(server_raw) else {
        respond_json(
            request,
            400,
            json!({"error": "missing or invalid `server`"}),
        );
        return;
    };
    if let Err(e) = check_server_allowed(state, &server) {
        respond_json(request, 403, json!({"error": e}));
        return;
    }
    let name = parsed.get("name").and_then(Value::as_str).unwrap_or("");
    let dirs = dirs_snapshot(state);
    let Some(path) = resolve_inside(&dirs.inputs_dir, name) else {
        respond_json(
            request,
            404,
            json!({"error": format!("input asset not found (or outside inputs dir): {name}")}),
        );
        return;
    };
    if let Err(e) = check_read_allowed(state, &path) {
        respond_json(request, 403, json!({"error": e}));
        return;
    }
    let meta = match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => m,
        _ => {
            respond_json(request, 404, json!({"error": "input asset not found"}));
            return;
        }
    };
    if meta.len() > MAX_UPLOAD_BYTES as u64 {
        respond_json(request, 413, json!({"error": "input asset is too large"}));
        return;
    }
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            respond_json(
                request,
                400,
                json!({"error": format!("cannot read input asset: {e}")}),
            );
            return;
        }
    };
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "asset".to_owned());
    let persist = parsed
        .get("persist")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match crate::generate_api::relay_upload(state, &server, &filename, &bytes, persist) {
        Ok(resp) => respond_json(request, 200, resp),
        Err(e) => respond_json(request, 502, json!({"error": e})),
    }
}

/// `POST /api/outputs/save` — Body: `{server, filename, subfolder?, type?}` または
/// `{historyId, imageIndex?}`。run 結果ファイルを ComfyUI から取得し、
/// 固定 outputs ディレクトリへ保存する (editor / generate 双方から使う)。
pub(crate) fn handle_save_output(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let (server_raw, filename, subfolder, ty) =
        if let Some(history_id) = parsed.get("historyId").and_then(Value::as_str) {
            let image_index = parsed
                .get("imageIndex")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let store = state.store.lock().unwrap();
            let Some(entry) = store.history.iter().find(|h| h.id == history_id) else {
                respond_json(request, 404, json!({"error": "history entry not found"}));
                return;
            };
            let Some(img) = entry.outputs.get(image_index) else {
                respond_json(request, 404, json!({"error": "history image not found"}));
                return;
            };
            (
                entry.server.clone(),
                img.get("filename")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                img.get("subfolder")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                img.get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("output")
                    .to_owned(),
            )
        } else {
            (
                parsed
                    .get("server")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                parsed
                    .get("filename")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                parsed
                    .get("subfolder")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                parsed
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("output")
                    .to_owned(),
            )
        };
    let Some(server) = valid_server_url(&server_raw) else {
        respond_json(
            request,
            400,
            json!({"error": "missing or invalid `server`"}),
        );
        return;
    };
    if filename.is_empty() {
        respond_json(request, 400, json!({"error": "missing `filename`"}));
        return;
    }
    if let Err(e) = check_server_allowed(state, &server) {
        respond_json(request, 403, json!({"error": e}));
        return;
    }
    let client = comfy_client(state, server.clone());
    let bytes = match client.download_view_limited(&filename, &subfolder, &ty, 256 * 1024 * 1024) {
        Ok(b) => b,
        Err(e) => {
            respond_json(
                request,
                502,
                json!({"error": format!("failed to fetch output file {filename}: {e}")}),
            );
            return;
        }
    };
    let dirs = dirs_snapshot(state);
    let _ = std::fs::create_dir_all(&dirs.outputs_dir);
    // 保存名はベース名のみ (サーバ応答のパス要素は捨てる)。衝突時は連番を付ける。
    let base = sanitize_output_filename(&filename);
    let mut dest = dirs.outputs_dir.join(&base);
    if let Err(e) = check_write_allowed(state, &dest) {
        respond_json(request, 403, json!({"error": e}));
        return;
    }
    if dest.exists() {
        let stem = Path::new(&base)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "output".to_owned());
        let ext = Path::new(&base)
            .extension()
            .map(|s| format!(".{}", s.to_string_lossy()))
            .unwrap_or_default();
        let mut n = 1;
        loop {
            dest = dirs.outputs_dir.join(format!("{stem}-{n}{ext}"));
            if !dest.exists() {
                break;
            }
            n += 1;
        }
    }
    match std::fs::write(&dest, &bytes) {
        Ok(()) => respond_json(
            request,
            200,
            json!({
                "path": dest.display().to_string(),
                "filename": dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                "size": bytes.len(),
            }),
        ),
        Err(e) => respond_json(
            request,
            400,
            json!({"error": format!("cannot save to {}: {e}", dest.display())}),
        ),
    }
}

/// `<root>/<rel>` を root 配下に解決する。絶対パス・`..` 等で外へ出る名前は拒否。
fn resolve_inside(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.trim().trim_start_matches(['/', '\\']);
    if rel.is_empty() {
        return None;
    }
    let candidate = root.join(rel);
    if comfyc_dirs::is_within(&candidate, root) {
        Some(candidate)
    } else {
        None
    }
}

/// 出力ファイル名のサニタイズ (ベース名化 + 制御文字除去)。
fn sanitize_output_filename(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('.');
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "output".to_owned()
    } else {
        cleaned
    }
}

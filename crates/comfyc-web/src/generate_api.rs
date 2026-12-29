use super::*;
use crate::editor_api::upload_response;
use crate::http::{
    percent_decode, read_bytes, read_json, read_value_limited, respond_json, valid_server_url,
    MAX_OBJECT_INFO_BYTES, MAX_UPLOAD_BYTES,
};
use crate::recipes::upload_extension_ok;
use crate::store::{
    save_store_locked, validate_preset_values, GenerateStore, MAX_HANDOFFS, MAX_HISTORY,
};
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tiny_http::Request;

/// `/object_info` の取得キャッシュ (サーバURL → (取得時刻, JSON))。
/// ComfyUI の初回 object_info 生成は数秒〜十数秒かかることがあり、種別ごとに
/// 毎回叩くとレシピ切替の体感が数秒単位で遅くなる。15秒だけ保持し、
/// ファイルのアップロード/取り込み成功時に無効化する。
const OBJECT_INFO_TTL: Duration = Duration::from_secs(15);

fn object_info_cache() -> &'static Mutex<std::collections::HashMap<String, (Instant, Value)>> {
    static CACHE: OnceLock<Mutex<std::collections::HashMap<String, (Instant, Value)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

pub(crate) fn invalidate_object_info(server: &str) {
    let key = server.trim_end_matches('/').to_owned();
    if let Ok(mut cache) = object_info_cache().lock() {
        cache.remove(&key);
    }
}

/// キャッシュ付きで `/object_info` を取得する。失敗時はメッセージを返す。
fn fetch_object_info_cached(
    server: &str,
    upstream: &str,
    headers: &[(String, String)],
) -> Result<Value, String> {
    // キャッシュはブラウザが渡す URL 単位。上流への接続には常に INTERNAL URL を使う。
    let key = server.trim_end_matches('/').to_owned();
    if let Ok(cache) = object_info_cache().lock() {
        if let Some((at, value)) = cache.get(&key) {
            if at.elapsed() < OBJECT_INFO_TTL {
                return Ok(value.clone());
            }
        }
    }
    let url = format!("{}/object_info", upstream.trim_end_matches('/'));
    let resp =
        apply_upstream_headers(ureq::get(&url).timeout(Duration::from_secs(30)), headers).call();
    let value: Value = match resp {
        Ok(r) => read_value_limited(r.into_reader(), MAX_OBJECT_INFO_BYTES, "object_info")?,
        Err(ureq::Error::Status(code, _)) => {
            return Err(format!("failed to fetch {url}: HTTP {code}"))
        }
        Err(e) => return Err(format!("failed to fetch {url}: {e}")),
    };
    if let Ok(mut cache) = object_info_cache().lock() {
        cache.insert(key, (Instant::now(), value.clone()));
    }
    Ok(value)
}

// ---------------------------------------------------------------------------
// API: 値つき再 compile → job 投入 (issue #40, 設計書 13 §8)
// ---------------------------------------------------------------------------

/// `POST /api/generate/run`: `{recipeId | source, values, server, timeoutSecs?, meta?}`。
/// `values` は `{"<paramName>": <value>}` の単一形式 (preset / history / ext API / CLI と共通)。
/// 既定値を実値で置換して `.chanpuru` を再 compile し、prompt を ComfyUI へ投入する。
pub(crate) fn handle_generate_run(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e, "diagnostics": []}));
            return;
        }
    };
    let server_raw = parsed.get("server").and_then(Value::as_str).unwrap_or("");
    if server_raw.trim().is_empty() {
        respond_json(
            request,
            400,
            json!({"error": "missing `server`", "diagnostics": []}),
        );
        return;
    }
    let Some(server) = valid_server_url(server_raw) else {
        respond_json(
            request,
            400,
            json!({"error": "invalid `server` URL (expected an origin like http://127.0.0.1:8188; path prefixes are not supported)", "diagnostics": []}),
        );
        return;
    };
    if let Err(e) = crate::check_server_allowed(state, &server) {
        respond_json(request, 403, json!({"error": e, "diagnostics": []}));
        return;
    }
    let Some(schema) = crate::compile::current_schema(state) else {
        respond_json(
            request,
            400,
            json!({"error": "no node schema loaded (use Sync nodes or pass --schema)", "diagnostics": []}),
        );
        return;
    };
    let values = match parsed.get("values") {
        None | Some(Value::Null) => comfyc_graph::lower::ParamValues::new(),
        Some(v) => match comfyc_graph::lower::parse_param_values(v) {
            Ok(vals) => vals,
            Err(e) => {
                respond_json(request, 400, json!({"error": e, "diagnostics": []}));
                return;
            }
        },
    };
    let (prompt, descriptor, warnings) =
        if let Some(recipe_id) = parsed.get("recipeId").and_then(Value::as_str) {
            let segs: Vec<&str> = recipe_id.split('/').collect();
            let Some(stem) = segs
                .last()
                .and_then(|s| crate::recipes::sanitize_recipe_segment(s))
            else {
                respond_json(
                    request,
                    400,
                    json!({"error": "invalid `recipeId`", "diagnostics": []}),
                );
                return;
            };
            let container_rel = segs[..segs.len().saturating_sub(1)].join("/");
            let Some(recipe_dir) = crate::recipes::find_recipe_dir(state, &container_rel) else {
                respond_json(
                    request,
                    404,
                    json!({"error": "recipe not found", "diagnostics": []}),
                );
                return;
            };
            let lib_paths = crate::recipes::recipe_lib_paths(state);
            match crate::recipes::compile_recipe_entry_with_values(
                &recipe_dir,
                &stem,
                &schema,
                &lib_paths,
                &values,
            ) {
                Ok(ok) => (ok.prompt, ok.descriptor, ok.warnings),
                Err(diags) => {
                    respond_json(
                        request,
                        400,
                        json!({"error": "compile failed", "diagnostics": diags}),
                    );
                    return;
                }
            }
        } else if let Some(source) = parsed.get("source").and_then(Value::as_str) {
            // generate UI の handoff 由来ソースは local trusted なので flag gate は
            // ext API 側だけに適用する (設計書 13 §8)。
            let ctx = crate::compile::ProjectContext::from_request(&parsed, state);
            match crate::compile::compile_source_with_values(source, &schema, None, &ctx, &values) {
                Ok((prompt, descriptor)) => (prompt, descriptor, Vec::new()),
                Err(diags) => {
                    respond_json(
                        request,
                        400,
                        json!({"error": "compile failed", "diagnostics": diags}),
                    );
                    return;
                }
            }
        } else {
            respond_json(
                request,
                400,
                json!({"error": "missing `recipeId` or `source`", "diagnostics": []}),
            );
            return;
        };

    if parsed.get("preview").and_then(Value::as_bool) == Some(true) {
        respond_json(
            request,
            200,
            json!({"prompt": prompt, "descriptor": descriptor, "warnings": warnings}),
        );
        return;
    }
    let timeout_secs = parsed
        .get("timeoutSecs")
        .and_then(Value::as_u64)
        .unwrap_or(600)
        .clamp(1, 3600);
    let meta = parsed.get("meta").cloned().filter(|v| v.is_object());
    let job_id = crate::jobs::spawn_run_job(
        state,
        server,
        prompt.clone(),
        timeout_secs,
        meta,
        crate::comfy_headers_snapshot(state),
    );
    respond_json(
        request,
        202,
        json!({
            "jobId": job_id,
            "status": "running",
            "prompt": prompt,
            "descriptor": descriptor,
            "warnings": warnings,
        }),
    );
}

// ---------------------------------------------------------------------------
// API: generate の user preset / 履歴 / handoff
// ---------------------------------------------------------------------------

pub(crate) fn handle_presets_list(request: Request, state: &State) {
    let store = state.store.lock().unwrap();
    let mut presets: Vec<Value> = store
        .presets
        .iter()
        .map(GenerateStore::preset_summary_json)
        .collect();
    // 更新の新しい順
    presets.sort_by_key(|b| {
        std::cmp::Reverse(b.get("updatedAt").and_then(Value::as_u64).unwrap_or(0))
    });
    respond_json(request, 200, json!({"presets": presets}));
}

/// Body: `{id?, name?, target, source?, values}`。id が既存なら更新、無ければ新規作成。
pub(crate) fn handle_preset_save(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let Some(target) = parsed
        .get("target")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    else {
        respond_json(request, 400, json!({"error": "missing `target`"}));
        return;
    };
    let values = match validate_preset_values(&parsed.get("values").cloned().unwrap_or(json!({}))) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let name = parsed
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| target.rsplit('/').next().unwrap_or("preset").to_owned());
    let source = parsed
        .get("source")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let now = now_unix();
    let saved = {
        let mut store = state.store.lock().unwrap();
        let id = match parsed
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            Some(existing) if store.presets.iter().any(|b| b.id == existing) => existing.to_owned(),
            _ => new_id(state, "preset"),
        };
        let saved = store.upsert_preset(id, name, target.to_owned(), source, values, now);
        save_store_locked(state, &store);
        saved
    };
    respond_json(
        request,
        200,
        json!({
            "id": saved.id,
            "name": saved.name,
            "target": saved.target,
            "values": saved.values,
            "createdAt": saved.created_at,
            "updatedAt": saved.updated_at,
        }),
    );
}

pub(crate) fn handle_preset_get(request: Request, state: &State, id: &str) {
    let id = percent_decode(id);
    let store = state.store.lock().unwrap();
    match store.presets.iter().find(|b| b.id == id) {
        Some(b) => respond_json(request, 200, GenerateStore::preset_to_json(b)),
        None => respond_json(request, 404, json!({"error": "preset not found"})),
    }
}

pub(crate) fn handle_preset_delete(request: Request, state: &State, id: &str) {
    let id = percent_decode(id);
    let mut store = state.store.lock().unwrap();
    let before = store.presets.len();
    store.presets.retain(|b| b.id != id);
    if store.presets.len() == before {
        respond_json(request, 404, json!({"error": "preset not found"}));
        return;
    }
    save_store_locked(state, &store);
    respond_json(request, 200, json!({"deleted": true, "id": id}));
}

/// 1ページあたりの既定件数 (issue #45: 直近 100 件をページ分割して表示する)。
pub(crate) const HISTORY_PAGE_SIZE: usize = 20;

/// `GET /api/generate/history` — 履歴一覧。
/// `?page=N&perPage=M` でページ分割する (page は 1 始まり、新しい順)。
/// クエリが無い場合は従来どおり全件 (上限 MAX_HISTORY) を返す。
pub(crate) fn handle_history_list(request: Request, query: &str, state: &State) {
    let q = query_params(query);
    let store = state.store.lock().unwrap();
    let total = store.history.len();
    let Some(page_raw) = q.get("page") else {
        let entries: Vec<Value> = store
            .history
            .iter()
            .map(|h| GenerateStore::history_to_json(h))
            .collect();
        respond_json(
            request,
            200,
            json!({"entries": entries, "page": 1, "perPage": MAX_HISTORY, "total": total, "totalPages": 1}),
        );
        return;
    };
    let per_page = q
        .get("perPage")
        .or_else(|| q.get("per_page"))
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(HISTORY_PAGE_SIZE)
        .clamp(1, MAX_HISTORY);
    let total_pages = total.div_ceil(per_page).max(1);
    let page = page_raw
        .parse::<usize>()
        .ok()
        .unwrap_or(1)
        .clamp(1, total_pages);
    let start = (page - 1) * per_page;
    let entries: Vec<Value> = store
        .history
        .iter()
        .skip(start)
        .take(per_page)
        .map(|h| GenerateStore::history_to_json(h))
        .collect();
    respond_json(
        request,
        200,
        json!({
            "entries": entries,
            "page": page,
            "perPage": per_page,
            "total": total,
            "totalPages": total_pages,
        }),
    );
}

pub(crate) fn handle_history_get(request: Request, state: &State, id: &str) {
    let id = percent_decode(id);
    let store = state.store.lock().unwrap();
    match store.history.iter().find(|h| h.id == id) {
        Some(h) => respond_json(request, 200, GenerateStore::history_to_json(h)),
        None => respond_json(request, 404, json!({"error": "history entry not found"})),
    }
}

pub(crate) fn handle_history_delete(request: Request, state: &State, id: &str) {
    let id = percent_decode(id);
    let mut store = state.store.lock().unwrap();
    let before = store.history.len();
    store.history.retain(|h| h.id != id);
    if store.history.len() == before {
        respond_json(request, 404, json!({"error": "history entry not found"}));
        return;
    }
    save_store_locked(state, &store);
    respond_json(request, 200, json!({"deleted": true, "id": id}));
}

pub(crate) fn handle_history_clear(request: Request, state: &State) {
    let mut store = state.store.lock().unwrap();
    let cleared = store.history.len();
    store.history.clear();
    save_store_locked(state, &store);
    respond_json(request, 200, json!({"cleared": cleared}));
}

/// editor → generate の引き継ぎ保存。Body: `{source, graph?, server?}` → `{id, url}`。
pub(crate) fn handle_handoff_save(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let Some(source) = parsed
        .get("source")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    else {
        respond_json(request, 400, json!({"error": "missing `source`"}));
        return;
    };
    let server = parsed
        .get("server")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/')
        .to_owned();
    let graph = parsed
        .get("graph")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let id = new_id(state, "handoff");
    {
        let mut handoffs = state.handoffs.lock().unwrap();
        if handoffs.len() >= MAX_HANDOFFS {
            if let Some(oldest) = handoffs
                .iter()
                .min_by_key(|(_, h)| h.created_at)
                .map(|(k, _)| k.clone())
            {
                handoffs.remove(&oldest);
            }
        }
        handoffs.insert(
            id.clone(),
            Handoff {
                source: source.to_owned(),
                graph,
                server,
                project_dir: parsed
                    .get("projectDir")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned),
                created_at: now_unix(),
            },
        );
    }
    respond_json(
        request,
        200,
        json!({"id": id, "url": format!("/generate?handoff={id}")}),
    );
}

/// handoff を1回だけ取り出す (取り出し後に削除)。generate ページのリダイレクト先。
pub(crate) fn handle_handoff_get(request: Request, state: &State, id: &str) {
    let id = percent_decode(id);
    let handoff = state.handoffs.lock().unwrap().remove(&id);
    match handoff {
        Some(h) => respond_json(
            request,
            200,
            json!({
                "source": h.source,
                "graph": h.graph,
                "server": h.server,
                "projectDir": h.project_dir,
                "createdAt": h.created_at,
            }),
        ),
        None => respond_json(
            request,
            404,
            json!({"error": "handoff not found (expired or already used)"}),
        ),
    }
}

// ---------------------------------------------------------------------------
// API: ComfyUI サーバの入力画像ファイル一覧 (generate の画像選択リスト用)
// ---------------------------------------------------------------------------

/// ファイル名の拡張子からメディア種別を判定する ("image" / "audio" / "video")。
pub(crate) fn media_kind_of_filename(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit('.').next()?;
    match ext {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "avif" => Some("image"),
        "wav" | "mp3" | "flac" | "ogg" | "m4a" | "aac" => Some("audio"),
        "mp4" | "webm" | "mov" | "mkv" | "avi" | "m4v" => Some("video"),
        _ => None,
    }
}

/// COMBO widget 仕様から選択肢 (文字列) を取り出す。形式は2通りある:
/// `[["a.png", ...], {...}]` (ファイル一覧そのもの) と `["COMBO", {"options": [...]}]`。
pub(crate) fn combo_options_of(spec: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(arr) = spec.as_array() else {
        return out;
    };
    if let Some(Value::Array(opts)) = arr.first() {
        for item in opts {
            if let Some(s) = item.as_str() {
                out.push(s.to_owned());
            }
        }
    }
    if let Some(opts) = arr
        .get(1)
        .and_then(|o| o.pointer("/options"))
        .and_then(Value::as_array)
    {
        for item in opts {
            // 通常の COMBO は文字列、DYNAMICCOMBO は {"key": ..., "inputs": ...}。
            if let Some(s) = item
                .as_str()
                .or_else(|| item.get("key").and_then(Value::as_str))
            {
                out.push(s.to_owned());
            }
        }
    }
    out
}

/// `/object_info` からファイル選択肢を集める。
///
/// `kind` は "image" / "audio" / "video" / "all"。全クラスの COMBO 入力を走査し、
/// メディア拡張子を持つ選択肢を種別で集める — LoadImage 系だけでなく
/// カスタムノードのファイル入力も対象になる。後方互換のため LoadImage 系の
/// `image` 選択肢は拡張子で弾かずに全件含める (kind が image/all のとき)。
/// 重複を除いてソートする。
pub(crate) fn input_files_from_object_info(v: &Value, kind: &str) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    let push = |files: &mut Vec<String>, s: &str| {
        if !s.is_empty() && !files.iter().any(|f| f == s) {
            files.push(s.to_owned());
        }
    };
    if let Some(classes) = v.as_object() {
        for node in classes.values() {
            for section in ["required", "optional"] {
                let Some(inputs) = node
                    .pointer(&format!("/input/{section}"))
                    .and_then(Value::as_object)
                else {
                    continue;
                };
                for spec in inputs.values() {
                    for opt in combo_options_of(spec) {
                        if let Some(k) = media_kind_of_filename(&opt) {
                            if kind == "all" || kind == k {
                                push(&mut files, &opt);
                            }
                        }
                    }
                }
            }
        }
    }
    if matches!(kind, "image" | "all") {
        for class in ["LoadImage", "LoadImageMask"] {
            for section in ["required", "optional"] {
                let Some(spec) = v
                    .get(class)
                    .and_then(|c| c.pointer(&format!("/input/{section}/image")))
                else {
                    continue;
                };
                for opt in combo_options_of(spec) {
                    push(&mut files, &opt);
                }
            }
        }
    }
    files.sort();
    files
}

/// `GET /api/generate/input-files?server=<url>&kind=<image|audio|video|all>`
/// 指定サーバの `/object_info` を叩き、ファイル入力が選べるメディアファイル一覧を返す。
/// generate フォームのファイル系パラメータ (enum / str) の選択肢を最新化するために使う。
pub(crate) fn handle_input_files(request: Request, query: &str, state: &State) {
    let params = query_params(query);
    let server_raw = params.get("server").map(|s| s.as_str()).unwrap_or("");
    if server_raw.trim().is_empty() {
        respond_json(request, 400, json!({"error": "missing `server`"}));
        return;
    }
    let Some(server) = valid_server_url(server_raw) else {
        respond_json(request, 400, json!({"error": "invalid server url"}));
        return;
    };
    if let Err(e) = check_server_allowed(state, &server) {
        respond_json(request, 403, json!({"error": e}));
        return;
    }
    let headers = comfy_headers_snapshot(state);
    let value =
        match fetch_object_info_cached(&server, &crate::comfy_upstream(state, &server), &headers) {
            Ok(v) => v,
            Err(e) => {
                respond_json(request, 502, json!({"error": e}));
                return;
            }
        };
    let kind_raw = params.get("kind").map(|s| s.as_str()).unwrap_or("image");
    let kind = if matches!(kind_raw, "image" | "audio" | "video" | "all") {
        kind_raw
    } else {
        "image"
    };
    let mut files = input_files_from_object_info(&value, kind);
    files.truncate(1000);
    respond_json(
        request,
        200,
        json!({"server": server, "kind": kind, "files": files}),
    );
}

/// `POST /api/generate/upload-image?server=<url>&filename=<name>[&type=temp|input][&persist=1]`
/// 本文は画像バイト列そのもの。ComfyUI の `/upload/image` へ中継する。
///
/// 既定は **temp 配置 (ephemeral)** で、応答 `value` は
/// `comfyc-web/<name>[temp]` 注釈形になる (ComfyUI 起動時に消去される)。
/// `persist=1` または `type=input` のときだけ input へ永続配置し、
/// 応答 `value` は従来どおり `<name>` になる (design/11 §6.1 と同じ方針)。
pub(crate) fn handle_upload_image(mut request: Request, query: &str, state: &State) {
    let params = query_params(query);
    let Some(server) = params.get("server").and_then(|s| valid_server_url(s)) else {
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
    let filename_raw = params.get("filename").cloned().unwrap_or_default();
    let filename = comfyc_client::sanitize_upload_filename(&filename_raw);
    if !upload_extension_ok(&filename) {
        respond_json(
            request,
            400,
            json!({"error": format!("unsupported media file name: {filename} (image/audio/video extensions only)")}),
        );
        return;
    }
    let bytes = match read_bytes(&mut request, MAX_UPLOAD_BYTES) {
        Ok(b) => b,
        Err(e) => {
            let status = if e.contains("too large") { 413 } else { 400 };
            respond_json(request, status, json!({"error": e}));
            return;
        }
    };
    if bytes.is_empty() {
        respond_json(request, 400, json!({"error": "empty image body"}));
        return;
    }
    // 配置先: 既定 temp (ephemeral)。persist=1 / type=input のみ永続化する。
    let persist = params
        .get("persist")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
        || params.get("type").map(|v| v == "input").unwrap_or(false);
    match relay_upload(state, &server, &filename, &bytes, persist) {
        Ok(resp) => respond_json(request, 200, resp),
        Err(e) => respond_json(request, 502, json!({"error": e})),
    }
}

/// バイト列を ComfyUI へアップロードし、応答 JSON を組み立てる
/// (browser upload と固定 inputs からの upload-asset で共用)。
/// `persist` のときだけ input へ永続配置し、既定は temp (ephemeral)。
pub(crate) fn relay_upload(
    state: &State,
    server: &str,
    filename: &str,
    bytes: &[u8],
    persist: bool,
) -> Result<Value, String> {
    let (upload_type, subfolder) = if persist {
        ("input", "")
    } else {
        ("temp", "comfyc-web")
    };
    let client = comfy_client(state, server.to_owned());
    let uploaded = client
        .upload_image_typed(filename, bytes, subfolder, true, upload_type)
        .map_err(|e| e.to_string())?;
    invalidate_object_info(server);
    let size = bytes.len();
    let mut resp = upload_response(&uploaded, size);
    let name = uploaded
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(filename)
        .to_owned();
    let resp_subfolder = uploaded
        .get("subfolder")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(subfolder)
        .to_owned();
    resp["placement"] = json!(upload_type);
    resp["type"] = json!(upload_type);
    resp["ephemeral"] = json!(!persist);
    resp["subfolder"] = json!(resp_subfolder);
    resp["value"] = json!(if persist {
        if resp_subfolder.is_empty() {
            name.clone()
        } else {
            format!("{resp_subfolder}/{name}")
        }
    } else if resp_subfolder.is_empty() {
        format!("{name}[temp]")
    } else {
        format!("{resp_subfolder}/{name}[temp]")
    });
    Ok(resp)
}

/// `POST /api/generate/use-as-input`
/// Body: `{server, filename, subfolder?, type?}` または
/// `{historyId, imageIndex?}` を受け、生成済み画像を ComfyUI の入力
/// フォルダ (LoadImage が読める場所) へコピーしてその名前を返す。
/// サーバ側で `/view` → `/upload/image` を合成し、バイト列はブラウザを
/// 通らない。宛先名は `comfyc-chain_<元名>` で冪等 (連打しても1ファイル)。
pub(crate) fn handle_use_as_input(mut request: Request, state: &State) {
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
            let entry = store.history.iter().find(|h| h.id == history_id);
            let Some(entry) = entry else {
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
    if let Err(e) = check_server_allowed(state, &server) {
        respond_json(request, 403, json!({"error": e}));
        return;
    }
    if filename.is_empty() {
        respond_json(request, 400, json!({"error": "missing `filename`"}));
        return;
    }
    let client = comfy_client(state, server.clone());
    // Use-as-input で取り込むファイルも上限付きで読む (悪意ある/壊れた
    // サーバ応答で OOM させない。アップロード上限と同値の 32 MiB)。
    let bytes = match client.download_view_limited(&filename, &subfolder, &ty, MAX_UPLOAD_BYTES) {
        Ok(b) => b,
        Err(e) => {
            respond_json(
                request,
                502,
                json!({"error": format!("failed to fetch source image {filename}: {e}")}),
            );
            return;
        }
    };
    let chained_name = format!(
        "comfyc-chain_{}",
        comfyc_client::sanitize_upload_filename(&filename)
    );
    let size = bytes.len();
    match client.upload_image(&chained_name, &bytes, "", true) {
        Ok(uploaded) => {
            invalidate_object_info(&server);
            respond_json(request, 200, upload_response(&uploaded, size))
        }
        Err(e) => respond_json(request, 502, json!({"error": e.to_string()})),
    }
}

/// `GET /api/generate/combo-options?server=<url>&class=<Class>&input=<name>`
/// 指定ノード入力の COMBO 選択肢をサーバから取得し直す (モデル一覧の更新用)。
pub(crate) fn handle_combo_options(request: Request, query: &str, state: &State) {
    let params = query_params(query);
    let Some(server) = params.get("server").and_then(|s| valid_server_url(s)) else {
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
    let class = params.get("class").cloned().unwrap_or_default();
    let input = params.get("input").cloned().unwrap_or_default();
    if class.is_empty() || input.is_empty() {
        respond_json(request, 400, json!({"error": "missing `class` or `input`"}));
        return;
    }
    let headers = comfy_headers_snapshot(state);
    let value =
        match fetch_object_info_cached(&server, &crate::comfy_upstream(state, &server), &headers) {
            Ok(v) => v,
            Err(e) => {
                respond_json(request, 502, json!({"error": e}));
                return;
            }
        };
    let options = combo_options_from_object_info(&value, &class, &input);
    respond_json(
        request,
        200,
        json!({"server": server, "class": class, "input": input, "options": options}),
    );
}

/// `/object_info` から1入力の COMBO 選択肢を取り出す。
/// 形式: `[["a", ...], {...}]` / `["COMBO", {"options": [...]}]` /
/// `["COMFY_DYNAMICCOMBO_V3", {"options": [{"key": ..., "inputs": ...}]}]` (キーを返す)。
/// `input` は DYNAMICCOMBO サブ入力のドット名 (`model.resolution`) も可。
pub(crate) fn combo_options_from_object_info(v: &Value, class: &str, input: &str) -> Vec<Value> {
    pub(crate) fn options_of(spec: &Value) -> Option<Vec<Value>> {
        let arr = spec.as_array()?;
        if let Some(Value::Array(opts)) = arr.first() {
            return Some(opts.clone());
        }
        let opts = arr
            .get(1)
            .and_then(|o| o.pointer("/options"))
            .and_then(Value::as_array)?;
        // DYNAMICCOMBO の選択肢オブジェクトはキー文字列に寄せる。
        Some(
            opts.iter()
                .map(|item| match item.get("key").and_then(Value::as_str) {
                    Some(k) => json!(k),
                    None => item.clone(),
                })
                .collect(),
        )
    }
    for section in ["required", "optional"] {
        let Some(spec) = v
            .get(class)
            .and_then(|c| c.pointer(&format!("/input/{section}/{input}")))
        else {
            continue;
        };
        if let Some(opts) = options_of(spec) {
            return opts;
        }
    }
    // ドット名: 親 DYNAMICCOMBO の選択肢を辿ってサブ入力仕様を探す。
    if let Some((head, rest)) = input.split_once('.') {
        for section in ["required", "optional"] {
            let Some(spec) = v
                .get(class)
                .and_then(|c| c.pointer(&format!("/input/{section}/{head}")))
            else {
                continue;
            };
            if let Some(sub) = find_dynamic_sub_spec(spec, rest) {
                if let Some(opts) = options_of(sub) {
                    return opts;
                }
            }
        }
    }
    Vec::new()
}

/// DYNAMICCOMBO 仕様の全選択肢からドットパス (`resolution`、`codec.encoding`) の
/// サブ入力仕様を探す。
pub(crate) fn find_dynamic_sub_spec<'a>(spec: &'a Value, rest: &str) -> Option<&'a Value> {
    let arr = spec.as_array()?;
    let ty = arr.first()?.as_str()?;
    if !ty.starts_with("COMFY_DYNAMICCOMBO_") {
        return None;
    }
    let options = arr.get(1)?.pointer("/options")?.as_array()?;
    let (head, tail) = match rest.split_once('.') {
        Some((h, t)) => (h, Some(t)),
        None => (rest, None),
    };
    for choice in options {
        for group in ["required", "optional"] {
            if let Some(sub) = choice.pointer(&format!("/inputs/{group}/{head}")) {
                return match tail {
                    None => Some(sub),
                    Some(t) => match find_dynamic_sub_spec(sub, t) {
                        Some(found) => Some(found),
                        None => continue,
                    },
                };
            }
        }
    }
    None
}

pub(crate) fn schema_const_plain(v: &comfyc_schema::ConstValue) -> Value {
    use comfyc_schema::ConstValue as C;
    match v {
        C::Int(n) => json!(n),
        C::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
        C::Str(s) => json!(s),
        C::Bool(b) => json!(b),
        C::List(items) => json!(items.iter().map(schema_const_plain).collect::<Vec<_>>()),
    }
}

pub(crate) fn schema_type_name(ty: &comfyc_schema::TypeRef) -> String {
    use comfyc_schema::TypeRef as T;
    match ty {
        T::Int => "int".to_owned(),
        T::Float => "float".to_owned(),
        T::Str => "str".to_owned(),
        T::Bool => "bool".to_owned(),
        T::Enum { .. } => "enum".to_owned(),
        T::RemoteCombo => "str (remote combo)".to_owned(),
        T::Any => "any".to_owned(),
    }
}

pub(crate) fn input_spec_json(spec: &comfyc_schema::InputSpec, required: bool) -> Value {
    use comfyc_schema::InputKind as K;
    match &spec.kind {
        K::Socket { ty } => {
            json!({"name": spec.name, "required": required, "kind": "socket", "type": ty})
        }
        K::Hidden => {
            json!({"name": spec.name, "required": required, "kind": "hidden"})
        }
        K::Widget { ty, spec: w } => {
            let options = match ty {
                comfyc_schema::TypeRef::Enum { options } => {
                    Some(options.iter().map(schema_const_plain).collect::<Vec<_>>())
                }
                _ => w
                    .options
                    .as_ref()
                    .map(|os| os.iter().map(schema_const_plain).collect::<Vec<_>>()),
            };
            json!({
                "name": spec.name,
                "required": required,
                "kind": "widget",
                "type": schema_type_name(ty),
                "default": w.default.as_ref().map(schema_const_plain).unwrap_or(Value::Null),
                "options": options.unwrap_or_default(),
                "tooltip": w.tooltip,
                "control_after_generate": w.control_after_generate,
                // editor サイドバーの input widget 一覧 / 機能表示で使う付加情報。
                "range": w.range.as_ref().map(|r| json!({
                    "min": r.min.as_ref().map(schema_const_plain).unwrap_or(Value::Null),
                    "max": r.max.as_ref().map(schema_const_plain).unwrap_or(Value::Null),
                    "step": r.step.as_ref().map(schema_const_plain).unwrap_or(Value::Null),
                    "round": r.round,
                })).unwrap_or(Value::Null),
                "multiline": w.multiline,
                "upload": w.upload,
                "dynamic": w.dynamic,
                "remote": w.remote,
                "socketless": w.socketless,
                "boolMap": w.bool_map.as_ref().map(|b| json!({"on": b.on, "off": b.off})).unwrap_or(Value::Null),
            })
        }
    }
}

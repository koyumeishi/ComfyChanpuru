//! `comfyc-web`: ComfyChanpuru の Web アプリ。
//!
//! - `/` — ComfyChanpuru Editor: `.chanpuru` を編集し、サーバ側で検査・コンパイルして
//!   prompt/workflow/recipe JSON を表示、ComfyUI へ投入・実行できる小型エディタ。
//! - `/generate` — recipe.json の param フォームから生成するアプリ。
//!   よく使う recipe をライブラリとして保存して切り替えられ (file / paste /
//!   editor からの handoff で投入)、生成履歴はギャラリーとして振り返れる。
//!   画像の実ファイルは保持せず、ComfyUI サーバの `/view` を都度プロキシ取得する。
//!   また `--recipe-dir` / `$COMFYC_RECIPE_DIR` (既定 `./recipes`) 配下の
//!   recipe ツリー (階層フォルダ＋説明＋生成例) からも recipe を選んで
//!   生成できる (design/03 §4.1)。
//!
//! 実行はサーバ側 (`comfyc-client`) 経由で行うためブラウザの CORS に依存しない。
//! 投入はジョブとして別スレッドで実行し、`GET /api/jobs/<id>` で進捗を引く。
//!
//! 起動: `comfyc-web [--host 127.0.0.1] [--port 8765] [--schema <object_info.json>] [--data-dir <dir>]`
//! 複数ファイルプロジェクト (モジュール) は `--project-dir <dir>` /
//! `$COMFYC_PROJECT_DIR` (起動時) または Editor の Project 入力・`POST /api/project`
//! でディレクトリを決めると、編集バッファをそのディレクトリのエントリとして
//! 依存モジュールを読み込んで検査・コンパイルできる (仕様 §11)。探索パスは
//! `--lib-path` (繰り返し可) / `$COMFYC_LIB_PATH` でも追加できる。
//! スキーマ探索順: `--schema` → `$COMFYC_OBJECT_INFO` → `./comfyui.object_info.json`
//! → `./docs/research/fixtures/object_info.json`。起動後に
//! `POST /api/nodes/sync` (サーバから `/object_info` 取得) や
//! `POST /api/schema` (object_info アップロード) で差し替え可能。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::Parser;
use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server};

const EDITOR_HTML: &str = include_str!("editor.html");
const GENERATE_HTML: &str = include_str!("generate.html");

#[derive(Parser)]
#[command(
    name = "comfyc-web",
    version,
    about = "ComfyChanpuru web app: editor + recipe generator"
)]
struct Args {
    /// リッスンポート (0 = 空きポートを自動選択)
    #[arg(long = "port", default_value_t = 8765)]
    port: u16,
    /// バインドアドレス
    #[arg(long = "host", default_value = "127.0.0.1")]
    host: String,
    /// `/object_info` JSON のパス (省略時は `$COMFYC_OBJECT_INFO` か
    /// `./comfyui.object_info.json` かリポジトリ内フィクスチャ)
    #[arg(long = "schema")]
    schema: Option<PathBuf>,
    /// generate 用の保存先ディレクトリ (recipe ライブラリ + 履歴の JSON ストア)。
    /// 省略時は `$COMFYC_WEB_DATA_DIR`、無ければ `./.comfyc-web`。
    #[arg(long = "data-dir")]
    data_dir: Option<PathBuf>,
    /// 複数ファイルプロジェクトのディレクトリ。Editor のバッファを
    /// このディレクトリのエントリとして依存モジュールを解決する。
    /// 省略時は `$COMFYC_PROJECT_DIR`。起動後に `POST /api/project` でも変更可。
    #[arg(long = "project-dir")]
    project_dir: Option<PathBuf>,
    /// ユーザー モジュール (.chanpuru ライブラリ) の追加探索ディレクトリ (複数指定可)
    #[arg(long = "lib-path")]
    lib_path: Vec<PathBuf>,
    /// generate 用 Recipe の探索ルート (複数指定可)。配下を再帰走査し、
    /// `*.chanpuru` を直下に持つディレクトリが Recipe の置き場になる。
    /// 省略時は `$COMFYC_RECIPE_DIR`、無ければ `./recipes` (design/03 §4.1)。
    #[arg(long = "recipe-dir")]
    recipe_dir: Vec<PathBuf>,
}

/// 複数ファイルプロジェクトの設定 (実行時に変更可能)。
struct ProjectSettings {
    dir: Option<PathBuf>,
    lib_paths: Vec<PathBuf>,
}

/// アプリ共有状態。
struct State {
    schema: Arc<Mutex<Option<Arc<comfyc_schema::SchemaSet>>>>,
    schema_path: Option<PathBuf>,
    jobs: Arc<Mutex<HashMap<String, Arc<Mutex<Job>>>>>,
    job_seq: AtomicU64,
    /// recipe ライブラリ + 生成履歴のストア (ファイルへ永続化、書き込み失敗時はメモリのみ)。
    store: Arc<Mutex<GenerateStore>>,
    store_path: PathBuf,
    /// editor → generate の recipe 引き継ぎ (1回だけ読めるメモリ上の受け渡し)。
    handoffs: Arc<Mutex<HashMap<String, Handoff>>>,
    /// 複数ファイルプロジェクトの設定 (ディレクトリとライブラリ探索パス)。
    project: Arc<Mutex<ProjectSettings>>,
    /// generate 用 Recipe の探索ルート (起動時に決まる。Recipe はファイルから
    /// 毎回発見されるため、編集は再起動なしで反映される)。
    recipe_dirs: Vec<PathBuf>,
}

#[derive(Default)]
struct Job {
    status: &'static str,
    message: String,
    prompt_id: Option<String>,
    progress: Option<Value>,
    entry: Option<Value>,
    error: Option<String>,
    server: String,
    /// generate 投入時のメタ情報 ({recipeName, recipeId, label, values})。
    /// 成功時に履歴へ記録される。editor の run では None。
    meta: Option<Value>,
}

/// editor から generate へ渡す recipe (リダイレクト直後に1回だけ取得できる)。
#[derive(Clone)]
struct Handoff {
    recipe: Value,
    server: String,
    name: String,
    created_at: u64,
}

fn main() {
    let args = Args::parse();
    let (schema, schema_path) = load_initial_schema(args.schema.as_deref());
    let data_dir = resolve_data_dir(args.data_dir.as_deref());
    let store_path = data_dir.join("generate-store.json");
    let store = load_store(&store_path);
    let project_dir = args.project_dir.clone().or_else(|| {
        std::env::var("COMFYC_PROJECT_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
    });
    let mut lib_paths = args.lib_path.clone();
    if let Ok(env) = std::env::var("COMFYC_LIB_PATH") {
        if !env.trim().is_empty() {
            for p in std::env::split_paths(&env) {
                if !lib_paths.contains(&p) {
                    lib_paths.push(p);
                }
            }
        }
    }
    let recipe_dirs = resolve_recipe_dirs(&args.recipe_dir);
    let state = Arc::new(State {
        schema: Arc::new(Mutex::new(schema)),
        schema_path,
        jobs: Arc::new(Mutex::new(HashMap::new())),
        job_seq: AtomicU64::new(0),
        store: Arc::new(Mutex::new(store)),
        store_path,
        handoffs: Arc::new(Mutex::new(HashMap::new())),
        project: Arc::new(Mutex::new(ProjectSettings {
            dir: project_dir,
            lib_paths,
        })),
        recipe_dirs,
    });
    let server = Server::http((args.host.as_str(), args.port)).expect("bind comfyc-web server");
    // 起動ログは stdout へベストエフォートで出す (パイプ切断時に落とさない)
    {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let addr = server.server_addr();
        let _ = writeln!(out, "comfyc-web listening on http://{addr}");
        let _ = writeln!(out, "  editor:   http://{addr}/");
        let _ = writeln!(out, "  generate: http://{addr}/generate");
        let loaded = state.schema.lock().unwrap().clone();
        match loaded {
            Some(set) => {
                let _ = writeln!(
                    out,
                    "  schema: {} node classes ({})",
                    set.len(),
                    set.fingerprint()
                );
            }
            None => {
                let _ = writeln!(
                    out,
                    "  schema: none (use Sync nodes in the editor, or pass --schema)"
                );
            }
        }
        {
            let settings = state.project.lock().unwrap();
            if let Some(dir) = &settings.dir {
                let _ = writeln!(out, "  project dir: {} (multi-file modules)", dir.display());
            }
            if !settings.lib_paths.is_empty() {
                let joined: Vec<String> = settings
                    .lib_paths
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect();
                let _ = writeln!(out, "  lib paths: {}", joined.join(", "));
            }
        }
        {
            let joined: Vec<String> = state
                .recipe_dirs
                .iter()
                .map(|p| p.display().to_string())
                .collect();
            let _ = writeln!(out, "  recipe dirs: {}", joined.join(", "));
        }
        {
            let store = state.store.lock().unwrap();
            let _ = writeln!(
                out,
                "  generate store: {} ({} recipes, {} history entries)",
                state.store_path.display(),
                store.recipes.len(),
                store.history.len()
            );
        }
        let _ = out.flush();
    }
    for request in server.incoming_requests() {
        handle(request, &state);
    }
}

fn load_initial_schema(
    arg: Option<&std::path::Path>,
) -> (Option<Arc<comfyc_schema::SchemaSet>>, Option<PathBuf>) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = arg {
        candidates.push(p.to_path_buf());
    }
    // 旧名 `CFL_OBJECT_INFO` (ComfyFlow 時代) も移行用に受ける。
    if let Ok(env) =
        std::env::var("COMFYC_OBJECT_INFO").or_else(|_| std::env::var("CFL_OBJECT_INFO"))
    {
        if !env.is_empty() {
            candidates.push(PathBuf::from(env));
        }
    }
    candidates.push(PathBuf::from("comfyui.object_info.json"));
    candidates.push(PathBuf::from("docs/research/fixtures/object_info.json"));
    // exe の2階層上 (crates/comfyc-web → リポジトリルート) も見る
    if let Ok(exe) = std::env::current_exe() {
        if let Some(root) = exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
        {
            candidates.push(root.join("docs/research/fixtures/object_info.json"));
        }
    }
    for path in candidates {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                let set = comfyc_schema::normalize_object_info(&v);
                if !set.is_empty() {
                    return (Some(Arc::new(set)), Some(path));
                }
            }
        }
    }
    (None, None)
}

fn resolve_data_dir(arg: Option<&std::path::Path>) -> PathBuf {
    if let Some(p) = arg {
        return p.to_path_buf();
    }
    if let Ok(env) = std::env::var("COMFYC_WEB_DATA_DIR") {
        if !env.is_empty() {
            return PathBuf::from(env);
        }
    }
    PathBuf::from(".comfyc-web")
}

/// Recipe 探索ルートの決定: `--recipe-dir` (繰り返し可) + `$COMFYC_RECIPE_DIR`
/// (PATH 区切り)。どちらも無ければ `./recipes`。
fn resolve_recipe_dirs(arg: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = arg.to_vec();
    if let Ok(env) = std::env::var("COMFYC_RECIPE_DIR") {
        if !env.trim().is_empty() {
            for p in std::env::split_paths(&env) {
                if !dirs.contains(&p) {
                    dirs.push(p);
                }
            }
        }
    }
    if dirs.is_empty() {
        dirs.push(PathBuf::from("recipes"));
    }
    dirs
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// プレフィックス付きの一意 id (`<prefix>-<seq>-<nanos>`)。
fn new_id(state: &State, prefix: &str) -> String {
    let seq = state.job_seq.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{seq}-{nanos}")
}

fn query_params(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_owned(), percent_decode(v)))
        .collect()
}

// ---------------------------------------------------------------------------
// generate ストア: recipe ライブラリ + 生成履歴 (JSON ファイルへ永続化)
// ---------------------------------------------------------------------------
//
// 画像の実バイト列は保持しない。履歴は「どの ComfyUI サーバの・どのファイルが・
// どんな入力で生まれたか」のメタデータだけを残し、画像は表示時に
// `/api/view?server=...` プロキシ経由で ComfyUI へ取りに行く。

/// 保存できる recipe の上限件数 (超過時は更新の古いものから間引く)。
const MAX_RECIPES: usize = 100;
/// 保持する生成履歴の上限件数 (超過時は古いものから間引く)。
const MAX_HISTORY: usize = 200;
/// 1 recipe あたりの JSON サイズ上限 (およその上限として文字列長で測る)。
const MAX_RECIPE_BYTES: usize = 2_000_000;
/// 同時に保持する handoff (editor → generate の受け渡し) の上限。
const MAX_HANDOFFS: usize = 20;

struct SavedRecipe {
    id: String,
    name: String,
    recipe: Value,
    created_at: u64,
    updated_at: u64,
}

struct HistoryEntry {
    id: String,
    created_at: u64,
    server: String,
    prompt_id: Option<String>,
    recipe_id: Option<String>,
    recipe_name: String,
    label: String,
    values: Value,
    prompt: Value,
    /// [{filename, subfolder, type, node}] — url は返却時に組み立てる。
    images: Vec<Value>,
    /// batch 実行時の情報 ({id, index, total, label})。単発生成では None。
    batch: Option<Value>,
}

#[derive(Default)]
struct GenerateStore {
    recipes: Vec<SavedRecipe>,
    history: Vec<HistoryEntry>,
}

impl GenerateStore {
    fn recipe_to_json(b: &SavedRecipe) -> Value {
        json!({
            "id": b.id,
            "name": b.name,
            "recipe": b.recipe,
            "createdAt": b.created_at,
            "updatedAt": b.updated_at,
        })
    }

    fn recipe_summary_json(b: &SavedRecipe) -> Value {
        let param_count = b
            .recipe
            .get("params")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        json!({
            "id": b.id,
            "name": b.name,
            "createdAt": b.created_at,
            "updatedAt": b.updated_at,
            "paramCount": param_count,
            "metaName": b.recipe.get("meta").and_then(|m| m.get("name")).and_then(Value::as_str).unwrap_or(""),
        })
    }

    /// 履歴1件の JSON。`include_prompt` の時だけ重い prompt 全文を付ける (一覧では省略)。
    fn history_to_json(h: &HistoryEntry, include_prompt: bool) -> Value {
        let images: Vec<Value> = h
            .images
            .iter()
            .map(|img| {
                let filename = img.get("filename").and_then(Value::as_str).unwrap_or("");
                let subfolder = img.get("subfolder").and_then(Value::as_str).unwrap_or("");
                let ty = img.get("type").and_then(Value::as_str).unwrap_or("output");
                json!({
                    "filename": filename,
                    "subfolder": subfolder,
                    "type": ty,
                    "node": img.get("node").cloned().unwrap_or(Value::Null),
                    "url": view_url_for_server(&h.server, filename, subfolder, ty),
                })
            })
            .collect();
        let mut v = json!({
            "id": h.id,
            "createdAt": h.created_at,
            "server": h.server,
            "promptId": h.prompt_id,
            "recipeId": h.recipe_id,
            "recipeName": h.recipe_name,
            "label": h.label,
            "values": h.values,
            "images": images,
            "hasPrompt": !h.prompt.is_null(),
        });
        if let Some(batch) = &h.batch {
            v["batch"] = batch.clone();
        }
        if include_prompt {
            v["prompt"] = h.prompt.clone();
        }
        v
    }

    fn history_to_stored_json(h: &HistoryEntry) -> Value {
        json!({
            "id": h.id,
            "createdAt": h.created_at,
            "server": h.server,
            "promptId": h.prompt_id,
            "recipeId": h.recipe_id,
            "recipeName": h.recipe_name,
            "label": h.label,
            "values": h.values,
            "prompt": h.prompt,
            "images": h.images,
            "batch": h.batch.clone().unwrap_or(Value::Null),
        })
    }

    fn history_from_json(v: &Value) -> Option<HistoryEntry> {
        let id = v.get("id")?.as_str()?.to_owned();
        let images = v
            .get("images")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|img| {
                let filename = img.get("filename")?.as_str()?.to_owned();
                Some(json!({
                    "filename": filename,
                    "subfolder": img.get("subfolder").and_then(Value::as_str).unwrap_or(""),
                    "type": img.get("type").and_then(Value::as_str).unwrap_or("output"),
                    "node": img.get("node").cloned().unwrap_or(Value::Null),
                }))
            })
            .collect();
        Some(HistoryEntry {
            id,
            created_at: v.get("createdAt").and_then(Value::as_u64).unwrap_or(0),
            server: v
                .get("server")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            prompt_id: v.get("promptId").and_then(Value::as_str).map(str::to_owned),
            recipe_id: v.get("recipeId").and_then(Value::as_str).map(str::to_owned),
            recipe_name: v
                .get("recipeName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            label: v
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            values: v.get("values").cloned().unwrap_or(json!({})),
            prompt: v.get("prompt").cloned().unwrap_or(Value::Null),
            images,
            batch: v.get("batch").cloned().filter(|b| b.is_object()),
        })
    }

    /// 履歴を追加し、上限を超えた古い分を落とす。履歴は新しい順に保持する。
    fn push_history(&mut self, entry: HistoryEntry) {
        self.history.insert(0, entry);
        self.history.truncate(MAX_HISTORY);
    }

    /// recipe を追加/更新する。id が既存なら更新し、新規なら追加して上限分間引く。
    /// 追加/更新後のエントリ (コピー) を返す。
    fn upsert_recipe(&mut self, id: String, name: String, recipe: Value, now: u64) -> SavedRecipe {
        if let Some(existing) = self.recipes.iter_mut().find(|b| b.id == id) {
            existing.name = name;
            existing.recipe = recipe;
            existing.updated_at = now;
        } else {
            self.recipes.push(SavedRecipe {
                id: id.clone(),
                name,
                recipe,
                created_at: now,
                updated_at: now,
            });
            while self.recipes.len() > MAX_RECIPES {
                let pos = self
                    .recipes
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, b)| b.updated_at)
                    .map(|(i, _)| i)
                    .unwrap_or(0);
                self.recipes.remove(pos);
            }
        }
        self.recipes
            .iter()
            .find(|b| b.id == id)
            .map(|b| SavedRecipe {
                id: b.id.clone(),
                name: b.name.clone(),
                recipe: b.recipe.clone(),
                created_at: b.created_at,
                updated_at: b.updated_at,
            })
            .unwrap_or_else(|| SavedRecipe {
                id,
                name: String::new(),
                recipe: Value::Null,
                created_at: now,
                updated_at: now,
            })
    }
}

fn load_store(path: &std::path::Path) -> GenerateStore {
    let Ok(text) = std::fs::read_to_string(path) else {
        return GenerateStore::default();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        eprintln!(
            "warning: generate store {} は壊れているため空で起動します",
            path.display()
        );
        return GenerateStore::default();
    };
    let mut store = GenerateStore::default();
    if let Some(recipes) = v.get("recipes").and_then(Value::as_array) {
        for b in recipes {
            let (Some(id), Some(recipe)) = (
                b.get("id").and_then(Value::as_str),
                b.get("recipe").cloned(),
            ) else {
                continue;
            };
            store.recipes.push(SavedRecipe {
                id: id.to_owned(),
                name: b
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                recipe,
                created_at: b.get("createdAt").and_then(Value::as_u64).unwrap_or(0),
                updated_at: b.get("updatedAt").and_then(Value::as_u64).unwrap_or(0),
            });
        }
    }
    if let Some(history) = v.get("history").and_then(Value::as_array) {
        for h in history {
            if let Some(entry) = GenerateStore::history_from_json(h) {
                store.history.push(entry);
            }
        }
    }
    store.history.truncate(MAX_HISTORY);
    store
}

/// ストアをファイルへ保存する (一時ファイル + rename、失敗時はベストエフォートで諦める)。
fn save_store(path: &std::path::Path, store: &GenerateStore) {
    let value = json!({
        "version": 1,
        "recipes": store.recipes.iter().map(GenerateStore::recipe_to_json).collect::<Vec<_>>(),
        "history": store.history.iter().map(GenerateStore::history_to_stored_json).collect::<Vec<_>>(),
    });
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp_path = path.with_extension("json.tmp");
    if std::fs::write(&tmp_path, value.to_string()).is_ok() {
        if std::fs::rename(&tmp_path, path).is_ok() {
            return;
        }
    }
    let _ = std::fs::write(path, value.to_string());
}

fn save_store_locked(state: &State, store: &GenerateStore) {
    save_store(&state.store_path, store);
}

/// recipe の形を検証し、正規化して返す (保存・handoff 共用)。
/// `graph` (非空のオブジェクト) が必須で、`params` が無ければ空配列を補う。
fn validate_recipe(recipe: &Value) -> Result<Value, String> {
    let obj = recipe
        .as_object()
        .ok_or_else(|| "recipe must be a JSON object".to_owned())?;
    let graph = obj
        .get("graph")
        .and_then(Value::as_object)
        .ok_or_else(|| "recipe has no `graph` object (expected a .recipe.json)".to_owned())?;
    if graph.is_empty() {
        return Err("recipe `graph` is empty".to_owned());
    }
    if let Some(params) = obj.get("params") {
        if !params.is_array() {
            return Err("recipe `params` must be an array".to_owned());
        }
    }
    if recipe.to_string().len() > MAX_RECIPE_BYTES {
        return Err(format!(
            "recipe is too large (max {MAX_RECIPE_BYTES} bytes)"
        ));
    }
    let mut normalized = recipe.clone();
    if normalized.get("params").is_none() {
        normalized["params"] = json!([]);
    }
    Ok(normalized)
}

/// ライブラリ名の決定: 明示指定 (保存時に入力した名前) があればそれを最優先し、
/// 無ければ recipe の meta.name、最後に既定の名前を使う。
fn recipe_display_name(recipe: &Value, explicit: &str) -> String {
    if !explicit.trim().is_empty() {
        return explicit.trim().to_owned();
    }
    let name = recipe
        .get("meta")
        .and_then(|m| m.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match name {
        Some(n) => n.to_owned(),
        None => "unnamed recipe".to_owned(),
    }
}

/// ComfyUI 本体から画像を取るプロキシ URL (サーバ URL を直接指定する形)。
fn view_url_for_server(server: &str, filename: &str, subfolder: &str, ty: &str) -> String {
    format!(
        "/api/view?server={}&filename={}&subfolder={}&type={}",
        percent_encode(server.trim_end_matches('/')),
        percent_encode(filename),
        percent_encode(subfolder),
        percent_encode(ty),
    )
}

// ---------------------------------------------------------------------------
// ルーティング
// ---------------------------------------------------------------------------

fn handle(request: Request, state: &State) {
    let method = request.method().clone();
    let url = request.url().to_owned();
    let (path, query) = match url.split_once('?') {
        Some((p, q)) => (p.to_owned(), q.to_owned()),
        None => (url.clone(), String::new()),
    };
    match (method, path.as_str()) {
        (Method::Get, "/") | (Method::Get, "/editor") => {
            respond_text(request, 200, "text/html; charset=utf-8", EDITOR_HTML);
        }
        (Method::Get, "/generate") | (Method::Get, "/index.html") => {
            respond_text(request, 200, "text/html; charset=utf-8", GENERATE_HTML);
        }
        (Method::Get, "/healthz") => {
            respond_text(request, 200, "text/plain; charset=utf-8", "ok");
        }
        (Method::Post, "/api/patch") => handle_patch(request),
        (Method::Post, "/api/check") => handle_check(request, state),
        (Method::Post, "/api/compile") => handle_compile(request, state),
        (Method::Post, "/api/format") => handle_format(request),
        (Method::Post, "/api/run") => handle_run(request, state),
        (Method::Post, "/api/submit") => handle_submit(request, state),
        (Method::Post, "/api/completion") => handle_completion(request, state),
        (Method::Post, "/api/hover") => handle_hover(request, state),
        (Method::Post, "/api/definition") => handle_definition(request, state),
        (Method::Post, "/api/generate/upload-image") => handle_upload_image(request, &query),
        (Method::Post, "/api/generate/use-as-input") => handle_use_as_input(request, state),
        (Method::Get, "/api/generate/combo-options") => handle_combo_options(request, &query),
        (Method::Get, "/api/node") => handle_node_detail(request, state, &query),
        (Method::Get, "/api/samples") => handle_samples(request),
        (Method::Get, "/api/library") => handle_library(request, state),
        (Method::Get, "/api/view") => handle_view(request, state, &query),
        (Method::Post, "/api/nodes/sync") => handle_nodes_sync(request, state),
        (Method::Post, "/api/schema") => handle_schema_upload(request, state),
        (Method::Get, "/api/schema") => handle_schema_info(request, state),
        (Method::Get, "/api/project") => handle_get_project(request, state),
        (Method::Post, "/api/project") => handle_set_project(request, state),
        (Method::Get, "/api/generate/recipes") => handle_recipes_list(request, state),
        (Method::Get, "/api/generate/library") => handle_saved_recipes_list(request, state),
        (Method::Post, "/api/generate/library") => handle_saved_recipe_save(request, state),
        (Method::Get, p) if p.starts_with("/api/generate/recipes/") => {
            handle_recipe_subpath(request, state, &p["/api/generate/recipes/".len()..]);
        }
        (Method::Get, "/api/generate/input-files") => handle_input_files(request, &query),
        (Method::Get, "/api/generate/history") => handle_history_list(request, state),
        (Method::Post, "/api/generate/history/clear") => handle_history_clear(request, state),
        (Method::Post, "/api/generate/handoff") => handle_handoff_save(request, state),
        (Method::Get, p) if p.starts_with("/api/generate/library/") => {
            handle_saved_recipe_get(request, state, &p["/api/generate/library/".len()..]);
        }
        (Method::Delete, p) if p.starts_with("/api/generate/library/") => {
            handle_saved_recipe_delete(request, state, &p["/api/generate/library/".len()..]);
        }
        (Method::Get, p) if p.starts_with("/api/generate/history/") => {
            handle_history_get(request, state, &p["/api/generate/history/".len()..]);
        }
        (Method::Delete, p) if p.starts_with("/api/generate/history/") => {
            handle_history_delete(request, state, &p["/api/generate/history/".len()..]);
        }
        (Method::Get, p) if p.starts_with("/api/generate/handoff/") => {
            handle_handoff_get(request, state, &p["/api/generate/handoff/".len()..]);
        }
        (Method::Get, p) if p.starts_with("/api/jobs/") => {
            handle_job(request, state, &p["/api/jobs/".len()..]);
        }
        _ => {
            let _ = query;
            respond_text(request, 404, "text/plain; charset=utf-8", "not found");
        }
    }
}

fn read_body(request: &mut Request) -> Result<String, ()> {
    let mut body = String::new();
    request
        .as_reader()
        .read_to_string(&mut body)
        .map_err(|_| ())?;
    Ok(body)
}

fn read_json(request: &mut Request) -> Result<Value, String> {
    let body = read_body(request).map_err(|_| "failed to read request body".to_owned())?;
    serde_json::from_str(&body).map_err(|e| format!("invalid JSON: {e}"))
}

/// バイナリ body (画像 upload 用) を上限付きで読む。
const MAX_UPLOAD_BYTES: usize = 32 * 1024 * 1024;

fn read_bytes(request: &mut Request, limit: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut buf = Vec::new();
    request
        .as_reader()
        .take((limit + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| "failed to read request body".to_owned())?;
    if buf.len() > limit {
        return Err("request body too large".to_owned());
    }
    Ok(buf)
}

/// server クエリ値の検証 (http/https のみ。handle_input_files と同規則)。
fn valid_server_url(raw: &str) -> Option<String> {
    let server = raw.trim().trim_end_matches('/').to_owned();
    if server.is_empty() {
        return None;
    }
    if server.starts_with("http://") || server.starts_with("https://") {
        Some(server)
    } else {
        None
    }
}

fn respond_text(request: Request, status: u16, content_type: &str, body: &str) {
    let header = Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes()).unwrap();
    // tiny_http は接続を順に処理するため keep-alive を切る。
    // (本文を読まないクライアントが残した接続でサーバ全体が詰まるのを防ぐ)
    let close = Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap();
    // tiny_http は既定で 32KB 超を chunked 転送に切り替えるため、チャンク境界が
    // 多バイト UTF-8 文字を分断してしまう。閾値を上げて Content-Length 固定にする。
    let resp = Response::from_data(body.as_bytes().to_vec())
        .with_status_code(status)
        .with_header(header)
        .with_header(close)
        .with_chunked_threshold(usize::MAX);
    let _ = request.respond(resp);
}

fn respond_json(request: Request, status: u16, value: Value) {
    let body = value.to_string();
    respond_text(request, status, "application/json", &body);
}

// ---------------------------------------------------------------------------
// 既存 API: recipe への param 適用
// ---------------------------------------------------------------------------

fn handle_patch(mut request: Request) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let Some(recipe) = parsed.get("recipe") else {
        respond_json(request, 400, json!({"error": "missing `recipe`"}));
        return;
    };
    let empty = serde_json::Map::new();
    let values = parsed
        .get("values")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    match comfyc_client::apply_params(recipe, values) {
        Ok(prompt) => respond_json(request, 200, prompt),
        Err(msg) => respond_json(request, 400, json!({"error": msg})),
    }
}

// ---------------------------------------------------------------------------
// API: generate の recipe ライブラリ / 履歴 / handoff
// ---------------------------------------------------------------------------

fn handle_saved_recipes_list(request: Request, state: &State) {
    let store = state.store.lock().unwrap();
    let mut recipes: Vec<Value> = store
        .recipes
        .iter()
        .map(GenerateStore::recipe_summary_json)
        .collect();
    // 更新の新しい順 (切り替え用セレクトの既定を直近のものにする)
    recipes.sort_by_key(|b| {
        std::cmp::Reverse(b.get("updatedAt").and_then(Value::as_u64).unwrap_or(0))
    });
    respond_json(request, 200, json!({"recipes": recipes}));
}

/// Body: `{id?, name?, recipe}`。id が既存なら更新、無ければ新規作成。
fn handle_saved_recipe_save(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let Some(recipe_raw) = parsed.get("recipe") else {
        respond_json(request, 400, json!({"error": "missing `recipe`"}));
        return;
    };
    let recipe = match validate_recipe(recipe_raw) {
        Ok(b) => b,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let name_hint = parsed.get("name").and_then(Value::as_str).unwrap_or("");
    let name = recipe_display_name(&recipe, name_hint);
    let now = now_unix();
    let saved = {
        let mut store = state.store.lock().unwrap();
        let id = match parsed
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            Some(existing) if store.recipes.iter().any(|b| b.id == existing) => existing.to_owned(),
            _ => new_id(state, "recipe"),
        };
        let saved = store.upsert_recipe(id, name, recipe, now);
        save_store_locked(state, &store);
        saved
    };
    respond_json(
        request,
        200,
        json!({
            "id": saved.id,
            "name": saved.name,
            "createdAt": saved.created_at,
            "updatedAt": saved.updated_at,
        }),
    );
}

fn handle_saved_recipe_get(request: Request, state: &State, id: &str) {
    let id = percent_decode(id);
    let store = state.store.lock().unwrap();
    match store.recipes.iter().find(|b| b.id == id) {
        Some(b) => respond_json(request, 200, GenerateStore::recipe_to_json(b)),
        None => respond_json(request, 404, json!({"error": "recipe not found"})),
    }
}

fn handle_saved_recipe_delete(request: Request, state: &State, id: &str) {
    let id = percent_decode(id);
    let mut store = state.store.lock().unwrap();
    let before = store.recipes.len();
    store.recipes.retain(|b| b.id != id);
    if store.recipes.len() == before {
        respond_json(request, 404, json!({"error": "recipe not found"}));
        return;
    }
    save_store_locked(state, &store);
    respond_json(request, 200, json!({"deleted": true, "id": id}));
}

// ---------------------------------------------------------------------------
// API: generate の Recipe ツリー (ディレクトリ管理)
// ---------------------------------------------------------------------------
//
// Recipe は `--recipe-dir` / `$COMFYC_RECIPE_DIR` の各探索ルート配下を
// 再帰走査して見つける。`*.chanpuru` を直下に持つディレクトリが置き場で、
// その相対パスがツリーの階層 (カテゴリ) になり、各 `*.chanpuru` が1 Recipe
// (エントリはそのファイルの最初の `pub graph`)。置き場の `README.md` が
// その階層の説明、`examples/<stem>-<label>.<ext>` +
// `<stem>-<label>.values.json` のペアが生成例になる。Recipe の正本は
// `.chanpuru` で、サーバが発見のたびにコンパイルするため、同梱の
// `<stem>.recipe.json` は配布用の派生物に過ぎない。
// Recipe の id は相対パス + stem を `/` でつないだもの (例: `image/sdxl/txt2img`)。

fn handle_recipes_list(request: Request, state: &State) {
    let recipes = discover_recipes(state);
    respond_json(
        request,
        200,
        json!({
            "recipes": recipes,
            "recipeDirs": state.recipe_dirs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        }),
    );
}

/// `/api/generate/recipes/<recipeId>` (本体) と
/// `/api/generate/recipes/<recipeId>/examples/<filename>` (生成例) の振り分け。
/// recipeId は URL エンコードされて届く (`/` を含むため、まず全体をデコードする)。
fn handle_recipe_subpath(request: Request, state: &State, rest: &str) {
    let rest = percent_decode(rest);
    let segs: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() >= 2 && segs[segs.len() - 2] == "examples" {
        let recipe_id = segs[..segs.len() - 2].join("/");
        let filename = segs[segs.len() - 1];
        handle_recipe_example(request, state, &recipe_id, filename);
    } else if !segs.is_empty() {
        let recipe_id = segs.join("/");
        handle_recipe_get(request, state, &recipe_id);
    } else {
        respond_json(request, 404, json!({"error": "recipe subpath not found"}));
    }
}

fn handle_recipe_get(request: Request, state: &State, recipe_id: &str) {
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
    match compile_recipe_entry(&recipe_dir, &stem, &schema, &lib_paths) {
        Ok((name, recipe)) => respond_json(
            request,
            200,
            json!({
                "id": recipe_id,
                "name": name,
                "stem": stem,
                "recipe": recipe,
            }),
        ),
        Err(e) => respond_json(request, 400, json!({"error": e})),
    }
}

fn handle_recipe_example(request: Request, state: &State, recipe_id: &str, filename: &str) {
    // ベース名だけ受け付ける (パストラバーサル防止)。拡張子はメディアのみ。
    let base = filename.rsplit(['/', '\\']).next().unwrap_or("");
    if base.is_empty()
        || base == ".."
        || !matches!(
            media_kind_of_filename(base),
            Some("image" | "video" | "audio")
        )
    {
        respond_json(request, 400, json!({"error": "invalid example filename"}));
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
    let path = recipe_dir.join("examples").join(base);
    let Ok(bytes) = std::fs::read(&path) else {
        respond_json(request, 404, json!({"error": "example not found"}));
        return;
    };
    if bytes.len() > 64 * 1024 * 1024 {
        respond_json(request, 413, json!({"error": "example too large"}));
        return;
    }
    let header = Header::from_bytes(&b"Content-Type"[..], content_type_for(base).as_bytes()).unwrap();
    let close = Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap();
    let resp = Response::from_data(bytes)
        .with_header(header)
        .with_header(close)
        .with_chunked_threshold(usize::MAX);
    let _ = request.respond(resp);
}

/// Recipe パス要素の検証 (単一セグメント・`.`/`..` 禁止)。
fn sanitize_recipe_segment(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s == "." || s == ".." || s.contains('/') || s.contains('\\') {
        return None;
    }
    Some(s.to_owned())
}

/// 探索ルートからの相対パス (空 = ルート直下) で Recipe の置き場ディレクトリを探す。
fn find_recipe_dir(state: &State, container_rel: &str) -> Option<PathBuf> {
    let mut rel = PathBuf::new();
    if !container_rel.is_empty() {
        for seg in container_rel.split('/') {
            rel.push(sanitize_recipe_segment(seg)?);
        }
    }
    for root in &state.recipe_dirs {
        let candidate = root.join(&rel);
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

fn recipe_lib_paths(state: &State) -> Vec<PathBuf> {
    state.project.lock().unwrap().lib_paths.clone()
}

/// Recipe の置き場にある1エントリ (`.chanpuru`) をコンパイルして Recipe JSON にする。
/// モジュール解決は置き場ディレクトリ内 (と lib-path) を見る。
fn compile_recipe_entry(
    recipe_dir: &std::path::Path,
    stem: &str,
    schema: &comfyc_schema::SchemaSet,
    lib_paths: &[PathBuf],
) -> Result<(String, Value), String> {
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
    let recipe = ok.recipe.ok_or_else(|| "recipe emit produced nothing".to_owned())?;
    Ok((ok.graph_name, recipe))
}

/// 探索ルート配下を再帰走査し、見つけた全 Recipe を一覧用 JSON にする。
/// コンパイルできない Recipe は `error` つきで残し、一覧全体を落とさない。
/// 同じ id が複数ルートで見つかった場合は先勝ち。
fn discover_recipes(state: &State) -> Vec<Value> {
    let schema = current_schema(state);
    let lib_paths = recipe_lib_paths(state);
    let mut recipes: Vec<Value> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut seen_roots: Vec<PathBuf> = Vec::new();
    for root in &state.recipe_dirs {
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
/// `examples` と隠しディレクトリは辿らず、深さは8階層までに制限する。
fn collect_recipe_containers(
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
        if name == "examples" || name.starts_with('.') || name == "target" {
            continue;
        }
        let mut child = segs.clone();
        child.push(name);
        collect_recipe_containers(&sub, child, out);
    }
}

fn discover_recipe_dir(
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
        let examples = recipe_entry_examples(recipe_dir, &recipe_id, &stem);
        let (name, prof_desc, param_count, error) = match schema {
            None => (
                stem.clone(),
                String::new(),
                0,
                Some("no node schema loaded".to_owned()),
            ),
            Some(schema) => match compile_recipe_entry(recipe_dir, &stem, schema, lib_paths) {
                Ok((graph_name, recipe)) => {
                    let param_count = recipe
                        .get("params")
                        .and_then(Value::as_array)
                        .map(|a| a.len())
                        .unwrap_or(0);
                    let meta_name = recipe
                        .pointer("/meta/name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let meta_desc = recipe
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
            "examples": examples,
            "error": error,
        }));
    }

    recipes
}

/// `examples/<stem>-<label>` のペア (画像 + values.json) を集める。
/// 画像だけ／values だけでも1件として数える (values のみは名前つきプリセット)。
fn recipe_entry_examples(
    recipe_dir: &std::path::Path,
    recipe_id: &str,
    stem: &str,
) -> Vec<Value> {
    let examples_dir = recipe_dir.join("examples");
    let Ok(entries) = std::fs::read_dir(&examples_dir) else {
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
            Some(f) => std::fs::read_to_string(examples_dir.join(f))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok()),
            None => None,
        };
        let image_url = image.as_ref().map(|f| {
            format!(
                "/api/generate/recipes/{}/examples/{}",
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

fn path_is_media(name: &str) -> bool {
    media_kind_of_filename(name).is_some()
}

/// README の先頭段落 (見出し行を除く) を要約にする。
fn readme_summary(readme: &str) -> String {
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

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    s.chars().take(max).collect()
}

fn handle_history_list(request: Request, state: &State) {
    let store = state.store.lock().unwrap();
    let entries: Vec<Value> = store
        .history
        .iter()
        .map(|h| GenerateStore::history_to_json(h, false))
        .collect();
    respond_json(request, 200, json!({"entries": entries}));
}

fn handle_history_get(request: Request, state: &State, id: &str) {
    let id = percent_decode(id);
    let store = state.store.lock().unwrap();
    match store.history.iter().find(|h| h.id == id) {
        Some(h) => respond_json(request, 200, GenerateStore::history_to_json(h, true)),
        None => respond_json(request, 404, json!({"error": "history entry not found"})),
    }
}

fn handle_history_delete(request: Request, state: &State, id: &str) {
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

fn handle_history_clear(request: Request, state: &State) {
    let mut store = state.store.lock().unwrap();
    let cleared = store.history.len();
    store.history.clear();
    save_store_locked(state, &store);
    respond_json(request, 200, json!({"cleared": cleared}));
}

/// editor → generate の引き継ぎ保存。Body: `{recipe, server?, name?}` → `{id, url}`。
fn handle_handoff_save(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let Some(recipe_raw) = parsed.get("recipe") else {
        respond_json(request, 400, json!({"error": "missing `recipe`"}));
        return;
    };
    let recipe = match validate_recipe(recipe_raw) {
        Ok(b) => b,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let name_hint = parsed.get("name").and_then(Value::as_str).unwrap_or("");
    let name = recipe_display_name(&recipe, name_hint);
    let server = parsed
        .get("server")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/')
        .to_owned();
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
                recipe,
                server,
                name,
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
fn handle_handoff_get(request: Request, state: &State, id: &str) {
    let id = percent_decode(id);
    let handoff = state.handoffs.lock().unwrap().remove(&id);
    match handoff {
        Some(h) => respond_json(
            request,
            200,
            json!({
                "recipe": h.recipe,
                "server": h.server,
                "name": h.name,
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
fn media_kind_of_filename(name: &str) -> Option<&'static str> {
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
fn combo_options_of(spec: &Value) -> Vec<String> {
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
fn input_files_from_object_info(v: &Value, kind: &str) -> Vec<String> {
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
fn handle_input_files(request: Request, query: &str) {
    let params = query_params(query);
    let server = params
        .get("server")
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .unwrap_or_default();
    if server.is_empty() {
        respond_json(request, 400, json!({"error": "missing `server`"}));
        return;
    }
    if !(server.starts_with("http://") || server.starts_with("https://")) {
        respond_json(request, 400, json!({"error": "invalid server url"}));
        return;
    }
    let url = format!("{server}/object_info");
    let resp = ureq::get(&url).timeout(Duration::from_secs(30)).call();
    let value: Value = match resp {
        Ok(r) => match r.into_json() {
            Ok(v) => v,
            Err(e) => {
                respond_json(
                    request,
                    502,
                    json!({"error": format!("invalid object_info JSON: {e}")}),
                );
                return;
            }
        },
        Err(e) => {
            respond_json(
                request,
                502,
                json!({"error": format!("failed to fetch {url}: {e}")}),
            );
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

// ---------------------------------------------------------------------------
// 診断 JSON 化 (CLI の prepare_diags + 位置情報)
// ---------------------------------------------------------------------------

/// バイトオフセット → (行, 列) (いずれも 1 始まり、列は文字数)。
fn line_col(source: &str, offset: usize) -> (usize, usize) {
    // 境界外オフセットでも panic しないよう文字境界へ切り捨てる
    let mut end = offset.min(source.len());
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    let upto = &source[..end];
    let line = upto.matches('\n').count() + 1;
    let col = upto
        .rsplit('\n')
        .next()
        .map(|s| s.chars().count() + 1)
        .unwrap_or(1);
    (line, col)
}

fn diag_json(d: &comfyc_syntax::Diagnostic, source: &str) -> Value {
    let (line, column) = line_col(source, d.span.start);
    let (end_line, end_column) = line_col(source, d.span.end);
    json!({
        "code": d.code,
        "message": d.message,
        "severity": match d.severity {
            comfyc_syntax::Severity::Error => "error",
            comfyc_syntax::Severity::Warning => "warning",
        },
        "start": d.span.start,
        "end": d.span.end,
        "line": line,
        "column": column,
        "endLine": end_line,
        "endColumn": end_column,
    })
}

fn prepare_diags(mut diags: Vec<comfyc_syntax::Diagnostic>) -> Vec<comfyc_syntax::Diagnostic> {
    let mut seen: HashSet<(String, usize, usize, String)> = HashSet::new();
    diags.retain(|d| seen.insert((d.code.clone(), d.span.start, d.span.end, d.message.clone())));
    diags.sort_by_key(|d| (d.span.start, d.code.clone()));
    diags
}

fn diags_to_json(diags: &[comfyc_syntax::Diagnostic], source: &str) -> Vec<Value> {
    diags.iter().map(|d| diag_json(d, source)).collect()
}

// ---------------------------------------------------------------------------
// 複数ファイルプロジェクト (Web): 編集バッファをエントリとして仮想ファイル化し、
// 依存モジュールをディスクから読み込む (仕様 §11)
// ---------------------------------------------------------------------------

/// 診断1件 (ファイル帰属つき)。`file` が None の診断は編集バッファ (エントリ) を指し、
/// Some の診断は依存モジュールファイルの診断 (行列はそのファイル基準)。
struct WebDiag {
    code: String,
    message: String,
    is_error: bool,
    file: Option<String>,
    text: String,
    span: comfyc_syntax::Span,
}

impl WebDiag {
    fn buffer(d: &comfyc_syntax::Diagnostic, source: &str) -> Self {
        WebDiag {
            code: d.code.clone(),
            message: d.message.clone(),
            is_error: d.severity == comfyc_syntax::Severity::Error,
            file: None,
            text: source.to_owned(),
            span: d.span,
        }
    }

    fn to_json(&self) -> Value {
        let d = comfyc_syntax::Diagnostic {
            code: self.code.clone(),
            span: self.span,
            message: self.message.clone(),
            severity: if self.is_error {
                comfyc_syntax::Severity::Error
            } else {
                comfyc_syntax::Severity::Warning
            },
        };
        let mut v = diag_json(&d, &self.text);
        match &self.file {
            Some(f) => {
                v["file"] = json!(f);
                v["external"] = json!(true);
            }
            None => {
                v["external"] = json!(false);
            }
        }
        v
    }
}

fn web_diags_to_json(diags: &[WebDiag]) -> Vec<Value> {
    diags.iter().map(|d| d.to_json()).collect()
}

/// 重複を取り除き (ファイル, 位置, コード) 順に並べる。
fn dedup_web_diags(mut diags: Vec<WebDiag>) -> Vec<WebDiag> {
    let mut seen: HashSet<(Option<String>, String, usize, usize, String)> = HashSet::new();
    diags.retain(|d| {
        seen.insert((
            d.file.clone(),
            d.code.clone(),
            d.span.start,
            d.span.end,
            d.message.clone(),
        ))
    });
    diags.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then(a.span.start.cmp(&b.span.start))
            .then(a.code.cmp(&b.code))
    });
    diags
}

fn buffer_diags(diags: &[comfyc_syntax::Diagnostic], source: &str) -> Vec<WebDiag> {
    diags.iter().map(|d| WebDiag::buffer(d, source)).collect()
}

/// プロジェクトのパース+ローダ診断 (元ファイル基準の Span) を WebDiag 化する。
fn project_file_diags(
    project: &comfyc_project::Project,
    diags: &[comfyc_project::FileDiagnostic],
) -> Vec<WebDiag> {
    diags
        .iter()
        .map(|fd| {
            let f = &project.files[fd.file_index];
            WebDiag {
                code: fd.diag.code.clone(),
                message: fd.diag.message.clone(),
                is_error: fd.diag.severity == comfyc_syntax::Severity::Error,
                file: (fd.file_index > 0).then(|| f.path.display().to_string()),
                text: f.text.clone(),
                span: fd.diag.span,
            }
        })
        .collect()
}

/// 合成 File 基準の診断を元のファイルへ戻して WebDiag 化する。
fn project_shifted_diags(
    project: &comfyc_project::Project,
    diags: &[comfyc_syntax::Diagnostic],
) -> Vec<WebDiag> {
    diags
        .iter()
        .map(|d| {
            let (idx, local) = project.locate(d.span);
            let f = &project.files[idx];
            WebDiag {
                code: d.code.clone(),
                message: d.message.clone(),
                is_error: d.severity == comfyc_syntax::Severity::Error,
                file: (idx > 0).then(|| f.path.display().to_string()),
                text: f.text.clone(),
                span: local,
            }
        })
        .collect()
}

/// ユーザー モジュール (`comfy.*` でない use) を含むか。
fn has_user_modules(ast: &comfyc_syntax::ast::File) -> bool {
    ast.items.iter().any(|i| {
        matches!(i, comfyc_syntax::ast::Item::Use(u) if !comfyc_project::is_builtin_namespace(&u.path))
    })
}

/// 1リクエスト分のプロジェクト文脈 (リクエストの指定をサーバ設定より優先する)。
struct ProjectContext {
    dir: Option<PathBuf>,
    lib_paths: Vec<PathBuf>,
    filename: Option<String>,
}

impl ProjectContext {
    fn from_request(parsed: &Value, state: &State) -> Self {
        let settings = state.project.lock().unwrap();
        let dir = parsed
            .get("projectDir")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| settings.dir.clone());
        let mut lib_paths = settings.lib_paths.clone();
        if let Some(arr) = parsed.get("libPaths").and_then(Value::as_array) {
            for v in arr {
                if let Some(s) = v.as_str() {
                    let p = PathBuf::from(s);
                    if !lib_paths.contains(&p) {
                        lib_paths.push(p);
                    }
                }
            }
        }
        let filename = parsed
            .get("filename")
            .and_then(Value::as_str)
            .map(sanitize_entry_filename);
        ProjectContext {
            dir,
            lib_paths,
            filename,
        }
    }
}

/// エントリの仮想ファイル名をベース名に落とす (パストラバーサル防止)。
fn sanitize_entry_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if base.is_empty() {
        "main.chanpuru".to_owned()
    } else if base.ends_with(".chanpuru") {
        base.to_owned()
    } else {
        format!("{base}.chanpuru")
    }
}

/// 編集バッファの仮想エントリパス (プロジェクトディレクトリ + ファイル名)。
fn virtual_entry_path(
    dir: &std::path::Path,
    ctx: &ProjectContext,
    entry_ast: &comfyc_syntax::ast::File,
) -> PathBuf {
    let name = ctx.filename.clone().unwrap_or_else(|| {
        let g = entry_ast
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
            .unwrap_or_else(|| "main".to_owned());
        format!("{g}.chanpuru")
    });
    dir.join(name)
}

/// エントリからの相対パス (`/` 区切り)。範囲外はベース名へ落とす (CLI と同規則)。
fn relative_module_path(entry_dir: &std::path::Path, module_path: &std::path::Path) -> String {
    if let Ok(rel) = module_path.strip_prefix(entry_dir) {
        let mut parts: Vec<String> = Vec::new();
        let mut ok = true;
        for c in rel.components() {
            match c {
                std::path::Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && !parts.is_empty() {
            return parts.join("/");
        }
    }
    module_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "module.chanpuru".to_owned())
}

fn emit_web_diag(message: String, source: &str) -> WebDiag {
    WebDiag::buffer(
        &comfyc_syntax::Diagnostic::error("CCP0502", comfyc_syntax::Span::new(0, 0), message),
        source,
    )
}

fn handle_get_project(request: Request, state: &State) {
    let settings = state.project.lock().unwrap();
    respond_json(
        request,
        200,
        json!({
            "projectDir": settings.dir.as_ref().map(|p| p.display().to_string()),
            "libPaths": settings.lib_paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        }),
    );
}

fn handle_set_project(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let mut settings = state.project.lock().unwrap();
    if let Some(v) = parsed.get("projectDir") {
        if v.is_null() {
            settings.dir = None;
        } else if let Some(s) = v.as_str() {
            let t = s.trim();
            if t.is_empty() {
                settings.dir = None;
            } else {
                let p = PathBuf::from(t);
                if !p.is_dir() {
                    respond_json(
                        request,
                        400,
                        json!({"error": format!("projectDir is not a directory: {t}")}),
                    );
                    return;
                }
                settings.dir = Some(p);
            }
        } else {
            respond_json(
                request,
                400,
                json!({"error": "projectDir must be a string or null"}),
            );
            return;
        }
    }
    if let Some(arr) = parsed.get("libPaths").and_then(Value::as_array) {
        let mut out: Vec<PathBuf> = Vec::new();
        for v in arr {
            let Some(s) = v.as_str() else {
                respond_json(
                    request,
                    400,
                    json!({"error": "libPaths entries must be strings"}),
                );
                return;
            };
            let p = PathBuf::from(s);
            if !p.is_dir() {
                respond_json(
                    request,
                    400,
                    json!({"error": format!("libPath is not a directory: {s}")}),
                );
                return;
            }
            out.push(p);
        }
        settings.lib_paths = out;
    }
    respond_json(
        request,
        200,
        json!({
            "projectDir": settings.dir.as_ref().map(|p| p.display().to_string()),
            "libPaths": settings.lib_paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        }),
    );
}

fn has_errors(diags: &[comfyc_syntax::Diagnostic]) -> bool {
    diags
        .iter()
        .any(|d| matches!(d.severity, comfyc_syntax::Severity::Error))
}

// ---------------------------------------------------------------------------
// コンパイルパイプライン (CLI の build_graph と同等、診断はデータで返す)
// ---------------------------------------------------------------------------

struct CompileOk {
    prompt: Value,
    workflow: Option<Value>,
    recipe: Option<Value>,
    graph_name: String,
    warnings: Vec<WebDiag>,
}

/// コンパイル入口: ユーザー モジュールを含みプロジェクトディレクトリが決まっていれば
/// 複数ファイルとして読み込み (compile_project)、それ以外は単一ファイル経路
/// (compile_source_single。モジュール参照時は型検査側が CCP0204 で案内する)。
fn compile_source(
    source: &str,
    schema: &comfyc_schema::SchemaSet,
    graph_name: Option<&str>,
    want_workflow: bool,
    want_recipe: bool,
    ctx: &ProjectContext,
) -> Result<CompileOk, Vec<WebDiag>> {
    let (ast, parse_diags) = comfyc_syntax::parse_source(source);
    let parse_diags = prepare_diags(parse_diags);
    if has_errors(&parse_diags) {
        return Err(buffer_diags(&parse_diags, source));
    }
    if has_user_modules(&ast) {
        if let Some(dir) = &ctx.dir {
            return compile_project(
                source,
                &ast,
                schema,
                graph_name,
                want_workflow,
                want_recipe,
                ctx,
                dir,
            );
        }
    }
    compile_source_single(source, schema, graph_name, want_workflow, want_recipe)
}

/// 編集バッファをエントリとして依存モジュールを読み込みコンパイルする。
#[allow(clippy::too_many_arguments)]
fn compile_project(
    source: &str,
    entry_ast: &comfyc_syntax::ast::File,
    schema: &comfyc_schema::SchemaSet,
    graph_name: Option<&str>,
    want_workflow: bool,
    want_recipe: bool,
    ctx: &ProjectContext,
    dir: &std::path::Path,
) -> Result<CompileOk, Vec<WebDiag>> {
    let virtual_entry = virtual_entry_path(dir, ctx, entry_ast);
    let entry_name = virtual_entry
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "main.chanpuru".to_owned());
    let project =
        comfyc_project::load_project_from_source(virtual_entry, source.to_owned(), &ctx.lib_paths);
    if project.has_errors() {
        return Err(dedup_web_diags(project_file_diags(
            &project,
            &project.diagnostics,
        )));
    }
    let chosen = project.find_graph(graph_name);
    let decl_name = chosen
        .as_ref()
        .map(|(_, n)| n.clone())
        .unwrap_or_else(|| "workflow".to_owned());
    let merged_name = chosen
        .as_ref()
        .and_then(|(i, n)| project.merged_decl_name(*i, n));
    let type_diags = prepare_diags(comfyc_typeck::check_file(&project.merged, schema));
    if has_errors(&type_diags) {
        return Err(project_shifted_diags(&project, &type_diags));
    }
    let (graph, lower_diags) =
        comfyc_graph::lower::lower_file(&project.merged, schema, merged_name.as_deref());
    let lower_diags = prepare_diags(lower_diags);
    let lower_web = project_shifted_diags(&project, &lower_diags);
    let Some(graph) = graph else {
        return Err(lower_web);
    };
    if has_errors(&lower_diags) {
        return Err(lower_web);
    }
    let prompt = comfyc_emit::to_prompt_json_with_schema(&graph, Some(schema))
        .map_err(|e| vec![emit_web_diag(format!("emit failed: {e}"), source)])?;

    // 依存モジュールも CLI と同じ形式で同梱する (相対パス + 全文)。
    let module_owns: Vec<(String, String)> = project
        .files
        .iter()
        .skip(1)
        .map(|f| (relative_module_path(dir, &f.path), f.text.clone()))
        .collect();
    let module_embeds: Vec<comfyc_emit::EmbeddedModule<'_>> = module_owns
        .iter()
        .map(|(p, t)| comfyc_emit::EmbeddedModule { path: p, text: t })
        .collect();
    let embed = comfyc_emit::SourceEmbed {
        text: source,
        filename: &entry_name,
        graph: &decl_name,
        modules: &module_embeds,
    };
    let workflow = if want_workflow {
        Some(
            comfyc_emit::to_workflow_json_with_source(&graph, schema, Some(embed.clone()))
                .map_err(|e| vec![emit_web_diag(format!("workflow emit failed: {e}"), source)])?,
        )
    } else {
        None
    };
    let recipe = if want_recipe {
        Some(
            comfyc_emit::to_recipe_json_with_source(&graph, schema, &decl_name, Some(embed))
                .map_err(|e| vec![emit_web_diag(format!("recipe emit failed: {e}"), source)])?,
        )
    } else {
        None
    };
    Ok(CompileOk {
        prompt,
        workflow,
        recipe,
        graph_name: decl_name,
        warnings: lower_web,
    })
}

fn compile_source_single(
    source: &str,
    schema: &comfyc_schema::SchemaSet,
    graph_name: Option<&str>,
    want_workflow: bool,
    want_recipe: bool,
) -> Result<CompileOk, Vec<WebDiag>> {
    let (ast, parse_diags) = comfyc_syntax::parse_source(source);
    let parse_diags = prepare_diags(parse_diags);
    if has_errors(&parse_diags) {
        return Err(buffer_diags(&parse_diags, source));
    }

    let type_diags = prepare_diags(comfyc_typeck::check_file(&ast, schema));
    if has_errors(&type_diags) {
        return Err(buffer_diags(&type_diags, source));
    }

    // graph 名の解決 (recipe の meta 用) — CLI と同じ規則
    let decl_name = ast
        .items
        .iter()
        .filter_map(|i| match i {
            comfyc_syntax::ast::Item::Decl(d) if d.kind == comfyc_syntax::ast::DeclKind::Graph => {
                Some(d.name.clone())
            }
            _ => None,
        })
        .find(|n| graph_name.map(|g| g == n).unwrap_or(true))
        .unwrap_or_else(|| "workflow".to_owned());

    let (graph, lower_diags) = comfyc_graph::lower::lower_file(&ast, schema, graph_name);
    let lower_diags = prepare_diags(lower_diags);
    let Some(graph) = graph else {
        return Err(buffer_diags(&lower_diags, source));
    };
    if has_errors(&lower_diags) {
        return Err(buffer_diags(&lower_diags, source));
    }

    let prompt = comfyc_emit::to_prompt_json_with_schema(&graph, Some(schema))
        .map_err(|e| vec![emit_web_diag(format!("emit failed: {e}"), source)])?;

    // エディタのソース全文を workflow/recipe に同梱する (CLI と同じ既定動作)。
    // ファイル名はエディタに無いため graph 名から導出する。
    let embed_filename = format!("{decl_name}.chanpuru");
    let embed = comfyc_emit::SourceEmbed {
        text: source,
        filename: &embed_filename,
        graph: &decl_name,
        modules: &[],
    };

    let workflow = if want_workflow {
        Some(
            comfyc_emit::to_workflow_json_with_source(&graph, schema, Some(embed.clone()))
                .map_err(|e| vec![emit_web_diag(format!("workflow emit failed: {e}"), source)])?,
        )
    } else {
        None
    };

    let recipe = if want_recipe {
        Some(
            comfyc_emit::to_recipe_json_with_source(&graph, schema, &decl_name, Some(embed))
                .map_err(|e| vec![emit_web_diag(format!("recipe emit failed: {e}"), source)])?,
        )
    } else {
        None
    };

    Ok(CompileOk {
        prompt,
        workflow,
        recipe,
        graph_name: decl_name,
        warnings: buffer_diags(&lower_diags, source),
    })
}

fn current_schema(state: &State) -> Option<Arc<comfyc_schema::SchemaSet>> {
    state.schema.lock().unwrap().clone()
}

// ---------------------------------------------------------------------------
// API: check / compile / format
// ---------------------------------------------------------------------------

fn handle_check(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let source = parsed.get("source").and_then(Value::as_str).unwrap_or("");
    let (ast, parse_diags) = comfyc_syntax::parse_source(source);
    let schema = current_schema(state);
    let ctx = ProjectContext::from_request(&parsed, state);
    let mut diags = buffer_diags(&prepare_diags(parse_diags), source);
    if has_user_modules(&ast) && ctx.dir.is_some() {
        // 複数ファイル: バッファをエントリとして依存モジュール込みで検査する。
        let dir = ctx.dir.clone().expect("checked above");
        let virtual_entry = virtual_entry_path(&dir, &ctx, &ast);
        let project = comfyc_project::load_project_from_source(
            virtual_entry,
            source.to_owned(),
            &ctx.lib_paths,
        );
        diags.extend(project_file_diags(&project, &project.diagnostics));
        if !project.has_errors() {
            if let Some(schema) = &schema {
                let td = prepare_diags(comfyc_typeck::check_file(&project.merged, schema));
                diags.extend(project_shifted_diags(&project, &td));
            }
        }
    } else if let Some(schema) = &schema {
        let td = prepare_diags(comfyc_typeck::check_file(&ast, schema));
        diags.extend(buffer_diags(&td, source));
    }
    let diags = dedup_web_diags(diags);
    let errors = diags.iter().filter(|d| d.is_error).count();
    respond_json(
        request,
        200,
        json!({
            "diagnostics": web_diags_to_json(&diags),
            "errors": errors,
            "warnings": diags.len() - errors,
            "hasSchema": schema.is_some(),
            "classCount": schema.as_ref().map(|s| s.len()).unwrap_or(0),
            "projectDir": ctx.dir.as_ref().map(|p| p.display().to_string()),
            "hasProject": ctx.dir.is_some(),
        }),
    );
}

fn handle_compile(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let source = parsed.get("source").and_then(Value::as_str).unwrap_or("");
    let graph_name = parsed.get("graph").and_then(Value::as_str);
    let want_workflow = parsed
        .get("workflow")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let want_recipe = parsed
        .get("recipe")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let Some(schema) = current_schema(state) else {
        respond_json(
            request,
            400,
            json!({
                "error": "no node schema loaded (use Sync nodes or pass --schema)",
                "diagnostics": [],
            }),
        );
        return;
    };

    let ctx = ProjectContext::from_request(&parsed, state);
    match compile_source(
        source,
        &schema,
        graph_name,
        want_workflow,
        want_recipe,
        &ctx,
    ) {
        Ok(ok) => {
            let mut body = json!({
                "prompt": ok.prompt,
                "graphName": ok.graph_name,
                "diagnostics": web_diags_to_json(&ok.warnings),
            });
            if let Some(w) = ok.workflow {
                body["workflow"] = w;
            }
            if let Some(b) = ok.recipe {
                body["recipe"] = b;
            }
            respond_json(request, 200, body);
        }
        Err(diags) => {
            respond_json(
                request,
                400,
                json!({
                    "error": "compile failed",
                    "diagnostics": web_diags_to_json(&diags),
                }),
            );
        }
    }
}

fn handle_format(mut request: Request) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let source = parsed.get("source").and_then(Value::as_str).unwrap_or("");
    match comfyc_fmt::format_source(source) {
        Ok(formatted) => respond_json(request, 200, json!({"source": formatted})),
        Err(diags) => {
            let diags = prepare_diags(diags);
            respond_json(
                request,
                400,
                json!({
                    "error": "format failed",
                    "diagnostics": diags_to_json(&diags, source),
                }),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// API: schema (info / upload / sync)
// ---------------------------------------------------------------------------

fn handle_schema_info(request: Request, state: &State) {
    match current_schema(state) {
        Some(set) => respond_json(
            request,
            200,
            json!({
                "loaded": true,
                "classes": set.len(),
                "fingerprint": set.fingerprint(),
                "path": state.schema_path.as_ref().map(|p| p.display().to_string()),
                "names": set.nodes.keys().collect::<Vec<_>>(),
            }),
        ),
        None => respond_json(
            request,
            200,
            json!({"loaded": false, "classes": 0, "fingerprint": null, "path": null, "names": []}),
        ),
    }
}

fn handle_schema_upload(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e, "loaded": false}));
            return;
        }
    };
    // {object_info: {...}} 形式と object_info そのものの両方を受ける
    let object_info = parsed.get("object_info").unwrap_or(&parsed);
    let set = comfyc_schema::normalize_object_info(object_info);
    if set.is_empty() {
        respond_json(
            request,
            400,
            json!({"error": "no node classes found in object_info", "loaded": false}),
        );
        return;
    }
    let fingerprint = set.fingerprint();
    *state.schema.lock().unwrap() = Some(Arc::new(set.clone()));
    respond_json(
        request,
        200,
        json!({"loaded": true, "classes": set.len(), "fingerprint": fingerprint}),
    );
}

fn handle_nodes_sync(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e, "loaded": false}));
            return;
        }
    };
    let server = parsed
        .get("server")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/')
        .to_owned();
    if server.is_empty() {
        respond_json(
            request,
            400,
            json!({"error": "missing `server`", "loaded": false}),
        );
        return;
    }
    let url = format!("{server}/object_info");
    let resp = ureq::get(&url).timeout(Duration::from_secs(30)).call();
    let value: Value = match resp {
        Ok(r) => match r.into_json() {
            Ok(v) => v,
            Err(e) => {
                respond_json(
                    request,
                    400,
                    json!({"error": format!("invalid object_info JSON: {e}"), "loaded": false}),
                );
                return;
            }
        },
        Err(e) => {
            respond_json(
                request,
                400,
                json!({"error": format!("failed to fetch {url}: {e}"), "loaded": false}),
            );
            return;
        }
    };
    let set = comfyc_schema::normalize_object_info(&value);
    if set.is_empty() {
        respond_json(
            request,
            400,
            json!({"error": "server returned no node classes", "loaded": false}),
        );
        return;
    }
    let fingerprint = set.fingerprint();
    *state.schema.lock().unwrap() = Some(Arc::new(set.clone()));
    respond_json(
        request,
        200,
        json!({"loaded": true, "classes": set.len(), "fingerprint": fingerprint}),
    );
}

// ---------------------------------------------------------------------------
// API: completion (LSP ロジック再利用) / node 詳細 / samples
// ---------------------------------------------------------------------------

const SAMPLES: &[(&str, &str, &str)] = &[
    (
        "古典的アップスケール (CPU・モデル不要)",
        "classical_upscale.chanpuru",
        include_str!("../../../examples/classical_upscale.chanpuru"),
    ),
    (
        "txt2img (param → generate フォーム)",
        "txt2img.chanpuru",
        include_str!("../../../examples/txt2img.chanpuru"),
    ),
    (
        "img2img (denoise 調整)",
        "img2img.chanpuru",
        include_str!("../../../examples/img2img.chanpuru"),
    ),
    (
        "ヘルパー fn と for 展開",
        "helpers.chanpuru",
        include_str!("../../../examples/helpers.chanpuru"),
    ),
    (
        "recipe 入力カタログ (param 型・範囲・seed)",
        "recipe_params.chanpuru",
        include_str!("../../../examples/recipe_params.chanpuru"),
    ),
    (
        "複数の画像入力 (DynamicEnum)",
        "recipe_images.chanpuru",
        include_str!("../../../examples/recipe_images.chanpuru"),
    ),
    (
        "widget (色・checkbox・bool-enum)",
        "recipe_widgets.chanpuru",
        include_str!("../../../examples/recipe_widgets.chanpuru"),
    ),
    (
        "UI確認用ショーケース (全コントロール種別)",
        "ui_showcase.chanpuru",
        include_str!("../../../examples/ui_showcase.chanpuru"),
    ),
    (
        "bool トグル分岐 (if → recipe variants)",
        "recipe_toggle.chanpuru",
        include_str!("../../../examples/recipe_toggle.chanpuru"),
    ),
];

fn handle_samples(request: Request) {
    let samples: Vec<Value> = SAMPLES
        .iter()
        .map(|(name, file, source)| json!({"name": name, "file": file, "source": source}))
        .collect();
    respond_json(request, 200, json!({"samples": samples}));
}

fn completion_kind_name(n: u64) -> &'static str {
    match n {
        1 => "text",
        2 => "method",
        3 => "function",
        4 => "constructor",
        5 => "field",
        6 => "variable",
        7 => "class",
        8 => "interface",
        9 => "module",
        10 => "property",
        11 => "unit",
        12 => "value",
        13 => "enum",
        14 => "keyword",
        15 => "snippet",
        16 => "color",
        17 => "file",
        18 => "reference",
        19 => "folder",
        20 => "enum-member",
        21 => "constant",
        22 => "struct",
        23 => "event",
        24 => "operator",
        25 => "type-parameter",
        _ => "item",
    }
}

fn handle_completion(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let source = parsed.get("source").and_then(Value::as_str).unwrap_or("");
    let offset = parsed.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let schema = current_schema(state);
    // LSP サーバ (comfyc-lsp) と同一の補完ロジックをライブラリ経由で呼ぶ
    let items = comfyc_lsp::features::completion_items(source, offset, schema.as_deref());
    let items: Vec<Value> = items
        .iter()
        .map(|item| {
            let v = serde_json::to_value(item).unwrap_or(Value::Null);
            let kind = v
                .get("kind")
                .and_then(Value::as_u64)
                .map(completion_kind_name)
                .unwrap_or("item");
            let documentation = match v.get("documentation") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Object(o)) => o
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                _ => String::new(),
            };
            json!({
                "label": v.get("label").cloned().unwrap_or(Value::Null),
                "kind": kind,
                "detail": v.get("detail").cloned().unwrap_or(Value::Null),
                "documentation": documentation,
            })
        })
        .collect();
    respond_json(request, 200, json!({"items": items}));
}

/// `POST /api/hover` `{source, offset}` — LSP の hover_at を再利用する。
/// ついでに定義位置も返す (Ctrl+click 用。追加のパースは1回だけ)。
fn handle_hover(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let source = parsed.get("source").and_then(Value::as_str).unwrap_or("");
    let offset = parsed.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let schema = current_schema(state);
    let hover = comfyc_lsp::features::hover_at(source, offset, schema.as_deref());
    let Some(hover) = hover else {
        respond_json(request, 200, json!({"found": false}));
        return;
    };
    // HoverContents は tower-lsp-server 型なので、クロス依存を増やさず
    // JSON 化して (completion と同じ方式) markdown 文字列を取り出す。
    let hover_json = serde_json::to_value(&hover).unwrap_or(Value::Null);
    let marked_text = |v: &Value| -> String {
        match v {
            Value::String(s) => s.clone(),
            Value::Object(_) => v
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            _ => String::new(),
        }
    };
    let markdown = match &hover_json["contents"] {
        Value::Array(items) => items
            .iter()
            .map(marked_text)
            .collect::<Vec<_>>()
            .join("\n\n"),
        other => marked_text(other),
    };
    let (range_start, range_end) = match &hover.range {
        Some(r) => (
            comfyc_lsp::features::offset_at(source, r.start),
            comfyc_lsp::features::offset_at(source, r.end),
        ),
        None => (offset, offset),
    };
    let definition = comfyc_lsp::features::definition_at(source, offset)
        .map(|(s, e)| json!({"start": s, "end": e}));
    respond_json(
        request,
        200,
        json!({
            "found": true,
            "markdown": markdown,
            "rangeStart": range_start,
            "rangeEnd": range_end,
            "definition": definition,
        }),
    );
}

/// `POST /api/definition` `{source, offset}` — LSP の definition_at を再利用する。
fn handle_definition(mut request: Request, state: &State) {
    let _ = state;
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let source = parsed.get("source").and_then(Value::as_str).unwrap_or("");
    let offset = parsed.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let definition = comfyc_lsp::features::definition_at(source, offset)
        .map(|(s, e)| json!({"start": s, "end": e}));
    respond_json(request, 200, json!({"definition": definition}));
}

/// upload 応答 JSON を組み立てる: ComfyUI の {name, subfolder, type} +
/// フォームへそのまま入れる `value` (subfolder/name 形式) と size。
fn upload_response(uploaded: &Value, size: usize) -> Value {
    let name = uploaded
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let subfolder = uploaded
        .get("subfolder")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let value = if subfolder.is_empty() {
        name.clone()
    } else {
        format!("{subfolder}/{name}")
    };
    json!({
        "name": name,
        "subfolder": subfolder,
        "type": uploaded.get("type").cloned().unwrap_or(json!("input")),
        "value": value,
        "size": size,
    })
}

fn upload_extension_ok(filename: &str) -> bool {
    media_kind_of_filename(filename).is_some()
}

/// `POST /api/generate/upload-image?server=<url>&filename=<name>`
/// 本文は画像バイト列そのもの。ComfyUI の `/upload/image` へ中継する。
fn handle_upload_image(mut request: Request, query: &str) {
    let params = query_params(query);
    let Some(server) = params.get("server").and_then(|s| valid_server_url(s)) else {
        respond_json(
            request,
            400,
            json!({"error": "missing or invalid `server`"}),
        );
        return;
    };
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
    let client = comfyc_client::Client::new(server);
    match client.upload_image(&filename, &bytes, "", true) {
        Ok(uploaded) => {
            let size = bytes.len();
            respond_json(request, 200, upload_response(&uploaded, size));
        }
        Err(e) => respond_json(request, 502, json!({"error": e.to_string()})),
    }
}

/// `POST /api/generate/use-as-input`
/// Body: `{server, filename, subfolder?, type?}` または
/// `{historyId, imageIndex?}` を受け、生成済み画像を ComfyUI の入力
/// フォルダ (LoadImage が読める場所) へコピーしてその名前を返す。
/// サーバ側で `/view` → `/upload/image` を合成し、バイト列はブラウザを
/// 通らない。宛先名は `comfyc-chain_<元名>` で冪等 (連打しても1ファイル)。
fn handle_use_as_input(mut request: Request, state: &State) {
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
            let Some(img) = entry.images.get(image_index) else {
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
    let client = comfyc_client::Client::new(server);
    let bytes = match client.download_view(&filename, &subfolder, &ty) {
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
        Ok(uploaded) => respond_json(request, 200, upload_response(&uploaded, size)),
        Err(e) => respond_json(request, 502, json!({"error": e.to_string()})),
    }
}

/// `GET /api/generate/combo-options?server=<url>&class=<Class>&input=<name>`
/// 指定ノード入力の COMBO 選択肢をサーバから取得し直す (モデル一覧の更新用)。
fn handle_combo_options(request: Request, query: &str) {
    let params = query_params(query);
    let Some(server) = params.get("server").and_then(|s| valid_server_url(s)) else {
        respond_json(
            request,
            400,
            json!({"error": "missing or invalid `server`"}),
        );
        return;
    };
    let class = params.get("class").cloned().unwrap_or_default();
    let input = params.get("input").cloned().unwrap_or_default();
    if class.is_empty() || input.is_empty() {
        respond_json(request, 400, json!({"error": "missing `class` or `input`"}));
        return;
    }
    let url = format!("{server}/object_info");
    let resp = ureq::get(&url).timeout(Duration::from_secs(30)).call();
    let value: Value = match resp {
        Ok(r) => match r.into_json() {
            Ok(v) => v,
            Err(e) => {
                respond_json(
                    request,
                    502,
                    json!({"error": format!("invalid object_info JSON: {e}")}),
                );
                return;
            }
        },
        Err(e) => {
            respond_json(
                request,
                502,
                json!({"error": format!("failed to fetch {url}: {e}")}),
            );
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
fn combo_options_from_object_info(v: &Value, class: &str, input: &str) -> Vec<Value> {
    fn options_of(spec: &Value) -> Option<Vec<Value>> {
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
fn find_dynamic_sub_spec<'a>(spec: &'a Value, rest: &str) -> Option<&'a Value> {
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

fn schema_const_plain(v: &comfyc_schema::ConstValue) -> Value {
    use comfyc_schema::ConstValue as C;
    match v {
        C::Int(n) => json!(n),
        C::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
        C::Str(s) => json!(s),
        C::Bool(b) => json!(b),
        C::List(items) => json!(items.iter().map(schema_const_plain).collect::<Vec<_>>()),
    }
}

fn schema_type_name(ty: &comfyc_schema::TypeRef) -> String {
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

fn input_spec_json(spec: &comfyc_schema::InputSpec, required: bool) -> Value {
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
            })
        }
    }
}

/// Node Library 用: 全クラスの概要 (名前・表示名・カテゴリ・提供元) を返す。
/// サイドバーはこれを Category (スラッシュ階層) / Provider (ドット階層) に
/// グルーピングしてツリー表示する。
fn handle_library(request: Request, state: &State) {
    let Some(schema) = current_schema(state) else {
        respond_json(request, 200, json!({"loaded": false, "nodes": []}));
        return;
    };
    let nodes: Vec<Value> = schema
        .nodes
        .values()
        .map(|ns| {
            json!({
                "name": ns.class,
                "displayName": ns.display_name,
                "category": ns.category,
                "provider": ns.python_module,
            })
        })
        .collect();
    respond_json(request, 200, json!({"loaded": true, "nodes": nodes}));
}

fn handle_node_detail(request: Request, state: &State, query: &str) {
    let name = query
        .split('&')
        .find_map(|kv| kv.split_once('='))
        .filter(|(k, _)| *k == "name")
        .map(|(_, v)| percent_decode(v))
        .unwrap_or_default();
    let Some(schema) = current_schema(state) else {
        respond_json(request, 400, json!({"error": "no node schema loaded"}));
        return;
    };
    let Some(ns) = schema.get(&name) else {
        respond_json(
            request,
            404,
            json!({"error": format!("unknown node class: {name}")}),
        );
        return;
    };
    let mut inputs: Vec<Value> = ns
        .inputs_required
        .iter()
        .map(|s| input_spec_json(s, true))
        .collect();
    inputs.extend(ns.inputs_optional.iter().map(|s| input_spec_json(s, false)));
    let outputs: Vec<Value> = ns
        .outputs
        .iter()
        .enumerate()
        .map(|(i, ty)| {
            json!({
                "name": ns.output_names.get(i).cloned().unwrap_or_else(|| ty.clone()),
                "type": ty,
            })
        })
        .collect();
    respond_json(
        request,
        200,
        json!({
            "name": ns.class,
            "displayName": ns.display_name,
            "category": ns.category,
            "provider": ns.python_module,
            "description": ns.description,
            "outputNode": ns.output_node,
            "deprecated": ns.deprecated,
            "inputs": inputs,
            "outputs": outputs,
        }),
    );
}

// ---------------------------------------------------------------------------
// API: run (compile → submit → wait、ジョブで非同期実行)
// ---------------------------------------------------------------------------

fn handle_run(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let source = parsed
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let server = parsed
        .get("server")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/')
        .to_owned();
    if server.is_empty() {
        respond_json(
            request,
            400,
            json!({"error": "missing `server`", "diagnostics": []}),
        );
        return;
    }
    let graph_name = parsed
        .get("graph")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let timeout_secs = parsed
        .get("timeoutSecs")
        .and_then(Value::as_u64)
        .unwrap_or(600)
        .clamp(1, 3600);

    let Some(schema) = current_schema(state) else {
        respond_json(
            request,
            400,
            json!({
                "error": "no node schema loaded (use Sync nodes or pass --schema)",
                "diagnostics": [],
            }),
        );
        return;
    };

    let ctx = ProjectContext::from_request(&parsed, state);
    let compiled = match compile_source(&source, &schema, graph_name.as_deref(), false, false, &ctx)
    {
        Ok(ok) => ok,
        Err(diags) => {
            respond_json(
                request,
                400,
                json!({
                    "error": "compile failed",
                    "diagnostics": web_diags_to_json(&diags),
                }),
            );
            return;
        }
    };

    let meta = parsed.get("meta").cloned().filter(|v| v.is_object());
    let job_id = spawn_run_job(state, server, compiled.prompt, timeout_secs, meta);
    respond_json(request, 202, json!({"jobId": job_id, "status": "running"}));
}

/// prompt 投入ジョブを別スレッドで開始し、job_id を返す。
/// ブラウザから ComfyUI へ直接 POST/WS しないことで、新しい ComfyUI の
/// Origin/Host チェック (403) を回避する (generate ページもこれを使う)。
fn spawn_run_job(
    state: &State,
    server: String,
    prompt: Value,
    timeout_secs: u64,
    meta: Option<Value>,
) -> String {
    let seq = state.job_seq.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let job_id = format!("job-{seq}-{nanos}");
    // meta 付きジョブ (generate) は成功時に履歴へ残すため、記録用コンテキストを渡す
    let history_ctx = meta.as_ref().map(|_| HistoryCtx {
        id: format!("history-{seq}-{nanos}"),
        store: state.store.clone(),
        store_path: state.store_path.clone(),
    });
    let job = Arc::new(Mutex::new(Job {
        status: "running",
        message: "submitting…".to_owned(),
        server: server.clone(),
        meta,
        ..Job::default()
    }));
    state
        .jobs
        .lock()
        .unwrap()
        .insert(job_id.clone(), job.clone());
    std::thread::spawn(move || {
        run_job(
            job,
            server,
            prompt,
            Duration::from_secs(timeout_secs),
            history_ctx,
        );
    });
    job_id
}

/// ジョブ成功時の履歴記録に必要な共有ストア参照。
struct HistoryCtx {
    id: String,
    store: Arc<Mutex<GenerateStore>>,
    store_path: PathBuf,
}

/// generate ページ用: 既存 prompt JSON をそのまま ComfyUI へ投入する。
/// Body: `{prompt, server, timeoutSecs?, meta?}`。
/// `meta` (`{recipeName?, recipeId?, label?, values?}`) があれば成功時に
/// その内容で生成履歴を1件記録する (generate ギャラリー用)。
fn handle_submit(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let Some(prompt) = parsed.get("prompt").cloned() else {
        respond_json(request, 400, json!({"error": "missing `prompt`"}));
        return;
    };
    if prompt.as_object().is_none_or(|o| o.is_empty()) {
        respond_json(
            request,
            400,
            json!({"error": "`prompt` must be a non-empty object"}),
        );
        return;
    }
    let server = parsed
        .get("server")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/')
        .to_owned();
    if server.is_empty() {
        respond_json(request, 400, json!({"error": "missing `server`"}));
        return;
    }
    let timeout_secs = parsed
        .get("timeoutSecs")
        .and_then(Value::as_u64)
        .unwrap_or(600)
        .clamp(1, 3600);
    let meta = parsed.get("meta").cloned().filter(|v| v.is_object());
    let job_id = spawn_run_job(state, server, prompt, timeout_secs, meta);
    respond_json(request, 202, json!({"jobId": job_id, "status": "running"}));
}

fn set_job<F: FnOnce(&mut Job)>(job: &Arc<Mutex<Job>>, f: F) {
    let mut j = job.lock().unwrap();
    f(&mut j);
}

fn run_job(
    job: Arc<Mutex<Job>>,
    server: String,
    prompt: Value,
    timeout: Duration,
    history_ctx: Option<HistoryCtx>,
) {
    let client = comfyc_client::Client::new(server.clone());
    let progress_job = job.clone();
    let result = client.submit_and_wait_with_progress(&prompt, timeout, &mut |ev| {
        let mut j = progress_job.lock().unwrap();
        match ev {
            comfyc_client::ProgressEvent::Progress {
                value,
                max,
                node,
                prompt_id,
            } => {
                j.progress = Some(json!({"value": value, "max": max, "node": node}));
                j.message = format!("running {value}/{max}");
                if let Some(pid) = prompt_id {
                    j.prompt_id = Some(pid.clone());
                }
            }
            comfyc_client::ProgressEvent::Executing {
                node: Some(n),
                prompt_id,
            } => {
                j.message = format!("executing node {n}");
                if let Some(pid) = prompt_id {
                    j.prompt_id = Some(pid.clone());
                }
            }
            comfyc_client::ProgressEvent::ExecutionStart { prompt_id } => {
                j.message = "execution started".to_owned();
                if let Some(pid) = prompt_id {
                    j.prompt_id = Some(pid.clone());
                }
            }
            comfyc_client::ProgressEvent::ExecutionSuccess { prompt_id } => {
                j.message = "execution succeeded, fetching history…".to_owned();
                if let Some(pid) = prompt_id {
                    j.prompt_id = Some(pid.clone());
                }
            }
            _ => {}
        }
    });

    let entry = match result {
        Ok(entry) => Ok(entry),
        Err(comfyc_client::ClientError::WebSocket(_)) => {
            // WS 不可時は投入前に戻っているため、ポーリング方式で再投入する (CLI と同等)
            set_job(&job, |j| {
                j.message = "websocket unavailable; falling back to polling".to_owned()
            });
            match client.submit_prompt(&prompt) {
                Ok(prompt_id) => {
                    set_job(&job, |j| {
                        j.prompt_id = Some(prompt_id.clone());
                        j.message = format!("queued: {prompt_id}");
                    });
                    client.wait_for_completion(&prompt_id, timeout)
                }
                Err(e) => Err(e),
            }
        }
        Err(e) => Err(e),
    };

    match entry {
        Ok(entry) => {
            // prompt_id がイベントで取れなかった場合は履歴エントリから拾う
            let pid_from_entry = entry
                .get("prompt")
                .and_then(|p| p.as_array())
                .and_then(|a| a.get(1))
                .and_then(Value::as_str)
                .map(str::to_owned);
            // generate 投入 (meta 付き) は履歴ギャラリーへ1件残す。
            // 画像バイト列は保持せず、ファイル名と入力だけを記録する。
            if let Some(ctx) = &history_ctx {
                let (meta, job_pid) = {
                    let j = job.lock().unwrap();
                    (j.meta.clone(), j.prompt_id.clone())
                };
                if let Some(meta) = meta {
                    let entry = HistoryEntry {
                        id: ctx.id.clone(),
                        created_at: now_unix(),
                        server: server.clone(),
                        prompt_id: job_pid.or_else(|| pid_from_entry.clone()),
                        recipe_id: meta
                            .get("recipeId")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        recipe_name: meta
                            .get("recipeName")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        label: meta
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        values: meta.get("values").cloned().unwrap_or(json!({})),
                        prompt: prompt.clone(),
                        images: images_from_entry(&entry),
                        batch: meta.get("batch").cloned().filter(|b| b.is_object()),
                    };
                    let mut store = ctx.store.lock().unwrap();
                    store.push_history(entry);
                    save_store(&ctx.store_path, &store);
                }
            }
            set_job(&job, |j| {
                j.status = "succeeded";
                j.message = "done".to_owned();
                if j.prompt_id.is_none() {
                    j.prompt_id = pid_from_entry;
                }
                j.entry = Some(entry);
            });
        }
        Err(e) => {
            set_job(&job, |j| {
                j.status = "failed";
                j.message = "failed".to_owned();
                j.error = Some(e.to_string());
            });
        }
    }
}

/// 履歴エントリの `outputs` から画像参照の一覧を取り出す (filename 必須)。
/// 返却要素は `{filename, subfolder, type, node}` で url は付けない (呼び出し側で組む)。
fn images_from_entry(entry: &Value) -> Vec<Value> {
    let mut images = Vec::new();
    if let Some(outputs) = entry.get("outputs").and_then(Value::as_object) {
        for (node, node_out) in outputs {
            let Some(list) = node_out.get("images").and_then(Value::as_array) else {
                continue;
            };
            for image in list {
                let filename = image.get("filename").and_then(Value::as_str).unwrap_or("");
                if filename.is_empty() {
                    continue;
                }
                images.push(json!({
                    "filename": filename,
                    "subfolder": image.get("subfolder").and_then(Value::as_str).unwrap_or(""),
                    "type": image.get("type").and_then(Value::as_str).unwrap_or("output"),
                    "node": node,
                }));
            }
        }
    }
    images
}

fn job_to_json(job_id: &str, job: &Job) -> Value {
    let mut images = Vec::new();
    if let Some(entry) = &job.entry {
        for image in images_from_entry(entry) {
            let filename = image.get("filename").and_then(Value::as_str).unwrap_or("");
            let subfolder = image.get("subfolder").and_then(Value::as_str).unwrap_or("");
            let ty = image
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("output");
            // 画像は comfyc-web 経由で配信する (ブラウザから ComfyUI を
            // 直接叩くと Origin チェックで 403 になるため)
            let url = format!(
                "/api/view?job={}&filename={}&subfolder={}&type={}",
                percent_encode(job_id),
                percent_encode(filename),
                percent_encode(subfolder),
                percent_encode(ty),
            );
            images.push(json!({
                "filename": filename,
                "subfolder": subfolder,
                "type": ty,
                "node": image.get("node").cloned().unwrap_or(Value::Null),
                "url": url,
            }));
        }
    }
    json!({
        "id": job_id,
        "status": job.status,
        "message": job.message,
        "promptId": job.prompt_id,
        "progress": job.progress,
        "error": job.error,
        "entry": job.entry,
        "images": images,
    })
}

fn handle_job(request: Request, state: &State, job_id: &str) {
    let found = {
        let jobs = state.jobs.lock().unwrap();
        jobs.get(job_id).cloned()
    };
    match found {
        Some(job) => {
            let j = job.lock().unwrap();
            respond_json(request, 200, job_to_json(job_id, &j));
        }
        None => respond_json(request, 404, json!({"error": "job not found"})),
    }
}

/// `GET /api/view?job=<id>&filename=<name>&subfolder=<sub>&type=<type>` または
/// `GET /api/view?server=<url>&filename=<name>&subfolder=<sub>&type=<type>`
/// ComfyUI の `/view` をプロキシしてバイト列を返す。job 指定は従来互換で、
/// server 指定は履歴ギャラリー用 (comfyc-web 再起動後も履歴から画像を引ける)。
fn handle_view(request: Request, state: &State, query: &str) {
    let params = query_params(query);
    let job_id = params.get("job").map(String::as_str).unwrap_or("");
    let filename = params.get("filename").map(String::as_str).unwrap_or("");
    let server_param = params
        .get("server")
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    if filename.is_empty() || (job_id.is_empty() && server_param.is_empty()) {
        respond_text(
            request,
            400,
            "text/plain; charset=utf-8",
            "missing job/server or filename",
        );
        return;
    }
    let server = if !server_param.is_empty() {
        if !(server_param.starts_with("http://") || server_param.starts_with("https://")) {
            respond_text(
                request,
                400,
                "text/plain; charset=utf-8",
                "invalid server url",
            );
            return;
        }
        server_param.trim_end_matches('/').to_owned()
    } else {
        let found = {
            let jobs = state.jobs.lock().unwrap();
            jobs.get(job_id).map(|j| j.lock().unwrap().server.clone())
        };
        let Some(server) = found else {
            respond_text(request, 404, "text/plain; charset=utf-8", "job not found");
            return;
        };
        server
    };
    let subfolder = params.get("subfolder").map(String::as_str).unwrap_or("");
    let ty = params.get("type").map(String::as_str).unwrap_or("output");
    let client = comfyc_client::Client::new(server);
    match client.download_view(filename, subfolder, ty) {
        Ok(bytes) => {
            let header =
                Header::from_bytes(&b"Content-Type"[..], content_type_for(filename).as_bytes())
                    .unwrap();
            let close = Header::from_bytes(&b"Connection"[..], &b"close"[..]).unwrap();
            let resp = Response::from_data(bytes)
                .with_header(header)
                .with_header(close)
                .with_chunked_threshold(usize::MAX);
            let _ = request.respond(resp);
        }
        Err(e) => {
            respond_text(request, 502, "text/plain; charset=utf-8", &e.to_string());
        }
    }
}

fn content_type_for(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".mp4") {
        "video/mp4"
    } else {
        "application/octet-stream"
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_positions() {
        let src = "ab\ncd\nef";
        assert_eq!(line_col(src, 0), (1, 1));
        assert_eq!(line_col(src, 2), (1, 3));
        assert_eq!(line_col(src, 3), (2, 1));
        assert_eq!(line_col(src, 4), (2, 2));
        assert_eq!(line_col(src, 8), (3, 3));
    }

    #[test]
    fn input_files_extracts_loadimage_options() {
        let v = json!({
            "LoadImage": {
                "input": {"required": {"image": [["b.jpg", "a.png", "a.png"]]}},
            },
            "LoadImageMask": {
                "input": {
                    "required": {"image": ["COMBO", {"options": ["c.webp"]}]},
                    "optional": {"image": [["d.png"]]},
                },
            },
            "CheckpointLoaderSimple": {
                "input": {"required": {"ckpt_name": [["model.safetensors"]]}},
            }
        });
        assert_eq!(
            input_files_from_object_info(&v, "image"),
            vec!["a.png", "b.jpg", "c.webp", "d.png"]
        );
        assert!(input_files_from_object_info(&json!({}), "image").is_empty());
    }

    #[test]
    fn input_files_by_media_kind_including_custom_nodes() {
        let v = json!({
            "LoadAudio": {
                "input": {"required": {"audio": [["song.wav", "voice.mp3"]]}},
            },
            "LoadVideo": {
                "input": {"required": {"file": ["COMBO", {"options": ["clip.mp4", "old.mov"]}]}},
            },
            "MyCustomLoader": {
                "input": {"required": {
                    "sound": [["custom.flac"]],
                    "pic": [["custom.png"]],
                    "model": [["model.safetensors"]],
                }},
            },
            "CheckpointLoaderSimple": {
                "input": {"required": {"ckpt_name": [["model.safetensors"]]}},
            }
        });
        assert_eq!(
            input_files_from_object_info(&v, "audio"),
            vec!["custom.flac", "song.wav", "voice.mp3"]
        );
        assert_eq!(
            input_files_from_object_info(&v, "video"),
            vec!["clip.mp4", "old.mov"]
        );
        assert_eq!(
            input_files_from_object_info(&v, "all"),
            vec![
                "clip.mp4",
                "custom.flac",
                "custom.png",
                "old.mov",
                "song.wav",
                "voice.mp3"
            ]
        );
        assert!(input_files_from_object_info(&v, "image") == vec!["custom.png"]);
    }

    #[test]
    fn job_json_collects_images_with_view_urls() {
        let job = Job {
            status: "succeeded",
            message: "done".to_owned(),
            prompt_id: Some("p1".to_owned()),
            progress: None,
            entry: Some(json!({
                "outputs": {
                    "n1": {"images": [{"filename": "a 1.png", "subfolder": "sub", "type": "output"}]}
                }
            })),
            error: None,
            server: "http://127.0.0.1:8188/".to_owned(),
            meta: None,
        };
        let v = job_to_json("job-1", &job);
        assert_eq!(v["status"], "succeeded");
        assert_eq!(v["images"][0]["filename"], "a 1.png");
        assert_eq!(
            v["images"][0]["url"],
            "/api/view?job=job-1&filename=a%201.png&subfolder=sub&type=output"
        );
    }

    #[test]
    fn combo_options_extracts_dynamiccombo_keys_and_subs() {
        let v = json!({
            "Extender": {
                "input": { "required": {
                    "model": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                        {"key": "a", "inputs": {"required": {
                            "resolution": ["COMBO", {"options": ["720P", "1080P"]}]
                        }}},
                        {"key": "b", "inputs": {"required": {}}}
                    ]}]
                }}
            }
        });
        // 親: 選択肢オブジェクトからキーを取り出す
        assert_eq!(
            combo_options_from_object_info(&v, "Extender", "model"),
            vec![json!("a"), json!("b")]
        );
        // サブ入力 (ドット名): 選択肢を辿って COMBO 候補を返す
        assert_eq!(
            combo_options_from_object_info(&v, "Extender", "model.resolution"),
            vec![json!("720P"), json!("1080P")]
        );
        // 生JSON走査のファイル抽出でもキーを拾える
        let ext = json!({
            "Extender": {
                "input": { "required": {
                    "model": ["COMFY_DYNAMICCOMBO_V3", {"options": [
                        {"key": "clip.mp4", "inputs": {"required": {}}}
                    ]}]
                }}
            }
        });
        let spec = ext.pointer("/Extender/input/required/model").unwrap();
        assert_eq!(combo_options_of(spec), vec!["clip.mp4"]);
    }
}

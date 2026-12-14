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
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use clap::Parser;
// サブモジュールが glob 経由で使うものを含む。
#[allow(unused_imports)]
use serde_json::{json, Value};
#[allow(unused_imports)]
use tiny_http::{Header, Method, Request, Response, Server};

// HTML は骨格と CSS/JS を別ファイルで持ち、起動時に一度だけ組み立てる
// (配信される単一 HTML の形は従来どおり)。
static EDITOR_HTML: OnceLock<String> = OnceLock::new();
static GENERATE_HTML: OnceLock<String> = OnceLock::new();

fn editor_html() -> &'static str {
    EDITOR_HTML.get_or_init(|| {
        include_str!("editor.html")
            .replace("__COMFYC_CSS__", include_str!("editor.css"))
            .replace("__COMFYC_JS__", include_str!("editor.js"))
    })
}

fn generate_html() -> &'static str {
    GENERATE_HTML.get_or_init(|| {
        include_str!("generate.html")
            .replace("__COMFYC_CSS__", include_str!("generate.css"))
            .replace("__COMFYC_JS__", include_str!("generate.js"))
    })
}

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
    store: Arc<Mutex<store::GenerateStore>>,
    store_path: PathBuf,
    /// editor → generate の recipe 引き継ぎ (1回だけ読めるメモリ上の受け渡し)。
    handoffs: Arc<Mutex<HashMap<String, Handoff>>>,
    /// 複数ファイルプロジェクトの設定 (ディレクトリとライブラリ探索パス)。
    project: Arc<Mutex<ProjectSettings>>,
    /// generate 用 Recipe の探索ルート (起動時に決まる。Recipe はファイルから
    /// 毎回発見されるため、編集は再起動なしで反映される)。
    recipe_dirs: Vec<PathBuf>,
    /// /api/compile の成功応答キャッシュ (キー = ソース+依存ファイル+スキーマの指紋)。
    /// 未変更の再ビルドを即応答するためのもので、最大件数を超えたら全消しする。
    compile_cache: Arc<Mutex<HashMap<String, Value>>>,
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
    let store = store::load_store(&store_path);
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
        compile_cache: Arc::new(Mutex::new(HashMap::new())),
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
    // リクエストごとにスレッドを分ける。直列処理だと、Recipe 探索のような
    // 重いリクエストが終わるまで他の全応答 (ライブラリ取得など) が止まる。
    for request in server.incoming_requests() {
        let state = Arc::clone(&state);
        std::thread::spawn(move || handle(request, &state));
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

mod compile;
mod editor_api;
mod generate_api;
mod http;
mod jobs;
mod recipes;
mod store;

use http::{percent_decode, respond_text};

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
            respond_text(request, 200, "text/html; charset=utf-8", editor_html());
        }
        (Method::Get, "/generate") | (Method::Get, "/index.html") => {
            respond_text(request, 200, "text/html; charset=utf-8", generate_html());
        }
        (Method::Get, "/healthz") => {
            respond_text(request, 200, "text/plain; charset=utf-8", "ok");
        }
        (Method::Post, "/api/patch") => generate_api::handle_patch(request),
        (Method::Post, "/api/check") => compile::handle_check(request, state),
        (Method::Post, "/api/compile") => compile::handle_compile(request, state),
        (Method::Post, "/api/format") => compile::handle_format(request),
        (Method::Post, "/api/run") => jobs::handle_run(request, state),
        (Method::Post, "/api/submit") => jobs::handle_submit(request, state),
        (Method::Post, "/api/completion") => editor_api::handle_completion(request, state),
        (Method::Post, "/api/hover") => editor_api::handle_hover(request, state),
        (Method::Post, "/api/definition") => editor_api::handle_definition(request, state),
        (Method::Post, "/api/generate/upload-image") => {
            generate_api::handle_upload_image(request, &query)
        }
        (Method::Post, "/api/generate/use-as-input") => {
            generate_api::handle_use_as_input(request, state)
        }
        (Method::Get, "/api/generate/combo-options") => {
            generate_api::handle_combo_options(request, &query)
        }
        (Method::Get, "/api/node") => editor_api::handle_node_detail(request, state, &query),
        (Method::Get, "/api/samples") => editor_api::handle_samples(request),
        (Method::Get, "/api/library") => editor_api::handle_library(request, state),
        (Method::Get, "/api/view") => jobs::handle_view(request, state, &query),
        (Method::Post, "/api/nodes/sync") => editor_api::handle_nodes_sync(request, state),
        (Method::Post, "/api/schema") => editor_api::handle_schema_upload(request, state),
        (Method::Get, "/api/schema") => editor_api::handle_schema_info(request, state),
        (Method::Get, "/api/backend") => editor_api::handle_backend_status(request, &query),
        (Method::Get, "/api/project") => compile::handle_get_project(request, state),
        (Method::Post, "/api/project") => compile::handle_set_project(request, state),
        (Method::Get, "/api/generate/recipes") => recipes::handle_recipes_list(request, state),
        (Method::Get, "/api/generate/library") => {
            generate_api::handle_saved_recipes_list(request, state)
        }
        (Method::Post, "/api/generate/library") => {
            generate_api::handle_saved_recipe_save(request, state)
        }
        (Method::Get, p) if p.starts_with("/api/generate/recipes/") => {
            recipes::handle_recipe_subpath(request, state, &p["/api/generate/recipes/".len()..]);
        }
        (Method::Get, "/api/generate/widgets") => {
            recipes::handle_widget_list(request, state)
        }
        (Method::Get, p) if p.starts_with("/api/generate/widgets/") => {
            recipes::handle_widget_script(request, state, &p["/api/generate/widgets/".len()..]);
        }
        (Method::Get, "/api/generate/input-files") => {
            generate_api::handle_input_files(request, &query)
        }
        (Method::Get, "/api/generate/history") => generate_api::handle_history_list(request, state),
        (Method::Post, "/api/generate/history/clear") => {
            generate_api::handle_history_clear(request, state)
        }
        (Method::Post, "/api/generate/handoff") => {
            generate_api::handle_handoff_save(request, state)
        }
        (Method::Get, p) if p.starts_with("/api/generate/library/") => {
            generate_api::handle_saved_recipe_get(
                request,
                state,
                &p["/api/generate/library/".len()..],
            );
        }
        (Method::Delete, p) if p.starts_with("/api/generate/library/") => {
            generate_api::handle_saved_recipe_delete(
                request,
                state,
                &p["/api/generate/library/".len()..],
            );
        }
        (Method::Get, p) if p.starts_with("/api/generate/history/") => {
            generate_api::handle_history_get(request, state, &p["/api/generate/history/".len()..]);
        }
        (Method::Delete, p) if p.starts_with("/api/generate/history/") => {
            generate_api::handle_history_delete(
                request,
                state,
                &p["/api/generate/history/".len()..],
            );
        }
        (Method::Get, p) if p.starts_with("/api/generate/handoff/") => {
            generate_api::handle_handoff_get(request, state, &p["/api/generate/handoff/".len()..]);
        }
        (Method::Get, p) if p.starts_with("/api/jobs/") => {
            jobs::handle_job(request, state, &p["/api/jobs/".len()..]);
        }
        _ => {
            let _ = query;
            respond_text(request, 404, "text/plain; charset=utf-8", "not found");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::line_col;
    use crate::generate_api::{
        combo_options_from_object_info, combo_options_of, input_files_from_object_info,
    };
    use crate::jobs::job_to_json;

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
        assert_eq!(v["images"][0]["kind"], "image");
        assert_eq!(
            v["images"][0]["url"],
            "/api/view?job=job-1&filename=a%201.png&subfolder=sub&type=output"
        );
    }

    #[test]
    fn job_json_collects_non_image_outputs_with_kinds() {
        // 動画 (gifs) / 音声 (audio) / テキスト (text) も収集され kind が付く。
        let job = Job {
            status: "succeeded",
            message: "done".to_owned(),
            prompt_id: Some("p1".to_owned()),
            progress: None,
            entry: Some(json!({
                "outputs": {
                    "v1": {"gifs": [{"filename": "clip.mp4", "subfolder": "", "type": "output"}]},
                    "a1": {"audio": [{"filename": "voice.wav", "subfolder": "", "type": "output"}]},
                    "t1": {"text": [{"filename": "note.txt", "subfolder": "", "type": "output"}]}
                }
            })),
            error: None,
            server: "http://127.0.0.1:8188/".to_owned(),
            meta: None,
        };
        let v = job_to_json("job-1", &job);
        let kinds: Vec<&str> = v["images"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds.len(), 3, "images: {}", v["images"]);
        assert!(kinds.contains(&"video"), "kinds: {kinds:?}");
        assert!(kinds.contains(&"audio"), "kinds: {kinds:?}");
        assert!(kinds.contains(&"text"), "kinds: {kinds:?}");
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

//! `comfyc-web`: ComfyChanpuru の Web アプリ。
//!
//! - `/` — ComfyChanpuru Editor: `.chanpuru` を編集し、サーバ側で検査・コンパイルして
//!   prompt/workflow JSON を表示、ComfyUI へ投入・実行できる小型エディタ。
//! - `/generate` — `.chanpuru` の descriptor から作る param フォームで生成するアプリ
//!   (issue #40: 実行は入力値で既定値を置換した再 compile)。
//!   presets を保存して切り替えられ (file / paste / editor からの handoff で投入)、
//!   生成履歴はギャラリーとして振り返れる。
//!   画像の実ファイルは保持せず、ComfyUI サーバの `/view` を都度プロキシ取得する。
//!   また `--recipe-dir` / `$COMFYC_RECIPE_DIR` (既定 `./recipes`) 配下の
//!   recipe ツリー (階層フォルダ＋説明＋presets) からも recipe を選んで
//!   生成できる (design/13 §7)。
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
//! → `./docs/fixtures/object_info.json`。起動後に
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
    /// 省略時は `$COMFYC_WEB_DATA_DIR`、無ければユーザー directory 配下の
    /// `data/`。旧レイアウト `./.comfyc-web/generate-store.json` が残っていれば
    /// そちらを優先して移行漏れ (履歴の消失) を防ぐ。
    #[arg(long = "data-dir")]
    data_dir: Option<PathBuf>,
    /// ComfyChanpuru のユーザー directory (設定ファイル・基本 project・
    /// 既定 recipe 置き場などの基点)。省略時は `$COMFYC_USER_DIR`、
    /// 無ければ OS 標準のユーザー領域 (Windows: `%APPDATA%\ComfyChanpuru`、
    /// macOS: `~/Library/Application Support/ComfyChanpuru`、
    /// Linux: `$XDG_CONFIG_HOME/ComfyChanpuru` か `~/.config/ComfyChanpuru`)。
    #[arg(long = "user-dir")]
    user_dir: Option<PathBuf>,
    /// 複数ファイルプロジェクトのディレクトリ。Editor のバッファを
    /// このディレクトリのエントリとして依存モジュールを解決する。
    /// 省略時は `$COMFYC_PROJECT_DIR` → ユーザー directory の `config.json`
    /// の `projectDir` → ユーザー directory 配下の `projects/`。
    /// 起動後に `POST /api/project` でも変更可 (config.json へ保存される)。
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
    /// ComfyUI へ API を投げるときのバックエンド専用 URL。
    /// 省略時は `$COMFYUI_INTERNAL_URL`、無ければレガシーの
    /// `$COMFYC_COMFY_SERVER`、それも無ければ `http://127.0.0.1:8188`。
    /// 外部 API (`/api/ext/v1/*`, design/11) の固定上流でもあり、
    /// リクエスト側の server 指定はこの値か `--allow-server` 一致時のみ受理する。
    #[arg(long = "comfy-server")]
    comfy_server: Option<String>,
    /// ブラウザに露出する ComfyUI の URL (Web UI の入力欄・"Open ComfyUI" リンク用)。
    /// 省略時は `$COMFYUI_PUBLIC_URL`、無ければ `http://localhost:8188`。
    /// バックエンドはこの値を ComfyUI への API 呼び出しには使わない。
    #[arg(long = "comfy-public-url")]
    comfy_public_url: Option<String>,
    /// 外部 API でリクエスト側から指定を許可する ComfyUI サーバ (完全一致、複数指定可)。
    /// 省略時は `$COMFYC_ALLOW_SERVER` (OS 区切り)。
    #[arg(long = "allow-server")]
    allow_server: Vec<String>,
    /// 外部 API の Bearer トークン。省略時は `$COMFYC_API_TOKEN`。
    /// 非 loopback bind では未設定なら起動を失敗させる (`--allow-unauthenticated-remote` 例外)。
    #[arg(long = "api-token")]
    api_token: Option<String>,
    /// ローテーション猶予用の前トークン (`$COMFYC_API_TOKEN_PREVIOUS`)。
    #[arg(long = "previous-api-token")]
    previous_api_token: Option<String>,
    /// 非 loopback bind でもトークンなし起動を明示許可する (危険)。
    #[arg(long = "allow-unauthenticated-remote")]
    allow_unauthenticated_remote: bool,
    /// 外部 API の Host 検証で許可するホスト名 (複数指定可)。省略時は bind から導出。
    #[arg(long = "allowed-host")]
    allowed_host: Vec<String>,
    /// 外部 API でインライン `.chanpuru` ソース指定を許可する (危険)。
    #[arg(long = "allow-inline-source")]
    allow_inline_source: bool,
    /// 外部 API の生成を generate UI の履歴にも記録する (既定は記録しない)。
    #[arg(long = "record-history")]
    record_history: bool,
    /// ComfyUI の temp ディレクトリ (同一FS運用時の ephemeral ファイル後片付け用)。
    /// 省略時は `$COMFYC_COMFY_TEMP_DIR`。未設定時は次回 ComfyUI 起動時の消去に委ねる。
    #[arg(long = "comfy-temp-dir")]
    comfy_temp_dir: Option<PathBuf>,
    /// 外部 API の同時実行数 (既定 2、超過はキューに入りさらに超過で 429)。
    #[arg(long = "max-concurrent", default_value_t = 2)]
    max_concurrent: usize,
    /// 外部 API のキュー長 (既定 8)。
    #[arg(long = "max-queue", default_value_t = 8)]
    max_queue: usize,
    /// 外部 API の入力バイト上限 (既定 32MiB)。
    #[arg(long = "max-input-bytes", default_value_t = 32 * 1024 * 1024)]
    max_input_bytes: usize,
    /// 外部 API の出力1ファイル上限 (既定 64MiB)。
    #[arg(long = "max-output-bytes", default_value_t = 64 * 1024 * 1024)]
    max_output_bytes: usize,
    /// ComfyUI への全リクエストへ付加するカスタムヘッダ (複数指定可、`名前: 値` 形式)。
    /// 省略時は `$COMFYC_COMFY_HEADER` (`;` 区切り)。Web アプリの Settings で保存した
    /// 設定 (config.json の `comfyHeaders`) があればそちらが優先される。
    #[arg(long = "comfy-header")]
    comfy_header: Vec<String>,
    /// 入力アセット (よく使う画像等) の置き場ディレクトリ。
    /// 省略時は `$COMFYC_INPUTS_DIR` → config.json の `inputsDir` →
    /// ユーザー directory 配下の `inputs/`。Settings からも変更できる。
    #[arg(long = "inputs-dir")]
    inputs_dir: Option<PathBuf>,
    /// run 結果をローカルへ保存 (`POST /api/outputs/save`) する置き場。
    /// 省略時は `$COMFYC_OUTPUTS_DIR` → config.json の `outputsDir` →
    /// ユーザー directory 配下の `outputs/`。Settings からも変更できる。
    #[arg(long = "outputs-dir")]
    outputs_dir: Option<PathBuf>,
    /// ユーザー library モジュール (.chanpuru) の既定探索ディレクトリ。
    /// 省略時は `$COMFYC_LIB_DIR` → config.json の `libDir` →
    /// ユーザー directory 配下の `lib/`。`--lib-path` とは別に常時探索される。
    #[arg(long = "lib-dir")]
    lib_dir: Option<PathBuf>,
    /// 実験的: アクセスポリシーで許可されたディレクトリ/アドレス以外の
    /// ファイル操作・接続を拒否する (`$COMFYC_RESTRICT_FS=1` でも有効)。
    /// 許可範囲は固定ディレクトリ一式 + 設定済み ComfyUI サーバになる。
    #[arg(long = "restrict-fs")]
    restrict_fs: bool,
    /// 実験的 (Windows、要 `mxc` feature ビルド): Microsoft Execution
    /// Containers (MXC) でプロセス自身を包み直して起動する
    /// (`$COMFYC_MXC=1` でも有効)。ホストが非対応の場合は起動しない。
    #[arg(long = "mxc")]
    mxc: bool,
    /// MXC が使えない場合に警告のみ出して制限なしで起動する (危険)。
    /// 既定は fail-closed (起動せず終了コード 2)。
    #[arg(long = "mxc-fallback")]
    mxc_fallback: bool,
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
    /// 固定ディレクトリ一式 (実行時に Settings から変更可能、config.json へ永続化)。
    /// `user_dir` は `dirs.user_dir` から取る。
    dirs: Arc<Mutex<comfyc_dirs::Dirs>>,
    /// recipe 探索ルートが起動時引数/環境変数で明示されていたか
    /// (Settings での recipesDir 変更時に再計算するかどうかの判定用)。
    recipe_dirs_explicit: bool,
    /// 実験的アクセス制限 (`--restrict-fs`) が有効か。
    restrict_fs: bool,
    /// /api/compile の成功応答キャッシュ (キー = ソース+依存ファイル+スキーマの指紋)。
    /// 未変更の再ビルドを即応答するためのもので、最大件数を超えたら全消しする。
    compile_cache: Arc<Mutex<HashMap<String, Value>>>,
    /// 外部 API (design/11) の設定。
    ext: Arc<ext_api::ExtConfig>,
    /// 外部 API の実行中ジョブ数 (セマフォ)。
    ext_inflight: Arc<std::sync::atomic::AtomicUsize>,
    /// Idempotency-Key → (本文ハッシュ, job_id)。
    ext_idem: Arc<Mutex<HashMap<String, (String, String)>>>,
    /// 外部ジョブの付随情報 (recipe / server / temp サブフォルダ等)。
    ext_jobs: Arc<Mutex<HashMap<String, ext_api::ExtJobMeta>>>,
    /// ephemeral upload のレジストリ (uploadId → 配置先)。
    ext_uploads: Arc<Mutex<HashMap<String, ext_api::UploadReg>>>,
    /// ComfyUI への全リクエストへ付加するカスタムヘッダ (認証等、Settings で設定)。
    comfy_headers: Arc<Mutex<Vec<(String, String)>>>,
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
    /// 掃除 (prune) 用の作成・終了時刻 (unix 秒)。
    created_at: u64,
    finished_at: Option<u64>,
    /// 投入から完了 (または失敗) までの処理時間 (ミリ秒、issue #10)。
    duration_ms: Option<u64>,
    /// 実行中キャンセルが要求されたか (issue #64)。スレッドは完了時にこれを見て
    /// `cancelled` ステータスへ落とす。
    cancel_requested: bool,
}

/// editor から generate へ渡す `.chanpuru` ソース (リダイレクト直後に1回だけ取得できる)。
#[derive(Clone)]
struct Handoff {
    source: String,
    graph: Option<String>,
    server: String,
    project_dir: Option<String>,
    created_at: u64,
}

fn main() {
    let args = Args::parse();
    // 旧レイアウト `./.comfyc-web/generate-store.json` が残っていれば
    // data dir の既定として優先する (移行時に履歴を失わない)。
    let legacy_data_dir = {
        let legacy = PathBuf::from(".comfyc-web");
        legacy
            .join("generate-store.json")
            .is_file()
            .then_some(legacy)
    };
    let mut dirs = comfyc_dirs::Dirs::resolve(&comfyc_dirs::DirOverrides {
        user_dir: args.user_dir.clone(),
        data_dir: args.data_dir.clone(),
        projects_dir: args.project_dir.clone(),
        lib_dir: args.lib_dir.clone(),
        recipes_dir: None,
        inputs_dir: args.inputs_dir.clone(),
        outputs_dir: args.outputs_dir.clone(),
        data_dir_legacy: legacy_data_dir,
    });
    let (recipe_dirs, recipe_dirs_explicit) = resolve_recipe_dirs(&args, &dirs);
    dirs.recipe_dirs = recipe_dirs;
    let user_dir = dirs.user_dir.clone();
    // MXC レイヤー (実験的): 指定時はプロセス自身を包み直して再起動する。
    // 包み直しに成功すると子プロセスの終了までここは戻らない。
    maybe_mxc_wrap(&args, &dirs);
    dirs.ensure_all();
    let (schema, schema_path) = load_initial_schema(args.schema.as_deref(), user_dir.as_deref());
    let store_path = dirs.data_dir.join("generate-store.json");
    let store = store::load_store(&store_path);
    let project_dir = resolve_project_dir(args.project_dir.clone(), user_dir.as_deref(), &dirs);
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
    // 固定 library ディレクトリ (`lib/`) は常時探索する (明示指定が優先)。
    if !lib_paths.contains(&dirs.lib_dir) {
        lib_paths.push(dirs.lib_dir.clone());
    }
    let restrict_fs = args.restrict_fs || env_flag("COMFYC_RESTRICT_FS");
    let initial_headers = initial_comfy_headers(&args, user_dir.as_deref());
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
        dirs: Arc::new(Mutex::new(dirs)),
        recipe_dirs_explicit,
        restrict_fs,
        compile_cache: Arc::new(Mutex::new(HashMap::new())),
        ext: Arc::new(ext_api::ExtConfig::from_args(&args)),
        ext_inflight: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        ext_idem: Arc::new(Mutex::new(HashMap::new())),
        ext_jobs: Arc::new(Mutex::new(HashMap::new())),
        ext_uploads: Arc::new(Mutex::new(HashMap::new())),
        comfy_headers: Arc::new(Mutex::new(initial_headers)),
    });
    // 非 loopback bind では外部 API のトークン必須 (fail-closed, design/11 §12.1)。
    if !ext_api::is_loopback_host(&args.host)
        && state.ext.token.is_none()
        && !args.allow_unauthenticated_remote
    {
        eprintln!(
            "refusing to start: --host {} is not loopback but no API token is configured \
             (set COMFYC_API_TOKEN / --api-token, or pass --allow-unauthenticated-remote)",
            args.host
        );
        std::process::exit(2);
    }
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
            let dirs = state.dirs.lock().unwrap();
            if let Some(dir) = &dirs.user_dir {
                let _ = writeln!(out, "  user dir: {}", dir.display());
            }
            let _ = writeln!(out, "  data dir: {}", dirs.data_dir.display());
            let _ = writeln!(out, "  inputs dir: {}", dirs.inputs_dir.display());
            let _ = writeln!(out, "  outputs dir: {}", dirs.outputs_dir.display());
            let _ = writeln!(out, "  lib dir: {}", dirs.lib_dir.display());
            if state.restrict_fs {
                let _ = writeln!(out, "  access policy: restricted (--restrict-fs)");
            }
            if std::env::var("COMFYC_MXC_ACTIVE").is_ok_and(|v| v == "1") {
                let _ = writeln!(out, "  mxc: active (Microsoft Execution Containers)");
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
            let dirs = state.dirs.lock().unwrap();
            let joined: Vec<String> = dirs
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
                "  generate store: {} ({} presets, {} history entries)",
                state.store_path.display(),
                store.presets.len(),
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
    user_dir: Option<&std::path::Path>,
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
    // 同期済み object_info はユーザー directory に保存される (次回起動で読む)。
    if let Some(dir) = user_dir {
        candidates.push(dir.join("object_info.json"));
    }
    candidates.push(PathBuf::from("comfyui.object_info.json"));
    candidates.push(PathBuf::from("docs/fixtures/object_info.json"));
    // exe の2階層上 (crates/comfyc-web → リポジトリルート) も見る
    if let Ok(exe) = std::env::current_exe() {
        if let Some(root) = exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
        {
            candidates.push(root.join("docs/fixtures/object_info.json"));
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

// ---------------------------------------------------------------------------
// ユーザー directory (OS 標準の per-user 領域) と既定パスの解決
// ---------------------------------------------------------------------------
//
// 実体は `comfyc-dirs` クレートに移した (CLI と共有するため)。
// レイアウトは同クレートのドキュメント/comments と
// docs/en/human/deployment.md を参照。
// 解決優先順位は各ディレクトリ共通で 引数 > 環境変数 > config.json > 既定。

#[allow(dead_code)]
fn resolve_user_dir(arg: Option<&std::path::Path>, env_override: Option<&str>) -> Option<PathBuf> {
    comfyc_dirs::resolve_user_dir(arg, env_override)
}

#[allow(dead_code)]
fn comfy_user_dir(arg: Option<&std::path::Path>) -> Option<PathBuf> {
    let env = std::env::var("COMFYC_USER_DIR").ok();
    resolve_user_dir(arg, env.as_deref())
}

/// ブール環境変数 (`1` / `true` / `yes`、大小無視) か。
pub(crate) fn env_flag(name: &str) -> bool {
    match std::env::var(name) {
        Ok(v) => matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"),
        Err(_) => false,
    }
}

/// 現在の固定ディレクトリ一式の複写。
pub(crate) fn dirs_snapshot(state: &State) -> comfyc_dirs::Dirs {
    state.dirs.lock().unwrap().clone()
}

/// 現在のユーザー directory (あれば)。
pub(crate) fn user_dir_snapshot(state: &State) -> Option<PathBuf> {
    state.dirs.lock().unwrap().user_dir.clone()
}

/// 現在のアクセスポリシー (固定ディレクトリ + 実行時プロジェクト設定 + 許可サーバ)。
pub(crate) fn current_policy(state: &State) -> comfyc_dirs::AccessPolicy {
    let dirs = dirs_snapshot(state);
    let settings = state.project.lock().unwrap();
    let mut extra_read = settings.lib_paths.clone();
    if let Some(d) = &settings.dir {
        extra_read.push(d.clone());
    }
    drop(settings);
    let mut servers = vec![state.ext.server.clone(), state.ext.public_server.clone()];
    servers.extend(state.ext.allow_servers.iter().cloned());
    comfyc_dirs::AccessPolicy::from_dirs(&dirs, &extra_read, &[], &servers)
}

/// 制限モード時のみサーバ接続を許可リストで検査する (無効時は常時 Ok)。
pub(crate) fn check_server_allowed(state: &State, server: &str) -> Result<(), String> {
    if !state.restrict_fs {
        return Ok(());
    }
    current_policy(state).check_server(server)
}

/// 制限モード時のみ読み取りを許可リストで検査する。
pub(crate) fn check_read_allowed(state: &State, path: &std::path::Path) -> Result<(), String> {
    if !state.restrict_fs {
        return Ok(());
    }
    current_policy(state).check_read(path)
}

/// 制限モード時のみ書き込みを許可リストで検査する。
pub(crate) fn check_write_allowed(state: &State, path: &std::path::Path) -> Result<(), String> {
    if !state.restrict_fs {
        return Ok(());
    }
    current_policy(state).check_write(path)
}

/// MXC レイヤー (実験的): `--mxc` / `$COMFYC_MXC=1` のときにプロセス自身を
/// Microsoft Execution Containers (MXC) で包み直して再起動する。
/// 包み直しに成功するとこの関数は戻らない (子の終了コードで終了する)。
/// 使えない場合は fail-closed で終了コード 2 (明示フォールバック時のみ続行)。
fn maybe_mxc_wrap(args: &Args, dirs: &comfyc_dirs::Dirs) {
    let requested = args.mxc || env_flag("COMFYC_MXC");
    if !requested {
        return;
    }
    let fallback = args.mxc_fallback || env_flag("COMFYC_MXC_FALLBACK");
    #[cfg(feature = "mxc")]
    {
        let mut servers: Vec<String> = Vec::new();
        if let Some(s) = &args.comfy_server {
            servers.push(s.clone());
        } else if let Some(s) = ext_api::env_nonempty("COMFYUI_INTERNAL_URL") {
            servers.push(s);
        } else if let Some(s) = ext_api::env_nonempty("COMFYC_COMFY_SERVER") {
            servers.push(s);
        }
        if let Some(s) = &args.comfy_public_url {
            servers.push(s.clone());
        } else if let Some(s) = ext_api::env_nonempty("COMFYUI_PUBLIC_URL") {
            servers.push(s);
        }
        servers.extend(args.allow_server.iter().cloned());
        if let Some(env_allow) = ext_api::env_nonempty("COMFYC_ALLOW_SERVER") {
            // URLs, not paths: split on ';' / ',' (see ExtConfig::from_args).
            for part in env_allow.split([';', ',']) {
                let part = part.trim();
                if !part.is_empty() {
                    servers.push(part.to_owned());
                }
            }
        }
        let mut extra_read: Vec<PathBuf> = Vec::new();
        if let Some(schema) = &args.schema {
            if let Some(parent) = schema.parent() {
                extra_read.push(parent.to_path_buf());
            }
        }
        let policy = comfyc_dirs::AccessPolicy::from_dirs(dirs, &extra_read, &[], &servers);
        let mut argv: Vec<String> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            argv.push(exe.to_string_lossy().into_owned());
        }
        argv.extend(std::env::args().skip(1));
        match comfyc_dirs::mxc::wrap_self_with_mxc(&policy, &argv) {
            Ok(()) => {}
            Err(e) => {
                if fallback {
                    eprintln!("warning: --mxc requested but MXC is unavailable ({e}); continuing WITHOUT the MXC layer");
                } else {
                    eprintln!("refusing to start: --mxc requested but MXC is unavailable: {e}");
                    eprintln!("hint: MXC needs a supported Windows 11 build; to run unrestricted pass --mxc-fallback");
                    std::process::exit(2);
                }
            }
        }
    }
    #[cfg(not(feature = "mxc"))]
    {
        let _ = dirs;
        if fallback {
            eprintln!("warning: --mxc requested but this build has no `mxc` feature; continuing WITHOUT the MXC layer");
        } else {
            eprintln!("refusing to start: --mxc requested but this build was compiled without the `mxc` feature (rebuild with `--features mxc`)");
            std::process::exit(2);
        }
    }
}

/// ユーザー (設定) directory を用意する (失敗は無視)。
/// 本体は `Dirs::ensure_all` を使うが、テスト用の薄い互換ラッパとして残す。
/// データ類のレイアウトは設定ディレクトリ配下に広げない (issue #56)。
#[allow(dead_code)]
fn ensure_user_dirs(user_dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(user_dir);
}

fn user_config_path(user_dir: &std::path::Path) -> PathBuf {
    user_dir.join("config.json")
}

/// ユーザー directory の config.json を読む (無ければ空オブジェクト)。
fn read_user_config(user_dir: &std::path::Path) -> Value {
    match std::fs::read_to_string(user_config_path(user_dir)) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(|v| v.is_object())
            .unwrap_or_else(|| json!({})),
        Err(_) => json!({}),
    }
}

/// config.json の `projectDir` (存在するディレクトリだけ採用)。
fn config_project_dir(user_dir: &std::path::Path) -> Option<PathBuf> {
    let cfg = read_user_config(user_dir);
    let s = cfg.get("projectDir")?.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    let p = PathBuf::from(s);
    if p.is_dir() {
        Some(p)
    } else {
        None
    }
}

/// projectDir の設定を config.json へ保存する (best effort。他のキーは保持)。
/// `None` のときはキーを消す。
fn store_config_project_dir(user_dir: &std::path::Path, dir: Option<&std::path::Path>) {
    let _ = std::fs::create_dir_all(user_dir);
    let mut cfg = read_user_config(user_dir);
    match dir {
        Some(p) => {
            cfg["projectDir"] = json!(p.display().to_string());
        }
        None => {
            if let Some(obj) = cfg.as_object_mut() {
                obj.remove("projectDir");
            }
        }
    }
    if let Ok(text) = serde_json::to_string_pretty(&cfg) {
        let _ = std::fs::write(user_config_path(user_dir), text + "\n");
    }
}

/// ComfyUI へ付加するカスタムヘッダの検証 (Settings 保存時と起動時で共用)。
/// 衝突を起こす標準ヘッダ (`Host` / `Content-Type` 等) の上書きは拒否する。
pub(crate) const BLOCKED_UPSTREAM_HEADERS: [&str; 5] = [
    "host",
    "content-length",
    "content-type",
    "connection",
    "transfer-encoding",
];

pub(crate) fn validate_comfy_headers(
    raw: &[(String, String)],
) -> Result<Vec<(String, String)>, String> {
    if raw.len() > 20 {
        return Err("too many custom headers (max 20)".to_owned());
    }
    let mut out = Vec::new();
    for (name, value) in raw {
        let name = name.trim();
        let valid_name = !name.is_empty()
            && name.len() <= 128
            && name.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(
                        c,
                        '!' | '#'
                            | '$'
                            | '%'
                            | '&'
                            | '\''
                            | '*'
                            | '+'
                            | '-'
                            | '.'
                            | '^'
                            | '_'
                            | '`'
                            | '|'
                            | '~'
                    )
            });
        if !valid_name {
            return Err(format!("invalid header name: `{name}`"));
        }
        if BLOCKED_UPSTREAM_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
            return Err(format!("header `{name}` cannot be overridden"));
        }
        if value.contains(['\r', '\n']) {
            return Err(format!("header `{name}` value contains CR/LF"));
        }
        if value.len() > 4096 {
            return Err(format!("header `{name}` value too long"));
        }
        out.push((name.to_owned(), value.trim().to_owned()));
    }
    Ok(out)
}

/// `名前: 値` (または `名前=値`) 形式の1エントリを分解する。
pub(crate) fn parse_comfy_header_entry(entry: &str) -> Option<(String, String)> {
    let entry = entry.trim();
    if entry.is_empty() || entry.starts_with('#') {
        return None;
    }
    let (name, value) = entry.split_once(':').or_else(|| entry.split_once('='))?;
    Some((name.trim().to_owned(), value.trim().to_owned()))
}

fn comfy_headers_from_config_value(v: &Value) -> Option<Vec<(String, String)>> {
    let arr = v.as_array()?;
    let mut raw: Vec<(String, String)> = Vec::new();
    for item in arr {
        if let Some(name) = item.get("name").and_then(Value::as_str) {
            let value = item.get("value").and_then(Value::as_str).unwrap_or("");
            raw.push((name.to_owned(), value.to_owned()));
        } else if let Some(s) = item.as_str() {
            if let Some(pair) = parse_comfy_header_entry(s) {
                raw.push(pair);
            }
        }
    }
    validate_comfy_headers(&raw).ok()
}

/// config.json の `comfyHeaders` を読む (キーがあれば Some)。
fn load_comfy_headers(user_dir: &std::path::Path) -> Option<Vec<(String, String)>> {
    let cfg = read_user_config(user_dir);
    cfg.get("comfyHeaders")
        .and_then(comfy_headers_from_config_value)
}

/// 起動時のカスタムヘッダ決定: config.json の保存値 > `--comfy-header` / 環境変数。
fn initial_comfy_headers(args: &Args, user_dir: Option<&std::path::Path>) -> Vec<(String, String)> {
    if let Some(dir) = user_dir {
        if let Some(headers) = load_comfy_headers(dir) {
            return headers;
        }
    }
    let mut entries: Vec<String> = args.comfy_header.clone();
    if let Some(env) = ext_api::env_nonempty("COMFYC_COMFY_HEADER") {
        entries.extend(env.split(';').map(|s| s.to_owned()));
    }
    let raw: Vec<(String, String)> = entries
        .iter()
        .filter_map(|e| parse_comfy_header_entry(e))
        .collect();
    match validate_comfy_headers(&raw) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("warning: ignoring invalid --comfy-header configuration: {e}");
            Vec::new()
        }
    }
}

/// カスタムヘッダを config.json へ保存する (best effort。他のキーは保持)。
pub(crate) fn store_comfy_headers(user_dir: &std::path::Path, headers: &[(String, String)]) {
    let _ = std::fs::create_dir_all(user_dir);
    let mut cfg = read_user_config(user_dir);
    if headers.is_empty() {
        if let Some(obj) = cfg.as_object_mut() {
            obj.remove("comfyHeaders");
        }
    } else {
        cfg["comfyHeaders"] = json!(headers
            .iter()
            .map(|(name, value)| json!({"name": name, "value": value}))
            .collect::<Vec<_>>());
    }
    if let Ok(text) = serde_json::to_string_pretty(&cfg) {
        let _ = std::fs::write(user_config_path(user_dir), text + "\n");
    }
}

/// 現在設定されている ComfyUI 向けカスタムヘッダの複写。
pub(crate) fn comfy_headers_snapshot(state: &State) -> Vec<(String, String)> {
    state.comfy_headers.lock().unwrap().clone()
}

/// Web UI が送る `server` はブラウザ用の PUBLIC URL なので、バックエンドから
/// ComfyUI への実際の API 呼び出しは常に INTERNAL URL へ向ける。
/// `--allow-server` 等で明示的に許可された別サーバ (外部 API) はそのまま使う。
pub(crate) fn comfy_upstream(state: &State, server: &str) -> String {
    let server = server.trim_end_matches('/');
    if server == state.ext.public_server || server == state.ext.server {
        state.ext.server.clone()
    } else {
        server.to_owned()
    }
}

/// 設定済みヘッダ付きの ComfyUI クライアントを作る。
pub(crate) fn comfy_client(state: &State, server: String) -> comfyc_client::Client {
    comfyc_client::Client::new_with_headers(
        comfy_upstream(state, &server),
        comfy_headers_snapshot(state),
    )
}

/// ureq リクエストへ設定済みヘッダを付加する (Client を使わない直接呼び出し用)。
pub(crate) fn apply_upstream_headers(
    mut req: ureq::Request,
    headers: &[(String, String)],
) -> ureq::Request {
    for (name, value) in headers {
        req = req.set(name, value);
    }
    req
}

/// 基本プロジェクト directory の決定: 引数 > 環境変数 > config.json >
/// 固定 projects ディレクトリ (存在しない場所を指す config 値は無効化し、
/// ユーザー directory の `projects/` へ落とす。ユーザー directory が
/// 無ければ None)。
fn resolve_project_dir(
    arg: Option<PathBuf>,
    user_dir: Option<&std::path::Path>,
    dirs: &comfyc_dirs::Dirs,
) -> Option<PathBuf> {
    if let Some(p) = arg {
        return Some(p);
    }
    if let Ok(env) = std::env::var("COMFYC_PROJECT_DIR") {
        if !env.trim().is_empty() {
            return Some(PathBuf::from(env));
        }
    }
    if let Some(dir) = user_dir {
        if let Some(p) = config_project_dir(dir) {
            return Some(p);
        }
        // config の projectDir が存在しないディレクトリを指していた場合は
        // 旧来どおり `projects/` 既定へ戻す。
        let from_config = dirs
            .sources
            .get("projectsDir")
            .is_some_and(|s| *s == comfyc_dirs::DirSource::Config);
        if from_config && !dirs.projects_dir.is_dir() {
            // 既定レイアウトへ戻す (Linux ではデータ側の projects/)。
            return Some(dirs.projects_dir.clone());
        }
        return Some(dirs.projects_dir.clone());
    }
    None
}

/// Recipe 探索ルートの決定: `--recipe-dir` (繰り返し可) + `$COMFYC_RECIPE_DIR`
/// (PATH 区切り)。どちらも無ければ、固定 recipes ディレクトリ
/// (ユーザーの recipe・widget) と `./recipes` (リポジトリ同梱の recipe・
/// widget plugin) の両方を見る。同じ id は先勝ちなのでユーザー側が優先される。
/// 第2戻り値は「明示指定があったか」(Settings での再計算判定用)。
fn resolve_recipe_dirs(args: &Args, dirs: &comfyc_dirs::Dirs) -> (Vec<PathBuf>, bool) {
    let mut roots = args.recipe_dir.clone();
    if let Ok(env) = std::env::var("COMFYC_RECIPE_DIR") {
        if !env.trim().is_empty() {
            for p in std::env::split_paths(&env) {
                if !roots.contains(&p) {
                    roots.push(p);
                }
            }
        }
    }
    if !roots.is_empty() {
        return (roots, true);
    }
    let mut roots = vec![dirs.recipes_dir.clone()];
    let bundled = PathBuf::from("recipes");
    if bundled.is_dir() {
        roots.push(bundled);
    }
    if roots.is_empty() {
        roots.push(PathBuf::from("recipes"));
    }
    (roots, false)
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
mod dirs_api;
mod editor_api;
mod ext_api;
mod generate_api;
mod http;
mod jobs;
mod recipes;
mod store;

use http::{percent_decode, request_header, respond_json, respond_text};

// ---------------------------------------------------------------------------
// ルーティング
// ---------------------------------------------------------------------------

/// エディタ/generate API 向けのブラウザ経由攻撃対策 (B1)。
///
/// エディタ API 自体には認証が無い (ローカルツール前提) ため、
/// - Host ヘッダが loopback / `--allowed-host` のいずれでもなければ拒否
///   (DNS リバインディング対策)
/// - 非 GET で Origin がありリクエスト Host と一致しなければ拒否
///   (クロスオリジン POST / CSRF 対策。Origin 無しは非ブラウザに許容)
///   を課す。`/api/ext/v1/*` は ext 側の `authorize` が処理するため対象外。
///   本物の認証が必要な配置 (非 loopback 公開) ではリバースプロキシ等で
///   認証すること。トークンは ext API の保護でありエディタ API を守らない。
fn editor_request_guard(request: &Request, state: &State, path: &str) -> Option<String> {
    if path.starts_with("/api/ext/") || path == "/healthz" {
        return None;
    }
    let host_hdr = request_header(request, "Host");
    // Host 無しは拒否する (fail-closed)。ブラウザは常に Host を送るため
    // 通常の UI 利用には影響しない。
    let Some(host) = &host_hdr else {
        return Some("missing Host header".to_owned());
    };
    {
        let h = ext_api::host_part(host).to_ascii_lowercase();
        let allowed = ext_api::is_loopback_host(&h)
            || state
                .ext
                .allowed_hosts
                .iter()
                .any(|a| a.to_ascii_lowercase() == h);
        if !allowed {
            return Some(format!(
                "Host not allowed: {host} (pass --allowed-host <host> to permit this hostname)"
            ));
        }
    }
    let method = request.method().clone();
    if method != Method::Get {
        if let Some(origin) = request_header(request, "Origin") {
            // ポートまで含めた authority の完全一致を要求する
            // (ホスト名だけの比較では別ポートのローカルページを許してしまう)。
            let oauth = origin
                .split_once("://")
                .map(|(_, rest)| rest.split('/').next().unwrap_or("").to_ascii_lowercase())
                .unwrap_or_default();
            let rauth = host_hdr
                .as_deref()
                .map(|h| h.trim().to_ascii_lowercase())
                .unwrap_or_default();
            if oauth.is_empty() || oauth != rauth {
                return Some("cross-origin request denied".to_owned());
            }
        }
    }
    None
}

fn handle(request: Request, state: &State) {
    let method = request.method().clone();
    let url = request.url().to_owned();
    let (path, query) = match url.split_once('?') {
        Some((p, q)) => (p.to_owned(), q.to_owned()),
        None => (url.clone(), String::new()),
    };
    if let Some(err) = editor_request_guard(&request, state, &path) {
        use serde_json::json;
        respond_json(request, 403, json!({"error": err}));
        return;
    }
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
        (Method::Post, "/api/generate/run") => generate_api::handle_generate_run(request, state),
        (Method::Post, "/api/check") => compile::handle_check(request, state),
        (Method::Post, "/api/compile") => compile::handle_compile(request, state),
        (Method::Post, "/api/format") => compile::handle_format(request),
        (Method::Post, "/api/run") => jobs::handle_run(request, state),
        (Method::Post, "/api/submit") => jobs::handle_submit(request, state),
        (Method::Post, "/api/completion") => editor_api::handle_completion(request, state),
        (Method::Post, "/api/hover") => editor_api::handle_hover(request, state),
        (Method::Post, "/api/definition") => editor_api::handle_definition(request, state),
        (Method::Post, "/api/generate/upload-image") => {
            generate_api::handle_upload_image(request, &query, state)
        }
        (Method::Post, "/api/generate/use-as-input") => {
            generate_api::handle_use_as_input(request, state)
        }
        (Method::Get, "/api/generate/combo-options") => {
            generate_api::handle_combo_options(request, &query, state)
        }
        (Method::Get, "/api/node") => editor_api::handle_node_detail(request, state, &query),
        (Method::Get, "/api/samples") => editor_api::handle_samples(request),
        (Method::Get, "/api/library") => editor_api::handle_library(request, state),
        (Method::Get, "/api/view") => jobs::handle_view(request, state, &query),
        (Method::Post, "/api/nodes/sync") => editor_api::handle_nodes_sync(request, state),
        (Method::Post, "/api/schema") => editor_api::handle_schema_upload(request, state),
        (Method::Get, "/api/schema") => editor_api::handle_schema_info(request, state),
        (Method::Get, "/api/backend") => editor_api::handle_backend_status(request, &query, state),
        (Method::Get, "/api/comfy-url") => editor_api::handle_comfy_url(request, state),
        (Method::Get, "/api/comfy-headers") => editor_api::handle_comfy_headers_get(request, state),
        (Method::Post, "/api/comfy-headers") => {
            editor_api::handle_comfy_headers_post(request, state)
        }
        (Method::Get, "/api/project") => compile::handle_get_project(request, state),
        (Method::Post, "/api/project") => compile::handle_set_project(request, state),
        (Method::Get, "/api/dirs") => dirs_api::handle_get_dirs(request, state),
        (Method::Post, "/api/dirs") => dirs_api::handle_post_dirs(request, state),
        (Method::Get, "/api/open-directory") => {
            dirs_api::handle_open_directory(request, &query, state)
        }
        (Method::Get, "/api/generate/input-assets") => {
            dirs_api::handle_input_assets(request, state)
        }
        (Method::Post, "/api/generate/upload-asset") => {
            dirs_api::handle_upload_asset(request, state)
        }
        (Method::Post, "/api/outputs/save") => dirs_api::handle_save_output(request, state),
        (Method::Get, "/api/generate/recipes") => recipes::handle_recipes_list(request, state),
        (Method::Get, "/api/generate/presets") => generate_api::handle_presets_list(request, state),
        (Method::Post, "/api/generate/presets") => generate_api::handle_preset_save(request, state),
        (Method::Get, p) if p.starts_with("/api/generate/recipes/") => {
            recipes::handle_recipe_subpath(request, state, &p["/api/generate/recipes/".len()..]);
        }
        (Method::Get, "/api/generate/widgets") => recipes::handle_widget_list(request, state),
        (Method::Get, p) if p.starts_with("/api/generate/widgets/") => {
            recipes::handle_widget_script(request, state, &p["/api/generate/widgets/".len()..]);
        }
        (Method::Get, "/api/generate/input-files") => {
            generate_api::handle_input_files(request, &query, state)
        }
        (Method::Get, "/api/generate/history") => {
            generate_api::handle_history_list(request, &query, state)
        }
        (Method::Post, "/api/generate/history/clear") => {
            generate_api::handle_history_clear(request, state)
        }
        (Method::Post, "/api/generate/handoff") => {
            generate_api::handle_handoff_save(request, state)
        }
        (Method::Get, p) if p.starts_with("/api/generate/presets/") => {
            generate_api::handle_preset_get(request, state, &p["/api/generate/presets/".len()..]);
        }
        (Method::Delete, p) if p.starts_with("/api/generate/presets/") => {
            generate_api::handle_preset_delete(
                request,
                state,
                &p["/api/generate/presets/".len()..],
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
        (Method::Get, "/api/ext/v1/health") => ext_api::handle_health(request, state),
        (Method::Get, "/api/ext/v1/recipes") => ext_api::handle_recipes(request, state),
        (Method::Post, "/api/ext/v1/uploads") => ext_api::handle_upload(request, state, &query),
        (Method::Post, "/api/ext/v1/generations") => ext_api::handle_create(request, state, &query),
        (Method::Get, p) if p.starts_with("/api/ext/v1/recipes/tree/") => {
            ext_api::handle_descriptor_tree(request, state, &p["/api/ext/v1/recipes/tree/".len()..])
        }
        (Method::Get, p) if p.starts_with("/api/ext/v1/generations/") => {
            ext_api::handle_get_generation(
                request,
                state,
                &p["/api/ext/v1/generations/".len()..],
                &query,
            )
        }
        (Method::Delete, p) if p.starts_with("/api/ext/v1/generations/") => {
            ext_api::handle_cancel(request, state, &p["/api/ext/v1/generations/".len()..])
        }
        (Method::Post, p) if p.starts_with("/api/jobs/") && p.ends_with("/cancel") => {
            jobs::handle_job_cancel(request, state, &p["/api/jobs/".len()..]);
        }
        (Method::Delete, p) if p.starts_with("/api/jobs/") && p.ends_with("/cancel") => {
            jobs::handle_job_cancel(request, state, &p["/api/jobs/".len()..]);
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
    fn user_dir_resolution_prefers_arg_then_env() {
        let arg = Some(std::path::Path::new("explicit-dir"));
        assert_eq!(
            resolve_user_dir(arg, Some("env-dir")),
            Some(PathBuf::from("explicit-dir"))
        );
        assert_eq!(
            resolve_user_dir(None, Some("env-dir")),
            Some(PathBuf::from("env-dir"))
        );
        // 空文字の環境変数は無効として OS 標準へ落ちる (戻り値自体はプラットフォーム依存)。
        let _ = resolve_user_dir(None, Some("  "));
        let _ = resolve_user_dir(None, None);
    }

    #[test]
    fn user_config_project_dir_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "comfyc-user-config-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp user dir");
        // 設定ディレクトリ自体だけを用意し、データ類のレイアウトを
        // 配下に広げない (issue #56)。
        ensure_user_dirs(&dir);
        assert!(dir.is_dir(), "user dir should exist");
        assert!(
            !dir.join("data").exists(),
            "data must not be created under config dir"
        );
        // 未設定なら None、保存すれば読み戻せる。
        assert_eq!(config_project_dir(&dir), None);
        let proj = dir.join("projects");
        std::fs::create_dir_all(&proj).expect("create projects dir");
        store_config_project_dir(&dir, Some(&proj));
        assert_eq!(config_project_dir(&dir), Some(proj.clone()));
        // 存在しないディレクトリは config にあっても採用しない。
        store_config_project_dir(&dir, Some(&dir.join("nope")));
        assert_eq!(config_project_dir(&dir), None);
        // None で消せる。
        store_config_project_dir(&dir, Some(&proj));
        store_config_project_dir(&dir, None);
        assert_eq!(config_project_dir(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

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
            created_at: 0,
            finished_at: None,
            duration_ms: Some(1234),
            cancel_requested: true,
        };
        let v = job_to_json("job-1", &job);
        assert_eq!(v["status"], "succeeded");
        assert_eq!(v["cancelRequested"], true);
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
            created_at: 0,
            finished_at: None,
            duration_ms: Some(1234),
            cancel_requested: false,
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

//! `comfyc` コマンドライン (`check` / `compile` / `extract` / `run` / `fmt` / `nodes sync`)。
//!
//! 仕様: `docs/en/agent/design/02-architecture.md` (CLI) / `04-diagnostics.md`。
//! 診断描画は codespan-reporting を使う (本プロジェクトの Span は
//! バイトオフセットであり、byte-index の codespan とそのまま噛み合うため。
//! ロードマップ記載の ariadne は char-span ベースのため見送った)。
//!
//! 終了コード: 0 = 正常 (警告のみ含む場合も 0)、1 = エラーあり、
//! 2 = 入出力・スキーマ読み込みの失敗。

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use codespan_reporting::diagnostic::{Diagnostic as CsDiagnostic, Label};
use codespan_reporting::files::SimpleFiles;
use codespan_reporting::term::termcolor::{ColorChoice, StandardStream};
use codespan_reporting::term::{self, Config};

#[derive(Parser)]
#[command(
    name = "comfyc",
    version,
    about = "ComfyChanpuru: a typed language for ComfyUI node graphs"
)]
struct Cli {
    /// 実験的 (Windows、要 `mxc` feature ビルド): Microsoft Execution
    /// Containers (MXC) でプロセス自身を包み直して実行する
    /// (`$COMFYC_MXC=1` でも有効)。ホストが非対応の場合は実行しない。
    #[arg(long = "mxc", global = true)]
    mxc: bool,
    /// MXC が使えない場合に警告のみ出して制限なしで実行する (危険)。
    #[arg(long = "mxc-fallback", global = true)]
    mxc_fallback: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 構文検査 + 型検査を行い、診断を位置表示つきで出す
    Check {
        /// 検査する `.chanpuru` ファイル
        file: PathBuf,
        /// `/object_info` JSON のパス
        /// (省略時は `$COMFYC_OBJECT_INFO` か `./comfyui.object_info.json`)
        #[arg(long = "schema")]
        schema: Option<PathBuf>,
        /// ユーザー モジュール (.chanpuru ライブラリ) の追加探索ディレクトリ
        /// (複数指定可。環境変数 `$COMFYC_LIB_PATH` も使う。仕様 §11)
        #[arg(long = "lib-path")]
        lib_path: Vec<PathBuf>,
        /// 診断の出力形式: `text` (既定) か `json`。
        /// `json` は診断を JSON (file/code/severity/message/span の一覧) で
        /// 標準出力に出す (入出力エラーは従来通り stderr のテキスト)。
        #[arg(long = "format")]
        format: Option<String>,
    },
    /// `.chanpuru` をコンパイルして prompt.json (と任意で workflow.json) を出す
    Compile {
        /// コンパイルする `.chanpuru` ファイル
        file: PathBuf,
        /// `/object_info` JSON のパス
        /// (省略時は `$COMFYC_OBJECT_INFO` か `./comfyui.object_info.json`)
        #[arg(long = "schema")]
        schema: Option<PathBuf>,
        /// 出力先ディレクトリ (省略時はソースと同じディレクトリ)
        #[arg(long = "out-dir")]
        out_dir: Option<PathBuf>,
        /// UI 形式の workflow.json も出力する
        #[arg(long = "workflow")]
        workflow: bool,
        /// 疑似 step 実行用の対応表を `<stem>.debug-map.json` に出す
        #[arg(long = "debug-map")]
        debug_map: bool,
        /// コンパイル対象の graph 名 (省略時は最初の graph 宣言)
        #[arg(long = "graph")]
        graph: Option<String>,
        /// workflow.json への `.chanpuru` ソース同梱を省略する
        /// (既定: 同梱する。prompt.json には入らない。03 §3.3)
        #[arg(long = "no-embed-source")]
        no_embed_source: bool,
        /// ユーザー モジュール (.chanpuru ライブラリ) の追加探索ディレクトリ
        /// (複数指定可。環境変数 `$COMFYC_LIB_PATH` も使う。仕様 §11)
        #[arg(long = "lib-path")]
        lib_path: Vec<PathBuf>,
    },
    /// workflow.json に同梱された `.chanpuru` ソースを取り出す
    Extract {
        /// 入力 JSON (workflow.json)
        file: PathBuf,
        /// 出力先 `.chanpuru` (省略時は同梱メタの filename、無ければ入力名から導出)
        #[arg(long = "out")]
        out: Option<PathBuf>,
        /// 出力先が存在しても上書きする
        #[arg(long = "force")]
        force: bool,
    },
    /// コンパイルしてサーバで実行し、出力画像をダウンロードする
    Run {
        /// 実行する `.chanpuru` ファイル
        file: PathBuf,
        /// ComfyUI サーバの URL (例: http://127.0.0.1:8188)
        #[arg(long = "server")]
        server: String,
        /// `/object_info` JSON のパス
        /// (省略時は `$COMFYC_OBJECT_INFO` か `./comfyui.object_info.json`)
        #[arg(long = "schema")]
        schema: Option<PathBuf>,
        /// 出力画像の保存先ディレクトリ
        /// (省略時は固定 outputs ディレクトリ:
        /// `$COMFYC_OUTPUTS_DIR` → config.json の `outputsDir` →
        /// ユーザー directory 配下の `outputs/`)
        #[arg(long = "out-dir")]
        out_dir: Option<PathBuf>,
        /// コンパイル対象の graph 名 (省略時は最初の graph 宣言)
        #[arg(long = "graph")]
        graph: Option<String>,
        /// 完了待ちタイムアウト (秒、既定 600)
        #[arg(long = "timeout")]
        timeout: Option<u64>,
        /// param 値を差し込む (`--set name=value`、複数指定可)。
        /// 値は JSON として解釈できるならその値、できなければ文字列になる。
        /// 既定値を実値で置換して再 compile する (issue #40)。
        #[arg(long = "set", value_name = "NAME=VALUE")]
        set: Vec<String>,
        /// param 値の JSON ファイル (`{"<paramName>": <value>}` 形式。
        /// preset / history と共通形式)。`--set` と併用可 (後勝ち)。
        #[arg(long = "values", value_name = "FILE")]
        values: Option<PathBuf>,
        /// ユーザー モジュール (.chanpuru ライブラリ) の追加探索ディレクトリ
        /// (複数指定可。環境変数 `$COMFYC_LIB_PATH` も使う。仕様 §11)
        #[arg(long = "lib-path")]
        lib_path: Vec<PathBuf>,
    },
    /// `.chanpuru` ファイルを整形する (その場で書き換える)
    Fmt {
        /// 整形する `.chanpuru` ファイル
        file: PathBuf,
        /// 差分がある場合に終了コード 1 を返し、ファイルを変更しない
        #[arg(long = "check")]
        check: bool,
    },
    /// 固定ディレクトリ (projects/lib/recipes/inputs/outputs 等) の解決結果を表示する。
    /// 各ディレクトリは引数 > 環境変数 (`COMFYC_*_DIR`) > config.json > OS 標準の既定で決まる。
    Dirs {
        /// 表示せずにそのディレクトリを OS のファイルマネージャで開く
        /// (種別: user/data/projects/lib/recipes/inputs/outputs)
        #[arg(long = "open")]
        open: Option<String>,
    },
    /// ノードスキーマの管理
    Nodes {
        #[command(subcommand)]
        command: NodesCommand,
    },
}

#[derive(Subcommand)]
enum NodesCommand {
    /// サーバの `/object_info` を取得してスキーマ JSON に保存する
    Sync {
        /// ComfyUI サーバの URL (例: http://127.0.0.1:8188)
        #[arg(long = "server")]
        server: String,
        /// 保存先 JSON (省略時は ./comfyui.object_info.json)
        #[arg(long = "out")]
        out: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    maybe_mxc_wrap_cli(&cli);
    match cli.command {
        Command::Dirs { open } => ExitCode::from(run_dirs(open.as_deref())),
        Command::Check {
            file,
            schema,
            lib_path,
            format,
        } => ExitCode::from(run_check(
            &file,
            schema.as_deref(),
            &lib_path,
            format.as_deref(),
        )),
        Command::Compile {
            file,
            schema,
            out_dir,
            workflow,
            debug_map,
            graph,
            no_embed_source,
            lib_path,
        } => ExitCode::from(run_compile(
            &file,
            schema.as_deref(),
            out_dir.as_deref(),
            workflow,
            debug_map,
            graph.as_deref(),
            no_embed_source,
            &lib_path,
        )),
        Command::Extract { file, out, force } => {
            ExitCode::from(run_extract(&file, out.as_deref(), force))
        }
        Command::Run {
            file,
            server,
            schema,
            out_dir,
            graph,
            timeout,
            set,
            values,
            lib_path,
        } => ExitCode::from(run_run(
            &file,
            &server,
            schema.as_deref(),
            out_dir.as_deref(),
            graph.as_deref(),
            timeout,
            &set,
            values.as_deref(),
            &lib_path,
        )),
        Command::Fmt { file, check } => ExitCode::from(run_fmt(&file, check)),
        Command::Nodes { command } => ExitCode::from(match command {
            NodesCommand::Sync { server, out } => run_nodes_sync(&server, out.as_deref()),
        }),
    }
}

/// `--lib-path` 引数と環境変数 `$COMFYC_LIB_PATH` をまとめた探索ルート。
/// 末尾に固定 library ディレクトリ (`lib/`) を常時追加する
/// (引数 > 環境変数 > config.json > 既定で解決。明示指定が優先される)。
fn effective_lib_paths(args: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = args.to_vec();
    if let Ok(env) = std::env::var("COMFYC_LIB_PATH") {
        if !env.trim().is_empty() {
            for p in std::env::split_paths(&env) {
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    let dirs = comfyc_dirs::Dirs::resolve(&comfyc_dirs::DirOverrides::default());
    if !out.contains(&dirs.lib_dir) {
        out.push(dirs.lib_dir);
    }
    out
}

/// `comfyc dirs` — 固定ディレクトリの解決結果を表示する (任意で開く)。
fn run_dirs(open: Option<&str>) -> u8 {
    let dirs = comfyc_dirs::Dirs::resolve(&comfyc_dirs::DirOverrides::default());
    if let Some(kind) = open {
        let Some(path) = dirs.kind_path(kind) else {
            eprintln!(
                "error: unknown directory kind `{kind}` (expected one of {})",
                comfyc_dirs::DIR_KINDS.join(", ")
            );
            return 2;
        };
        return match comfyc_dirs::open_directory(&path) {
            Ok(()) => {
                println!("{}", path.display());
                0
            }
            Err(e) => {
                eprintln!("error: {e}");
                2
            }
        };
    }
    let src = |k: &str| dirs.sources.get(k).map(|s| s.as_str()).unwrap_or("default");
    let show = |name: &str, key: &str, path: &Path| {
        println!("{name}: {} ({})", path.display(), src(key));
    };
    if let Some(u) = &dirs.user_dir {
        show("userDir", "userDir", u);
    }
    show("dataDir", "dataDir", &dirs.data_dir);
    show("projectsDir", "projectsDir", &dirs.projects_dir);
    show("libDir", "libDir", &dirs.lib_dir);
    show("recipesDir", "recipesDir", &dirs.recipes_dir);
    show("inputsDir", "inputsDir", &dirs.inputs_dir);
    show("outputsDir", "outputsDir", &dirs.outputs_dir);
    println!(
        "hint: override with --*-dir flags (web), COMFYC_*_DIR env vars, or config.json in the user directory"
    );
    0
}

/// MXC レイヤー (実験的): `--mxc` / `$COMFYC_MXC=1` のときにプロセス自身を
/// Microsoft Execution Containers (MXC) で包み直して再実行する。
/// 包み直しに成功すると子の終了コードで終了する。
fn maybe_mxc_wrap_cli(cli: &Cli) {
    let requested = cli.mxc
        || matches!(
            std::env::var("COMFYC_MXC").map(|v| v.trim().to_ascii_lowercase()),
            Ok(v) if matches!(v.as_str(), "1" | "true" | "yes")
        );
    if !requested {
        return;
    }
    let fallback = cli.mxc_fallback
        || matches!(
            std::env::var("COMFYC_MXC_FALLBACK").map(|v| v.trim().to_ascii_lowercase()),
            Ok(v) if matches!(v.as_str(), "1" | "true" | "yes")
        );
    #[cfg(feature = "mxc")]
    {
        let dirs = comfyc_dirs::Dirs::resolve(&comfyc_dirs::DirOverrides::default());
        // argv からサーバ・スキーマ・出力先を拾ってポリシーに反映する (実験的)。
        let argv: Vec<String> = std::env::args().collect();
        let mut servers: Vec<String> = Vec::new();
        let mut extra_read: Vec<PathBuf> = Vec::new();
        let mut extra_write: Vec<PathBuf> = Vec::new();
        let mut i = 0;
        while i < argv.len() {
            let (flag, inline) = match argv[i].split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
                _ => (argv[i].clone(), None),
            };
            let value = inline.or_else(|| argv.get(i + 1).cloned());
            match flag.as_str() {
                "--server" => {
                    if let Some(v) = value {
                        servers.push(v);
                    }
                }
                "--schema" => {
                    if let Some(v) = value {
                        if let Some(p) = Path::new(&v).parent() {
                            extra_read.push(p.to_path_buf());
                        }
                    }
                }
                "--lib-path" => {
                    if let Some(v) = value {
                        extra_read.push(PathBuf::from(v));
                    }
                }
                "--out-dir" | "--out" => {
                    if let Some(v) = value {
                        let p = PathBuf::from(&v);
                        extra_write.push(
                            p.parent()
                                .filter(|x| !x.as_os_str().is_empty())
                                .map(|x| x.to_path_buf())
                                .unwrap_or_else(|| PathBuf::from(".")),
                        );
                        extra_read.push(p);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        if let Ok(cwd) = std::env::current_dir() {
            extra_read.push(cwd);
        }
        for key in [
            "COMFYUI_INTERNAL_URL",
            "COMFYUI_PUBLIC_URL",
            "COMFYC_COMFY_SERVER",
        ] {
            if let Ok(env_server) = std::env::var(key) {
                if !env_server.trim().is_empty() {
                    servers.push(env_server);
                }
            }
        }
        let policy =
            comfyc_dirs::AccessPolicy::from_dirs(&dirs, &extra_read, &extra_write, &servers);
        let mut wrapped_argv: Vec<String> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            wrapped_argv.push(exe.to_string_lossy().into_owned());
        }
        wrapped_argv.extend(argv.iter().skip(1).cloned());
        match comfyc_dirs::mxc::wrap_self_with_mxc(&policy, &wrapped_argv) {
            Ok(()) => {}
            Err(e) => {
                if fallback {
                    eprintln!("warning: --mxc requested but MXC is unavailable ({e}); continuing WITHOUT the MXC layer");
                } else {
                    eprintln!("error: --mxc requested but MXC is unavailable: {e}");
                    eprintln!("hint: MXC needs a supported Windows 11 build; to run unrestricted pass --mxc-fallback");
                    std::process::exit(2);
                }
            }
        }
    }
    #[cfg(not(feature = "mxc"))]
    {
        if fallback {
            eprintln!("warning: --mxc requested but this build has no `mxc` feature; continuing WITHOUT the MXC layer");
        } else {
            eprintln!("error: --mxc requested but this build was compiled without the `mxc` feature (rebuild with `--features mxc`)");
            std::process::exit(2);
        }
    }
}

/// プロジェクト読み込み (`comfyc-project`)。エントリの読み込み失敗は終了コード 2。
fn load_cli_project(file: &Path, lib_paths: &[PathBuf]) -> Result<comfyc_project::Project, u8> {
    match comfyc_project::load_project(file, &effective_lib_paths(lib_paths)) {
        Ok(p) => Ok(p),
        Err(e) => {
            eprintln!("error: {e}");
            Err(2)
        }
    }
}

/// ファイル帰属つき診断 (パース + モジュール解決) をファイルごとに描画する。
fn render_project_diags(
    project: &comfyc_project::Project,
    diags: &[comfyc_project::FileDiagnostic],
) -> (u32, u32) {
    let mut errors = 0u32;
    let mut warnings = 0u32;
    for (i, f) in project.files.iter().enumerate() {
        let group: Vec<comfyc_syntax::Diagnostic> = diags
            .iter()
            .filter(|d| d.file_index == i)
            .map(|d| d.diag.clone())
            .collect();
        if group.is_empty() {
            continue;
        }
        let group = prepare_diags(group);
        let (e, w) = render_diags(&f.path, &f.text, &group);
        errors += e;
        warnings += w;
    }
    (errors, warnings)
}

/// 合成 File 基準の診断 (Span シフト済み) を元のファイルへ戻して描画する。
fn render_shifted_diags(
    project: &comfyc_project::Project,
    diags: &[comfyc_syntax::Diagnostic],
) -> (u32, u32) {
    let mut grouped: Vec<Vec<comfyc_syntax::Diagnostic>> = vec![Vec::new(); project.files.len()];
    for d in diags {
        let (idx, local) = project.locate(d.span);
        let mut c = d.clone();
        c.span = local;
        grouped[idx].push(c);
    }
    let mut errors = 0u32;
    let mut warnings = 0u32;
    for (i, f) in project.files.iter().enumerate() {
        if grouped[i].is_empty() {
            continue;
        }
        let group = prepare_diags(std::mem::take(&mut grouped[i]));
        let (e, w) = render_diags(&f.path, &f.text, &group);
        errors += e;
        warnings += w;
    }
    (errors, warnings)
}

fn run_check(
    file: &Path,
    schema_arg: Option<&Path>,
    lib_path: &[PathBuf],
    format: Option<&str>,
) -> u8 {
    let json = match format {
        None | Some("text") => false,
        Some("json") => true,
        Some(other) => {
            eprintln!("error: unknown --format `{other}` (expected `text` or `json`)");
            return 2;
        }
    };
    let schema = match load_schema_set(schema_arg) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let project = match load_cli_project(file, lib_path) {
        Ok(p) => p,
        Err(code) => return code,
    };
    // JSON 形式では診断を集めて最後にまとめて出す (描画はしない)。
    let mut json_diags: Vec<serde_json::Value> = Vec::new();
    if !project.diagnostics.is_empty() {
        if json {
            json_diags.extend(collect_project_diags_json(&project, &project.diagnostics));
            let errors = count_json_errors(&json_diags);
            if errors > 0 {
                print_check_json(file, &json_diags);
                return 1;
            }
        } else {
            let (errors, warnings) = render_project_diags(&project, &project.diagnostics);
            eprintln!("comfyc check: {errors} error(s), {warnings} warning(s)");
            if errors > 0 {
                return 1;
            }
        }
    }
    let type_diags = prepare_diags(comfyc_typeck::check_file(&project.merged, &schema));
    if json {
        json_diags.extend(collect_shifted_diags_json(&project, &type_diags));
        print_check_json(file, &json_diags);
        return if count_json_errors(&json_diags) > 0 {
            1
        } else {
            0
        };
    }
    if type_diags.is_empty() {
        println!("{}: ok", file.display());
        return 0;
    }
    let (errors, warnings) = render_shifted_diags(&project, &type_diags);
    eprintln!("comfyc check: {errors} error(s), {warnings} warning(s)");
    if errors > 0 {
        1
    } else {
        0
    }
}

/// 1 件分の診断を JSON オブジェクトにする (span はファイル内バイト範囲)。
fn diag_json_entry(file: &Path, d: &comfyc_syntax::Diagnostic) -> serde_json::Value {
    serde_json::json!({
        "file": file.display().to_string(),
        "code": d.code,
        "severity": if d.severity == comfyc_syntax::Severity::Error { "error" } else { "warning" },
        "message": d.message,
        "span": { "start": d.span.start, "end": d.span.end },
    })
}

fn count_json_errors(entries: &[serde_json::Value]) -> usize {
    entries.iter().filter(|e| e["severity"] == "error").count()
}

fn print_check_json(file: &Path, entries: &[serde_json::Value]) {
    let warnings = entries.len() - count_json_errors(entries);
    let out = serde_json::json!({
        "file": file.display().to_string(),
        "errors": count_json_errors(entries),
        "warnings": warnings,
        "diagnostics": entries,
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
}

/// パース/モジュール解決診断を JSON 用に集める (ファイル順)。
fn collect_project_diags_json(
    project: &comfyc_project::Project,
    diags: &[comfyc_project::FileDiagnostic],
) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for (i, f) in project.files.iter().enumerate() {
        for d in diags.iter().filter(|d| d.file_index == i) {
            out.push(diag_json_entry(&f.path, &d.diag));
        }
    }
    out
}

/// 合成ファイル基準の診断を元のファイルへ戻して JSON 用に集める。
fn collect_shifted_diags_json(
    project: &comfyc_project::Project,
    diags: &[comfyc_syntax::Diagnostic],
) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for d in diags {
        let (idx, local) = project.locate(d.span);
        let mut c = d.clone();
        c.span = local;
        out.push(diag_json_entry(&project.files[idx].path, &c));
    }
    out
}

/// プロジェクト読み込み → 型検査 → lowering の結果一式。
struct BuiltGraph {
    graph: comfyc_graph::Graph,
    /// 選択した graph 宣言の元の名前 (recipe meta 用)。
    decl_name: String,
    /// debug-map 用のソース呼び出し列。
    bindings: Vec<SourceCall>,
    /// エントリファイルの全文 (workflow/recipe 同梱用)。
    source_text: String,
    /// 依存モジュール (エントリからの相対パス, 全文) の列 (同梱用)。
    modules: Vec<(String, String)>,
}

/// parse → 型検査 → lowering を一括で行い、GraphIR と graph 名、ソース全文を返す。
/// ソース全文は workflow/recipe への同梱 (`SourceEmbed`) 用。
/// 診断は描画済みで、エラー時は終了コードを Err で返す。
type SourceCall = (String, Option<String>);

fn build_graph(
    file: &Path,
    schema: &comfyc_schema::SchemaSet,
    graph_name: Option<&str>,
    lib_paths: &[PathBuf],
) -> Result<BuiltGraph, u8> {
    build_graph_with_values(file, schema, graph_name, lib_paths, None)
}

/// [`build_graph`] に実行時の input values を渡す版 (issue #40)。
/// `values` は param 表の既定値を置換して lowering に使われる。
/// `values` が指定された場合 (run 経路)、既定値の無い seed param には
/// 実行ごとの乱数を割り当てる (設計書 13 §6 と同じ規約)。
fn build_graph_with_values(
    file: &Path,
    schema: &comfyc_schema::SchemaSet,
    graph_name: Option<&str>,
    lib_paths: &[PathBuf],
    values: Option<&comfyc_graph::lower::ParamValues>,
) -> Result<BuiltGraph, u8> {
    let project = load_cli_project(file, lib_paths)?;

    if !project.diagnostics.is_empty() {
        let (errors, warnings) = render_project_diags(&project, &project.diagnostics);
        eprintln!("comfyc compile: {errors} error(s), {warnings} warning(s)");
    }
    if project.has_errors() {
        return Err(1);
    }

    let type_diags = prepare_diags(comfyc_typeck::check_file(&project.merged, schema));
    let type_errors = count_errors(&type_diags);
    if !type_diags.is_empty() {
        let (errors, warnings) = render_shifted_diags(&project, &type_diags);
        eprintln!("comfyc compile: {errors} error(s), {warnings} warning(s)");
    }
    if type_errors > 0 {
        return Err(1);
    }

    // graph 名の解決 (ファイル順 = エントリ優先。--graph 指定時は名前で引く)。
    let chosen = project.find_graph(graph_name);
    if let Some(wanted) = graph_name {
        if chosen.is_none() {
            // 未指定名を黙って先頭 graph に落とすと別物がコンパイルされてしまうため、
            // 利用可能な graph 名を示して失敗させる。
            let mut available: Vec<String> = Vec::new();
            for f in &project.files {
                for item in &f.ast.items {
                    if let comfyc_syntax::ast::Item::Decl(d) = item {
                        if d.kind == comfyc_syntax::ast::DeclKind::Graph
                            && !available.contains(&d.name)
                        {
                            available.push(d.name.clone());
                        }
                    }
                }
            }
            let cands: Vec<&str> = available.iter().map(String::as_str).collect();
            let suggestion = cli_did_you_mean(wanted, &cands)
                .map(|s| format!("; did you mean `{s}`?"))
                .unwrap_or_default();
            eprintln!(
                "error: unknown graph `{wanted}`{} (available: {})",
                suggestion,
                available.join(", ")
            );
            return Err(2);
        }
    }
    let decl_name = chosen
        .as_ref()
        .map(|(_, n)| n.clone())
        .unwrap_or_else(|| "workflow".to_owned());
    let merged_name = chosen
        .as_ref()
        .and_then(|(i, n)| project.merged_decl_name(*i, n));

    // 既定値の無い seed param への乱数割り当て (run 経路のみ: values が
    // 渡されたとき。compile 経路は従来どおり宣言既定値で決定的)。
    let values = match values {
        Some(given) => {
            let mut vals = given.clone();
            let decl_params: Vec<&comfyc_syntax::ast::Param> = project
                .merged
                .items
                .iter()
                .filter_map(|i| match i {
                    comfyc_syntax::ast::Item::Decl(d)
                        if d.kind == comfyc_syntax::ast::DeclKind::Graph
                            && merged_name.as_deref().is_none_or(|n| n == d.name) =>
                    {
                        Some(d)
                    }
                    _ => None,
                })
                .next()
                .map(|d| d.params.iter().collect())
                .unwrap_or_default();
            for p in decl_params {
                let randomize = matches!(
                    &p.ty.kind,
                    comfyc_syntax::ast::TypeKind::Name(n) if n.eq_ignore_ascii_case("seed")
                ) && p.default.as_ref().is_none_or(|e| {
                    matches!(&e.kind, comfyc_syntax::ast::ExprKind::Ident(n) if n == "random")
                });
                if !vals.contains_key(&p.name) && randomize {
                    vals.insert(p.name.clone(), serde_json::json!(comfyc_client::random_seed()));
                }
            }
            vals
        }
        None => comfyc_graph::lower::ParamValues::new(),
    };

    let (graph, lower_diags) = comfyc_graph::lower::lower_file_with_values(
        &project.merged,
        schema,
        merged_name.as_deref(),
        &values,
    );
    let lower_diags = prepare_diags(lower_diags);
    if !lower_diags.is_empty() {
        render_shifted_diags(&project, &lower_diags);
    }
    let Some(graph) = graph else {
        return Err(1);
    };
    if count_errors(&lower_diags) > 0 {
        return Err(1);
    }
    // debug-map 用: 選択した graph 宣言のソース呼び出し列 (評価順の近似)
    let mut bindings: Vec<SourceCall> = Vec::new();
    if let Some((file_idx, orig_name)) = &chosen {
        if let Some(decl) = project.files[*file_idx]
            .ast
            .items
            .iter()
            .filter_map(|i| match i {
                comfyc_syntax::ast::Item::Decl(d)
                    if d.kind == comfyc_syntax::ast::DeclKind::Graph && &d.name == orig_name =>
                {
                    Some(d)
                }
                _ => None,
            })
            .next()
        {
            collect_calls_in_block(&decl.body, &mut bindings);
        }
    }
    let entry_dir = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let modules: Vec<(String, String)> = project
        .files
        .iter()
        .skip(1)
        .map(|f| (relative_module_path(&entry_dir, &f.path), f.text.clone()))
        .collect();
    Ok(BuiltGraph {
        graph,
        decl_name,
        bindings,
        source_text: project.entry().text.clone(),
        modules,
    })
}

/// エントリからの相対パス (`/` 区切り)。範囲外はベース名へ落とす
/// (同梱ファイルに絶対パスや `..` を漏らさない)。
fn relative_module_path(entry_dir: &Path, module_path: &Path) -> String {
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

fn collect_calls_in_block(block: &comfyc_syntax::ast::Block, out: &mut Vec<SourceCall>) {
    use comfyc_syntax::ast::StmtKind;
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Let { name, value, .. } => {
                collect_calls_in_expr(value, Some(name.clone()), out)
            }
            StmtKind::Assign { name, value, .. } => {
                collect_calls_in_expr(value, Some(name.clone()), out)
            }
            StmtKind::Expr(e) => collect_calls_in_expr(e, None, out),
            StmtKind::For { iter, body, .. } => {
                collect_calls_in_expr(iter, None, out);
                collect_calls_in_block(body, out);
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                collect_calls_in_expr(cond, None, out);
                collect_calls_in_block(then_block, out);
                if let Some(eb) = else_block {
                    collect_calls_in_block(eb, out);
                }
            }
        }
    }
    if let Some(trailing) = &block.trailing {
        collect_calls_in_expr(trailing, None, out);
    }
}

fn collect_calls_in_expr(
    expr: &comfyc_syntax::ast::Expr,
    binding: Option<String>,
    out: &mut Vec<SourceCall>,
) {
    use comfyc_syntax::ast::ExprKind;
    match &expr.kind {
        ExprKind::Call { callee, args } => {
            for arg in args {
                collect_calls_in_expr(&arg.value, None, out);
            }
            if let ExprKind::Field { name, .. } = &callee.kind {
                out.push((name.clone(), binding));
            } else {
                collect_calls_in_expr(callee, None, out);
            }
        }
        ExprKind::Field { base, .. } => collect_calls_in_expr(base, binding, out),
        ExprKind::List(elems) => {
            for e in elems {
                collect_calls_in_expr(e, None, out);
            }
        }
        ExprKind::Unary { expr: inner, .. } => collect_calls_in_expr(inner, binding, out),
        ExprKind::Binary { lhs, rhs, .. } => {
            collect_calls_in_expr(lhs, None, out);
            collect_calls_in_expr(rhs, None, out);
        }
        ExprKind::Range { start, end, .. } => {
            collect_calls_in_expr(start, None, out);
            collect_calls_in_expr(end, None, out);
        }
        _ => {}
    }
}

/// 疑似 step 実行用の対応表を作る。
/// step はトポロジカル順 (実行順の近似)。binding はソースの let 名を
/// クラス出現順で対応付けたベストエフォート (CSE で統合されたノードは
/// 代表ノード側に寄る)。
fn debug_map_json(
    graph: &comfyc_graph::Graph,
    bindings: &[SourceCall],
    decl_name: &str,
    schema: &comfyc_schema::SchemaSet,
) -> serde_json::Value {
    use comfyc_graph::InputValue;
    let order =
        comfyc_graph::topological_order(graph).unwrap_or_else(|_| (0..graph.nodes.len()).collect());
    let mut step_of: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (step, &idx) in order.iter().enumerate() {
        step_of.insert(graph.nodes[idx].id.as_str(), step);
    }
    // クラス出現順で binding を対応付け (graph.nodes の保持順 = 発行順)
    let mut counters: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut binding_of: std::collections::HashMap<&str, Option<String>> =
        std::collections::HashMap::new();
    for node in &graph.nodes {
        let class_bindings: Vec<&SourceCall> =
            bindings.iter().filter(|(c, _)| c == &node.class).collect();
        let n = counters.entry(node.class.as_str()).or_insert(0);
        let b = class_bindings.get(*n).and_then(|(_, b)| b.clone());
        *n += 1;
        binding_of.insert(node.id.as_str(), b);
    }

    let params_by_index: std::collections::HashMap<u32, &comfyc_graph::Param> =
        graph.params.iter().map(|p| (p.index, p)).collect();

    let mut steps = Vec::new();
    for (step, &idx) in order.iter().enumerate() {
        let node = &graph.nodes[idx];
        let mut inputs = serde_json::Map::new();
        for (name, value) in &node.inputs {
            let entry = match value {
                InputValue::Const(v) => serde_json::json!({
                    "kind": "const",
                    "value": const_preview(v),
                }),
                InputValue::Link { node: src, slot } => serde_json::json!({
                    "kind": "link",
                    "from": src,
                    "from_step": step_of.get(src.as_str()),
                    "slot": slot,
                }),
                InputValue::Param { index, format } => serde_json::json!({
                    "kind": "param",
                    "index": index,
                    "name": params_by_index.get(index).map(|p| p.name.as_str()),
                    "default": graph.param_default(*index).map(const_preview),
                    "format": format,
                }),
                InputValue::Defaulted => serde_json::json!({ "kind": "defaulted" }),
            };
            inputs.insert(name.clone(), entry);
        }
        steps.push(serde_json::json!({
            "step": step,
            "id": node.id,
            "class": node.class,
            "binding": binding_of.get(node.id.as_str()).cloned().flatten(),
            "output_node": graph.outputs.contains(&node.id),
            "inputs": inputs,
        }));
    }

    serde_json::json!({
        "format": "comfyc-debug-map/1",
        "graph": decl_name,
        "schema_fingerprint": schema.fingerprint(),
        "outputs": graph.outputs,
        "steps": steps,
    })
}

/// debug-map JSON を人向けの step 一覧テキストにする。
fn debug_map_text(map: &serde_json::Value) -> String {
    fn short_value(v: &serde_json::Value) -> String {
        match v {
            serde_json::Value::String(s) => {
                let head: String = s.chars().take(40).collect();
                if s.chars().count() > 40 {
                    format!("\"{head}…\"")
                } else {
                    format!("\"{head}\"")
                }
            }
            serde_json::Value::Array(items) => {
                let parts: Vec<String> = items.iter().take(3).map(short_value).collect();
                format!("[{}]", parts.join(", "))
            }
            other => other.to_string(),
        }
    }
    let graph_name = map["graph"].as_str().unwrap_or("?");
    let steps = map["steps"].as_array().cloned().unwrap_or_default();
    let mut out = format!("debug-map: graph {graph_name} ({} steps)\n", steps.len());
    for step in &steps {
        let n = step["step"].as_u64().unwrap_or(0);
        let binding = step["binding"].as_str().unwrap_or("-");
        let class = step["class"].as_str().unwrap_or("?");
        let id = step["id"].as_str().unwrap_or("?");
        let output_mark = if step["output_node"].as_bool() == Some(true) {
            " (output)"
        } else {
            ""
        };
        let mut summary: Vec<String> = Vec::new();
        if let Some(inputs) = step["inputs"].as_object() {
            for (name, entry) in inputs {
                let kind = entry["kind"].as_str().unwrap_or("?");
                let text = match kind {
                    "const" => format!("{name}={}", short_value(&entry["value"])),
                    "link" => {
                        let from = entry["from_step"]
                            .as_u64()
                            .map_or("?".to_owned(), |s| s.to_string());
                        format!("{name}<-#{from}.{}", entry["slot"].as_u64().unwrap_or(0))
                    }
                    "param" => format!("{name}=param({})", entry["name"].as_str().unwrap_or("?")),
                    _ => format!("{name}=({kind})"),
                };
                summary.push(text);
            }
        }
        let inputs_text = if summary.is_empty() {
            String::new()
        } else {
            format!("  {}", summary.join(", "))
        };
        out.push_str(&format!(
            "#{n} {binding} = {class} [{id}]{output_mark}{inputs_text}\n"
        ));
    }
    out
}

fn const_preview(v: &comfyc_graph::ConstValue) -> serde_json::Value {
    use comfyc_graph::ConstValue;
    match v {
        ConstValue::Int(n) => serde_json::json!(n),
        ConstValue::Float(f) => serde_json::Number::from_f64(*f)
            .map_or(serde_json::Value::Null, serde_json::Value::Number),
        ConstValue::Str(s) => {
            if s.chars().count() > 80 {
                let head: String = s.chars().take(80).collect();
                serde_json::json!(format!("{head}… ({} chars)", s.chars().count()))
            } else {
                serde_json::json!(s)
            }
        }
        ConstValue::Bool(b) => serde_json::json!(b),
        ConstValue::List(items) => {
            let mut arr: Vec<serde_json::Value> = items.iter().take(5).map(const_preview).collect();
            if items.len() > 5 {
                arr.push(serde_json::json!(format!("… ({} items)", items.len())));
            }
            serde_json::Value::Array(arr)
        }
    }
}

fn run_compile(
    file: &Path,
    schema_arg: Option<&Path>,
    out_dir_arg: Option<&Path>,
    workflow: bool,
    debug_map: bool,
    graph_name: Option<&str>,
    no_embed_source: bool,
    lib_paths: &[PathBuf],
) -> u8 {
    let schema = match load_schema_set(schema_arg) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let built = match build_graph(file, &schema, graph_name, lib_paths) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let BuiltGraph {
        graph,
        decl_name,
        bindings,
        source_text,
        modules,
    } = &built;
    // ソース同梱 (既定): workflow にだけ入れる。prompt.json には入れない。
    // 複数ファイルプロジェクトでは依存モジュールも相対パス付きで同梱する。
    let source_filename = file
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "workflow.chanpuru".to_owned());
    let module_embeds: Vec<comfyc_emit::EmbeddedModule<'_>> = modules
        .iter()
        .map(|(p, t)| comfyc_emit::EmbeddedModule { path: p, text: t })
        .collect();
    let embed = if no_embed_source {
        None
    } else {
        Some(comfyc_emit::SourceEmbed {
            text: source_text,
            filename: &source_filename,
            graph: decl_name,
            modules: &module_embeds,
        })
    };

    let prompt = match comfyc_emit::to_prompt_json_with_schema(graph, Some(&schema)) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: emit failed: {e}");
            return 2;
        }
    };

    let out_dir: PathBuf = match out_dir_arg {
        Some(p) => p.to_path_buf(),
        None => file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("error: cannot create {}: {e}", out_dir.display());
        return 2;
    }
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "workflow".to_owned());

    let prompt_path = out_dir.join(format!("{stem}.prompt.json"));
    if let Err(code) = write_json(&prompt_path, &prompt) {
        return code;
    }
    println!("{}", prompt_path.display());

    if workflow {
        match comfyc_emit::to_workflow_json_with_source(graph, &schema, embed.clone()) {
            Ok(v) => {
                let workflow_path = out_dir.join(format!("{stem}.workflow.json"));
                if let Err(code) = write_json(&workflow_path, &v) {
                    return code;
                }
                println!("{}", workflow_path.display());
            }
            Err(e) => {
                eprintln!("error: workflow emit failed: {e}");
                return 2;
            }
        }
    }

    if debug_map {
        let map = debug_map_json(graph, bindings, decl_name, &schema);
        let map_path = out_dir.join(format!("{stem}.debug-map.json"));
        if let Err(code) = write_json(&map_path, &map) {
            return code;
        }
        println!("{}", map_path.display());
        print!("{}", debug_map_text(&map));
    }
    0
}

/// workflow.json から同梱された `.chanpuru` を取り出す。
///
/// 優先順位と形式は `comfyc_emit::extract_embedded_source` (03 §3.3)。
/// 出力先は `--out`、無ければ同梱メタの filename (ベース名のみ)、
/// それも無ければ入力ファイル名から導出して入力と同じディレクトリに置く。
/// 既存ファイルは `--force` 無しに上書きしない。終了コードは 2 (入出力の問題)。
fn run_extract(file: &Path, out_arg: Option<&Path>, force: bool) -> u8 {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: cannot read {}: {e}", file.display());
            return 2;
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: invalid JSON in {}: {e}", file.display());
            return 2;
        }
    };
    let Some(embed) = comfyc_emit::extract_embedded_source(&value) else {
        eprintln!(
            "error: no embedded ComfyChanpuru source found in {} \
             (expected comfyc-source/1 in workflow `extra.comfyc.source` \
             or a `Note` node)",
            file.display()
        );
        return 2;
    };
    let Some(source_text) = embed["text"].as_str() else {
        eprintln!("error: embedded source in {} has no text", file.display());
        return 2;
    };
    if let Some(expected) = embed["source_sha256"].as_str() {
        let actual = comfyc_emit::source_sha256(source_text);
        if actual != expected {
            eprintln!(
                "warning: embedded source sha256 mismatch (meta: {expected}, text: {actual}); \
                 the Note node may have been edited in the GUI"
            );
        }
    }

    let out_path: PathBuf = match out_arg {
        Some(p) => p.to_path_buf(),
        None => {
            let name = embed["filename"]
                .as_str()
                .and_then(|n| {
                    let base = Path::new(n).file_name()?.to_string_lossy().into_owned();
                    base.ends_with(".chanpuru").then_some(base)
                })
                .unwrap_or_else(|| {
                    let stem = file
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "workflow".to_owned());
                    let stem = stem
                        .strip_suffix(".workflow")
                        .or_else(|| stem.strip_suffix(".recipe"))
                        .unwrap_or(&stem);
                    format!("{stem}.chanpuru")
                });
            match file.parent().filter(|p| !p.as_os_str().is_empty()) {
                Some(dir) => dir.join(name),
                None => PathBuf::from(name),
            }
        }
    };
    // 複数ファイルプロジェクト: 依存モジュールも相対配置で書き戻す。
    // パスは埋め込み側の `..` / 絶対パスをそのまま信じず Normal 成分だけ採用する。
    let out_dir = out_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut module_outputs: Vec<(PathBuf, String)> = Vec::new();
    if let Some(modules) = embed.get("modules").and_then(serde_json::Value::as_array) {
        for m in modules {
            let (Some(rel), Some(mtext)) = (
                m.get("path").and_then(serde_json::Value::as_str),
                m.get("text").and_then(serde_json::Value::as_str),
            ) else {
                continue;
            };
            if let Some(expected) = m.get("source_sha256").and_then(serde_json::Value::as_str) {
                let actual = comfyc_emit::source_sha256(mtext);
                if actual != expected {
                    eprintln!(
                        "warning: embedded module `{rel}` sha256 mismatch (meta: {expected}, text: {actual})"
                    );
                }
            }
            let mut dest = out_dir.clone();
            let mut sanitized = false;
            for c in Path::new(rel).components() {
                if let std::path::Component::Normal(s) = c {
                    dest.push(s);
                    sanitized = true;
                }
            }
            if sanitized {
                module_outputs.push((dest, mtext.to_owned()));
            }
        }
    }
    if out_path.exists() && !force {
        eprintln!(
            "error: {} already exists (use --force to overwrite)",
            out_path.display()
        );
        return 2;
    }
    for (dest, _) in &module_outputs {
        if dest.exists() && !force {
            eprintln!(
                "error: {} already exists (use --force to overwrite)",
                dest.display()
            );
            return 2;
        }
    }
    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        if let Err(e) = std::fs::create_dir_all(parent) {
            eprintln!("error: cannot create {}: {e}", parent.display());
            return 2;
        }
    }
    if let Err(e) = std::fs::write(&out_path, source_text) {
        eprintln!("error: cannot write {}: {e}", out_path.display());
        return 2;
    }
    println!("{}", out_path.display());
    for (dest, mtext) in &module_outputs {
        if let Some(parent) = dest.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                eprintln!("error: cannot create {}: {e}", parent.display());
                return 2;
            }
        }
        if let Err(e) = std::fs::write(dest, mtext) {
            eprintln!("error: cannot write {}: {e}", dest.display());
            return 2;
        }
        println!("{}", dest.display());
    }
    0
}

/// `--set name=value` の値部分の解釈: JSON として有効ならその値、
/// 無効なら素の文字列として扱う (`--set tag=hello world` のような指定用)。
fn parse_set_value(raw: &str) -> serde_json::Value {
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(v @ (serde_json::Value::Number(_) | serde_json::Value::Bool(_))) => v,
        Ok(v @ serde_json::Value::Array(_)) => v,
        _ => serde_json::Value::String(raw.to_owned()),
    }
}

/// `--set name=value` (繰り返し可) と `--values <file>` を parse_param_values
/// 形式へマージする (後勝ち: --values → --set)。
fn collect_run_values(
    sets: &[String],
    values_file: Option<&Path>,
) -> Result<comfyc_graph::lower::ParamValues, u8> {
    let mut values = comfyc_graph::lower::ParamValues::new();
    if let Some(path) = values_file {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("error: cannot read {}: {e}", path.display());
                return Err(2);
            }
        };
        let parsed: serde_json::Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("error: invalid JSON in {}: {e}", path.display());
                return Err(2);
            }
        };
        match comfyc_graph::lower::parse_param_values(&parsed) {
            Ok(v) => values = v,
            Err(e) => {
                eprintln!("error: {e} (in {})", path.display());
                return Err(2);
            }
        }
    }
    for s in sets {
        let Some((name, value)) = s.split_once('=') else {
            eprintln!("error: --set expects NAME=VALUE (got `{s}`)");
            return Err(2);
        };
        let name = name.trim();
        if name.is_empty() {
            eprintln!("error: --set expects NAME=VALUE (got `{s}`)");
            return Err(2);
        }
        values.insert(name.to_owned(), parse_set_value(value));
    }
    Ok(values)
}

fn run_run(
    file: &Path,
    server: &str,
    schema_arg: Option<&Path>,
    out_dir_arg: Option<&Path>,
    graph_name: Option<&str>,
    timeout_secs: Option<u64>,
    sets: &[String],
    values_file: Option<&Path>,
    lib_paths: &[PathBuf],
) -> u8 {
    let schema = match load_schema_set(schema_arg) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let values = match collect_run_values(sets, values_file) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let built = match build_graph_with_values(file, &schema, graph_name, lib_paths, Some(&values)) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let graph = &built.graph;
    let prompt = match comfyc_emit::to_prompt_json_with_schema(graph, Some(&schema)) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: emit failed: {e}");
            return 2;
        }
    };

    let client = comfyc_client::Client::new(server);
    let timeout_dur = std::time::Duration::from_secs(timeout_secs.unwrap_or(600));
    let mut printed_id = false;
    let entry = match client.submit_and_wait_with_progress(&prompt, timeout_dur, &mut |ev| match ev
    {
        comfyc_client::ProgressEvent::Progress {
            value, max, node, ..
        } => {
            eprintln!(
                "progress: {value}/{max} node={}",
                node.as_deref().unwrap_or("?")
            );
        }
        comfyc_client::ProgressEvent::Executing { node: Some(n), .. } => {
            eprintln!("executing node {n}");
        }
        _ => {}
    }) {
        Ok(entry) => entry,
        Err(comfyc_client::ClientError::WebSocket(m)) => {
            eprintln!("note: websocket unavailable ({m}); falling back to history polling");
            let prompt_id = match client.submit_prompt(&prompt) {
                Ok(id) => id,
                Err(e) => {
                    eprintln!("error: {e}");
                    return 1;
                }
            };
            println!("prompt_id: {prompt_id}");
            printed_id = true;
            match client.wait_for_completion(&prompt_id, timeout_dur) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("error: {e}");
                    return 1;
                }
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            return match e {
                comfyc_client::ClientError::Http(_) => 2,
                _ => 1,
            };
        }
    };
    if !printed_id {
        if let Some(pid) = entry
            .get("prompt")
            .and_then(|p| p.as_array())
            .and_then(|a| a.get(1))
            .and_then(|v| v.as_str())
        {
            println!("prompt_id: {pid}");
        }
    }

    let out_dir: PathBuf = out_dir_arg.map(|p| p.to_path_buf()).unwrap_or_else(|| {
        // 既定は固定 outputs ディレクトリ (run 結果の保存先)。
        comfyc_dirs::Dirs::resolve(&comfyc_dirs::DirOverrides::default()).outputs_dir
    });
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("error: cannot create {}: {e}", out_dir.display());
        return 2;
    }

    let mut saved = 0u32;
    if let Some(outputs) = entry.get("outputs").and_then(|o| o.as_object()) {
        for node_out in outputs.values() {
            let Some(images) = node_out.get("images").and_then(|i| i.as_array()) else {
                continue;
            };
            for image in images {
                let filename = image.get("filename").and_then(|v| v.as_str()).unwrap_or("");
                let subfolder = image
                    .get("subfolder")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let ty = image
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("output");
                if filename.is_empty() {
                    continue;
                }
                match client.download_view(filename, subfolder, ty) {
                    Ok(bytes) => {
                        let safe_name = Path::new(filename)
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| filename.to_owned());
                        let path = out_dir.join(safe_name);
                        match std::fs::write(&path, &bytes) {
                            Ok(()) => {
                                println!("{}", path.display());
                                saved += 1;
                            }
                            Err(e) => {
                                eprintln!("error: cannot write {}: {e}", path.display());
                                return 2;
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("error: download failed for {filename}: {e}");
                        return 2;
                    }
                }
            }
        }
    }
    if saved == 0 {
        eprintln!("note: no image outputs in the completed entry");
    }
    0
}

fn run_fmt(file: &Path, check: bool) -> u8 {
    let source = match read_source(file) {
        Ok(s) => s,
        Err(code) => return code,
    };
    match comfyc_fmt::format_source(&source) {
        Err(diags) => {
            let diags = prepare_diags(diags);
            render_diags(file, &source, &diags);
            1
        }
        Ok(text) => {
            if check {
                if text == source {
                    0
                } else {
                    eprintln!("{}: not formatted", file.display());
                    1
                }
            } else if text != source {
                match std::fs::write(file, &text) {
                    Ok(()) => {
                        println!("formatted {}", file.display());
                        0
                    }
                    Err(e) => {
                        eprintln!("error: cannot write {}: {e}", file.display());
                        2
                    }
                }
            } else {
                0
            }
        }
    }
}

fn run_nodes_sync(server: &str, out_arg: Option<&Path>) -> u8 {
    let base = server.trim_end_matches('/');
    let url = format!("{base}/object_info");
    let resp = match ureq::get(&url).timeout(Duration::from_secs(30)).call() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: failed to fetch {url}: {e}");
            eprintln!("  = help: is the ComfyUI server running at {base}?");
            return 2;
        }
    };
    let mut text = String::new();
    if let Err(e) = resp.into_reader().read_to_string(&mut text) {
        eprintln!("error: failed to read response from {url}: {e}");
        return 2;
    }
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: invalid JSON from {url}: {e}");
            return 2;
        }
    };
    let schema = comfyc_schema::normalize_object_info(&value);
    let fp = schema.fingerprint();

    let out: PathBuf = out_arg
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("comfyui.object_info.json"));

    // 既存ファイルとの fingerprint 差分 (02 §4.4)
    let mut unchanged = false;
    if let Ok(old_text) = std::fs::read_to_string(&out) {
        if let Ok(old_json) = serde_json::from_str::<serde_json::Value>(&old_text) {
            unchanged = comfyc_schema::normalize_object_info(&old_json).fingerprint() == fp;
        }
    }

    let pretty = serde_json::to_string_pretty(&value).unwrap_or_default();
    if let Err(e) = std::fs::write(&out, format!("{pretty}\n")) {
        eprintln!("error: cannot write {}: {e}", out.display());
        return 2;
    }
    if unchanged {
        println!("{}: unchanged ({fp})", out.display());
    } else {
        println!("{}: {} node classes ({fp})", out.display(), schema.len());
    }
    0
}

/// CLI 用の簡易「did you mean」(Damerau–Levenshtein、大小無視)。
fn cli_did_you_mean<'a>(name: &str, candidates: &[&'a str]) -> Option<&'a str> {
    fn dist(a: &str, b: &str) -> usize {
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
    let max_dist = (name.chars().count() / 3).max(2);
    let mut best: Option<(usize, &str)> = None;
    for &cand in candidates {
        let d = dist(name, cand);
        if d > max_dist {
            continue;
        }
        let take = match best {
            None => true,
            Some((bd, bc)) => d < bd || (d == bd && cand < bc),
        };
        if take {
            best = Some((d, cand));
        }
    }
    best.map(|(_, c)| c)
}

fn count_errors(diags: &[comfyc_syntax::Diagnostic]) -> usize {
    diags
        .iter()
        .filter(|d| d.severity == comfyc_syntax::Severity::Error)
        .count()
}

fn prepare_diags(mut diags: Vec<comfyc_syntax::Diagnostic>) -> Vec<comfyc_syntax::Diagnostic> {
    let mut seen: HashSet<(String, usize, usize, String)> = HashSet::new();
    diags.retain(|d| seen.insert((d.code.clone(), d.span.start, d.span.end, d.message.clone())));
    diags.sort_by_key(|d| (d.span.start, d.code.clone()));
    diags
}

fn render_diags(file: &Path, source: &str, diags: &[comfyc_syntax::Diagnostic]) -> (u32, u32) {
    let mut files = SimpleFiles::new();
    let file_id = files.add(file.display().to_string(), source.to_owned());
    let stderr = StandardStream::stderr(ColorChoice::Auto);
    let mut writer = stderr.lock();
    let mut errors = 0u32;
    let mut warnings = 0u32;
    for d in diags {
        let is_error = d.severity == comfyc_syntax::Severity::Error;
        if is_error {
            errors += 1;
        } else {
            warnings += 1;
        }
        let (start, end) = clamp_span(d.span, source.len());
        let diag = if is_error {
            CsDiagnostic::error()
        } else {
            CsDiagnostic::warning()
        }
        .with_code(d.code.clone())
        .with_message(d.message.clone())
        .with_labels(vec![Label::primary(file_id, start..end)]);
        if term::emit_to_write_style(&mut writer, &Config::default(), &files, &diag).is_err() {
            eprintln!("error: failed to render diagnostic");
            break;
        }
    }
    (errors, warnings)
}

fn load_schema_set(schema_arg: Option<&Path>) -> Result<comfyc_schema::SchemaSet, u8> {
    let schema_path = resolve_schema_path(schema_arg);
    match load_schema(&schema_path) {
        Ok(v) => {
            let schema = comfyc_schema::normalize_object_info(&v);
            if schema.is_empty() {
                // 空・別形状の JSON を「ノード無しスキーマ」として通すと、
                // 以降の診断がすべて未定義クラスに化けるため早めに弾く。
                eprintln!(
                    "error[CCP0501] schema at {} contains no node classes \
                     (expected a ComfyUI `/object_info` response)",
                    schema_path.display()
                );
                eprintln!(
                    "  = help: run `comfyc nodes sync --server <url>` or pass --schema <object_info.json>"
                );
                return Err(2);
            }
            Ok(schema)
        }
        Err((msg, not_found)) => {
            eprintln!("error[CCP0501] {msg}");
            if not_found {
                eprintln!(
                    "  = help: run `comfyc nodes sync --server <url>` or pass --schema <object_info.json>"
                );
            } else {
                eprintln!(
                    "  = help: fix the JSON file, or regenerate it with `comfyc nodes sync --server <url>`"
                );
            }
            Err(2)
        }
    }
}

fn read_source(file: &Path) -> Result<String, u8> {
    std::fs::read_to_string(file).map_err(|e| {
        eprintln!("error: cannot read {}: {e}", file.display());
        2
    })
}

fn write_json(path: &Path, value: &serde_json::Value) -> Result<(), u8> {
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    std::fs::write(path, format!("{text}\n")).map_err(|e| {
        eprintln!("error: cannot write {}: {e}", path.display());
        2
    })
}

fn resolve_schema_path(arg: Option<&Path>) -> PathBuf {
    if let Some(p) = arg {
        return p.to_path_buf();
    }
    // 旧名 `CFL_OBJECT_INFO` (ComfyFlow 時代) も移行用に受ける。
    if let Ok(env) =
        std::env::var("COMFYC_OBJECT_INFO").or_else(|_| std::env::var("CFL_OBJECT_INFO"))
    {
        if !env.is_empty() {
            return PathBuf::from(env);
        }
    }
    PathBuf::from("comfyui.object_info.json")
}

/// (メッセージ, ファイル不在系か)。不在系は sync を促し、JSON不正系は修正を促す。
fn load_schema(path: &Path) -> Result<serde_json::Value, (String, bool)> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        (
            format!("schema not found at {} ({e})", path.display()),
            true,
        )
    })?;
    serde_json::from_str(&text).map_err(|e| {
        (
            format!("invalid schema JSON at {} ({e})", path.display()),
            false,
        )
    })
}

fn clamp_span(span: comfyc_syntax::Span, len: usize) -> (usize, usize) {
    let start = span.start.min(len);
    let mut end = span.end.min(len);
    if end <= start && start < len {
        end = start + 1;
    }
    (start, end)
}

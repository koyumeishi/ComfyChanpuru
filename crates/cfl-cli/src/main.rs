//! `cfl` コマンドライン (`check` / `compile`)。
//!
//! 仕様: `docs/design/02-architecture.md` (CLI) / `04-diagnostics.md`。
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
#[command(name = "cfl", version, about = "ComfyFlow: a typed language for ComfyUI node graphs")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 構文検査 + 型検査を行い、診断を位置表示つきで出す
    Check {
        /// 検査する `.cfl` ファイル
        file: PathBuf,
        /// `/object_info` JSON のパス
        /// (省略時は `$CFL_OBJECT_INFO` か `./comfyui.object_info.json`)
        #[arg(long = "schema")]
        schema: Option<PathBuf>,
    },
    /// `.cfl` をコンパイルして prompt.json (と任意で workflow.json) を出す
    Compile {
        /// コンパイルする `.cfl` ファイル
        file: PathBuf,
        /// `/object_info` JSON のパス
        /// (省略時は `$CFL_OBJECT_INFO` か `./comfyui.object_info.json`)
        #[arg(long = "schema")]
        schema: Option<PathBuf>,
        /// 出力先ディレクトリ (省略時はソースと同じディレクトリ)
        #[arg(long = "out-dir")]
        out_dir: Option<PathBuf>,
        /// UI 形式の workflow.json も出力する
        #[arg(long = "workflow")]
        workflow: bool,
        /// bundle.json (グラフ + param スキーマ) も出力する
        #[arg(long = "bundle")]
        bundle: bool,
        /// コンパイル対象の graph 名 (省略時は最初の graph 宣言)
        #[arg(long = "graph")]
        graph: Option<String>,
    },
    /// コンパイルしてサーバで実行し、出力画像をダウンロードする
    Run {
        /// 実行する `.cfl` ファイル
        file: PathBuf,
        /// ComfyUI サーバの URL (例: http://127.0.0.1:8188)
        #[arg(long = "server")]
        server: String,
        /// `/object_info` JSON のパス
        /// (省略時は `$CFL_OBJECT_INFO` か `./comfyui.object_info.json`)
        #[arg(long = "schema")]
        schema: Option<PathBuf>,
        /// 出力画像の保存先ディレクトリ (省略時はカレントディレクトリ)
        #[arg(long = "out-dir")]
        out_dir: Option<PathBuf>,
        /// コンパイル対象の graph 名 (省略時は最初の graph 宣言)
        #[arg(long = "graph")]
        graph: Option<String>,
        /// 完了待ちタイムアウト (秒、既定 600)
        #[arg(long = "timeout")]
        timeout: Option<u64>,
    },
    /// `.cfl` ファイルを整形する (その場で書き換える)
    Fmt {
        /// 整形する `.cfl` ファイル
        file: PathBuf,
        /// 差分がある場合に終了コード 1 を返し、ファイルを変更しない
        #[arg(long = "check")]
        check: bool,
    },
    /// prompt.json / workflow.json を `.cfl` ソースへ逆変換する
    Decompile {
        /// 逆変換する JSON ファイル
        file: PathBuf,
        /// `/object_info` JSON のパス
        /// (省略時は `$CFL_OBJECT_INFO` か `./comfyui.object_info.json`)
        #[arg(long = "schema")]
        schema: Option<PathBuf>,
        /// 出力先 `.cfl` パス (省略時は入力と同じ名前で拡張子だけ変える)
        #[arg(long = "out")]
        out: Option<PathBuf>,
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
    match cli.command {
        Command::Check { file, schema } => {
            ExitCode::from(run_check(&file, schema.as_deref()))
        }
        Command::Compile { file, schema, out_dir, workflow, bundle, graph } => {
            ExitCode::from(run_compile(
                &file,
                schema.as_deref(),
                out_dir.as_deref(),
                workflow,
                bundle,
                graph.as_deref(),
            ))
        }
        Command::Run { file, server, schema, out_dir, graph, timeout } => {
            ExitCode::from(run_run(
                &file,
                &server,
                schema.as_deref(),
                out_dir.as_deref(),
                graph.as_deref(),
                timeout,
            ))
        }
        Command::Fmt { file, check } => ExitCode::from(run_fmt(&file, check)),
        Command::Decompile { file, schema, out } => ExitCode::from(run_decompile(
            &file,
            schema.as_deref(),
            out.as_deref(),
        )),
        Command::Nodes { command } => ExitCode::from(match command {
            NodesCommand::Sync { server, out } => {
                run_nodes_sync(&server, out.as_deref())
            }
        }),
    }
}

fn run_check(file: &Path, schema_arg: Option<&Path>) -> u8 {
    let schema = match load_schema_set(schema_arg) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let source = match read_source(file) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let (ast, parse_diags) = cfl_syntax::parse_source(&source);
    let mut diags = parse_diags;
    diags.extend(cfl_typeck::check_file(&ast, &schema));
    let diags = prepare_diags(diags);
    if diags.is_empty() {
        println!("{}: ok", file.display());
        return 0;
    }
    let (errors, warnings) = render_diags(file, &source, &diags);
    eprintln!("cfl check: {errors} error(s), {warnings} warning(s)");
    if errors > 0 {
        1
    } else {
        0
    }
}

/// parse → 型検査 → lowering を一括で行い、GraphIR と graph 名を返す。
/// 診断は描画済みで、エラー時は終了コードを Err で返す。
fn build_graph(
    file: &Path,
    schema: &cfl_schema::SchemaSet,
    graph_name: Option<&str>,
) -> Result<(cfl_graph::Graph, String), u8> {
    let source = read_source(file)?;

    let (ast, parse_diags) = cfl_syntax::parse_source(&source);
    let parse_diags = prepare_diags(parse_diags);
    let parse_errors = count_errors(&parse_diags);
    if !parse_diags.is_empty() {
        let (errors, warnings) = render_diags(file, &source, &parse_diags);
        eprintln!("cfl compile: {errors} error(s), {warnings} warning(s)");
    }
    if parse_errors > 0 {
        return Err(1);
    }

    let type_diags = prepare_diags(cfl_typeck::check_file(&ast, schema));
    let type_errors = count_errors(&type_diags);
    if !type_diags.is_empty() {
        let (errors, warnings) = render_diags(file, &source, &type_diags);
        eprintln!("cfl compile: {errors} error(s), {warnings} warning(s)");
    }
    if type_errors > 0 {
        return Err(1);
    }

    // graph 名の解決 (bundle の meta 用)
    let decl_name = ast
        .items
        .iter()
        .filter_map(|i| match i {
            cfl_syntax::ast::Item::Decl(d)
                if d.kind == cfl_syntax::ast::DeclKind::Graph =>
            {
                Some(d.name.clone())
            }
            _ => None,
        })
        .find(|n| graph_name.map(|g| g == n).unwrap_or(true))
        .unwrap_or_else(|| "workflow".to_owned());

    let (graph, lower_diags) = cfl_graph::lower::lower_file(&ast, schema, graph_name);
    let lower_diags = prepare_diags(lower_diags);
    if !lower_diags.is_empty() {
        render_diags(file, &source, &lower_diags);
    }
    let Some(graph) = graph else {
        return Err(1);
    };
    if count_errors(&lower_diags) > 0 {
        return Err(1);
    }
    Ok((graph, decl_name))
}

fn run_compile(
    file: &Path,
    schema_arg: Option<&Path>,
    out_dir_arg: Option<&Path>,
    workflow: bool,
    bundle: bool,
    graph_name: Option<&str>,
) -> u8 {
    let schema = match load_schema_set(schema_arg) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let (graph, decl_name) = match build_graph(file, &schema, graph_name) {
        Ok(v) => v,
        Err(code) => return code,
    };

    let prompt = match cfl_emit::to_prompt_json(&graph) {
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
        match cfl_emit::to_workflow_json(&graph, &schema) {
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

    if bundle {
        match cfl_emit::to_bundle_json(&graph, &schema, &decl_name) {
            Ok(v) => {
                let bundle_path = out_dir.join(format!("{stem}.bundle.json"));
                if let Err(code) = write_json(&bundle_path, &v) {
                    return code;
                }
                println!("{}", bundle_path.display());
            }
            Err(e) => {
                eprintln!("error: bundle emit failed: {e}");
                return 2;
            }
        }
    }
    0
}

fn run_run(
    file: &Path,
    server: &str,
    schema_arg: Option<&Path>,
    out_dir_arg: Option<&Path>,
    graph_name: Option<&str>,
    timeout_secs: Option<u64>,
) -> u8 {
    let schema = match load_schema_set(schema_arg) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let (graph, _decl_name) = match build_graph(file, &schema, graph_name) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let prompt = match cfl_emit::to_prompt_json(&graph) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: emit failed: {e}");
            return 2;
        }
    };

    let client = cfl_client::Client::new(server);
    let timeout_dur = std::time::Duration::from_secs(timeout_secs.unwrap_or(600));
    let mut printed_id = false;
    let entry = match client.submit_and_wait_with_progress(&prompt, timeout_dur, &mut |ev| {
        match ev {
            cfl_client::ProgressEvent::Progress { value, max, node, .. } => {
                eprintln!("progress: {value}/{max} node={}", node.as_deref().unwrap_or("?"));
            }
            cfl_client::ProgressEvent::Executing { node: Some(n), .. } => {
                eprintln!("executing node {n}");
            }
            _ => {}
        }
    }) {
        Ok(entry) => entry,
        Err(cfl_client::ClientError::WebSocket(m)) => {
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
                cfl_client::ClientError::Http(_) => 2,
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

    let out_dir: PathBuf = out_dir_arg
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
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
                let filename = image
                    .get("filename")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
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
                                eprintln!(
                                    "error: cannot write {}: {e}",
                                    path.display()
                                );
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
    match cfl_fmt::format_source(&source) {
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

fn run_decompile(file: &Path, schema_arg: Option<&Path>, out_arg: Option<&Path>) -> u8 {
    let schema = match load_schema_set(schema_arg) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let text = match std::fs::read_to_string(file) {
        Ok(s) => s,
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
    let is_workflow = value.get("nodes").is_some();
    let result = if is_workflow {
        cfl_decompile::decompile_workflow_json(&value, &schema)
    } else {
        cfl_decompile::decompile_prompt_json(&value, &schema)
    };
    let source = match result {
        Ok(s) => s,
        Err(diags) => {
            for d in &diags {
                eprintln!("error[{}] {}", d.code, d.message);
            }
            return 1;
        }
    };
    let out_path: PathBuf = match out_arg {
        Some(p) => p.to_path_buf(),
        None => file.with_extension("cfl"),
    };
    match std::fs::write(&out_path, &source) {
        Ok(()) => {
            println!("{}", out_path.display());
            0
        }
        Err(e) => {
            eprintln!("error: cannot write {}: {e}", out_path.display());
            2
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
    let schema = cfl_schema::normalize_object_info(&value);
    let fp = schema.fingerprint();

    let out: PathBuf = out_arg
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("comfyui.object_info.json"));

    // 既存ファイルとの fingerprint 差分 (02 §4.4)
    let mut unchanged = false;
    if let Ok(old_text) = std::fs::read_to_string(&out) {
        if let Ok(old_json) = serde_json::from_str::<serde_json::Value>(&old_text) {
            unchanged = cfl_schema::normalize_object_info(&old_json).fingerprint() == fp;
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

fn count_errors(diags: &[cfl_syntax::Diagnostic]) -> usize {
    diags
        .iter()
        .filter(|d| d.severity == cfl_syntax::Severity::Error)
        .count()
}

fn prepare_diags(mut diags: Vec<cfl_syntax::Diagnostic>) -> Vec<cfl_syntax::Diagnostic> {
    let mut seen: HashSet<(String, usize, usize, String)> = HashSet::new();
    diags.retain(|d| {
        seen.insert((d.code.clone(), d.span.start, d.span.end, d.message.clone()))
    });
    diags.sort_by_key(|d| (d.span.start, d.code.clone()));
    diags
}

fn render_diags(file: &Path, source: &str, diags: &[cfl_syntax::Diagnostic]) -> (u32, u32) {
    let mut files = SimpleFiles::new();
    let file_id = files.add(file.display().to_string(), source.to_owned());
    let stderr = StandardStream::stderr(ColorChoice::Auto);
    let mut writer = stderr.lock();
    let mut errors = 0u32;
    let mut warnings = 0u32;
    for d in diags {
        let is_error = d.severity == cfl_syntax::Severity::Error;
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

fn load_schema_set(schema_arg: Option<&Path>) -> Result<cfl_schema::SchemaSet, u8> {
    let schema_path = resolve_schema_path(schema_arg);
    match load_schema(&schema_path) {
        Ok(v) => Ok(cfl_schema::normalize_object_info(&v)),
        Err(msg) => {
            eprintln!("error[CF0501] {msg}");
            eprintln!(
                "  = help: run `cfl nodes sync --server <url>` or pass --schema <object_info.json>"
            );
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
    if let Ok(env) = std::env::var("CFL_OBJECT_INFO") {
        if !env.is_empty() {
            return PathBuf::from(env);
        }
    }
    PathBuf::from("comfyui.object_info.json")
}

fn load_schema(path: &Path) -> Result<serde_json::Value, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("schema not found at {} ({e})", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|e| format!("invalid schema JSON at {} ({e})", path.display()))
}

fn clamp_span(span: cfl_syntax::Span, len: usize) -> (usize, usize) {
    let start = span.start.min(len);
    let mut end = span.end.min(len);
    if end <= start && start < len {
        end = start + 1;
    }
    (start, end)
}

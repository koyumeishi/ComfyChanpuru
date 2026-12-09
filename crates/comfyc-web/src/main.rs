//! `comfyc-web`: ComfyChanpuru の Web アプリ。
//!
//! - `/` — ComfyChanpuru Editor: `.chanpuru` を編集し、サーバ側で検査・コンパイルして
//!   prompt/workflow/bundle JSON を表示、ComfyUI へ投入・実行できる小型エディタ。
//! - `/generate` — bundle.json の param フォームから生成するアプリ (M5 v0)。
//!
//! 実行はサーバ側 (`comfyc-client`) 経由で行うためブラウザの CORS に依存しない。
//! 投入はジョブとして別スレッドで実行し、`GET /api/jobs/<id>` で進捗を引く。
//!
//! 起動: `comfyc-web [--host 127.0.0.1] [--port 8765] [--schema <object_info.json>]`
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
#[command(name = "comfyc-web", version, about = "ComfyChanpuru web app: editor + bundle generator")]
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
}

/// アプリ共有状態。
struct State {
    schema: Arc<Mutex<Option<Arc<comfyc_schema::SchemaSet>>>>,
    schema_path: Option<PathBuf>,
    jobs: Arc<Mutex<HashMap<String, Arc<Mutex<Job>>>>>,
    job_seq: AtomicU64,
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
}

fn main() {
    let args = Args::parse();
    let (schema, schema_path) = load_initial_schema(args.schema.as_deref());
    let state = Arc::new(State {
        schema: Arc::new(Mutex::new(schema)),
        schema_path,
        jobs: Arc::new(Mutex::new(HashMap::new())),
        job_seq: AtomicU64::new(0),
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
    if let Ok(env) = std::env::var("COMFYC_OBJECT_INFO")
        .or_else(|_| std::env::var("CFL_OBJECT_INFO"))
    {
        if !env.is_empty() {
            candidates.push(PathBuf::from(env));
        }
    }
    candidates.push(PathBuf::from("comfyui.object_info.json"));
    candidates.push(PathBuf::from("docs/research/fixtures/object_info.json"));
    // exe の2階層上 (crates/comfyc-web → リポジトリルート) も見る
    if let Ok(exe) = std::env::current_exe() {
        if let Some(root) = exe.parent().and_then(|p| p.parent()).and_then(|p| p.parent()) {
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
        (Method::Get, "/api/node") => handle_node_detail(request, state, &query),
        (Method::Get, "/api/samples") => handle_samples(request),
        (Method::Get, "/api/library") => handle_library(request, state),
        (Method::Get, "/api/view") => handle_view(request, state, &query),
        (Method::Post, "/api/nodes/sync") => handle_nodes_sync(request, state),
        (Method::Post, "/api/schema") => handle_schema_upload(request, state),
        (Method::Get, "/api/schema") => handle_schema_info(request, state),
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

fn respond_text(request: Request, status: u16, content_type: &str, body: &str) {
    let header = Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes()).unwrap();
    let resp = Response::from_string(body.to_owned())
        .with_status_code(status)
        .with_header(header);
    let _ = request.respond(resp);
}

fn respond_json(request: Request, status: u16, value: Value) {
    let body = value.to_string();
    respond_text(request, status, "application/json", &body);
}

// ---------------------------------------------------------------------------
// 既存 API: bundle への param 適用
// ---------------------------------------------------------------------------

fn handle_patch(mut request: Request) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let Some(bundle) = parsed.get("bundle") else {
        respond_json(request, 400, json!({"error": "missing `bundle`"}));
        return;
    };
    let empty = serde_json::Map::new();
    let values = parsed.get("values").and_then(Value::as_object).unwrap_or(&empty);
    match comfyc_client::apply_params(bundle, values) {
        Ok(prompt) => respond_json(request, 200, prompt),
        Err(msg) => respond_json(request, 400, json!({"error": msg})),
    }
}

// ---------------------------------------------------------------------------
// 診断 JSON 化 (CLI の prepare_diags + 位置情報)
// ---------------------------------------------------------------------------

/// バイトオフセット → (行, 列) (いずれも 1 始まり、列は文字数)。
fn line_col(source: &str, offset: usize) -> (usize, usize) {
    let upto = &source[..offset.min(source.len())];
    let line = upto.matches('\n').count() + 1;
    let col = upto.rsplit('\n').next().map(|s| s.chars().count() + 1).unwrap_or(1);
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

fn prepare_diags(
    mut diags: Vec<comfyc_syntax::Diagnostic>,
) -> Vec<comfyc_syntax::Diagnostic> {
    let mut seen: HashSet<(String, usize, usize, String)> = HashSet::new();
    diags.retain(|d| {
        seen.insert((d.code.clone(), d.span.start, d.span.end, d.message.clone()))
    });
    diags.sort_by_key(|d| (d.span.start, d.code.clone()));
    diags
}

fn diags_to_json(diags: &[comfyc_syntax::Diagnostic], source: &str) -> Vec<Value> {
    diags.iter().map(|d| diag_json(d, source)).collect()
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
    bundle: Option<Value>,
    graph_name: String,
    warnings: Vec<comfyc_syntax::Diagnostic>,
}

fn compile_source(
    source: &str,
    schema: &comfyc_schema::SchemaSet,
    graph_name: Option<&str>,
    want_workflow: bool,
    want_bundle: bool,
) -> Result<CompileOk, Vec<comfyc_syntax::Diagnostic>> {
    let (ast, parse_diags) = comfyc_syntax::parse_source(source);
    let parse_diags = prepare_diags(parse_diags);
    if has_errors(&parse_diags) {
        return Err(parse_diags);
    }

    let type_diags = prepare_diags(comfyc_typeck::check_file(&ast, schema));
    if has_errors(&type_diags) {
        return Err(type_diags);
    }

    // graph 名の解決 (bundle の meta 用) — CLI と同じ規則
    let decl_name = ast
        .items
        .iter()
        .filter_map(|i| match i {
            comfyc_syntax::ast::Item::Decl(d)
                if d.kind == comfyc_syntax::ast::DeclKind::Graph =>
            {
                Some(d.name.clone())
            }
            _ => None,
        })
        .find(|n| graph_name.map(|g| g == n).unwrap_or(true))
        .unwrap_or_else(|| "workflow".to_owned());

    let (graph, lower_diags) = comfyc_graph::lower::lower_file(&ast, schema, graph_name);
    let lower_diags = prepare_diags(lower_diags);
    let Some(graph) = graph else {
        return Err(lower_diags);
    };
    if has_errors(&lower_diags) {
        return Err(lower_diags);
    }

    let prompt = comfyc_emit::to_prompt_json(&graph).map_err(|e| {
        vec![comfyc_syntax::Diagnostic::error(
            "CCP0502",
            comfyc_syntax::Span::new(0, 0),
            format!("emit failed: {e}"),
        )]
    })?;

    let workflow = if want_workflow {
        Some(comfyc_emit::to_workflow_json(&graph, schema).map_err(|e| {
            vec![comfyc_syntax::Diagnostic::error(
                "CCP0502",
                comfyc_syntax::Span::new(0, 0),
                format!("workflow emit failed: {e}"),
            )]
        })?)
    } else {
        None
    };

    let bundle = if want_bundle {
        Some(comfyc_emit::to_bundle_json(&graph, schema, &decl_name).map_err(|e| {
            vec![comfyc_syntax::Diagnostic::error(
                "CCP0502",
                comfyc_syntax::Span::new(0, 0),
                format!("bundle emit failed: {e}"),
            )]
        })?)
    } else {
        None
    };

    Ok(CompileOk {
        prompt,
        workflow,
        bundle,
        graph_name: decl_name,
        warnings: lower_diags,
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
    let mut diags = parse_diags;
    let schema = current_schema(state);
    if let Some(schema) = &schema {
        diags.extend(comfyc_typeck::check_file(&ast, schema));
    }
    let diags = prepare_diags(diags);
    let errors = diags
        .iter()
        .filter(|d| matches!(d.severity, comfyc_syntax::Severity::Error))
        .count();
    respond_json(
        request,
        200,
        json!({
            "diagnostics": diags_to_json(&diags, source),
            "errors": errors,
            "warnings": diags.len() - errors,
            "hasSchema": schema.is_some(),
            "classCount": schema.as_ref().map(|s| s.len()).unwrap_or(0),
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
    let want_workflow = parsed.get("workflow").and_then(Value::as_bool).unwrap_or(false);
    let want_bundle = parsed.get("bundle").and_then(Value::as_bool).unwrap_or(false);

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

    match compile_source(source, &schema, graph_name, want_workflow, want_bundle) {
        Ok(ok) => {
            let mut body = json!({
                "prompt": ok.prompt,
                "graphName": ok.graph_name,
                "diagnostics": diags_to_json(&ok.warnings, source),
            });
            if let Some(w) = ok.workflow {
                body["workflow"] = w;
            }
            if let Some(b) = ok.bundle {
                body["bundle"] = b;
            }
            respond_json(request, 200, body);
        }
        Err(diags) => {
            respond_json(
                request,
                400,
                json!({
                    "error": "compile failed",
                    "diagnostics": diags_to_json(&diags, source),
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
    let offset = parsed
        .get("offset")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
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

fn schema_const_plain(v: &comfyc_schema::ConstValue) -> Value {
    use comfyc_schema::ConstValue as C;
    match v {
        C::Int(n) => json!(n),
        C::Float(f) => serde_json::Number::from_f64(*f)
            .map_or(Value::Null, Value::Number),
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
        respond_json(request, 404, json!({"error": format!("unknown node class: {name}")}));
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
        respond_json(request, 400, json!({"error": "missing `server`", "diagnostics": []}));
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

    let compiled = match compile_source(&source, &schema, graph_name.as_deref(), false, false) {
        Ok(ok) => ok,
        Err(diags) => {
            respond_json(
                request,
                400,
                json!({
                    "error": "compile failed",
                    "diagnostics": diags_to_json(&diags, &source),
                }),
            );
            return;
        }
    };

    let job_id = spawn_run_job(state, server, compiled.prompt, timeout_secs);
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
) -> String {
    let seq = state.job_seq.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let job_id = format!("job-{seq}-{nanos}");
    let job = Arc::new(Mutex::new(Job {
        status: "running",
        message: "submitting…".to_owned(),
        server: server.clone(),
        ..Job::default()
    }));
    state
        .jobs
        .lock()
        .unwrap()
        .insert(job_id.clone(), job.clone());
    std::thread::spawn(move || {
        run_job(job, server, prompt, Duration::from_secs(timeout_secs));
    });
    job_id
}

/// generate ページ用: 既存 prompt JSON をそのまま ComfyUI へ投入する。
/// Body: `{prompt, server, timeoutSecs?}`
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
        respond_json(request, 400, json!({"error": "`prompt` must be a non-empty object"}));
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
    let job_id = spawn_run_job(state, server, prompt, timeout_secs);
    respond_json(request, 202, json!({"jobId": job_id, "status": "running"}));
}

fn set_job<F: FnOnce(&mut Job)>(job: &Arc<Mutex<Job>>, f: F) {
    let mut j = job.lock().unwrap();
    f(&mut j);
}

fn run_job(job: Arc<Mutex<Job>>, server: String, prompt: Value, timeout: Duration) {
    let client = comfyc_client::Client::new(server);
    let progress_job = job.clone();
    let result = client.submit_and_wait_with_progress(&prompt, timeout, &mut |ev| {
        let mut j = progress_job.lock().unwrap();
        match ev {
            comfyc_client::ProgressEvent::Progress { value, max, node, prompt_id } => {
                j.progress = Some(json!({"value": value, "max": max, "node": node}));
                j.message = format!("running {value}/{max}");
                if let Some(pid) = prompt_id {
                    j.prompt_id = Some(pid.clone());
                }
            }
            comfyc_client::ProgressEvent::Executing { node: Some(n), prompt_id } => {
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
            set_job(&job, |j| j.message = "websocket unavailable; falling back to polling".to_owned());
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

fn job_to_json(job_id: &str, job: &Job) -> Value {
    let mut images = Vec::new();
    if let Some(entry) = &job.entry {
        if let Some(outputs) = entry.get("outputs").and_then(Value::as_object) {
            for node_out in outputs.values() {
                let Some(list) = node_out.get("images").and_then(Value::as_array) else {
                    continue;
                };
                for image in list {
                    let filename = image.get("filename").and_then(Value::as_str).unwrap_or("");
                    if filename.is_empty() {
                        continue;
                    }
                    let subfolder = image.get("subfolder").and_then(Value::as_str).unwrap_or("");
                    let ty = image.get("type").and_then(Value::as_str).unwrap_or("output");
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
                        "url": url,
                    }));
                }
            }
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

/// `GET /api/view?job=<id>&filename=<name>&subfolder=<sub>&type=<type>`
/// ジョブが投げた先の ComfyUI の `/view` をプロキシしてバイト列を返す。
fn handle_view(request: Request, state: &State, query: &str) {
    let params: HashMap<String, String> = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_owned(), percent_decode(v)))
        .collect();
    let job_id = params.get("job").map(String::as_str).unwrap_or("");
    let filename = params.get("filename").map(String::as_str).unwrap_or("");
    if job_id.is_empty() || filename.is_empty() {
        respond_text(request, 400, "text/plain; charset=utf-8", "missing job/filename");
        return;
    }
    let server = {
        let jobs = state.jobs.lock().unwrap();
        jobs.get(job_id).map(|j| j.lock().unwrap().server.clone())
    };
    let Some(server) = server else {
        respond_text(request, 404, "text/plain; charset=utf-8", "job not found");
        return;
    };
    let subfolder = params.get("subfolder").map(String::as_str).unwrap_or("");
    let ty = params.get("type").map(String::as_str).unwrap_or("output");
    let client = comfyc_client::Client::new(server);
    match client.download_view(filename, subfolder, ty) {
        Ok(bytes) => {
            let header = Header::from_bytes(
                &b"Content-Type"[..],
                content_type_for(filename).as_bytes(),
            )
            .unwrap();
            let resp = Response::from_data(bytes).with_header(header);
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
        };
        let v = job_to_json("job-1", &job);
        assert_eq!(v["status"], "succeeded");
        assert_eq!(v["images"][0]["filename"], "a 1.png");
        assert_eq!(
            v["images"][0]["url"],
            "/api/view?job=job-1&filename=a%201.png&subfolder=sub&type=output"
        );
    }
}

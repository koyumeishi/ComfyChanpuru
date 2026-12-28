use super::*;
use crate::http::{read_json, respond_json};
use serde_json::{json, Value};
use std::path::PathBuf;
use tiny_http::Request;

// ---------------------------------------------------------------------------
// 診断 JSON 化 (CLI の prepare_diags + 位置情報)
// ---------------------------------------------------------------------------

/// バイトオフセット → (行, 列) (いずれも 1 始まり、列は文字数)。
pub(crate) fn line_col(source: &str, offset: usize) -> (usize, usize) {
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

pub(crate) fn diag_json(d: &comfyc_syntax::Diagnostic, source: &str) -> Value {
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

pub(crate) fn prepare_diags(
    mut diags: Vec<comfyc_syntax::Diagnostic>,
) -> Vec<comfyc_syntax::Diagnostic> {
    let mut seen: HashSet<(String, usize, usize, String)> = HashSet::new();
    diags.retain(|d| seen.insert((d.code.clone(), d.span.start, d.span.end, d.message.clone())));
    diags.sort_by_key(|d| (d.span.start, d.code.clone()));
    diags
}

pub(crate) fn diags_to_json(diags: &[comfyc_syntax::Diagnostic], source: &str) -> Vec<Value> {
    diags.iter().map(|d| diag_json(d, source)).collect()
}

// ---------------------------------------------------------------------------
// 複数ファイルプロジェクト (Web): 編集バッファをエントリとして仮想ファイル化し、
// 依存モジュールをディスクから読み込む (仕様 §11)
// ---------------------------------------------------------------------------

/// 診断1件 (ファイル帰属つき)。`file` が None の診断は編集バッファ (エントリ) を指し、
/// Some の診断は依存モジュールファイルの診断 (行列はそのファイル基準)。
pub(crate) struct WebDiag {
    pub(crate) code: String,
    pub(crate) message: String,
    pub(crate) is_error: bool,
    pub(crate) file: Option<String>,
    pub(crate) text: String,
    pub(crate) span: comfyc_syntax::Span,
}

impl WebDiag {
    pub(crate) fn buffer(d: &comfyc_syntax::Diagnostic, source: &str) -> Self {
        WebDiag {
            code: d.code.clone(),
            message: d.message.clone(),
            is_error: d.severity == comfyc_syntax::Severity::Error,
            file: None,
            text: source.to_owned(),
            span: d.span,
        }
    }

    pub(crate) fn to_json(&self) -> Value {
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

pub(crate) fn web_diags_to_json(diags: &[WebDiag]) -> Vec<Value> {
    diags.iter().map(|d| d.to_json()).collect()
}

/// 重複を取り除き (ファイル, 位置, コード) 順に並べる。
pub(crate) fn dedup_web_diags(mut diags: Vec<WebDiag>) -> Vec<WebDiag> {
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

pub(crate) fn buffer_diags(diags: &[comfyc_syntax::Diagnostic], source: &str) -> Vec<WebDiag> {
    diags.iter().map(|d| WebDiag::buffer(d, source)).collect()
}

/// プロジェクトのパース+ローダ診断 (元ファイル基準の Span) を WebDiag 化する。
pub(crate) fn project_file_diags(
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
pub(crate) fn project_shifted_diags(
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
pub(crate) fn has_user_modules(ast: &comfyc_syntax::ast::File) -> bool {
    ast.items.iter().any(|i| {
        matches!(i, comfyc_syntax::ast::Item::Use(u) if !comfyc_project::is_builtin_namespace(&u.path))
    })
}

/// 1リクエスト分のプロジェクト文脈 (リクエストの指定をサーバ設定より優先する)。
pub(crate) struct ProjectContext {
    pub(crate) dir: Option<PathBuf>,
    pub(crate) lib_paths: Vec<PathBuf>,
    pub(crate) filename: Option<String>,
}

impl ProjectContext {
    pub(crate) fn from_request(parsed: &Value, state: &State) -> Self {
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
        let mut ctx = ProjectContext {
            dir,
            lib_paths,
            filename,
        };
        // 制限モード: リクエスト指定のプロジェクト/lib が許可領域外なら
        // 設定済みの値へ戻す (lib は許可分だけ残す)。
        if state.restrict_fs {
            let settings_dir = settings.dir.clone();
            drop(settings);
            let policy = crate::current_policy(state);
            if let Some(d) = &ctx.dir {
                if policy.check_read(d).is_err() {
                    ctx.dir = settings_dir.filter(|d| policy.check_read(d).is_ok());
                }
            }
            ctx.lib_paths.retain(|p| policy.check_read(p).is_ok());
        }
        ctx
    }
}

/// エントリの仮想ファイル名をベース名に落とす (パストラバーサル防止)。
pub(crate) fn sanitize_entry_filename(name: &str) -> String {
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
pub(crate) fn virtual_entry_path(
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
pub(crate) fn relative_module_path(
    entry_dir: &std::path::Path,
    module_path: &std::path::Path,
) -> String {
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

pub(crate) fn emit_web_diag(message: String, source: &str) -> WebDiag {
    WebDiag::buffer(
        &comfyc_syntax::Diagnostic::error("CCP0502", comfyc_syntax::Span::new(0, 0), message),
        source,
    )
}

pub(crate) fn handle_get_project(request: Request, state: &State) {
    let settings = state.project.lock().unwrap();
    let user_dir = state.dirs.lock().unwrap().user_dir.clone();
    respond_json(
        request,
        200,
        json!({
            "projectDir": settings.dir.as_ref().map(|p| p.display().to_string()),
            "libPaths": settings.lib_paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "userDir": user_dir.map(|p| p.display().to_string()),
        }),
    );
}

pub(crate) fn handle_set_project(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let mut settings = state.project.lock().unwrap();
    // 制限モードではポリシー外のディレクトリ設定を拒否する
    // (設定ロックを保持したまま current_policy は呼べないため、
    //  固定ディレクトリから直接ポリシーを組み立てる)。
    let restrict_policy = state.restrict_fs.then(|| {
        let dirs = crate::dirs_snapshot(state);
        let mut servers = vec![state.ext.server.clone()];
        servers.extend(state.ext.allow_servers.iter().cloned());
        comfyc_dirs::AccessPolicy::from_dirs(&dirs, &settings.lib_paths, &[], &servers)
    });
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
                if let Some(policy) = &restrict_policy {
                    if let Err(e) = policy.check_read(&p) {
                        respond_json(request, 403, json!({"error": e}));
                        return;
                    }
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
            if let Some(policy) = &restrict_policy {
                if let Err(e) = policy.check_read(&p) {
                    respond_json(request, 403, json!({"error": e}));
                    return;
                }
            }
            out.push(p);
        }
        settings.lib_paths = out;
    }
    let resp = json!({
        "projectDir": settings.dir.as_ref().map(|p| p.display().to_string()),
        "libPaths": settings.lib_paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        "userDir": state.dirs.lock().unwrap().user_dir.as_ref().map(|p| p.display().to_string()),
    });
    let new_dir = settings.dir.clone();
    drop(settings);
    // 設定をユーザー directory の config.json へ永続化する (次回起動時の既定になる)。
    if let Some(user_dir) = crate::user_dir_snapshot(state) {
        crate::store_config_project_dir(&user_dir, new_dir.as_deref());
    }
    respond_json(request, 200, resp);
}

pub(crate) fn has_errors(diags: &[comfyc_syntax::Diagnostic]) -> bool {
    diags
        .iter()
        .any(|d| matches!(d.severity, comfyc_syntax::Severity::Error))
}

// ---------------------------------------------------------------------------
// コンパイルパイプライン (CLI の build_graph と同等、診断はデータで返す)
// ---------------------------------------------------------------------------

pub(crate) struct CompileOk {
    pub(crate) prompt: Value,
    pub(crate) workflow: Option<Value>,
    /// issue #40: graph を含まない form 定義 (recipe.json の後継)。
    pub(crate) descriptor: Option<Value>,
    pub(crate) graph_name: String,
    pub(crate) warnings: Vec<WebDiag>,
}

/// コンパイル入口: ユーザー モジュールを含みプロジェクトディレクトリが決まっていれば
/// 複数ファイルとして読み込み (compile_project)、それ以外は単一ファイル経路
/// (compile_source_single。モジュール参照時は型検査側が CCP0204 で案内する)。
pub(crate) fn compile_source(
    source: &str,
    schema: &comfyc_schema::SchemaSet,
    graph_name: Option<&str>,
    want_workflow: bool,
    want_descriptor: bool,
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
                want_descriptor,
                ctx,
                dir,
            );
        }
    }
    compile_source_single(source, schema, graph_name, want_workflow, want_descriptor)
}

/// 編集バッファをエントリとして依存モジュールを読み込みコンパイルする。
#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_project(
    source: &str,
    entry_ast: &comfyc_syntax::ast::File,
    schema: &comfyc_schema::SchemaSet,
    graph_name: Option<&str>,
    want_workflow: bool,
    want_descriptor: bool,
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
    let descriptor = if want_descriptor {
        let mut descriptor =
            comfyc_emit::to_descriptor_with_source(&graph, schema, &decl_name, Some(embed.clone()))
                .map_err(|e| {
                    vec![emit_web_diag(
                        format!("descriptor emit failed: {e}"),
                        source,
                    )]
                })?;
        annotate_seed_modes(&project.merged, &decl_name, &mut descriptor);
        Some(descriptor)
    } else {
        None
    };
    Ok(CompileOk {
        prompt,
        workflow,
        descriptor,
        graph_name: decl_name,
        warnings: lower_web,
    })
}

pub(crate) fn compile_source_single(
    source: &str,
    schema: &comfyc_schema::SchemaSet,
    graph_name: Option<&str>,
    want_workflow: bool,
    want_descriptor: bool,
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

    let descriptor = if want_descriptor {
        let mut descriptor =
            comfyc_emit::to_descriptor_with_source(&graph, schema, &decl_name, Some(embed.clone()))
                .map_err(|e| {
                    vec![emit_web_diag(
                        format!("descriptor emit failed: {e}"),
                        source,
                    )]
                })?;
        annotate_seed_modes(&ast, &decl_name, &mut descriptor);
        Some(descriptor)
    } else {
        None
    };

    Ok(CompileOk {
        prompt,
        workflow,
        descriptor,
        graph_name: decl_name,
        warnings: buffer_diags(&lower_diags, source),
    })
}

/// `.chanpuru` を既定値で compile し、descriptor を返す (generate の form 定義用)。
pub(crate) fn compile_source_descriptor(
    source: &str,
    schema: &comfyc_schema::SchemaSet,
    ctx: &ProjectContext,
) -> Result<(String, Value), Vec<WebDiag>> {
    let ok = compile_source(source, schema, None, false, true, ctx)?;
    let descriptor = ok.descriptor.ok_or_else(|| {
        vec![emit_web_diag(
            "descriptor emit produced nothing".into(),
            source,
        )]
    })?;
    Ok((ok.graph_name, descriptor))
}

/// GraphIR stores seed defaults as numeric values, so preserve the source's
/// `random` / `fixed(...)` / `increment(...)` choice in the form descriptor.
pub(crate) fn annotate_seed_modes(
    file: &comfyc_syntax::ast::File,
    graph_name: &str,
    descriptor: &mut Value,
) {
    use comfyc_syntax::ast::{DeclKind, ExprKind, Item, TypeKind};

    let Some(decl) = file.items.iter().find_map(|item| match item {
        Item::Decl(decl) if decl.kind == DeclKind::Graph && decl.name == graph_name => Some(decl),
        _ => None,
    }) else {
        return;
    };
    let Some(params) = descriptor.get_mut("params").and_then(Value::as_array_mut) else {
        return;
    };
    for param in &decl.params {
        if !matches!(&param.ty.kind, TypeKind::Name(name) if name.eq_ignore_ascii_case("seed")) {
            continue;
        }
        let mode = match &param.default {
            None => "random",
            Some(expr) => match &expr.kind {
                ExprKind::Ident(name) if name == "random" => "random",
                ExprKind::Call { callee, .. } => match &callee.kind {
                    ExprKind::Ident(name) if name == "increment" => "increment",
                    _ => "fixed",
                },
                _ => "fixed",
            },
        };
        if let Some(entry) = params
            .iter_mut()
            .find(|entry| entry.get("name").and_then(Value::as_str) == Some(param.name.as_str()))
        {
            entry["seed_mode"] = json!(mode);
        }
    }
}

/// `control: "randomize"` 相当の seed param (既定値なし、または `= random`)。
pub(crate) fn is_randomize_seed(p: &comfyc_syntax::ast::Param) -> bool {
    matches!(&p.ty.kind, comfyc_syntax::ast::TypeKind::Name(n) if n.eq_ignore_ascii_case("seed"))
        && p.default.as_ref().is_none_or(
            |e| matches!(&e.kind, comfyc_syntax::ast::ExprKind::Ident(n) if n == "random"),
        )
}

/// `.chanpuru` ソースを values で既定値置換して compile する (issue #40)。
/// prompt と descriptor を返す。エラー時は診断 JSON の配列を返す。
pub(crate) fn compile_source_with_values(
    source: &str,
    schema: &comfyc_schema::SchemaSet,
    graph_name: Option<&str>,
    ctx: &ProjectContext,
    values: &comfyc_graph::lower::ParamValues,
) -> Result<(Value, Value), Vec<Value>> {
    let mut values = values.clone();
    let (ast, parse_diags) = comfyc_syntax::parse_source(source);
    let parse_diags = prepare_diags(parse_diags);
    if has_errors(&parse_diags) {
        return Err(parse_diags.iter().map(|d| diag_json(d, source)).collect());
    }
    let merged = if has_user_modules(&ast) {
        let dir = ctx.dir.clone().ok_or_else(|| {
            vec![
                json!({"code": "CCP0204", "message": "module imports require a project directory"}),
            ]
        })?;
        let entry = virtual_entry_path(&dir, ctx, &ast);
        let project =
            comfyc_project::load_project_from_source(entry, source.to_owned(), &ctx.lib_paths);
        if project.has_errors() {
            return Err(project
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
                .collect());
        }
        project.merged.clone()
    } else {
        ast
    };
    let chosen = merged.items.iter().find_map(|i| match i {
        comfyc_syntax::ast::Item::Decl(d)
            if d.kind == comfyc_syntax::ast::DeclKind::Graph
                && graph_name.map(|n| n == d.name).unwrap_or(true) =>
        {
            Some(d.name.clone())
        }
        _ => None,
    });
    let type_diags = prepare_diags(comfyc_typeck::check_file(&merged, schema));
    if type_diags
        .iter()
        .any(|d| d.severity == comfyc_syntax::Severity::Error)
    {
        return Err(type_diags.iter().map(|d| diag_json(d, source)).collect());
    }
    for item in &merged.items {
        let comfyc_syntax::ast::Item::Decl(decl) = item else {
            continue;
        };
        if decl.kind != comfyc_syntax::ast::DeclKind::Graph {
            continue;
        }
        for p in &decl.params {
            if !values.contains_key(&p.name) && is_randomize_seed(p) {
                values.insert(p.name.clone(), json!(crate::jobs::random_seed()));
            }
        }
    }
    let (graph, lower_diags) =
        comfyc_graph::lower::lower_file_with_values(&merged, schema, graph_name, &values);
    let lower_diags = prepare_diags(lower_diags);
    if lower_diags
        .iter()
        .any(|d| d.severity == comfyc_syntax::Severity::Error)
    {
        return Err(lower_diags.iter().map(|d| diag_json(d, source)).collect());
    }
    let Some(graph) = graph else {
        return Err(lower_diags.iter().map(|d| diag_json(d, source)).collect());
    };
    let name = chosen.unwrap_or_else(|| "workflow".to_owned());
    let prompt = comfyc_emit::to_prompt_json_with_schema(&graph, Some(schema))
        .map_err(|e| vec![json!({"code": "CCP0000", "message": format!("emit failed: {e}")})])?;
    let mut descriptor = comfyc_emit::to_descriptor(&graph, schema, &name).map_err(|e| {
        vec![json!({"code": "CCP0000", "message": format!("descriptor emit failed: {e}")})]
    })?;
    annotate_seed_modes(&merged, &name, &mut descriptor);
    Ok((prompt, descriptor))
}

pub(crate) fn current_schema(state: &State) -> Option<Arc<comfyc_schema::SchemaSet>> {
    state.schema.lock().unwrap().clone()
}

// ---------------------------------------------------------------------------
// API: check / compile / format
// ---------------------------------------------------------------------------

pub(crate) fn handle_check(mut request: Request, state: &State) {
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

/// プロジェクトディレクトリ (とライブラリ探索パス) 配下の `*.chanpuru` の
/// 内容指紋。エントリ以外の依存ファイルが変わってもキャッシュが効かない
/// ようにする。読めない/大きすぎる場合は None (キャッシュしない)。
pub(crate) fn project_files_fingerprint(dirs: &[&std::path::Path]) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut stack: Vec<PathBuf> = dirs.iter().map(|d| d.to_path_buf()).collect();
    // symlink の循環で無限に辿らないよう訪問済みを覚える。
    let mut visited: HashSet<PathBuf> = HashSet::new();
    while let Some(dir) = stack.pop() {
        if !visited.insert(comfyc_dirs::normalize_path(&dir)) {
            continue;
        }
        let entries = std::fs::read_dir(&dir).ok()?;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                // 隠しディレクトリ (.git 等) は辿らない
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !name.starts_with('.') {
                    stack.push(p);
                }
            } else if p.extension().map(|e| e == "chanpuru").unwrap_or(false) {
                paths.push(p);
            }
        }
        if paths.len() > 512 {
            return None;
        }
    }
    paths.sort();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for p in paths {
        let bytes = std::fs::read(&p).ok()?;
        if bytes.len() > 1_000_000 {
            return None;
        }
        p.to_string_lossy().hash(&mut hasher);
        bytes.hash(&mut hasher);
    }
    Some(hasher.finish())
}

/// コンパイル応答キャッシュのキー。ソース・要求フラグ・プロジェクトファイル群・
/// スキーマ指紋が全て一致するときだけヒットする。
fn compile_cache_key(
    source: &str,
    graph_name: Option<&str>,
    want_workflow: bool,
    want_descriptor: bool,
    ctx: &ProjectContext,
    schema_fingerprint: &str,
) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    graph_name.hash(&mut hasher);
    want_workflow.hash(&mut hasher);
    want_descriptor.hash(&mut hasher);
    schema_fingerprint.hash(&mut hasher);
    let mut dirs: Vec<&std::path::Path> = Vec::new();
    if let Some(d) = &ctx.dir {
        dirs.push(d.as_path());
    }
    for d in &ctx.lib_paths {
        dirs.push(d.as_path());
    }
    if !dirs.is_empty() {
        project_files_fingerprint(&dirs)?.hash(&mut hasher);
    }
    Some(format!("{:016x}", hasher.finish()))
}

pub(crate) fn handle_compile(mut request: Request, state: &State) {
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
    let want_descriptor = parsed
        .get("descriptor")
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
    // 未変更の再ビルド回避: ソース+依存ファイル+スキーマが同一ならキャッシュを返す。
    let cache_key = compile_cache_key(
        source,
        graph_name,
        want_workflow,
        want_descriptor,
        &ctx,
        &schema.fingerprint(),
    );
    if let Some(key) = &cache_key {
        let hit = state.compile_cache.lock().unwrap().get(key).cloned();
        if let Some(body) = hit {
            respond_json(request, 200, body);
            return;
        }
    }
    match compile_source(
        source,
        &schema,
        graph_name,
        want_workflow,
        want_descriptor,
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
            if let Some(d) = ok.descriptor {
                body["descriptor"] = d;
            }
            if let Some(key) = &cache_key {
                let mut cache = state.compile_cache.lock().unwrap();
                if cache.len() > 64 {
                    cache.clear();
                }
                cache.insert(key.clone(), body.clone());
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

pub(crate) fn handle_format(mut request: Request) {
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

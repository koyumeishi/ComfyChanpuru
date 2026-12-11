//! `comfyc-lsp`: ComfyChanpuru 言語サーバ (M3 骨格)。
//!
//! 仕様: `docs/design/02-architecture.md` (LSP 機能表)。
//! v0: initialize / didOpen / didChange (FULL 同期) / didClose / formatting。
//! 診断は開く・編集するたびに再計算して publish する (デバウンスは後続)。
//! スキーマは initialize 時に `$COMFYC_OBJECT_INFO` → `<root>/comfyui.object_info.json`
//! → `./comfyui.object_info.json` の順に探す。見つからなければ構文診断のみ出す。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use tower_lsp_server::jsonrpc::Result;
use tower_lsp_server::ls_types::*;
use tower_lsp_server::{Client, LanguageServer, LspService, Server};
use tokio::sync::Mutex;

use comfyc_lsp::features;
use features::position_at;

struct Backend {
    client: Client,
    documents: Arc<Mutex<HashMap<Uri, String>>>,
    schema: Arc<Mutex<Option<Arc<comfyc_schema::SchemaSet>>>>,
    /// デバウンス用世代カウンタ (uri ごと)
    generations: Arc<Mutex<HashMap<Uri, u32>>>,
}

impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        let root = params
            .workspace_folders
            .as_ref()
            .and_then(|folders| folders.first())
            .map(|f| f.uri.clone());
        let schema = load_schema(root.as_ref());
        let has_schema = schema.is_some();
        *self.schema.lock().await = schema;
        self.client
            .log_message(
                MessageType::INFO,
                if has_schema {
                    "comfyc-lsp: schema loaded (comfyui.object_info.json)"
                } else {
                    "comfyc-lsp: no schema found; publishing syntax diagnostics only (run `comfyc nodes sync`)"
                },
            )
            .await;
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                document_formatting_provider: Some(OneOf::Left(true)),
                completion_provider: Some(CompletionOptions {
                    // `.` でメンバー候補、(`=`/`,`/`(` で引数名・形式名などの文脈候補。
                    trigger_characters: Some(vec![
                        ".".to_owned(),
                        "\"".to_owned(),
                        "(".to_owned(),
                        ",".to_owned(),
                        "=".to_owned(),
                    ]),
                    ..Default::default()
                }),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                signature_help_provider: Some(SignatureHelpOptions {
                    trigger_characters: Some(vec!["(".to_owned(), ",".to_owned()]),
                    retrigger_characters: Some(vec![",".to_owned()]),
                    ..Default::default()
                }),
                definition_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                ..Default::default()
            },
            server_info: Some(ServerInfo {
                name: "comfyc-lsp".to_owned(),
                version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            }),
            ..Default::default()
        })
    }

    async fn initialized(&self, _params: InitializedParams) {}

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let doc = params.text_document;
        self.documents
            .lock()
            .await
            .insert(doc.uri.clone(), doc.text.clone());
        self.check_and_publish(doc.uri, &doc.text, Some(doc.version)).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        // FULL 同期のため最終変更が全文。診断は 150ms デバウンスする。
        let Some(last) = params.content_changes.last() else {
            return;
        };
        let uri = params.text_document.uri.clone();
        let version = params.text_document.version;
        let text = last.text.clone();
        self.documents.lock().await.insert(uri.clone(), text.clone());
        let gen = {
            let mut gens = self.generations.lock().await;
            let entry = gens.entry(uri.clone()).or_insert(0);
            *entry += 1;
            *entry
        };
        let client = self.client.clone();
        let schema = self.schema.clone();
        let generations = self.generations.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            let current = generations.lock().await.get(&uri).copied().unwrap_or(0);
            if current != gen {
                return;
            }
            publish_for(client, schema, uri, &text, Some(version)).await;
        });
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri.clone();
        {
            let mut gens = self.generations.lock().await;
            *gens.entry(uri.clone()).or_insert(0) += 1;
        }
        self.documents.lock().await.remove(&uri);
        self.client.publish_diagnostics(uri, Vec::new(), None).await;
    }

    async fn formatting(
        &self,
        params: DocumentFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>> {
        let uri = params.text_document.uri.clone();
        let text = self.documents.lock().await.get(&uri).cloned();
        let Some(text) = text else {
            return Ok(None);
        };
        match comfyc_fmt::format_source(&text) {
            Ok(formatted) => {
                if formatted == text {
                    return Ok(Some(Vec::new()));
                }
                let end = position_at(&text, text.len());
                Ok(Some(vec![TextEdit {
                    range: Range {
                        start: Position { line: 0, character: 0 },
                        end,
                    },
                    new_text: formatted,
                }]))
            }
            Err(_) => Ok(None),
        }
    }

    async fn completion(
        &self,
        params: CompletionParams,
    ) -> Result<Option<CompletionResponse>> {
        let uri = params.text_document_position.text_document.uri.clone();
        let text = self.documents.lock().await.get(&uri).cloned();
        let Some(text) = text else {
            return Ok(None);
        };
        let offset = features::offset_at(&text, params.text_document_position.position);
        let schema = self.schema.lock().await.clone();
        let items = features::completion_items(&text, offset, schema.as_deref());
        Ok(Some(CompletionResponse::Array(items)))
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = params.text_document_position_params.text_document.uri.clone();
        let text = self.documents.lock().await.get(&uri).cloned();
        let Some(text) = text else {
            return Ok(None);
        };
        let offset =
            features::offset_at(&text, params.text_document_position_params.position);
        let schema = self.schema.lock().await.clone();
        Ok(features::hover_at(&text, offset, schema.as_deref()))
    }

    async fn signature_help(
        &self,
        params: SignatureHelpParams,
    ) -> Result<Option<SignatureHelp>> {
        let uri = params.text_document_position_params.text_document.uri.clone();
        let text = self.documents.lock().await.get(&uri).cloned();
        let Some(text) = text else {
            return Ok(None);
        };
        let offset =
            features::offset_at(&text, params.text_document_position_params.position);
        let schema = self.schema.lock().await.clone();
        Ok(features::signature_help(&text, offset, schema.as_deref()))
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let uri = params.text_document_position_params.text_document.uri.clone();
        let text = self.documents.lock().await.get(&uri).cloned();
        let Some(text) = text else {
            return Ok(None);
        };
        let offset =
            features::offset_at(&text, params.text_document_position_params.position);
        let Some((s, e)) =
            features::definition_at(&text, offset).map(|(s, e)| (s, e))
        else {
            return Ok(None);
        };
        Ok(Some(GotoDefinitionResponse::Scalar(Location {
            uri: uri.clone(),
            range: Range {
                start: features::position_at(&text, s),
                end: features::position_at(&text, e),
            },
        })))
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        let uri = params.text_document.uri.clone();
        let text = self.documents.lock().await.get(&uri).cloned();
        let Some(text) = text else {
            return Ok(None);
        };
        let symbols = features::document_symbols(&text);
        Ok(Some(DocumentSymbolResponse::Nested(symbols)))
    }
}

impl Backend {
    async fn check_and_publish(&self, uri: Uri, text: &str, version: Option<i32>) {
        publish_for(self.client.clone(), self.schema.clone(), uri, text, version).await;
    }
}

/// 診断を計算してクライアントへ公開する (デバウンス経路からも呼ぶ)。
async fn publish_for(
    client: Client,
    schema_store: Arc<Mutex<Option<Arc<comfyc_schema::SchemaSet>>>>,
    uri: Uri,
    text: &str,
    version: Option<i32>,
) {
    let (ast, parse_diags) = comfyc_syntax::parse_source(text);
    let mut diags = parse_diags;
    if let Some(schema) = schema_store.lock().await.clone() {
        diags.extend(comfyc_typeck::check_file(&ast, &schema));
    }
    let mut seen: HashSet<(String, usize, usize, String)> = HashSet::new();
    diags.retain(|d| {
        seen.insert((d.code.clone(), d.span.start, d.span.end, d.message.clone()))
    });
    diags.sort_by_key(|d| (d.span.start, d.code.clone()));
    let lsp_diags: Vec<Diagnostic> =
        diags.iter().map(|d| to_lsp_diagnostic(d, text)).collect();
    client.publish_diagnostics(uri, lsp_diags, version).await;
}

fn load_schema(root_uri: Option<&Uri>) -> Option<Arc<comfyc_schema::SchemaSet>> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    // 旧名 `CFL_OBJECT_INFO` (ComfyFlow 時代) も移行用に受ける。
    if let Ok(env) = std::env::var("COMFYC_OBJECT_INFO")
        .or_else(|_| std::env::var("CFL_OBJECT_INFO"))
    {
        if !env.is_empty() {
            candidates.push(PathBuf::from(env));
        }
    }
    if let Some(root) = root_uri {
        if let Some(p) = root.to_file_path() {
            candidates.push(p.join("comfyui.object_info.json"));
        }
    }
    candidates.push(PathBuf::from("comfyui.object_info.json"));
    for path in candidates {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                return Some(Arc::new(comfyc_schema::normalize_object_info(&v)));
            }
        }
    }
    None
}

fn to_lsp_diagnostic(d: &comfyc_syntax::Diagnostic, source: &str) -> Diagnostic {
    Diagnostic {
        range: Range {
            start: position_at(source, d.span.start),
            end: position_at(source, d.span.end),
        },
        severity: Some(match d.severity {
            comfyc_syntax::Severity::Error => DiagnosticSeverity::ERROR,
            comfyc_syntax::Severity::Warning => DiagnosticSeverity::WARNING,
        }),
        code: Some(NumberOrString::String(d.code.clone())),
        source: Some("comfychanpuru".to_owned()),
        message: d.message.clone(),
        ..Default::default()
    }
}

#[tokio::main]
async fn main() {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    let (service, socket) = LspService::new(|client| Backend {
        client,
        documents: Arc::new(Mutex::new(HashMap::new())),
        schema: Arc::new(Mutex::new(None)),
        generations: Arc::new(Mutex::new(HashMap::new())),
    });
    Server::new(stdin, stdout, socket).serve(service).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_conversion_handles_lines_and_utf16() {
        let src = "ab\n日本語cd\nx";
        // '日' の開始バイト位置
        let offset = src.find('日').unwrap();
        let pos = position_at(src, offset);
        assert_eq!(pos, Position { line: 1, character: 0 });
        // 'c' の位置: 行2列目 (日・本・語は各1単位 → 3)
        let offset_c = src.find('c').unwrap();
        assert_eq!(position_at(src, offset_c), Position { line: 1, character: 3 });
        assert_eq!(position_at(src, src.len()), Position { line: 2, character: 1 });
    }

    #[test]
    fn diagnostic_conversion_carries_code_and_range() {
        let src = "x = 1\ny = 2";
        let d = comfyc_syntax::Diagnostic::error(
            "CCP0307",
            comfyc_syntax::Span::new(10, 11),
            "out of range",
        );
        let lsp = to_lsp_diagnostic(&d, src);
        assert_eq!(lsp.range.start, Position { line: 1, character: 4 });
        assert_eq!(lsp.range.end, Position { line: 1, character: 5 });
        assert_eq!(lsp.code, Some(NumberOrString::String("CCP0307".to_owned())));
        assert_eq!(lsp.severity, Some(DiagnosticSeverity::ERROR));
        assert_eq!(lsp.source.as_deref(), Some("comfychanpuru"));
    }
}

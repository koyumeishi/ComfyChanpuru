//! `comfyc-wasm`: ComfyChanpuru コンパイラの WebAssembly モジュール。
//!
//! GitHub Pages の簡易エディタ (`webapp/`) が `.chanpuru` → `workflow.json`
//! (と `prompt.json`) 変換だけを行うために使う。依存は wasm-bindgen 等を
//! 持ち込まず、素の `extern "C"` ABI (バイト列の受け渡し) のみで構成する
//! ため、ビルドは `cargo build --target wasm32-unknown-unknown` だけで
//! 完結し、実行時の import も不要になる。
//!
//! ABI:
//! - `comfyc_alloc(len) -> *mut u8` / `comfyc_free(ptr, len)`
//! - `comfyc_compile(source_ptr, source_len, schema_ptr, schema_len,
//!    name_ptr, name_len, out_len) -> *mut u8`
//!   - `source` は `.chanpuru` 全文、`schema` は ComfyUI の
//!     `object_info.json` 全文 (schema 未指定なら空でよい)、
//!     `name` は埋め込むファイル名 (任意、既定 `main.chanpuru`)。
//!   - 戻り値は UTF-8 JSON へのポインタ (`out_len` へバイト長を書く)。
//!     成功: `{"ok": true, "workflow": {...}, "prompt": {...}, "graphName": "..."}`
//!     失敗: `{"ok": false, "diagnostics": [{code, message, severity,
//!             "start", "end", "line", "column"}]}` (行列は 1 始まり)
//!   - 解放は `comfyc_free(ptr, out_len)`。
//!
//! 変換は `comfyc-web` の単一ファイル経路 (compile_source_single) と同じ
//! パイプライン: パース → 型検査 → lowering → emit。
//! 複数ファイルプロジェクト (モジュール解決) は対象外 (単一ファイルのみ)。

use serde_json::{json, Value};

/// コンパイル結果 (ホスト側テストからも直接呼べる純粋関数)。
pub fn compile_workflow_json(source: &str, schema_json: &str, filename: &str) -> Value {
    let schema_value: Value = if schema_json.trim().is_empty() {
        json!({})
    } else {
        match serde_json::from_str(schema_json) {
            Ok(v) => v,
            Err(e) => {
                return json!({
                    "ok": false,
                    "diagnostics": [diag_json(
                        "CCP0502", format!("schema JSON is invalid: {e}"), "error", 0, 0, source,
                    )],
                });
            }
        }
    };
    let schema = comfyc_schema::normalize_object_info(&schema_value);
    if schema.is_empty() {
        return json!({
            "ok": false,
            "diagnostics": [diag_json(
                "CCP0502",
                "no node schema loaded (load an object_info.json from your ComfyUI server)".to_owned(),
                "error", 0, 0, source,
            )],
        });
    }

    let (ast, parse_diags) = comfyc_syntax::parse_source(source);
    let mut diags: Vec<comfyc_syntax::Diagnostic> = parse_diags;
    let has_error = |ds: &[comfyc_syntax::Diagnostic]| {
        ds.iter()
            .any(|d| d.severity == comfyc_syntax::Severity::Error)
    };
    if !has_error(&diags) {
        diags.extend(comfyc_typeck::check_file(&ast, &schema));
    }
    if has_error(&diags) {
        return json!({
            "ok": false,
            "diagnostics": dedup_diags(&diags, source),
        });
    }

    // graph 名の解決 (comfyc-web / CLI と同規則: 省略時は最初の graph 宣言)。
    let decl_name = ast
        .items
        .iter()
        .filter_map(|i| match i {
            comfyc_syntax::ast::Item::Decl(d) if d.kind == comfyc_syntax::ast::DeclKind::Graph => {
                Some(d.name.clone())
            }
            _ => None,
        })
        .next()
        .unwrap_or_else(|| "workflow".to_owned());

    let (graph, lower_diags) = comfyc_graph::lower::lower_file(&ast, &schema, None);
    diags.extend(lower_diags);
    if has_error(&diags) {
        return json!({
            "ok": false,
            "diagnostics": dedup_diags(&diags, source),
        });
    }
    let Some(graph) = graph else {
        return json!({
            "ok": false,
            "diagnostics": dedup_diags(&diags, source),
        });
    };

    let prompt = match comfyc_emit::to_prompt_json_with_schema(&graph, Some(&schema)) {
        Ok(v) => v,
        Err(e) => {
            return json!({
                "ok": false,
                "diagnostics": [diag_json(
                    "CCP0502", format!("emit failed: {e}"), "error", 0, 0, source,
                )],
            });
        }
    };
    let embed = comfyc_emit::SourceEmbed {
        text: source,
        filename,
        graph: &decl_name,
        modules: &[],
    };
    let workflow = match comfyc_emit::to_workflow_json_with_source(&graph, &schema, Some(embed)) {
        Ok(v) => v,
        Err(e) => {
            return json!({
                "ok": false,
                "diagnostics": [diag_json(
                    "CCP0502", format!("workflow emit failed: {e}"), "error", 0, 0, source,
                )],
            });
        }
    };
    json!({
        "ok": true,
        "graphName": decl_name,
        "workflow": workflow,
        "prompt": prompt,
    })
}

fn line_col(source: &str, offset: usize) -> (usize, usize) {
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

fn diag_json(
    code: &str,
    message: String,
    severity: &str,
    start: usize,
    end: usize,
    source: &str,
) -> Value {
    let (line, column) = line_col(source, start);
    json!({
        "code": code,
        "message": message,
        "severity": severity,
        "start": start,
        "end": end,
        "line": line,
        "column": column,
    })
}

fn dedup_diags(diags: &[comfyc_syntax::Diagnostic], source: &str) -> Vec<Value> {
    let mut seen: std::collections::HashSet<(String, usize, usize, String)> =
        std::collections::HashSet::new();
    let mut out: Vec<&comfyc_syntax::Diagnostic> = diags
        .iter()
        .filter(|d| seen.insert((d.code.clone(), d.span.start, d.span.end, d.message.clone())))
        .collect();
    out.sort_by_key(|d| (d.span.start, d.code.clone()));
    out.iter()
        .map(|d| {
            diag_json(
                &d.code,
                d.message.clone(),
                match d.severity {
                    comfyc_syntax::Severity::Error => "error",
                    comfyc_syntax::Severity::Warning => "warning",
                },
                d.span.start,
                d.span.end,
                source,
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// extern "C" ABI (wasm-bindgen を使わない最小接着)
// ---------------------------------------------------------------------------

/// `len` バイトの書き込み可能領域を確保する。
///
/// # Safety
/// 呼び出し側 (JS) は戻りポインタへ `len` バイトまで書き込んでよい。
#[no_mangle]
pub extern "C" fn comfyc_alloc(len: u32) -> *mut u8 {
    let mut buf = vec![0u8; len as usize].into_boxed_slice();
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// `comfyc_alloc` / `comfyc_compile` の戻りポインタを解放する。
///
/// # Safety
/// `ptr` と `len` は確保時と一致していること。
#[no_mangle]
pub unsafe extern "C" fn comfyc_free(ptr: *mut u8, len: u32) {
    if ptr.is_null() || len == 0 {
        return;
    }
    // SAFETY: comfyc_alloc / comfyc_compile が返した (ptr, len) のみが渡される。
    let slice = unsafe { std::slice::from_raw_parts_mut(ptr, len as usize) };
    drop(unsafe { Box::from_raw(slice as *mut [u8]) });
}

fn read_input(ptr: *const u8, len: u32) -> Vec<u8> {
    if ptr.is_null() || len == 0 {
        return Vec::new();
    }
    // SAFETY: JS 側が alloc で確保し len バイト書き込んだ領域を読む。
    unsafe { std::slice::from_raw_parts(ptr, len as usize) }.to_vec()
}

/// `.chanpuru` + `object_info.json` → 結果 JSON (UTF-8) へのポインタ。
///
/// # Safety
/// ポインタ/長さの組は `comfyc_alloc` で確保した領域を指すこと。
/// 戻りポインタは `comfyc_free(ptr, *out_len)` で解放すること。
#[no_mangle]
pub unsafe extern "C" fn comfyc_compile(
    source_ptr: *const u8,
    source_len: u32,
    schema_ptr: *const u8,
    schema_len: u32,
    name_ptr: *const u8,
    name_len: u32,
    out_len: *mut u32,
) -> *mut u8 {
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let source = String::from_utf8_lossy(&read_input(source_ptr, source_len)).into_owned();
        let schema = String::from_utf8_lossy(&read_input(schema_ptr, schema_len)).into_owned();
        let mut name = String::from_utf8_lossy(&read_input(name_ptr, name_len)).into_owned();
        if name.trim().is_empty() {
            name = "main.chanpuru".to_owned();
        }
        let result = compile_workflow_json(&source, &schema, &name);
        serde_json::to_string(&result).unwrap_or_else(|_| {
            "{\"ok\":false,\"diagnostics\":[{\"code\":\"CCP0502\",\"message\":\"internal error\",\"severity\":\"error\",\"start\":0,\"end\":0,\"line\":1,\"column\":1}]}".to_owned()
        })
    }));
    let text = match run {
        Ok(t) => t,
        Err(_) => {
            "{\"ok\":false,\"diagnostics\":[{\"code\":\"CCP0502\",\"message\":\"internal panic\",\"severity\":\"error\",\"start\":0,\"end\":0,\"line\":1,\"column\":1}]}".to_owned()
        }
    };
    let mut boxed = text.into_bytes().into_boxed_slice();
    let ptr = boxed.as_mut_ptr();
    let len = boxed.len() as u32;
    std::mem::forget(boxed);
    if !out_len.is_null() {
        // SAFETY: JS 側が用意した u32 領域への書き込み。
        unsafe {
            *out_len = len;
        }
    }
    ptr
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINI_SCHEMA: &str = r#"{
        "LoadImage": {
            "input": {"required": {"image": [["example.png"]]}},
            "output": ["IMAGE", "MASK"], "output_name": ["IMAGE", "MASK"]
        },
        "ImageScaleBy": {
            "input": {"required": {
                "image": ["IMAGE"],
                "upscale_method": [["nearest-exact", "bilinear"]],
                "scale_by": ["FLOAT", {"default": 1.0, "min": 0.01, "max": 8.0, "step": 0.01}]
            }},
            "output": ["IMAGE"], "output_name": ["IMAGE"]
        },
        "SaveImage": {
            "input": {"required": {
                "images": ["IMAGE"],
                "filename_prefix": ["STRING", {"default": "ComfyUI"}]
            }},
            "output": ["IMAGE"], "output_name": ["IMAGE"],
            "output_node": true
        }
    }"#;

    const SAMPLE: &str = r#"use comfy.nodes as n;

pub graph classical_upscale() -> Image {
    let img = n.LoadImage(image = "example.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");
    up
}
"#;

    #[test]
    fn compiles_sample_to_workflow_and_prompt() {
        let v = compile_workflow_json(SAMPLE, MINI_SCHEMA, "main.chanpuru");
        assert_eq!(v["ok"], true, "result: {v}");
        assert_eq!(v["graphName"], "classical_upscale");
        let wf = &v["workflow"];
        assert!(
            wf.get("nodes").and_then(Value::as_array).is_some(),
            "workflow nodes: {wf}"
        );
        let prompt = &v["prompt"];
        let s = prompt.to_string();
        assert!(s.contains("LoadImage"), "prompt: {prompt}");
        assert!(s.contains("ImageScaleBy"), "prompt: {prompt}");
    }

    #[test]
    fn diagnostics_on_bad_source_and_missing_schema() {
        let v = compile_workflow_json("pub graph g( {", MINI_SCHEMA, "main.chanpuru");
        assert_eq!(v["ok"], false, "result: {v}");
        assert!(v["diagnostics"].as_array().is_some_and(|a| !a.is_empty()));

        let v = compile_workflow_json(SAMPLE, "", "main.chanpuru");
        assert_eq!(v["ok"], false, "result: {v}");
        assert!(v.to_string().contains("no node schema"));
    }
}

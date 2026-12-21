use super::*;
use crate::compile::current_schema;
use crate::generate_api::input_spec_json;
use crate::http::{percent_decode, read_json, respond_json};
use serde_json::{json, Value};
use tiny_http::Request;

// ---------------------------------------------------------------------------
// API: schema (info / upload / sync)
// ---------------------------------------------------------------------------

pub(crate) fn handle_schema_info(request: Request, state: &State) {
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

/// ヘッダ値を API 応答で伏せるためのマスク。POST でこの値が返ってきたら
/// 既存値を保持する (設定画面の保存し直しで秘密がクリアされないため)。
const HEADER_VALUE_MASK: &str = "***";

fn masked_headers_json(headers: &[(String, String)]) -> Vec<Value> {
    headers
        .iter()
        .map(|(name, _)| json!({"name": name, "value": HEADER_VALUE_MASK}))
        .collect()
}

/// `GET /api/comfy-headers` — ComfyUI へ付加するカスタムヘッダ設定 (Settings 用)。
/// 値は秘密情報を含み得るため伏せて返す (`value` は `"***"`)。
pub(crate) fn handle_comfy_headers_get(request: Request, state: &State) {
    let headers = masked_headers_json(&comfy_headers_snapshot(state));
    respond_json(request, 200, json!({"headers": headers}));
}

/// `POST /api/comfy-headers` Body: `{headers: [{name, value} ...]}` または
/// `{headers: ["名前: 値", ...]}`。検証して config.json へ保存し、即時適用する。
pub(crate) fn handle_comfy_headers_post(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    let Some(arr) = parsed.get("headers").and_then(Value::as_array) else {
        respond_json(request, 400, json!({"error": "missing `headers` array"}));
        return;
    };
    let mut raw: Vec<(String, String)> = Vec::new();
    for item in arr {
        if let Some(name) = item.get("name").and_then(Value::as_str) {
            let value = item.get("value").and_then(Value::as_str).unwrap_or("");
            if !name.trim().is_empty() {
                raw.push((name.to_owned(), value.to_owned()));
            }
        } else if let Some(s) = item.as_str() {
            if let Some(pair) = parse_comfy_header_entry(s) {
                raw.push(pair);
            }
        } else {
            respond_json(
                request,
                400,
                json!({"error": "each header must be {name, value} or \"名前: 値\""}),
            );
            return;
        }
    }
    // GET のマスク `"***"` をそのまま保存し直した場合、既存値を保持する
    // (マスクしたまま実値を上書きして消してしまわないため)。
    // 既存に無い名前のマスクは、リネーム等で実値と対応付けられないため
    // そのエントリ自体を落とす ("***" が実値として保存されるのを防ぐ)。
    let existing = comfy_headers_snapshot(state);
    let mut kept: Vec<(String, String)> = Vec::with_capacity(raw.len());
    for (name, value) in raw {
        if value.trim() == HEADER_VALUE_MASK {
            match existing
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
            {
                Some((_, ev)) => kept.push((name, ev.clone())),
                None => continue,
            }
        } else {
            kept.push((name, value));
        }
    }
    let raw = kept;
    let validated = match validate_comfy_headers(&raw) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e}));
            return;
        }
    };
    *state.comfy_headers.lock().unwrap() = validated.clone();
    if let Some(user_dir) = user_dir_snapshot(state) {
        store_comfy_headers(&user_dir, &validated);
    }
    let headers = masked_headers_json(&validated);
    respond_json(request, 200, json!({"headers": headers}));
}

/// `GET /api/comfy-url` — ブラウザに露出する ComfyUI URL を返す。
/// バックエンドが実際に接続する INTERNAL URL は返さない (内部情報)。
pub(crate) fn handle_comfy_url(request: Request, state: &State) {
    respond_json(request, 200, json!({"server": state.ext.public_server}));
}

/// `GET /api/backend?server=<urlencoded>` — ComfyUI バックエンドの死活確認。
/// エディタのステータスバーが定期的に叩き、接続が切れたら即座に表示へ反映する
/// (サーバ停止後に "Connected" のまま固まる問題の対策)。応答は常に 200 で
/// `{connected, error}` を返す。
pub(crate) fn handle_backend_status(request: Request, query: &str, state: &State) {
    let server = query
        .split('&')
        .find_map(|kv| kv.split_once('='))
        .filter(|(k, _)| *k == "server")
        .map(|(_, v)| percent_decode(v).trim_end_matches('/').to_owned())
        .unwrap_or_default();
    if server.is_empty() {
        respond_json(
            request,
            200,
            json!({"connected": false, "error": "missing `server`"}),
        );
        return;
    }
    // パス/クエリ注入とポリシー外サーバへの接続を防ぐ (B3)。
    // 応答は常に 200 のまま、`connected: false` で理由を返す契約を維持する。
    let Some(server) = crate::http::valid_server_url(&server) else {
        respond_json(
            request,
            200,
            json!({"connected": false, "error": "invalid `server` URL (expected an origin like http://127.0.0.1:8188; path prefixes are not supported)"}),
        );
        return;
    };
    if let Err(e) = check_server_allowed(state, &server) {
        respond_json(request, 200, json!({"connected": false, "error": e}));
        return;
    }
    let url = format!("{}/system_stats", crate::comfy_upstream(state, &server));
    let headers = comfy_headers_snapshot(state);
    match apply_upstream_headers(ureq::get(&url).timeout(Duration::from_secs(3)), &headers).call() {
        Ok(_) => respond_json(request, 200, json!({"connected": true, "error": null})),
        // HTTP ステータスエラー応答があるサーバは「到達可能」として扱う。
        Err(ureq::Error::Status(_, _)) => {
            respond_json(request, 200, json!({"connected": true, "error": null}))
        }
        Err(e) => respond_json(
            request,
            200,
            json!({"connected": false, "error": format!("{e}")}),
        ),
    }
}

pub(crate) fn handle_schema_upload(mut request: Request, state: &State) {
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
    persist_schema_to_user_dir(state, object_info);
    respond_json(
        request,
        200,
        json!({"loaded": true, "classes": set.len(), "fingerprint": fingerprint}),
    );
}

/// 取り込んだ object_info をユーザー directory の `object_info.json` へ保存する
/// (best effort)。`--schema` で明示ファイルを渡している場合は上書きしない。
fn persist_schema_to_user_dir(state: &State, object_info: &Value) {
    let Some(user_dir) = user_dir_snapshot(state) else {
        return;
    };
    let target = user_dir.join("object_info.json");
    if let Some(current) = &state.schema_path {
        if current != &target {
            return;
        }
    }
    if std::fs::create_dir_all(user_dir).is_ok() {
        if let Ok(text) = serde_json::to_string(object_info) {
            let _ = std::fs::write(&target, text);
        }
    }
}

pub(crate) fn handle_nodes_sync(mut request: Request, state: &State) {
    let parsed = match read_json(&mut request) {
        Ok(v) => v,
        Err(e) => {
            respond_json(request, 400, json!({"error": e, "loaded": false}));
            return;
        }
    };
    let server_raw = parsed.get("server").and_then(Value::as_str).unwrap_or("");
    if server_raw.trim().is_empty() {
        respond_json(
            request,
            400,
            json!({"error": "missing `server`", "loaded": false}),
        );
        return;
    }
    let Some(server) = crate::http::valid_server_url(server_raw) else {
        respond_json(
            request,
            400,
            json!({"error": "invalid `server` URL (expected an origin like http://127.0.0.1:8188; path prefixes are not supported)", "loaded": false}),
        );
        return;
    };
    if let Err(e) = check_server_allowed(state, &server) {
        respond_json(request, 403, json!({"error": e, "loaded": false}));
        return;
    }
    let url = format!("{}/object_info", crate::comfy_upstream(state, &server));
    let headers = comfy_headers_snapshot(state);
    let resp =
        apply_upstream_headers(ureq::get(&url).timeout(Duration::from_secs(30)), &headers).call();
    let value: Value = match resp {
        Ok(r) => match crate::http::read_value_limited(
            r.into_reader(),
            crate::http::MAX_OBJECT_INFO_BYTES,
            "object_info",
        ) {
            Ok(v) => v,
            Err(e) => {
                respond_json(request, 400, json!({"error": e, "loaded": false}));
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
    persist_schema_to_user_dir(state, &value);
    respond_json(
        request,
        200,
        json!({"loaded": true, "classes": set.len(), "fingerprint": fingerprint}),
    );
}

// ---------------------------------------------------------------------------
// API: completion (LSP ロジック再利用) / node 詳細 / samples
// ---------------------------------------------------------------------------

pub(crate) const SAMPLES: &[(&str, &str, &str)] = &[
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
    (
        "list とバッチの変換 (BatchImagesNode / ImageFromBatch)",
        "batch_list.chanpuru",
        include_str!("../../../examples/batch_list.chanpuru"),
    ),
    (
        "カスタムウィジェット (plugin / textarea / radio / tags)",
        "custom_widget.chanpuru",
        include_str!("../../../examples/custom_widget.chanpuru"),
    ),
];

pub(crate) fn handle_samples(request: Request) {
    let samples: Vec<Value> = SAMPLES
        .iter()
        .map(|(name, file, source)| json!({"name": name, "file": file, "source": source}))
        .collect();
    respond_json(request, 200, json!({"samples": samples}));
}

pub(crate) fn completion_kind_name(n: u64) -> &'static str {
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

pub(crate) fn handle_completion(mut request: Request, state: &State) {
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
pub(crate) fn handle_hover(mut request: Request, state: &State) {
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
pub(crate) fn handle_definition(mut request: Request, state: &State) {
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
pub(crate) fn upload_response(uploaded: &Value, size: usize) -> Value {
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

/// Node Library 用: 全クラスの概要 (名前・表示名・カテゴリ・提供元) を返す。
/// サイドバーはこれを Category (スラッシュ階層) / Provider (ドット階層) に
/// グルーピングしてツリー表示する。
pub(crate) fn handle_library(request: Request, state: &State) {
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

pub(crate) fn handle_node_detail(request: Request, state: &State, query: &str) {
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
            "inputOrder": ns.input_order,
            "outputs": outputs,
        }),
    );
}

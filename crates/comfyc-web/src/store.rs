use super::*;
use crate::http::percent_encode;
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// generate ストア: recipe ライブラリ + 生成履歴 (JSON ファイルへ永続化)
// ---------------------------------------------------------------------------
//
// 画像の実バイト列は保持しない。履歴は「どの ComfyUI サーバの・どのファイルが・
// どんな入力で生まれたか」のメタデータだけを残し、画像は表示時に
// `/api/view?server=...` プロキシ経由で ComfyUI へ取りに行く。

/// 保存できる recipe の上限件数 (超過時は更新の古いものから間引く)。
pub(crate) const MAX_RECIPES: usize = 100;
/// 保持する生成履歴の上限件数 (超過時は古いものから間引き、メモリから破棄する: issue #45)。
pub(crate) const MAX_HISTORY: usize = 100;
/// 1 recipe あたりの JSON サイズ上限 (およその上限として文字列長で測る)。
pub(crate) const MAX_RECIPE_BYTES: usize = 2_000_000;
/// 同時に保持する handoff (editor → generate の受け渡し) の上限。
pub(crate) const MAX_HANDOFFS: usize = 20;

pub(crate) struct SavedRecipe {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) recipe: Value,
    pub(crate) created_at: u64,
    pub(crate) updated_at: u64,
}

pub(crate) struct HistoryEntry {
    pub(crate) id: String,
    pub(crate) created_at: u64,
    pub(crate) server: String,
    pub(crate) prompt_id: Option<String>,
    pub(crate) recipe_id: Option<String>,
    pub(crate) recipe_name: String,
    pub(crate) label: String,
    pub(crate) values: Value,
    /// 生成時の recipe スナップショット (issue #31: ライブラリ未保存でも復元できるようにする)
    pub(crate) recipe: Value,
    pub(crate) prompt: Value,
    /// [{filename, subfolder, type, node}] — url は返却時に組み立てる。
    pub(crate) images: Vec<Value>,
    /// 代表として表示する出力 node id (graph の return value 由来の出力)。
    pub(crate) primary_node: Option<String>,
    /// batch 実行時の情報 ({id, index, total, label})。単発生成では None。
    pub(crate) batch: Option<Value>,
    /// 投入から完了までの処理時間 (ミリ秒、issue #10)。
    pub(crate) duration_ms: Option<u64>,
}

#[derive(Default)]
pub(crate) struct GenerateStore {
    pub(crate) recipes: Vec<SavedRecipe>,
    pub(crate) history: Vec<HistoryEntry>,
}

impl GenerateStore {
    pub(crate) fn recipe_to_json(b: &SavedRecipe) -> Value {
        json!({
            "id": b.id,
            "name": b.name,
            "recipe": b.recipe,
            "createdAt": b.created_at,
            "updatedAt": b.updated_at,
        })
    }

    pub(crate) fn recipe_summary_json(b: &SavedRecipe) -> Value {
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
    pub(crate) fn history_to_json(h: &HistoryEntry, include_prompt: bool) -> Value {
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
            "primaryNode": h.primary_node,
            "hasPrompt": !h.prompt.is_null(),
            "hasRecipe": !h.recipe.is_null(),
            "durationMs": h.duration_ms,
        });
        if let Some(batch) = &h.batch {
            v["batch"] = batch.clone();
        }
        if include_prompt {
            v["prompt"] = h.prompt.clone();
            v["recipe"] = h.recipe.clone();
        }
        v
    }

    pub(crate) fn history_to_stored_json(h: &HistoryEntry) -> Value {
        json!({
            "id": h.id,
            "createdAt": h.created_at,
            "server": h.server,
            "promptId": h.prompt_id,
            "recipeId": h.recipe_id,
            "recipeName": h.recipe_name,
            "label": h.label,
            "values": h.values,
            "recipe": h.recipe,
            "prompt": h.prompt,
            "images": h.images,
            "primaryNode": h.primary_node,
            "batch": h.batch.clone().unwrap_or(Value::Null),
            "durationMs": h.duration_ms,
        })
    }

    pub(crate) fn history_from_json(v: &Value) -> Option<HistoryEntry> {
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
            recipe: v.get("recipe").cloned().unwrap_or(Value::Null),
            prompt: v.get("prompt").cloned().unwrap_or(Value::Null),
            images,
            primary_node: v
                .get("primaryNode")
                .and_then(Value::as_str)
                .map(str::to_owned),
            batch: v.get("batch").cloned().filter(|b| b.is_object()),
            duration_ms: v.get("durationMs").and_then(Value::as_u64),
        })
    }

    /// 履歴を追加し、上限を超えた古い分を落とす。履歴は新しい順に保持する。
    pub(crate) fn push_history(&mut self, entry: HistoryEntry) {
        self.history.insert(0, entry);
        self.history.truncate(MAX_HISTORY);
    }

    /// recipe を追加/更新する。id が既存なら更新し、新規なら追加して上限分間引く。
    /// 追加/更新後のエントリ (コピー) を返す。
    pub(crate) fn upsert_recipe(
        &mut self,
        id: String,
        name: String,
        recipe: Value,
        now: u64,
    ) -> SavedRecipe {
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

pub(crate) fn load_store(path: &std::path::Path) -> GenerateStore {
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
    // 新しい順に揃えてから上限で切り、古いものをメモリから破棄する (issue #45)。
    store
        .history
        .sort_by(|a, b| b.created_at.cmp(&a.created_at));
    store.history.truncate(MAX_HISTORY);
    store
}

/// ストアをファイルへ保存する (一時ファイル + rename、失敗時はベストエフォートで諦める)。
pub(crate) fn save_store(path: &std::path::Path, store: &GenerateStore) {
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

pub(crate) fn save_store_locked(state: &State, store: &GenerateStore) {
    save_store(&state.store_path, store);
}

/// recipe の形を検証し、正規化して返す (保存・handoff 共用)。
/// `graph` (非空のオブジェクト) が必須で、`params` が無ければ空配列を補う。
pub(crate) fn validate_recipe(recipe: &Value) -> Result<Value, String> {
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
pub(crate) fn recipe_display_name(recipe: &Value, explicit: &str) -> String {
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
pub(crate) fn view_url_for_server(
    server: &str,
    filename: &str,
    subfolder: &str,
    ty: &str,
) -> String {
    format!(
        "/api/view?server={}&filename={}&subfolder={}&type={}",
        percent_encode(server.trim_end_matches('/')),
        percent_encode(filename),
        percent_encode(subfolder),
        percent_encode(ty),
    )
}

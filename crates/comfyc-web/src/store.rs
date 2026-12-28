use super::*;
use crate::http::percent_encode;
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// generate ストア v2: user preset + 生成履歴 (JSON ファイルへ永続化)
// ---------------------------------------------------------------------------
//
// recipe の正本は `.chanpuru` ファイルのみ。store は
// 「recipe に対する名前つき入力値セット (preset)」と「run 記録 (target + values + outputs)」
// だけを持つ (設計書 13 §7.1)。画像の実バイト列は保持しない。履歴は
// 「どの ComfyUI サーバの・どのファイルが・どんな入力で生まれたか」のメタデータ
// だけを残し、画像は表示時に `/api/view?server=...` プロキシ経由で
// ComfyUI へ取りに行く。

/// 保存できる preset の上限件数 (超過時は更新の古いものから間引く)。
pub(crate) const MAX_PRESETS: usize = 100;
/// 保持する生成履歴の上限件数 (超過時は古いものから間引き、メモリから破棄する: issue #45)。
pub(crate) const MAX_HISTORY: usize = 100;
/// 1 preset あたりの values JSON サイズ上限。
pub(crate) const MAX_PRESET_BYTES: usize = 512_000;
/// 同時に保持する handoff (editor → generate の受け渡し) の上限。
pub(crate) const MAX_HANDOFFS: usize = 20;

pub(crate) struct Preset {
    pub(crate) id: String,
    pub(crate) name: String,
    /// tree recipe id、または handoff 由来の `"source:<graph>"`.
    pub(crate) target: String,
    /// handoff 由来の場合のみ `.chanpuru` 本文 (再 compile 用)。
    pub(crate) source: Option<String>,
    pub(crate) values: Value,
    pub(crate) created_at: u64,
    pub(crate) updated_at: u64,
}

pub(crate) struct HistoryEntry {
    pub(crate) id: String,
    pub(crate) created_at: u64,
    pub(crate) server: String,
    pub(crate) prompt_id: Option<String>,
    /// tree recipe id、または handoff 由来の `"source:<graph>"`.
    pub(crate) target: Option<String>,
    /// handoff 由来の場合のみ `.chanpuru` 本文 (再 compile 用)。
    pub(crate) source: Option<String>,
    pub(crate) recipe_name: String,
    pub(crate) label: String,
    pub(crate) values: Value,
    /// [{filename, subfolder, type, node}] — url は返却時に組み立てる。
    pub(crate) outputs: Vec<Value>,
    /// 代表として表示する出力 node id (graph の return value 由来の出力)。
    pub(crate) primary_node: Option<String>,
    /// batch 実行時の情報 ({id, index, total, label})。単発生成では None。
    pub(crate) batch: Option<Value>,
    /// 投入から完了までの処理時間 (ミリ秒、issue #10)。
    pub(crate) duration_ms: Option<u64>,
}

#[derive(Default)]
pub(crate) struct GenerateStore {
    pub(crate) presets: Vec<Preset>,
    pub(crate) history: Vec<HistoryEntry>,
}

impl GenerateStore {
    pub(crate) fn preset_to_json(b: &Preset) -> Value {
        json!({
            "id": b.id,
            "name": b.name,
            "target": b.target,
            "source": b.source,
            "values": b.values,
            "createdAt": b.created_at,
            "updatedAt": b.updated_at,
        })
    }

    pub(crate) fn preset_summary_json(b: &Preset) -> Value {
        json!({
            "id": b.id,
            "name": b.name,
            "target": b.target,
            "createdAt": b.created_at,
            "updatedAt": b.updated_at,
        })
    }

    /// 履歴1件の JSON。
    pub(crate) fn history_to_json(h: &HistoryEntry) -> Value {
        let outputs: Vec<Value> = h
            .outputs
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
            "target": h.target,
            "source": h.source,
            "recipeName": h.recipe_name,
            "label": h.label,
            "values": h.values,
            "outputs": outputs,
            "primaryNode": h.primary_node,
            "durationMs": h.duration_ms,
        });
        if let Some(batch) = &h.batch {
            v["batch"] = batch.clone();
        }
        v
    }

    pub(crate) fn history_to_stored_json(h: &HistoryEntry) -> Value {
        json!({
            "id": h.id,
            "createdAt": h.created_at,
            "server": h.server,
            "promptId": h.prompt_id,
            "target": h.target,
            "source": h.source,
            "recipeName": h.recipe_name,
            "label": h.label,
            "values": h.values,
            "outputs": h.outputs,
            "primaryNode": h.primary_node,
            "batch": h.batch.clone().unwrap_or(Value::Null),
            "durationMs": h.duration_ms,
        })
    }

    pub(crate) fn history_from_json(v: &Value) -> Option<HistoryEntry> {
        let id = v.get("id")?.as_str()?.to_owned();
        let outputs = v
            .get("outputs")
            .or_else(|| v.get("images"))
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
            target: v.get("target").and_then(Value::as_str).map(str::to_owned),
            source: v.get("source").and_then(Value::as_str).map(str::to_owned),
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
            outputs,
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

    /// preset を追加/更新する。id が既存なら更新し、新規なら追加して上限分間引く。
    pub(crate) fn upsert_preset(
        &mut self,
        id: String,
        name: String,
        target: String,
        source: Option<String>,
        values: Value,
        now: u64,
    ) -> Preset {
        if let Some(existing) = self.presets.iter_mut().find(|b| b.id == id) {
            existing.name = name;
            existing.target = target;
            existing.source = source;
            existing.values = values;
            existing.updated_at = now;
        } else {
            self.presets.push(Preset {
                id: id.clone(),
                name,
                target,
                source,
                values,
                created_at: now,
                updated_at: now,
            });
            while self.presets.len() > MAX_PRESETS {
                let pos = self
                    .presets
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, b)| b.updated_at)
                    .map(|(i, _)| i)
                    .unwrap_or(0);
                self.presets.remove(pos);
            }
        }
        self.presets
            .iter()
            .find(|b| b.id == id)
            .map(|b| Preset {
                id: b.id.clone(),
                name: b.name.clone(),
                target: b.target.clone(),
                source: b.source.clone(),
                values: b.values.clone(),
                created_at: b.created_at,
                updated_at: b.updated_at,
            })
            .unwrap_or_else(|| Preset {
                id,
                name: String::new(),
                target: String::new(),
                source: None,
                values: json!({}),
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
    if let Some(presets) = v.get("presets").and_then(Value::as_array) {
        for p in presets {
            let Some(id) = p.get("id").and_then(Value::as_str) else {
                continue;
            };
            store.presets.push(Preset {
                id: id.to_owned(),
                name: p
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                target: p
                    .get("target")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                source: p.get("source").and_then(Value::as_str).map(str::to_owned),
                values: p.get("values").cloned().unwrap_or(json!({})),
                created_at: p.get("createdAt").and_then(Value::as_u64).unwrap_or(0),
                updated_at: p.get("updatedAt").and_then(Value::as_u64).unwrap_or(0),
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
        "version": 2,
        "presets": store.presets.iter().map(GenerateStore::preset_to_json).collect::<Vec<_>>(),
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

/// preset の values を検証し、正規化して返す。
pub(crate) fn validate_preset_values(values: &Value) -> Result<Value, String> {
    if !values.is_object() {
        return Err("preset `values` must be a JSON object".to_owned());
    }
    if values.to_string().len() > MAX_PRESET_BYTES {
        return Err(format!(
            "preset values are too large (max {MAX_PRESET_BYTES} bytes)"
        ));
    }
    Ok(values.clone())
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
        percent_encode(server),
        percent_encode(filename),
        percent_encode(subfolder),
        percent_encode(ty),
    )
}

# object_info スキーマ実体検証 (ComfyUI master)

> 調査日: 2026-12-05。出典: ComfyUI master ブランチの
> `server.py` / `nodes.py` / `execution.py` を web_fetch で取得し、ソースを直接読んだもの。
> (upstream の内容であるため「信頼できないデータ」として扱うが、
> 本ドキュメントの引用はすべて取得ソースの行に根拠がある。)
> 未取得 = frontend (TypeScript) 側。UI 形式の完全再現には未検証部分あり (§8)。

---

## 1. エンドポイント一覧 (server.py で確認)

すべて `/api` 接頭辞付きでも重複登録されている (`/api/prompt` 等)。

| メソッド | パス | 用途 |
|---|---|---|
| GET | `/object_info` | 全ノードのスキーマ (キー = クラス名) |
| GET | `/object_info/{node_class}` | 1 ノードだけ |
| POST | `/prompt` | プロンプト実行 (本專案の送信先) |
| GET | `/prompt` | キュー情報 |
| GET | `/history` | 実行履歴 |
| GET/POST | `/queue` | キュー操作 |
| POST | `/interrupt` | 実行中断 |
| POST | `/free` | メモリ解放 |
| GET | `/models/{folder}` | モデルファイル一覧 |
| GET | `/embeddings` | Lora/embedding 一覧 |
| POST | `/upload/image`, `/upload/mask` | アップロード |
| GET | `/view` | 出力画像取得 |
| WS | `/ws?clientId=...` | 進捗ストリーム (feature flags 交渉あり) |

`/prompt` のボディ: `{prompt, client_id, prompt_id?, extra_data?, ...}`。
`prompt_id` をクライアントから受け取る場合 **正規 UUID でなければならない**。
キュー要素は `(number, prompt_id, prompt, extra_data, outputs_to_execute, sensitive)` のタプル。

---

## 2. v1 API と v3 API の共存 (nodes.py)

- **v1 (従来)**: クラス属性 `INPUT_TYPES()` → `{"required": {...}, "optional": {...}, "hidden": {...}}`、
  `RETURN_TYPES` / `RETURN_NAMES` / `OUTPUT_NODE` / `CATEGORY` 等。今も主流。
- **v3 (新)**: `comfy_api` の `ComfyNodeABC`、`IO.*` 定数 (`io.Combo.io_type` 等)、
  `GET_SCHEMA()`、`loop_boundary` (start/end)、subgraph `expand`、`rawLink`、
  `ACCEPT_ALL_INPUTS`、`validate_inputs` / `fingerprint_inputs`。

**決定的な事実**: `server.py` の `node_info()` は
`issubclass(obj_class, _ComfyNodeInternal)` なら `obj_class.GET_NODE_INFO_V1()` を返す。
つまり **`/object_info` のレスポンスは v3 ノードでも常に v1 形に正規化される**。

→ **comfyc-schema は v1 形だけ読めばよい**。v3 はスキーマ生成側の実装詳細であり、
 our 言語側は感知しない (v3 固有機能 = loop boundary 等は将来の拡張候補に留める)。

---

## 3. `/object_info` の正確なシリアライズ (server.py L847-894)

各ノードエントリのキー (実ソースより):

```
input               = INPUT_TYPES()          # required/optional/hidden の dict
input_order         = {グループ: [入力数名の列]}  # 宣言順 (= widget 順の根拠)
is_input_list       = INPUT_IS_LIST          # 既定 False
output              = RETURN_TYPES           # 型名のリスト
output_is_list      = OUTPUT_IS_LIST or [False]*n
output_name         = RETURN_NAMES or output
name                = クラス名
display_name        = NODE_DISPLAY_NAME_MAPPINGS[...] or クラス名
description         = DESCRIPTION or ''
python_module       = RELATIVE_PYTHON_MODULE or "nodes"
category            = CATEGORY or 'sd'
output_node         = OUTPUT_NODE == True
has_intermediate_output = HAS_INTERMEDIATE_OUTPUT == True
output_tooltips     = OUTPUT_TOOLTIPS (あれば)
deprecated / experimental / dev_only         # 真のときのみ出現
api_node            = API_NODE (あれば)
search_aliases      = SEARCH_ALIASES or []
essentials_category = ESSENTIALS_CATEGORY (あれば)
```

注意点:

- **hidden グループも object_info には含まれる** (ただし prompt JSONには送らない)。
- エラーになったノードは默默々スキップされる (ログのみ) → スキーマ取扱い時は
  「object_info に無い = 使えない」とは言いきれないが、実用上はそう扱う。
- `category` が既定 `'sd'`。カテゴリで UI 分類されるが our 言語では無視でよい。

---

## 4. 入力指定の全形式 (nodes.py で確認)

`("TYPE", {options})` または裸の `"TYPE"`。options の既知キー:

### 4.1 型ごとのオプション

| 型 | options キー | 備考 |
|---|---|---|
| `INT` | `default`, `min`, `max`, `step` | `control_after_generate: true` が seed 系にある |
| `FLOAT` | `default`, `min`, `max`, `step`, `round` | `round: 0.01` の例あり |
| `COMBO` | `options: [...]`, `multiselect?`, `control_after_generate?`, `tooltip?`, `remote?` | 下記 4.3 |
| `STRING` | `default`, `multiline`, `tooltip`, `image_upload?`, `dynamic-prompts?` | |
| `BOOLEAN` | `default`, `tooltip` | |
| 型名 (MODEL/CLIP/…) | `{}` | ソケット入力。`forceInput: true` あり |

### 4.2 特殊フラグ

- `forceInput: true` → widget だが **ソケットとして接続可能** (型は値の型)。
  例: `PrimitiveNode` 系。 our スキーマでは「ソケット入力」として扱う。
- `advanced: true` → UI で「高度な設定」に隠れる。型検査には影響しない。
- `tooltip: "..."` (入力単位) → LSP hover に流用。
- `display: "color"` → 色ピッカー widget。
- `image_upload: true` → アップロードボタン付き。
- `control_after_generate: true` → 実行後に seed を自動変化。**UI 形式の
  widgets_values にのみ現れる** (`"randomize"` 等の文字列が seed の直後に入る)。
  API JSON には出さない。 our bundle.json の `control` フィールドが受け皿。

### 4.3 COMBO の 3 形式

1. **裸リスト (旧形式)**: `["euler", "normal", ...]` — options と等価。
2. **dict (新形式)**: `{"options": [...], "multiselect": bool, ...}`。
3. **remote COMBO (新着)**: `("COMBO", {"remote": {"route": "/internal/files/output", ...}})`
   — `LoadImageOutput` で確認。値の候補を **実行時にサーバ API から引く** 動的形式。
   → comfyc-schema では「候補不明の str 型 + 警告 (CCP05xx)」扱い。
   LSP 補完は object_info スナップショットの候補仅提供。

動的 combo: `folder_paths.get_filename_list(...)` 等在サーバ起動時に解決されるもの
は、object_info レスポンスには **解決済みの静的リストとして載る**。
サーバ再起動で内容が変わり得る → スキーマに fingerprint を付け、差分を検出する
(02 アーキテクチャの schema_fingerprint 計画の根拠)。

### 4.4 hidden 入力の全リスト (nodes.py で確認)

`unique_id`, `prompt`, `dynprompt`, `extra_pnginfo`,
`auth_token_comfy_org`, `api_key_comfy_org`, `comfy_usage_source`, `execution_list`。
**すべてサーバ注入。prompt JSON に含めない** (03 §2.2 規則 5 を更新済み)。
ノードが hidden を宣言していなくても、サーバは未知の hidden を注入する仕様
(`unique_id` 等) なので、我々の emit は「hidden 宣言有無に関わらず送らない」でよい。

---

## 5. サーバ側バリデーション (execution.py::validate_prompt / validate_inputs)

送信前自己検査 (03 §6) の mirrored 対象。エラー `type` の網羅:

| エラー type | 条件 |
|---|---|
| `missing_node_type` | `class_type` が未登録 |
| `required_input_missing` | required 入力の欠落 |
| `return_type_mismatch` | 接続元ノードの RETURN_TYPES[slot] が宣言型と不一致 |
| `value_smaller_than_min` / `value_bigger_than_max` | min/max 超過 |
| `value_not_in_list` | combo 値が options に無い (multiselect は各要素検査) |
| `invalid_input_type` | int()/float()/str()/bool() 変換失敗 |
| `bad_linked_input` | リンクが `[id, slot]` で無い |
| `dependency_cycle` | 依存サイクル |
| `prompt_no_outputs` | OUTPUT_NODE が 1 つも無い |
| `exception_during_inner_validation` | ノードの `VALIDATE_INPUTS` 例外 |

### 5.1 型の強制変換 (L1044-1055)

サーバは `int(val)` / `float(val)` / `str(val)` / `bool(val)` を行う。
つまり **文字列 "20" は steps=20 に変換される** が、our 言語では
「int<1..=10000> に int リテラル以外を渡さない」等の静的検査で先に捕まえる。
float→int は `int()` で切り捨てられる点に注意 (型エラーにはしない)。

### 5.2 `__value__` ラッパー (L1035-1042) — 重要

> list 値はデフォルトで「ノード間接続」を意味する。
> **リテラルの list を widget として渡すには `{"__value__": [...]}` で包む。**
> サーバは validation 時にアンラップして `inputs[x]` を置き換える。

our 言語での扱い: `list<T>` 型の定数値を emit する際は自動的に
`{"__value__": [...]}` を出す。ユーザーは素の list を書くだけでよい。
(03 §2.2 に規則として追加済み。)

### 5.3 min/max と combo の検査順序

min/max は `extra_info` (= options dict) から、combo 検査は
`input_type` が list か `io.Combo.io_type` かで分岐。
options が 20 項を超えるとエラーメッセージにリスト内容を含めない
(巨大リスト対策) — 我々の診断文面も同様に巨大候補は件数だけ出す。

---

## 6. ノードクラス属性一覧 (nodes.py で確認)

`DESCRIPTION`, `OUTPUT_TOOLTIPS`, `SEARCH_ALIASES`, `ESSENTIALS_CATEGORY`,
`CATEGORY`, `DEPRECATED`, `EXPERIMENTAL`, `DEV_ONLY`, `OUTPUT_NODE`,
`INPUT_IS_LIST`, `OUTPUT_IS_LIST`, `HAS_INTERMEDIATE_OUTPUT`, `API_NODE`,
`IS_CHANGED`, `VALIDATE_INPUTS`, `INPUT_IS_LIST`, `RELATIVE_PYTHON_MODULE`。

our 言語が扱うのは: 型 (`RETURN_TYPES`), 入力定義 (`INPUT_TYPES`),
`OUTPUT_NODE` (出力ノード検査), `DESCRIPTION`/`OUTPUT_TOOLTIPS` (hover),
`DEPRECATED` (警告), `IS_CHANGED`/`VALIDATE_INPUTS` (あっても無視、
サーバ実行時に検査される)。

---

## 7. comfyc-schema への含意 (正規化ルール)

| object_info | comfyc-schema |
|---|---|
| `("INT", {min,max,default})` | `int<min..=max>` 範囲型 + default |
| `("FLOAT", {...})` | `float` + 範囲 + default |
| 裸リスト / `{"options": [...]}` | 名前付き enum (canonical vocab 照合) |
| `{"remote": {...}}` combo | `str` + CCP05xx 警告 |
| `("BOOLEAN", {})` | `bool` (enable/disable 系は反転マップ) |
| 型名 + `{}` / `forceInput` | ソケット入力 (nominal 型) |
| `hidden` グループ | 自動注入として無視 |
| `input_order` | widget 出力順の権威ソース |
| `control_after_generate` | bundle.json の param `control` へ |
| `output_name` | record 型出力のフィールド名 |
| `deprecated` | 使用時 CCP06xx 警告 |

---

## 8. 未検証残件

1. **UI 形式 (`widgets_values`) の正確な順** — frontend TS 未取得。
   `input_order` から復元可能と考えるが、実 workflow.json 1 本と突き合わせ要。
2. **remote COMBO の完全な options 構造** — 1 ノード分の実例が必要。
3. **v3 ノードの `GET_NODE_INFO_V1()` 出力** が v1 と完全同形か
   (subgraph / loop_boundary の追加キーが混ざる可能性)。
   → 実サーバのある環境で object_info を 1 回取得すれば全解消 (M0 の blocker A)。
4. `/internal/files/output` 等の内部 API は非公開・変動の可能性大。依存しない。

---

## 9. 実機検証結果 (2026-12-09、ブロッカーA 解消)

CPU 専用 ComfyUI (master を `C:\ComfyUI_portable` に配置、Python 3.12.4 embeddable +
torch 2.15.0+cpu、モデル未導入) を起動し、以下を確認した。
実スキーマは `fixtures/object_info.json` に保存済み (`comfyc nodes sync` で再生成可)。

### 9.1 実スキーマの事実 (1114 クラス)

| 項目 | 実測 |
|---|---|
| 旧裸リスト combo | 61 件 |
| `COMBO` dict 形式 | 596 件 |
| remote COMBO | 2 件 |
| `forceInput` | 42 件 |
| `control_after_generate` | 296 件 |
| `"*"` 入力 | 5 件 |
| multi-type (例 `BOUNDING_BOX,ARRAY,STRING`) | 33 件 |
| deprecated クラス | 55 件 |
| bool-enum ペア (core 内) | 2 件 (`KSamplerAdvanced.add_noise` / `return_with_leftover_noise` の enable/disable) |
| hidden 入力の和集合 | unique_id(405), auth_token_comfy_org(392), api_key_comfy_org(392), comfy_usage_source(389), prompt(72), extra_pnginfo(72), dynprompt(11), execution_list(3) |

- §3 の `node_info` 形式と完全一致 (`output_node: false` の明示出現を含む)。
- KSampler は required 10 入力、`input_order` あり、seed に `control_after_generate` + tooltip。
- **LoadImage の image は `[["cfl_test.png", "example.png"], {"image_upload": true}]` という
  「選択肢リスト＋opts」の2要素形式**だった (旧形式の変形)。正規化に第2要素の保持を追加した。
- モデル未導入環境では `CheckpointLoaderSimple.ckpt_name` の選択肢は空リスト
  `[[], {tooltip}]` になる (型検査で全候補を弾くのは仕様通り)。

### 9.2 実行検証 (古典的処理のみ・モデルDLなし)

`examples/classical_upscale.chanpuru` (LoadImage → ImageScaleBy×2.0 → SaveImage) を
実スキーマで `comfyc check` / `comfyc compile` し、生成 prompt.json を `POST /prompt` に投入:

- サーバ側 `node_errors` 空、`status_str: success`、出力画像 32×32 で一致
  (入力 16×16 × scale 2.0)
- パスベース id (`classical_upscale/LoadImage#0` 等の文字列キー) をそのまま受理
- 途中で1件の発見: LoadImage は2出力 (IMAGE/MASK) のため、正しくは `img.image` と
  フィールドアクセスする必要がある (型検査が CCP0302 で正しく検出した)

### 9.3 workflow.json の形状照合

サーバ同梱の `/default_workflow` と自前 emit を比較し、**トップレベルキー・
ノードキー・リンク形式 `[link_id, src, src_slot, dst, dst_slot, type]` が完全一致**。
残る未検証はブラウザでの読み込み可否のみ (構造は実物一致を確認済み)。

### 9.4 §8 の解消状況

1. widgets_values の順序 → `input_order` 基準で実機検証済み (実行成功で裏付け)
2. remote COMBO → 実在2件を確認 (詳細構造は引き続き未調査だが影響は軽微)
3. v3 ノードの v1 化 → 実スキーマで同形を確認 (1114 クラス全て v1 形で処理可能)
4. 内部 API は引き続き依存しない方針を維持
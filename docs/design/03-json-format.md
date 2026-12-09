# 03. API 形式 JSON 出力仕様

> ステータス: ComfyUI master の `server.py` / `execution.py` ソースで検証済み
> (詳細: [../research/object-info-schema.md](../research/object-info-schema.md))。
> 未検証: UI 形式の widget 順 (frontend TS 未取得)。

---

## 1. 出力ファイル一覧

| ファイル | 用途 | 形式 |
|---|---|---|
| `*.prompt.json` | `POST /prompt` に投げる本体 | API 形式 |
| `*.workflow.json` | 目視確認 / GUI に読み込ませる | UI 形式 |
| `*.bundle.json` | 生成アプリ用 (グラフ + param schema) | 独自 |

---

## 2. API 形式 (prompt.json)

### 2.1 全体

```json
{
  "3": {
    "class_type": "KSampler",
    "inputs": {
      "seed": 156680208700286,
      "steps": 20,
      "cfg": 8.0,
      "sampler_name": "euler",
      "scheduler": "normal",
      "denoise": 1.0,
      "model": ["4", 0],
      "positive": ["6", 0],
      "negative": ["7", 0],
      "latent_image": ["5", 0]
    },
    "_meta": { "title": "KSampler" }
  }
}
```

そして `POST /prompt` のボディは:

```json
{ "prompt": { ...上記... }, "client_id": "comfyc-<uuid>", "extra_data": { "extra_pnginfo": { "workflow": {...} } } }
```

### 2.2 規則

1. **id は文字列**。数値に見えても文字列で送る (`"3"`)。数値だと拒否される。
2. エッジは `[<id>, <output_index>]` の 2 要素配列で、**必ず文字列 id**。
3. `class_type` はノードクラス名 (名前空間修飾なし)。
4. `_meta.title` は任意。無くても動くが、ログ可読性のため出力する。
5. `hidden` 入力は **送らない** (サーバが注入)。 master の hidden 入力は
   `unique_id`, `prompt`, `dynprompt`, `extra_pnginfo`, `auth_token_comfy_org`,
   `api_key_comfy_org`, `comfy_usage_source`, `execution_list`。
   hidden 宣言の有無に関わらず emit しない。
6. デフォルト値の入力は **省略可能**。省略するとサーバ側デフォルトが使われる。
   - 我々は「ソースに書かれた値だけ出す」方針 (差分が読みやすい)。
   - ただし `--verbose-prompt` で全デフォルト埋めも可能にする。
7. **リテラルの list 値は `{"__value__": [...]}` で包む** (execution.py L1035 検証済み)。
   素の配列は「リンク」を意味するため、list widget に値を渡すにはラッパー必須。
   emit 側で自動付与し、ユーザーは素の list を書く。
8. サーバは `int()/float()/str()/bool()` で値を変換するが、我々は
   静的型検査で先に弾く (float→int の暗黙切り捨て等を LSP で警告)。

### 2.3 id 生成

01 §5.7 のパスベース id。実装上は:

```
base = graph 名 + "/" + 呼び出しの系列 (ネストしたブロックのインデックス) + "#" + unroll_index
```

- 英数字と `/`, `#`, `_` のみ使用 (JSON キーとして安全)。
- 衝突時は `_2`, `_3` を付与。
- **`--hash-ids`** オプションで内容ハッシュ id に切り替え可能
  (キャッシュを最大限効かせたいが、ノード追加で全 id が変わるのを許容する場合)。

---

## 3. UI 形式 (workflow.json)

目的は **GUI で開いて目視確認できること**。完全再現は目指さない。

```json
{
  "last_node_id": 9,
  "last_link_id": 9,
  "nodes": [
    {
      "id": 3,
      "type": "KSampler",
      "pos": [0, 0],
      "size": [315, 262],
      "flags": {},
      "order": 3,
      "mode": 0,
      "inputs": [
        {"name": "model", "type": "MODEL", "link": 1},
        {"name": "positive", "type": "CONDITIONING", "link": 2},
        {"name": "negative", "type": "CONDITIONING", "link": 3},
        {"name": "latent_image", "type": "LATENT", "link": 4}
      ],
      "outputs": [
        {"name": "LATENT", "type": "LATENT", "links": [5], "slot_index": 0}
      ],
      "properties": {"Node name for S&R": "KSampler"},
      "widgets_values": [156680208700286, "randomize", 20, 8, "euler", "normal", 1]
    }
  ],
  "links": [[1, 4, 0, 3, 0, "MODEL"], ...],
  "groups": [],
  "config": {},
  "extra": {},
  "version": 0.4
}
```

### 3.1 変換規則

| API 形式 | UI 形式 |
|---|---|
| 文字列 id | 整数 id (トポロジカル順) |
| `inputs` の定数 | `widgets_values` に **widget の宣言順** で並べる |
| `inputs` のリンク | `inputs[i].link` + `links` 配列 |
| ソケット入力 | `inputs` にのみ出現 |
| `_meta.title` | `properties["Node name for S&R"]` |

### 3.2 落とし穴

- **`widgets_values` の順序は `INPUT_TYPES` の required→optional の宣言順**。
  これは `/object_info` の JSON 順序に依存する。順序を保証するため
  `IndexMap` 相当で読む (BTreeMap にすると壊れる)。
- `control_after_generate` は **widgets_values にだけ存在**し、API には送らない。
  seed ウィジェットの直後に `"randomize"` 等が入る。
- `pos` / `size` は自動レイアウトで良い (層ごとに x をずらす)。
- `mode`: 0=常時, 2=mute, 4=bypass。bypass を表現する場合、UI 形式では mode 4 +
  「同型の入力を出力に繋ぐ」必要がある。v0 では bypass を **コンパイル時に解決**して
  ノードを消す方が単純なので、mode 4 は出力しない (将来対応)。

---

## 4. bundle.json (アプリ用)

```json
{
  "comfyc_version": "0.1.0",
  "schema_fingerprint": "sha256:…",
  "graph": { "/* API 形式と同じ */": "…" },
  "params": [
    {
      "index": 0,
      "name": "prompt",
      "json_path": ["6", "inputs", "text"],
      "json_paths": [["6", "inputs", "text"]],
      "type": {"kind": "str", "multiline": true},
      "default": ""
    },
    {
      "index": 1,
      "name": "seed",
      "json_path": ["3", "inputs", "seed"],
      "json_paths": [["3", "inputs", "seed"]],
      "type": {"kind": "seed"},
      "default": null,
      "control": "randomize"
    }
  ],
  "outputs": [
    {"node": "txt2img/SaveImage#0", "kind": "image", "json_id": "9"}
  ],
  "meta": {"name": "txt2img", "description": "…"}
}
```

- `json_path` は prompt ルートからの完全パス (`["<id>", "inputs", "<name>"]`)。
  実行時は **JSON をパッチするだけ**でパラメータを反映できる (再コンパイル不要)。
  複数箇所で使う param は `json_paths` に全パスを列挙する。
- 列挙型 widget に刺さる param の `type` は `{"kind": "enum", "options": [...]}` になる。
- パラメータがエッジ (リンク) に刺さる場合は `json_path` が
  `["<id>", "inputs", "<name>", 0]` の形になり、PrimitiveNode の値を書き換える。

---

## 5. 逆変換 (decompile) — 廃止

> **注 (2026-12-09)**: 逆変換は廃止した。製品は `.chanpuru` → JSON の一方向に特化する
> (既存 workflow の移行は LLM 等が `.chanpuru` を書く想定)。
> デバッグ用途は `comfyc compile --debug-map` の対応表で代替する。
> 以下の記述は廃止前の設計記録として残す。

`workflow.json` (UI 形式) または `prompt.json` (API 形式) → `.chanpuru`。

### 5.1 アルゴリズム

1. API 形式に正規化 (UI 形式なら widget を inputs に戻す)。
2. 出力ノードを根として DFS。
3. 各ノードに、出力を消費するノード数に応じた変数名を付ける:
   - 1 箇所 → インライン展開も可
   - 2 箇所以上 → `let` で束縛
4. 共有部分 (同じノードを複数が参照) は自然に `let` になる。
5. 到達不能ノードは `// unused` コメントで末尾にまとめる。
6. 定数は型からリテラルへ。string は escape。

### 5.2 再コンパイル時の同値性

decompile → compile で **意味的同値** (02 §9.1) になることをテストする。
id は変わるが、グラフ構造と値が一致すれば合格。

### 5.3 逆変換できないもの

- Python の JS 機能に依存するノード (動的 `INPUT_TYPES`)。
- `Reroute` / `PrimitiveNode` は解決して消す。
- `Note` / `MarkdownNote` はコメントとして残す (任意)。

### 5.4 サブグラフ / 動的入力の扱い (言語側は実装済み)

> 注: インスタンス展開と合成端末は廃止した decompile 側の機能だった。
> 以下は言語として残っている autogrow 等の扱いのみ現行仕様として読むこと。

- `COMFY_AUTOGROW_V3` (GLSLShader の `images`/`floats` 等) は
  言語の `list<要素型>` として書き、lowering で `images.image0` 等の
  展開名へ変換する。
- `COMFY_DYNAMICCOMBO_V3` (`size_mode` 等) は選択肢キーの Enum として扱う。
  選択肢ごとのサブ入力 (width/height 等) は未表現。
- `socketless` ウィジェット (CURVE/COLOR 等) はウィジェットとして扱い、
  表現できない既定オブジェクトは省略してサーバ既定に委ねる。
- 候補が空の COMBO は動的候補として値検査をスキップする。

---

## 6. バリデーション (送信前の自己検証)

emit 後、`/prompt` に投げる前に以下を自己検査する (二重チェック):

1. 全リンクの参照先 id が存在する。
2. `class_type` がスキーマに存在する。
3. リンクの output index が範囲内。
4. 型が一致する (スキーマ上の静的な範囲で)。
5. サイクルが無い。
6. combo 値が options に属する (候補 >20 項は件数のみ報告、サーバと同方針)。
7. 数値が min/max 範囲内。
8. required 入力が揃っている。
9. OUTPUT_NODE が 1 つ以上ある。

これは `execution.py` の `validate_prompt` を先取りするもので、
エラーの早期発見に効く (サーバ往復を減らす)。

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
| descriptor (JSON) | 生成アプリ用 (graph を含まない params + outputs + meta。comfyc-web が応答で返し、コミットする成果物ではない) | 独自 (13 §5) |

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
9. **コンパイル前ソースは同梱しない** (§3.3)。API 形式に未知クラス
   (`Note` 等) を入れるとサーバ検証で落ちるため、同梱は workflow/recipe のみ。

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
- **コメント (JSONC) は入れられない**。フロントエンドは素の `JSON.parse`
  (`parseJsonWithNonFinite`。フォールバックは NaN/Infinity トークン置換のみで
  コメント除去はしない) で読み込むため、`//` はそのまま構文エラーになる。
  `.jsonc` 拡張子も JSON ファイルとしてのドロップ判定 (`\.json$`) の外。
  同梱はコメントではなく §3.3 の構造化フィールドで行う。

### 3.3 コンパイル前ソースの同梱 (`comfyc-source/1`)

`comfyc compile --workflow` は既定で、コンパイル元の `.chanpuru` 全文を
**実行に影響しない場所へ二重に**同梱する (省略は `--no-embed-source`)。

1. **`Note` ノード** (末尾に追加しグラフの左に配置): フロントエンド専用ノードで
   `isVirtualNode` のため prompt 変換時に除外される (`/object_info` には無い)。
   GUI 上でソースを目視・編集できる。`widgets_values[0]` が全文、
   `properties.comfyc_source` がメタ情報 (全文は含まない)。
2. **`extra.comfyc.source`**: 機械可読な正本。GUI で `Note` を編集・削除しても残る。

同梱オブジェクトの形式 (recipe の `source` も同形式):

```json
{
  "format": "comfyc-source/1",
  "filename": "txt2img.chanpuru",
  "graph": "txt2img",
  "comfyc_version": "0.1.0",
  "schema_fingerprint": "sha256:…",
  "source_sha256": "sha256:…",
  "source_bytes": 1234,
  "text": "use comfy.nodes as n\n…"
}
```

- `filename` はベース名のみ (絶対パスを共有ファイルへ漏らさない)。
- `source_sha256` は全文 (`text`) の完全性確認用。GUI 編集で `Note` 側が
  ずれていれば復元時に警告する (時刻等の非決定的メタは入れない)。
- 複数ファイルプロジェクト (spec §11) では、依存モジュールも
  `modules: [{path, text, source_sha256}]` として同梱する。`path` は
  エントリからの相対パス (`/` 区切り) で、`text` はエントリ全文として互換に保つ
  (単一ファイルのときは `modules` を出さない)。`Note` ノードにはエントリ全文のみ。
  復元 (`comfyc extract`) はエントリと各モジュールを相対配置で書き戻す
  (パスは `..` / 絶対成分を採用せず、既存ファイルは `--force` 無しに上書きしない)。
- 復元は `comfyc extract <workflow.json>`。探索優先順位は
  `extra.comfyc.source` → `properties.comfyc_source` 付き
  `Note` → `pub graph` を含む `Note` が1件だけの場合 (GUI 保存で `extra` が
  落ちたファイル向け)。issue #40 で recipe.json は廃止したため recipe の `source` 経路は無い。

---

## 4. descriptor (アプリ用フォーム定義)

> **issue #40 (設計書 13) で recipe.json は廃止した。** `graph`、`json_path` /
> `json_paths`、`variants`、同梱 `source` は無い。実行は入力値で param 既定値を
> 置換して `.chanpuru` を再 compile し、得た prompt を投入する。
> descriptor は generate のフォーム生成に必要な射影で、graph を含まない。

```json
{
  "comfyc_version": "0.1.0",
  "schema_fingerprint": "sha256:…",
  "params": [
    {
      "index": 0,
      "name": "prompt",
      "type": {"kind": "str", "multiline": true},
      "default": ""
    },
    {
      "index": 1,
      "name": "seed",
      "type": {"kind": "seed"},
      "default": null,
      "control": "randomize"
    },
    {
      "index": 2,
      "name": "width",
      "type": {"kind": "int", "min": 64, "max": 2048},
      "default": 1024
    }
  ],
  "outputs": [
    {
      "node": "txt2img/SaveImage#0",
      "kind": "image",
      "type": "IMAGE",
      "json_id": "txt2img/SaveImage#0",
      "sink": "save",
      "persistent": true
    }
  ],
  "meta": {
    "name": "txt2img",
    "description": "…",
    "source_format": "comfyc-source/1",
    "source_filename": "txt2img.chanpuru",
    "source_sha256": "sha256:…"
  }
}
```

- descriptor は**既定値 compile** (宣言既定値で決定的) から作る。
  含むのは `params` + `outputs` + `meta` のみで、`graph`・`json_path`・
  `variants`・ソース本文は含まない。
- `values` は全経路 (generate フォーム / preset / history / 外部 API / CLI) で
  共通の単一形式 `{"<paramName>": <value>}`。実行時はサーバが値を param 表へ
  置換して `.chanpuru` を再 compile する。
- `type` は [`08-generate-widgets.md`](08-generate-widgets.md) と
  [`10-custom-widgets.md`](10-custom-widgets.md) の widget 記述子をそのまま
  継承する: `widget` (`checkbox` / `color` / `file` / `select` / `slider` /
  `number` / `text` / `seed` / `list`)、`on`/`off` (bool-enum)、`media`、
  `element_widget`、plugin フィールド、数値範囲・step。
- 既定値の無い seed param には `control: "randomize"` が付き、サーバが
  seed を採番して値として渡す。
- DYNAMICCOMBO / DYNAMICGROUP のサブ入力としてのみ使われる param には、
  `variant: {"param": "<親 param>", "values": [...]}` の表示条件が付くことがある
  (親の選択肢に応じてフォームの表示を切り替える)。廃止した bool トグルの
  `variants` とは無関係。
- `meta.description` は `pub graph` 宣言の直前にある連続コメント行 (`//` / `///`、
  属性行は読み飛ばす) を集めたもの。ソースメタが無い場合は空文字列になる。
  `meta.source_*` はファイル名とハッシュのみで、ソース本文は同梱しない。
- `schema_fingerprint` は情報用 (実行ごとに現行スキーマで再検証するため)。
- 実行後の実際の出力 (構造 param により件数が変わり得る) はその回の compile
  結果から得る (descriptor の既定値スナップショットではない)。

### 4.1 Recipe ツリーと同梱 preset

recipe は `.chanpuru` ファイルであり、「動画用」「あのモデル用」「i2i 用」の
ようなモデル・用途ごとの階層フォルダで管理する (manifest ファイルは不要):

```text
<recipe-root>/<カテゴリ階層...>/
  README.md                  # この置き場の説明 (先頭段落がツリーの要約になる)
  <stem>.chanpuru            # Recipe の正本 (直下の各 *.chanpuru が1 Recipe)
  presets/
    <stem>-<label>.values.json    # 同梱 preset の入力値 (全経路共通の values 形式)
    <stem>-<label>.<ext>          # preset のプレビュー媒体 (任意)
```

- 探索ルートは `comfyc-web --recipe-dir` (繰り返し可) / `$COMFYC_RECIPE_DIR`、
  既定は `./recipes`。配下を再帰走査し、`*.chanpuru` を直下に持つディレクトリが
  Recipe の置き場になる (階層の深さは8まで、`presets` と隠しディレクトリは辿らない)。
  Recipe の id はルートからの相対パスと stem をつないだもの (例: `image/sdxl/txt2img`)。
  画面では左サイドバーの折りたたみ式ツリーとして表示し、ユーザー preset も
  同サイドバーから参照する。
- Web サーバは `GET /api/generate/recipes` で発見・概要 (`presets` を含む) を返し、
  `GET /api/generate/recipes/<id>` で descriptor (`id` / `name` / `stem` 付き)、
  `GET /api/generate/recipes/<id>/presets/<file>` でプレビュー媒体を配信する。
  preset の values は発見応答に含め、ピッカーから適用できる。
  コンパイルできないエントリは一覧に `error` つきで残し、一覧全体は落とさない。
- ユーザー preset は `/api/generate/presets` の CRUD (`GET` / `POST` /
  `GET /<id>` / `DELETE /<id>`) で管理する (旧 library API は廃止)。
  history は `{target, values, outputs}` を記録し、復元は source + values の再 compile。
- 同梱 preset は `<stem>-<label>` ベース名で Recipe に紐づく。
  画像なしの `.values.json` だけのエントリも名前つき preset として扱う。
- モジュール参照 (`use`) は置き場ディレクトリ内と `--lib-path` から解決する
  (複数ファイルプロジェクト §11 と同じ規則)。
- recipe の永続化は `.chanpuru` のみ。コミットする `*.recipe.json` 成果物は無く、
  単体配布も `.chanpuru` をそのまま使う。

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
- `COMFY_DYNAMICCOMBO_V3` (`size_mode` 等) は選択肢キーの Enum として扱い、
  サブ入力はドット付き引数名で書く。prompt への出力も同じドット平坦キー
  (`size_mode.width`) で、既定値のある必須サブ入力は emit 時に補完する。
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

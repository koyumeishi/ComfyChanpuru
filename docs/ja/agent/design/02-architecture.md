# 02. アーキテクチャ

> 言語仕様の規範は [`reference/README.md`](../../reference/README.md)。本書中の旧記法 (`.get()` 等) は v1 の記録である。

> ステータス: ドラフト。実装スタック (§8) は選定中。

---

## 1. 全体像

```
┌──────────────────────────────────────────────────────────────┐
│ エディタ (VSCode / Web)                                       │
│   textDocument/didChange ──► LSP ──► diagnostics, completion  │
└──────────────────────────────────────────────────────────────┘
                                  │ (LSP over stdio)
┌─────────────────────────────────▼────────────────────────────┐
│ comfyc-lsp (サーバ)                                              │
│   document store (VFS) / incremental parse                    │
├──────────────────────────────────────────────────────────────┤
│ comfyc-analyzer (中核ライブラリ)                                 │
│   lexer → parser → AST → HIR → typeck → graph IR → emit       │
│                        ▲                                      │
│                        │ Schema DB                            │
│              ┌─────────┴──────────┐                           │
│              │ object_info.json   │ ← ComfyUI から取得/更新    │
│              └────────────────────┘                           │
└──────────────────────────────────────────────────────────────┘
                                  │
                    ┌─────────────┴─────────────┐
                    ▼                           ▼
          prompt.json (API)            descriptor (graph を含まないフォーム定義)
                    │
                    ▼
          ComfyUI HTTP API  (/prompt, /ws, /history)
```

---

## 2. クレート構成 (Rust の場合)

| クレート | 責務 | 依存 |
|---|---|---|
| `comfyc-syntax` | lexer, parser, AST, rowan による lossless CST | 最小 |
| `comfyc-schema` | `object_info` → 型モデル / 列挙型 / レンジ型の生成、バージョン管理 | serde |
| `comfyc-hir` | AST → HIR (名前解決済み・型注釈付き) | syntax, schema |
| `comfyc-typeck` | 型検査、定数評価 (const-eval)、診断 | hir, schema |
| `comfyc-graph` | HIR → グラフ IR (ノード/エッジ/パラメータ穴)、トポロジカル整列、id 決定 | typeck |
| `comfyc-emit` | グラフ IR → prompt.json / workflow.json / descriptor (params + outputs + meta) | graph |
| `comfyc-fmt` | フォーマッタ | syntax |
| `comfyc-cli` | `comfyc` (`compile` / `check` / `fmt` / `run` / `nodes sync`) | 全部 |
| `comfyc-lsp` | LSP サーバ | analyzer 全部 |
| `comfyc-client` | ComfyUI HTTP/WS クライアント (queue, 進捗, 履歴, 画像取得) | graph |
| `comfyc-web` | 生成用アプリ (UI + comfyc-client + 値つき再 compile 実行) | client |

**設計原則**: `comfyc-analyzer` 系は **I/O を持たない純粋ライブラリ**にする。
そうすれば同じコードが (a) CLI、(b) LSP、(c) WASM でブラウザ内、(d) アプリ内に載る。

---

## 3. コンパイルパイプライン

```
bytes
  │ lexer (logos / 手書き)
  ▼
tokens
  │ parser (再帰下降 + Pratt)
  ▼
CST (rowan)  ──────────────► formatter / semantic tokens
  │ lower
  ▼
AST (typed, 所有権あり)
  │ resolve (スコープ、use 文、関数シグネチャ)
  ▼
HIR
  │ const-eval & typeck (単一パスで相互再帰)
  ▼
THIR (型付き・定数畳み込み済み)
  │ graph build (ノード発行、DCE、トポロジカル整列)
  ▼
GraphIR  ──► emit ──► prompt.json / workflow.json / descriptor
```

### 3.1 なぜ CST と AST を分けるか

- LSP の編集耐性: 壊れたソースでも CST は常に作れる → 補完が効く。
- フォーマッタは CST 上で動く (コメント・空白を保持)。
- AST は意味解析用に簡略化した所有権付き構造。

### 3.2 定数評価と型検査を同時に行う理由

`KSampler(steps = 20 + 5)` のように定数式が引数に来るため、
型検査の時点で定数値を確定させる必要がある。よって:

- `ConstValue` を型検査の結果に持たせる (`ty + Option<ConstValue>`)。
- 定数でない式 (`Handle`) は型だけを持つ。
- レンジ検査・列挙検査は定数があるときだけ厳密に行い、無いときは型で判定。

### 3.3 診断

`comfyc-typeck` は診断を **収集して返す** (最初のエラーで止めない)。
各診断は以下を持つ:

```rust
struct Diagnostic {
    span: Span,              // ソース位置
    code: DiagCode,          // CCP0101 など
    severity: Error | Warning | Hint,
    message: String,
    labels: Vec<(Span, String)>,
    fixes: Vec<Fix>,         // quickfix (LSP code action)
}
```

エラーコード表は `docs/ja/agent/design/04-diagnostics.md`。

---

## 4. スキーマ DB (`/object_info`)

### 4.1 取得とキャッシュ

```
comfyc nodes sync --server http://127.0.0.1:8188
```
- `GET /object_info` を取得し、`comfyui.object_info.json` として保存。
- 併せて **fingerprint** を記録: `sha256(sorted(class_name + input 構造))`。
- サーバの `object_info` は起動ごとに変わり得るので、LSP 起動時に
  サーバへ問い合わせ、fingerprint が変わっていれば **通知 + 差分表示**。
- サーバに繋がらない場合はキャッシュで動く (オフラインで型検査可能)。

### 4.2 正規化

`/object_info` の生 JSON は書き方が揺れる (`[[...]]` 旧形式 vs `["COMBO", {options}]` 新形式、
multi-type 文字列 `"FLOAT,INT"`、`"*"`)。これを一度だけ正規化する:

```rust
enum InputKind {
    Socket { ty: TypeRef },              // ソケット接続専用
    Widget { ty: TypeRef, widget: WidgetSpec },  // 値もリンクも可
    Hidden { origin: HiddenOrigin },
}

struct WidgetSpec {
    default: Option<ConstValue>,
    range: Option<Range>,        // min/max/step/round
    options: Option<Vec<ConstValue>>,  // COMBO
    multiline: bool,
    upload: bool,                // image_upload
    dynamic: bool,               // 動的 combo (ファイル一覧など)
}
```

正規化ルール (ComfyUI master ソースで検証済み — 詳細は
[../research/object-info-schema.md](../research/object-info-schema.md)):
- `["INT", {min,max,default}]` → `Widget{ ty: int<min..=max>, ... }`
- 裸リスト `["a","b","c"]` / `["COMBO", {options:[...]}]` → `Widget{ ty: enum{...} }`
- `["COMBO", {"remote": {...}}]` (新形式) → `str` + CCP05xx 警告 (候補不明)
- `["IMAGE", {}]` → `Socket{ IMAGE }`
- `"FLOAT,INT"` → `Union(float, int)`
- `"*"` → `Any`
- `forceInput: true` → widget を落として `Socket` 扱い
- `hidden` グループ (`unique_id`, `prompt`, `dynprompt`, `extra_pnginfo`,
  `auth_token_comfy_org`, `api_key_comfy_org`, `comfy_usage_source`, `execution_list`)
  は言語からは設定不可 (自動注入)。宣言有無に関わらず emit しない。
- `input_order` は widget 出力順の権威ソース (`preserve_order` で読む)。
- `control_after_generate: true` → descriptor param の `control` へ (API には出さない)。
- `tooltip` (入力単位) / `DESCRIPTION` / `OUTPUT_TOOLTIPS` → LSP hover。
- `DEPRECATED: true` → 使用時 CCP06xx 警告。
- v3 API ノードも `GET_NODE_INFO_V1()` により **v1 形として返る** ため、
  schema 側は v1 形のみ parse すればよい。

### 4.3 動的 combo の扱い

2 系統ある (検証済み):
1. **サーバ起動時に解決されるもの** (`folder_paths.get_filename_list` 等):
   object_info に静的リストとして載るが、サーバ再起動で内容が変わり得る
   → fingerprint 差分検出 (02 §4.4) で対応。
2. **remote COMBO** (`{"remote": {"route": ...}}`, LoadImageOutput で確認):
   候補が object_info に載らない。ソースでは `str` として受け、**値は検査しない**
   (存在チェックは任意の `comfyc check --online`)。
将来 `image = @input.foo.png` のようなファイル参照リテラルを用意する。

### 4.4 スキーマのバージョンと互換性

- descriptor に `schema_fingerprint` を埋める。
- アプリは起動時にサーバの fingerprint と比較し、不一致なら警告 + 再コンパイル促し。
- カスタムノードの削除・改名を検出するため、**クラス名の集合差分** を diagnostics に出す。

---

## 5. グラフ IR

```rust
struct Graph {
    nodes: Vec<Node>,
    params: Vec<Param>,          // アプリが差し替える穴
    outputs: Vec<NodeId>,        // 出力ノード
}

struct Node {
    id: NodeId,                  // 決定的文字列 id
    class: ClassRef,             // "KSampler" / "impact.FaceDetailer"
    inputs: BTreeMap<InputName, InputValue>,
    // provenance: ソース上の span (hover / go-to-definition / 逆引き用)
    origin: Option<Span>,
    aliases: Vec<Span>,          // CSE で併合された他の出現位置
}

enum InputValue {
    Const(ConstValue),
    Link { node: NodeId, slot: u8 },
    Param { index: u32 },
    Defaulted,                   // 省略 (JSON に出さない)
}
```

### 5.1 トポロジカル整列と id 決定性

- 並び順は「DFS のポストオーダー」で決定的に。
- id はソースパスから生成 (01 §5.7)。
- CSE は別レイヤ (01 §5.7)。パス id を振ってから併合する。
- **出力:** `prompt.json` は `{"<id>": {"class_type": ..., "inputs": {...}}}`。
  id の順序は JSON オブジェクトなので意味は無いが、差分を見やすくするためソートして出す。

### 5.2 到達可能性

出力ノードから辿れないノードは **コンパイル時に警告** (`unused node`)。
ComfyUI 側でも実行されないため、デバッグ時間の浪費を防ぐ。

### 5.3 キャッシュ効率

- ノード id が安定 → ComfyUI の実行キャッシュが効く。
- 定数もソースから決定的に決まる → 同一入力なら同一ハッシュ。
- `seed` が `random` のときは **コンパイル時に乱数を固定しない**。
  代わりに `param` としてアプリ側が毎回埋める (もしくは `randomize` 指定で
  送信時に生成)。これにより「グラフは同じ、seed だけ違う」を表現できる。

---

## 6. LSP 機能

| 機能 | 実装 | 優先度 |
|---|---|---|
| diagnostics (parse/type/range/combo) | typeck | P0 |
| completion (ノード名、引数名、列挙値、メンバ) | schema + resolve | P0 |
| hover (ノード説明、引数の説明、型) | schema (`description`, `tooltip`) | P0 |
| signature help (引数一覧、required マーク) | schema | P0 |
| go-to-definition (変数、use、ノード定義) | resolve | P0 |
| document symbols (graph 一覧) | AST | P1 |
| semantic tokens (ソケット型で色分け) | CST | P1 |
| code action (did-you-mean、型変換ノード挿入、引数補完) | typeck | P1 |
| inlay hints (引数型、出力型、id) | THIR | P1 |
| formatting | comfyc-fmt | P1 |
| rename (変数、graph 名) | resolve | P2 |
| compile-on-save → JSON プレビュー | emit | P1 |
| グラフのプレビュー (Mermaid / canvas) | graph | P2 |
| ~~逆方向: JSON → ソース (decompile)~~ | 廃止（一方向化） | — |

### 6.1 補完の UX (最重要)

`n.CheckpointLoaderSimple(ckpt_name = "|")` の位置で:

1. `ckpt_name` の combo 候補 (モデル一覧) を **ファイル名でフィルタ**して出す。
2. 候補には分類ラベル (checkpoints / loras …) を付ける。
3. 不正値なら diagnostics に「近い候補 3 件」を出す。

`n.|` の位置で:
1. ノード名を fuzzy 検索 (`KSampl` → `KSampler`, `KSamplerAdvanced`)。
2. カテゴリ (`sampling`, `loaders`) でグループ化。
3. 直前に使ったノードを優先。

`n.KSampler(|)` の位置で:
1. 未指定の `required` 引数を先に、`optional` を後に。
2. 既に指定済みの引数は出さない。
3. 各引数の型とデフォルトをラベルに表示。

変数・呼び出しの後の `.` の位置 (`ckpt.|`、`tint.|`、`tint.get().|`) では:
1. レシーバの型を推論し、ノード出力レコードのフィールド、レコード型の
   フィールド、`widget.*` の `.get()`、色の `.to_str(fmt = ...)` 等の
   メンバー候補を出す (チェーン連鎖にも対応)。
2. `.to_str(|)` では `fmt` 引数名、`.to_str(fmt = "|")` では形式名
   (`hex` / `0x` / ...) を出す。hover / signature help でも同じ情報を示す。

### 6.2 サーバとの連携

LSP 起動時に `--server` が指定されていれば:
- `GET /object_info` を取得 (fingerprint 比較)。
- `GET /models`, `/embeddings` で combo 候補を最新化。
- 以降はポーリングせず、変更検知は手動コマンド (`comfyc nodes sync`) か
  `--watch-schema` 指定時のみ。

> 補完候補を毎回サーバに問い合わせる設計は遅い。**スキーマをローカルに持つ**のが正解。

---

## 7. 生成アプリ (最終形)

### 7.1 構成

```
┌────────────────────────────────────────────┐
│ UI (Web / Tauri / egui)                    │
│  ├ パラメータパネル  ← descriptor.params (型から自動生成) │
│  ├ プレビュー / ギャラリー ← /view, /history       │
│  ├ キュー状態       ← /ws (progress, executed)     │
│  └ ソースエディタ (任意) ← comfyc-lsp (WASM or 別プロセス)│
├────────────────────────────────────────────┤
│ comfyc-runtime                                 │
│  ├ values → 既定値を置換 → .chanpuru を再 compile → prompt.json │
│  ├ POST /prompt (client_id)                 │
│  ├ WS 購読 → UI へ進捗                      │
│  └ 結果取得 (/history, /view)               │
└────────────────────────────────────────────┘
```

### 7.2 「graph mode ではない」の意味

ユーザはノードを触らない。触るのは **recipe が公開したパラメータだけ**。
よって descriptor の `params` スキーマが UI 生成の唯一の情報源になる:

```json
{
  "params": [
    {"name": "prompt", "type": "str", "multiline": true, "default": ""},
    {"name": "width",  "type": "int", "range": {"min": 64, "max": 2048, "step": 8}, "default": 512},
    {"name": "seed",   "type": "seed", "default": "random", "control": "randomize"},
    {"name": "sampler_name", "type": "enum", "options": ["euler", "dpmpp_2m"], "default": "euler"}
  ],
  "outputs": [{"node": "txt2img/SaveImage#0", "kind": "image", "type": "IMAGE"}]
}
```

→ アプリ側はこの JSON からフォームを自動生成できる。型情報がそのまま UI になる。

`outputs` はグラフの戻り値ノードと、出力ノード（`output_node` の `SaveImage` 等）の
呼び出しごとに1件ずつ入ります。`kind` はノードの出力型（`type` に生型を保持）からの
対応付けで、対応表は次のとおりです。

| kind | 対応する出力型 | 実行結果の扱い |
|---|---|---|
| `image` | `IMAGE` | 画像ファイルとして表示 |
| `mask` | `MASK` | （単独ではファイル化されず、画像変換ノード経由で `image` になるのが通常） |
| `audio` | `AUDIO` | 音声ファイルとして表示・再生 |
| `video` | `VIDEO` | 動画ファイルとして表示・再生 |
| `text` | `TEXT` / `STRING` | テキストファイルへのリンクとして表示 |
| `int` / `float` / `bool` | `INT` / `FLOAT` / `BOOLEAN` | スカラー値（ファイル出力なし） |
| `latent` | `LATENT` | 内部配線用の値（ファイル出力なし） |
| `model` / `clip` / `vae` / `conditioning` / `controlnet` | `MODEL` / `CLIP` / `VAE` / `CONDITIONING` / `CONTROL_NET` | 内部配線用の値（ファイル出力なし） |
| `value` | 上記以外 | `type` フィールドで生型を参照 |

実行時にファイルが生成される出力（画像・動画・音声・テキスト）は、履歴エントリの
`images` 配列に `{filename, kind, url, ...}` として収集されます（キー名は互換のため
`images` のまま、`kind` で区別します）。複合出力ノード（例: チェックポイント
ローダの `MODEL/CLIP/VAE`）の戻り値は、参照したスロットの型で種別が決まります。

`IMAGE` は_ComfyUI ではバッチ (テンソル) 値_であり、1つの出力に複数画像が
含まれ得ます。`outputs` のエントリはシンクノード単位なので、生成ファイル数は
エントリ数と一致するとは限りません。`list<Image>` の戻り値は要素ごとに
シンクされるため、ファイル数は「要素数 × 各要素のバッチサイズ」の合計になります。

### 7.3 実行時のパラメータ埋め込み

`param` は graph IR の `InputValue::Param { index }`。
実行時に `index → 実値` を解決して `prompt.json` を組み立てる。
**コンパイルは 1 回、実行は何度でも** — これがパフォーマンス上の要点。

---

## 8. 実装スタック (選定中)

要件:
- Windows で動く (現状 Rust のみ導入済み)。
- LSP サーバとして動く。
- コアをブラウザ (WASM) でも動かせるとなお良い (アプリ内エディタ用)。
- パーサ/型検査の記述が苦痛でないこと。

候補と評価は `docs/ja/agent/design/05-stack.md` (リサーチ結果を反映して確定)。

暫定方針: **Rust コア + WASM + 薄いシェル**。
理由: (a) 現環境で即ビルドできる、(b) 単一バイナリ配布、(c) 同一コードを
CLI/LSP/アプリで共有、(d) rowan/salsa という LSP の実績ある部品がある。

---

## 9. テスト戦略

| 層 | 手法 |
|---|---|
| lexer/parser | `insta` スナップショット (入力 → CST の S 式) |
| 型検査 | テーブル駆動: `tests/typeck/*.chanpuru` + 期待診断 (`//~ ERROR CCP0102`) |
| codegen | ゴールデン: `tests/codegen/*.chanpuru` → `*.prompt.json` |
| 一方向compile | `.chanpuru` → prompt.json のゴールデン比較 (往復は廃止) |
| LSP | `tower-lsp` を stdio で起動し JSON-RPC を流す統合テスト |
| スキーマ | 実サーバの `object_info` を複数バージョン分フィクスチャ化 |
| 回帰 | 実在ワークフロー 20 本をコーパスに |

### 9.1 意味的同値比較

JSON は id が異なり得るので、比較は **正規化**してから:
1. id をトポロジカル順の連番に振り直す。
2. キーをソート。
3. 浮動小数は `1e-6` の相対誤差で比較。
4. ウィジェットのデフォルト省略は「サーバ側デフォルトと同じ」なら同値とみなす。

---

## 10. リスク

| リスク | 影響 | 対策 |
|---|---|---|
| カスタムノードの型が信用できない (`*`, 動的 INPUT_TYPES) | 型検査が通っても実行時に落ちる | `any` を警告、`comfyc check --online` で実サーバ検証 |
| `OUTPUT_IS_LIST` の実行時型変化 | 静的型と実値がズレる | 型に `list<T>` を明示、`INPUT_IS_LIST` ノードは専用型 |
| サブグラフ非対応 | 大きなワークフローで平坦化が辛い | 言語側の関数で吸収 (インライン展開) |
| ノード id の不安定性 | キャッシュミス | パスベース id (01 §5.7) |
| UI 形式 workflow.json の仕様変更 | workflow.json 出力が壊れる | API 形式を正とし、UI 形式はベストエフォートとする |

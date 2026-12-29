# 13. 値つき再 compile・recipe.json 廃止・preset 管理 (Issue #40)

> 本書は 2026-12-27 の設計判断の記録。**実装済み** (2026-12-27/28 の step 1–6、
> recipe.json / variants の残存整理とドキュメント更新まで完了)。Issue #40「設計の見直し」
> (recipe を compile 済みで渡すのをやめ、`.chanpuru` のまま毎回 compile する)
> を、pre-release のため破壊的変更を許容した上で全面的に採用する。
>
> 前提資料: [`03-json-format.md`](03-json-format.md) §4 (recipe 形式 — **本書で廃止**)、
> §4.1 (recipe ツリー — 形式を変えて存続)、
> [`08-generate-widgets.md`](08-generate-widgets.md) (descriptor / widget 記述子)、
> [`09-editor-mode-ui.md`](09-editor-mode-ui.md) (Editor の成果物定義 — 改訂)、
> [`10-custom-widgets.md`](10-custom-widgets.md) (plugin と descriptor)、
> [`11-external-rest-api.md`](11-external-rest-api.md) (D8 / ext API)。

## 1. 背景と決定

現行は「compile 一回 → 実行は JSON patch」である: recipe.json が param の
`json_path` を持ち、実行時に `apply_params` が値を patch する。構造可変は
bool param の `if` 条件に限られ、全組み合わせを `variants` として事前列挙
(toggle ≤ 4 = 2^n グラフの同梱) していた。非 bool param は構造に入れられず、
`for` の要素数・`if` の閾値・文字列分岐などは表現できない。

実測 (release build, プロセス起動・書き出し込み):

```text
txt2img 110ms / recipe_params 83ms / recipe_toggle 83ms / ui_showcase 84ms
```

compile 1 件が 100ms 未満であり、run ごとに compile し直しても画像生成時間
に対して無視できる。よって **中間成果物 (recipe.json) を抜き、実行の正本を
「既定値を入力値で置換した再 compile」に一本化する** (2026-12-27 決定):

- generate mode は **`.chanpuru` を参照し、input widget と生成物のみに集中**する
  モードとする (recipe を受け取る設計は廃止)
- 実行 = default を入力値で置換して compile → prompt → 従来どおり
  `comfyc-web` 経由で ComfyUI へ投入 (間接投入は `/api/submit` + jobs を維持)
- CLI も不要なものは削除してよい

## 2. 用語

| 用語 | 意味 |
|---|---|
| **recipe** | generate に公開された `.chanpuru` 1 件 (原本)。永続化は `.chanpuru` ファイルのみ (ディレクトリ・API path の名称は変えない) |
| **descriptor** | 既定値 compile から得られる form 定義 (`params` + `outputs` + `meta`)。recipe.json の後継で、**graph を含まない** |
| **values** | param 名 → 値の JSON object。generate form・preset・history・ext API・CLI で**共通の単一形式** |
| **preset** | recipe に対する名前つき values セット (+ 任意の preview media)。1 workflow に対し prompt・出力 size 等を変えた入力を複数運用するユースケースの中核 |
| **history** | run 記録 `{recipe 参照, values, outputs}`。復元 = source + values の再 compile |

## 3. 実行モデル

```text
.chanpuru (param = 宣言既定値つき compile-time constant)
   ├─ check / editor / descriptor 生成 … 既定値で決定的 compile (旧 toggle と同じ不変条件)
   └─ run … 既定値を入力値で置換して再 compile → prompt.json
             → POST /api/submit (comfyc-web 経由) → ComfyUI
```

- **決定性**: check・editor 診断は宣言既定値で決定的 (「compile は宣言既定値で
  決定的」という従来の不変条件を維持)。run 時だけ実値で評価される。
- **性能**: run 時 compile は 1 件のみ (~100ms)。sweep N 件 = N 回 compile
  (生成時間に対し無視できる)。descriptor 用の既定値 compile は従来の
  files+schema 指紋キャッシュ (`recipes.rs` 方式) を継続。run 側のキャッシュは
  不要 (必要なら値 hash を鍵に追加する程度で足りる)。

### 3.1 言語一般化 — const context への param 参照を全型で許可

- 対象: `if` 条件 / `for` iterator / 定数演算 / f-string 補間 / `.len`。
  `if width > 1024`、`for i in 0..count`、`for x in list_param`、
  `"{prompt} {style}"`、`items.len` などが書けるようになる。
- bool に限った toggle 特殊扱い (`bool_formula_branch` の toggle 収集、
  `MAX_TOGGLE_PARAMS`、`variants` 生成) は**全部削除**し、一般機構に置換。
- 「const context で使う param には既定値が必要」要件を bool 限定から
  全型に一般化 (CCP0314 の文面更新)。
- 実装箇所は 2 箇所の並列 const-eval: `comfyc-typeck` (`check/pure.rs`,
  `check/stmt.rs`) と `comfyc-graph` (`lower/expr.rs`, `lower/stmt.rs`)。
  両方を同じ規則にする (既定値で評価)。
- run 時の暴走保護は既存 budget がそのまま有効: unroll ≤ 256
  (`DEFAULT_UNROLL_LIMIT`)、expand 2M、nodes 10 万、str 4MiB、list 10 万。
  超過は diagnostic → run 失敗として表面化。
- 置換値の型・範囲検証 (`int<1..=50>` 等) は bind 時に宣言型に対して行う。
  descriptor 検証との二重は compile 側を最終防线とする。

### 3.2 実装 seam — param 表の既定値置換

値の差し込みは **Value 束縛の差し替えではなく、param 表の既定値置換**で行う
(2026-12-27 決定):

- 低下前に param 表 (`Builder` 内の `self.params`、`builder.rs:run_inner`)
  の既定値を実値で置き、`Value::Param` / `Value::ColorParam` / `Value::SeedParam`
  の identity は変えない。
- 理由: color param の `.to_str(fmt=…)` 形式メソッド (`lower/call.rs`)、
  autogrow 入力の param 行 (`lower/autogrow.rs`)、seed 束縛が param identity に
  依存しており、`Value::Const` 束縛 (旧 `Builder.overrides` の方式) では
  これらが壊れる。param 表置換なら既存の配管 (emit の既定値埋め、format 変換、
  seed) がそのまま実値に対して動く。
- const context の評価は param 表の値を読む (旧 `bool_formula_branch` の
  eval が既にそうしているのを一般化)。
- 旧 `Builder.overrides` (bool 束縛) と `generate_variants` は削除。
- 新入口: `lower_file_with_values(file, schema, graph, values)` +
  「values → 置換値」の正規化 helper (§6)。CLI と web で共用。

## 4. 廃止リスト (breaking)

| 廃止対象 | 現状の場所 |
|---|---|
| **recipe.json 形式そのもの** (03 §4) | `to_recipe_json*` (`comfyc-emit/recipe.rs`)、`comfyc compile --recipe`、recipe への source 同梱 (workflow 同梱 §3.3 は**残す**) |
| **variants 機構** | `GraphVariant` / `graph.variants` / `generate_variants` / `MAX_TOGGLE_PARAMS` / `toggle_params`、emit の `variants` 出力、param の `toggle` フィールド |
| **json_path patch 実行** | `apply_params` / `select_recipe_variant` / `json_path`・`json_paths` フィールド (`comfyc-client`)、`POST /api/patch` (`generate_api.rs`) |
| **`structural` フラグ** | **採用しない** (決定)。毎回 compile するため patch の整合性問題が存在せず、generate mode は graph を表示しないため区別を示す場所もない。将来必要になれば descriptor への additive 追加で足せる |
| **store の recipe JSON snapshot** | library (保存済み) / history の recipe 本体保存 → source snapshot + values (§7) |
| **editor handoff の recipe JSON** | `editor.js` の `{recipe, server}` → `{source, graph, server}` |
| **ext API の inline recipe JSON** | D8 の 3 形式から `recipe` を削除。inline `source` のみ flag gate (`--allow-inline-recipe` → `--allow-inline-source` に統一) |
| **`examples/` ディレクトリ規約** | `presets/` に改名 (§7)。`<stem>.recipe.json` 同梱も廃止 |
| **repo 内の *.recipe.json** | `examples/*.recipe.json`、`recipes/image-basic/*.recipe.json` 等 |
| **generate UI の recipe 系表示** | variants カウント (`generate.js`)、recipe JSON の参照経路 |

## 5. descriptor (recipe.json の後継)

compile 結果から form 生成に必要な投影のみを返す。実体は recipe.json から
graph・`json_path`・`variants` を抜いたもの:

```json
{
  "comfyc_version": "0.1.0",
  "schema_fingerprint": "sha256:…",
  "meta": {"name": "txt2img", "description": "…", "source_filename": "txt2img.chanpuru"},
  "params": [
    {"index": 0, "name": "prompt", "type": {"kind": "str", "multiline": true}, "default": ""},
    {"index": 3, "name": "seed",  "type": {"kind": "seed"}, "default": null, "control": "randomize"},
    {"index": 4, "name": "cfg",   "type": {"kind": "float", "min": 0.0, "max": 20.0, "step": 0.1}, "default": 7.0}
  ],
  "outputs": [{"node": "txt2img/SaveImage#0", "kind": "image"}]
}
```

- `type` 記述子 (`on`/`off`・`format`・`element_widget`・`widget`・`plugin` 系) は
  08-generate-widgets / 10-custom-widgets の仕様を**形状そのまま**継続。
- 生成は既定値 compile から (`comfyc-emit` の `recipe_params` /
  `recipe_outputs` / `param_type_descriptor` を `recipe.rs` → `descriptor.rs`
  に移設)。キャッシュは `recipes.rs` の指紋方式を継続。
- `schema_fingerprint` は informational (実行は毎回現スキーマで再検証される)。
- run 後の実 outputs (構造 param で件数が変わり得る) は run compile の結果から。

## 6. values の形式と正規化

- **単一形式** `{"<paramName>": <value>}` を全経路で共用 (決定):
  generate form / bundled preset / user preset / history / ext API `values` /
  CLI `--values <file>` (examples の `.values.json` と同一形式)。
- 正規化 (values → param 表の置換値) は descriptor 記述子で駆動して
  server 側に一元化。`apply_params` 側にあった変換群はここに一本化される:
  - checkbox bool-enum → `bool` (on/off 文字列は emit が widget 形状化)
  - color → 正規化 hex (出力形式は `.to_str(fmt=…)` 宣言に従い emit が変換)
  - list → 要素列 (autogrow 行は低下時に展開)
  - file/media → `<subfolder>/<name>[temp]` 注釈形 (11 の D10 を継続)
  - seed `control: "randomize"` → **server が採番して値として渡す** (決定。
    `jobs.rs` の現行規約と同じ)
- 違反の表面化: 型・範囲・enum 非属は param 名つき diagnostic。
  ext API では値起因を 422 `validation_failed`、構造由来
  (unroll 超過・compile 失敗) を 422 `compile_failed` + diagnostics。

## 7. preset 管理 (library の置換)

ユースケース: **1 つの workflow (.chanpuru) に対し、prompt や出力 size を
変えた入力セットを複数用意して使い分ける**。よって管理単位は
「recipe (.chanpuru 原本) + そこから派生した入力設定ファイル群」であり、
旧 library (recipe snapshot の保存) は **preset 管理**に役割変更する。

### 7.1 3 系統の values とその置き場

| 系統 | 実体 | 置き場 |
|---|---|---|
| **bundled preset** | `<name>.values.json` (+ 同名 media = 生成例 preview) | recipe 置き場直下の `presets/` (旧 `examples/` から改名) |
| **user preset** | `{id, name, target, values, createdAt}`。`target` は tree recipe id または handoff source | store (旧 library の後継。API も library → presets に改名) |
| **history** | run 記録 `{target, values, outputs}`。復元 = source + values の再 compile (決定)。「save as preset」導線を付ける | store |

- bundled preset は values.json 必須、同名 media は任意の preview。
  media 単独 (旧「生成例」) を一覧に残すかは実装時の軽微な判断とする。
- recipe の永続化は `.chanpuru` ファイルのみ (tree ディレクトリ)。store は
  preset と history だけを持つ。editor 由来の取り込みは handoff
  (一次性、§9) か、`.chanpuru` として recipe ディレクトリへ保存する導線
  (将来項目) で行う。
- store v2: `{version: 2, presets: […], history: […]}`。旧 library の recipe
  snapshot は破棄 (source 埋め込みから values を取り出して preset 化する
  軽微 migration は任意・best effort)。

### 7.2 UI

- recipe を開く → descriptor で form 生成 → preset picker
  (bundled + user を統合表示) で値を流し込む → Run。
- **Run のたびに compile するため、どの param が構造に効くかを UI は区別しない**
  (`structural` 不要の決定どおり)。
- prompt preview は run と同一の値つき compile 経路で生成する。

## 8. Web API 変更 (comfyc-web)

| API | 変更 |
|---|---|
| `GET /api/generate/recipes` | 継続。応答は descriptor 由来の summary (`examples` → `presets`) |
| `GET /api/generate/recipes/<id>` | recipe 本体 → **descriptor 応答**に変更 |
| `GET /api/generate/recipes/<id>/presets/<file>` | 旧 `examples/<file>` から改名 (values / preview media 配信) |
| `POST /api/generate/run` (新) | `{recipeId または handoff/source, values}` → 値つき compile → prompt → job。`POST /api/patch` は削除 |
| `POST /api/generate/presets` 系 (新) | 旧 library CRUD の改名・置換 (`{target, values, name}`) |
| `POST /api/generate/handoff` | body を `{source, graph, server}` に変更 (recipe JSON 廃止) |
| history | 記録を `{target, values, outputs}` に。復元は run と同一経路 |
| `POST /api/run` (editor Run) | 継続 (既定値 + seed 乱数の compile → 投入) |

browser は compile しない (server のみ)。`/api/submit` + jobs による
ComfyUI への間接投入は現行のまま。

## 9. editor mode

- handoff: `{source, graph, server}`。未保存バッファ・複数ファイル
  プロジェクトは `/api/run` と同じ ProjectContext 扱いで source + modules を渡す。
- Artifacts の recipe タブは削除 (prompt / workflow は維持)。設計書 09 の
  「Editor の主要な成果物は Recipe」を「成果物は `.chanpuru` そのもの」に改訂。
- `/api/run` は現状維持 (値を渡す口は将来追加可)。

## 10. CLI (comfyc)

| 種別 | 項目 |
|---|---|
| 維持 | `check` / `compile` (prompt, `--workflow`) / `fmt` / `nodes` / `dirs` / `extract` (**workflow.json のみ**。recipe 経路は削除) |
| 削除 | `compile --recipe`、`--no-embed-source` の recipe 部分 |
| 追加 | `run --set <name>=<value>` (繰り返し可) と `run --values <file>` — values 形式は §6 と共通。既定値を置換して compile → 実行 |

`comfyc-client` は `apply_params` / `select_recipe_variant` を削除し、
**ComfyUI への enqueue / poll / download に縮小**する。

## 11. クレート影響表

| crate | 変更 |
|---|---|
| `comfyc-graph` | `lower_file_with_values` 追加、param 表既定値置換、const context の param 許可 (`lower/expr.rs`, `lower/stmt.rs`)、`variants`/`GraphVariant`/`generate_variants`/`overrides`(bool 束縛) 削除 |
| `comfyc-typeck` | `check/pure.rs`, `check/stmt.rs` の const 評価を同じ一般化、既定値必須要件の全型化 |
| `comfyc-emit` | `recipe.rs` → `descriptor.rs` (params/outputs/meta のみ)。`to_recipe_json*`・variants 出力・recipe source 同梱を削除 |
| `comfyc-client` | `apply_params` 系削除、HTTP client のみに縮小 |
| `comfyc-web` | `recipes.rs` (descriptor 化・presets 改名)、`generate_api.rs` (`handle_patch` 削除 → run-compile)、`jobs.rs` (値つき compile)、`store.rs` (v2: presets + history)、`ext_api/*` (内部差し替え、語彙維持)、`editor.js` / `generate.js` |
| `comfyc-cli` | §10 の通り |
| docs | §12 の通り |

## 12. 移行・テスト・ドキュメント更新

- repo 内 `*.recipe.json` (examples / recipes 配下) を削除。
- tests: `comfyc-emit` の recipe tests → descriptor tests へ書き換え、
  `comfyc-client` の `apply_params` tests 削除、`comfyc-web/tests/app.rs` の
  patch/variants 系を run-compile 系へ、CLI `run.rs` に `--set`/`--values`
  を追加、`comfyc-graph`/`comfyc-typeck` に値置換と const-context param の
  一般化テスト (if 閾値・for 回数・list param・範囲違反・unroll 超過)。
- docs: 03 §4 を本書 §5 へ差し替え、§4.1 は `presets/` 規約に更新。
  00-overview の成果物表 (`*.recipe.json` 行) 削除、08 の `json_path` 記述削除、
  09 の成果物定義、10 の descriptor 形状維持を明記、11 の D8 更新
  (`library:` 削除、`--allow-inline-source`)、README / CHANGELOG。
- store v2 移行 (§7.1)。

## 13. 実装順序 (ハンドオフ)

1. **言語側**: `comfyc-graph` + `comfyc-typeck` — param 表置換・const context
   一般化・variants 削除 (この時点で `recipe_toggle` 例は「toggle param つき
   if」がそのまま動き、variants なしで意味が保たれることを確認)
2. **emit**: `recipe.rs` → `descriptor.rs` 移設、`comfyc-client` 縮小
3. **web**: run-compile endpoint・descriptor 応答・store v2・presets 改名、
   `generate.js` / `editor.js` 差し替え
4. **ext API**: create/descriptor/params の内部を差し替え、`library:` 削除
5. **CLI**: `--recipe` 削除、`run --set` / `--values`
6. docs・examples・repo 内生成物の片付け

各段階で workspace のテストが緑のまま通る形で分割できる
(1–2 は純粋な library 変更、3–5 は server/CLI の段階的な差し替え)。

## 14. 決定記録 (2026-12-27)

| 項目 | 決定 |
|---|---|
| 実行モデル | recipe.json 受けを廃止。実行 = 既定値を入力値で置換した再 compile (Issue #40 を全面採用、破壊的変更許容) |
| generate mode | `.chanpuru` 参照・input widget と生成物のみに集中 |
| seed `control:"randomize"` | server が採番して値として渡す |
| history 復元 | source + values の再 compile (schema drift 時は診断つき失敗が正しい) |
| `structural` フラグ | **不要・出さない** (毎回 compile のため区別に意味が無い) |
| values 形式 | 全経路で単一形式 `{"<paramName>": <value>}` に統一 |
| 用語・管理 | recipe = `.chanpuru` 原本 / **preset** = 派生した入力値セットの複数管理。library → preset 管理へ役割変更 |
| 用語の継続 | 「recipe」は artifact でなく `.chanpuru` 単位を指す語として継続 (dir・API path の改名 churn を避ける) |

## 15. 残る未決点 (実装時に軽く決める)

- ~~media 単独の旧「生成例」エントリを presets 一覧に残すか (§7.1)~~ — 実装済み: media 単独も values 単独も preset として一覧に出す
- ext API に `preset:` ref を公開するか (values は直接渡せるので Optional) — 未実装 (open)
- editor から recipe ディレクトリへの `.chanpuru` 保存導線 (将来項目) — open
- preset の import/export UI (ファイル形式は共通のため transfer 自体は自明) — open

# ComfyChanpuru 進捗まとめ

> 最終更新: 2026-12-28（issue #40 値つき再 compile・recipe.json 廃止・preset 管理。旧称ComfyFlow / `.cfl` / `cfl`）
> 規範となる言語仕様は [`../reference/`](../reference/README.md)、
> v1 の設計履歴は [`design/01-language.md`](design/01-language.md)、
> ロードマップは [`design/07-roadmap.md`](design/07-roadmap.md) を参照。

## プロジェクト概要

ComfyUI のノードグラフ（workflow.json）を、型付きプログラミング言語 `.chanpuru`
で記述し、LSP で型検査しながら `prompt.json` / `workflow.json` /
`prompt.json` / `workflow.json` と、生成アプリ用の descriptor へコンパイルするツールチェーン (issue #40)。

- 言語名: **ComfyChanpuru**、拡張子 `.chanpuru`、CLI `comfyc`
  （2026-12-10 改名。旧 ComfyFlow / `.cfl` / `cfl`。LSP は `comfyc-lsp`、
  Web は `comfyc-web`、クレート接頭辞は `comfyc-`、診断コードは `CCP0xxx`、
  環境変数は `$COMFYC_OBJECT_INFO` で旧 `$CFL_OBJECT_INFO` も移行用に受理。
  拡張子 `.chanpuru` は衝突調査の結果 (`.cfl` = IMVU 製品ファイル、
  `.ccp` = 3 用途で使用中) による選定で、詳細は design/01-language.md §6。
  例外として、サンプルが参照する入力画像 `cfl_test.png` は
  ComfyUI/input 側の実ファイル名のため旧名のまま維持している）
- トップレベル宣言は `pub graph`（エントリ）と `fn`（ヘルパ）に加え、
  ファイルスコープの不変定数 `const`（可変グローバルは持たない）
- 出力は暗黙ルート（出力ノード呼び出しの収集）＋末尾式 return の併用
- 最終目標: 言語を内蔵した非グラフ型の生成アプリケーション

## リポジトリ構成

| クレート | 役割 |
|---|---|
| `comfyc-schema` | `/object_info` 正規化（型モデル、fingerprint、bool-enum 吸収） |
| `comfyc-syntax` | lexer / rowan CST / AST 低下、範囲式 `a..b`、raw string |
| `comfyc-typeck` | 型検査＋定数評価（単一パス）、診断コード CCP0xxx |
| `comfyc-graph` | AST → GraphIR 低下（CSE、到達不能剪定）、autogrow 展開 |
| `comfyc-emit` | prompt.json / workflow.json / descriptor 出力 |
| `comfyc-fmt` | AST プリンタによる整形（冪等） |
| `comfyc-cli` | `comfyc` バイナリ（check/compile/run/fmt/nodes sync） |
| `comfyc-lsp` | LSP サーバ（診断・補完・hover・定義ジャンプ・整形） |
| `comfyc-client` | ComfyUI API クライアント（submit/history/WS 進捗） |
| `comfyc-web` | Web UI（ComfyChanpuru エディタ＋ComfyUI 実行 `/`、recipe 生成フォーム `/generate`） |
| `comfyc-project` | 複数ファイルプロジェクトの読み込みと合成（モジュール解決・`pub` 可視性） |
| `comfyc-dirs` | 固定ディレクトリ解決（OS 標準既定・環境変数/config 上書き）＋アクセスポリシー＋任意の MXC レイヤー |
| `comfyc-wasm` | GitHub Pages エディタ (`webapp/`) 向けの依存ゼロ WebAssembly モジュール |
| `comfyc-licenses` | バイナリ配布用サードパーティライセンス収集（THIRD_PARTY_LICENSES.txt / licenses.json / CycloneDX SBOM。ライセンス文書参照） |

フィクスチャ:

- `docs/fixtures/object_info.json` — 実 ComfyUI から取得したスキーマ（1114 クラス）
- `docs/fixtures/workflows/` — 実 workflow 17 件（blueprint 16 件＋default_workflow）。
  GLSLShader / ResizeImageMaskNode（いずれも `COMFY_DYNAMICCOMBO_V3` 使用）の
  公式 blueprint から workflow 生成を検証するテストが `crates/comfyc-cli/tests/templates.rs` にある
- `examples/classical_upscale.chanpuru` — 実サーバ検証済みの古典処理グラフ例

## 検証済みの到達点

- **M0〜M5 の基盤が実装済み。** 詳細は [`design/07-roadmap.md`](design/07-roadmap.md)。
- 実 ComfyUI（CPU、embeddable Python）で古典的処理グラフを実行し、
  32×32 出力と workflow.json 形状の完全一致を確認（ブロッカー A 解消）。
- `comfyc run` の WebSocket 進捗表示を実サーバで確認（接続失敗時は履歴ポーリングへフォールバック）。
- ワークスペース全体テストが通過する（`cargo test --workspace`、0.1.0-beta.1 フリーズ時点で 369 テスト。`test result` 行から再集計可能）。

## 値つき再 compile・recipe.json 廃止・preset 管理 (Issue #40、2026-12-27/28)

設計記録: [`design/13-compile-per-run.md`](design/13-compile-per-run.md)。

- **言語**: `lower_file_with_values` / `lower_decl_with_values` /
  `parse_param_values` が入力値を param 表へ置換しつつ `Value::Param` identity を維持する
  (color の `.to_str`、autogrow、seed)。const context (`if` / `for` / 範囲 / 定数演算 /
  f-string / `.len` / index) への param 参照を bool 限定から全型へ一般化 (既定値つきのみ、
  既定値なしは CCP0314)。bool トグルの `variants` 機構 (`GraphVariant` / `variants` /
  `generate_variants` / `overrides` / `MAX_TOGGLE_PARAMS`) は撤去した。
- **emit**: `recipe.rs` を `descriptor.rs` に改名し、`to_descriptor` は
  `params` + `outputs` + `meta` のみを返す (graph・`json_path`・`variants`・ソース本文なし)。
  `to_recipe_json*` は削除。`comfyc-client` は HTTP/WS クライアントに縮小。
- **web**: `POST /api/generate/run` が値で既定値を置換して毎回再 compile する
  (preview は compile のみ)。`GET /api/generate/recipes/<id>` は descriptor を返し、
  `examples/` は `presets/` に改名、`POST /api/patch` と recipe JSON 経路は削除。
  store v2 は `{version: 2, presets, history}`、library CRUD は
  `/api/generate/presets` に改名、history は `{target, values, outputs}` を記録し復元は
  再 compile。handoff は `{source, graph, server, projectDir}`、Editor Artifacts の
  recipe タブは削除、Generate のフォームは descriptor から作り構造 param を区別しない。
- **ext API**: `library:` と inline recipe JSON を廃止。`recipeRef` は `tree:` のみ、
  inline `source` は `--allow-inline-source` gate、prompt 生成は同じ値置換→再 compile 経路。
- **CLI**: `compile --recipe` を削除し、`run --set name=value` (反復可) と
  `run --values <file>` を追加。`comfyc extract` は workflow.json のみ。
- **docs/examples**: repo 内の `*.recipe.json` と `examples/` presets を整理し、
  設計書 00/01/02/03/05/07/08/09/10/11/13 とユーザー文書を descriptor / preset モデルへ更新。
  残る未決点は設計書 13 §15 に記載。

## 名前付き enum 型と `include_str` (Issue #49, #62、2026-12-30)

- **名前付き enum 型 (#49)**: トップレベル宣言 `enum Name { A, B, ... }`
  (lexer/CST/AST/fmt)。バリアントは文字列そのもので、`Name.Variant` は
  その enum 型の文字列定数。enum 型名は宣言ファイルの型名前空間で解決する
  (ドット区切り型名は廃止のまま。モジュール越しは `pub enum` の
  バリアント値を `lib.Name.Variant` で参照し、マージ時に書き換え)。
  enum 型の `graph` パラメータは selector になる: `Param.enum_options` →
  descriptor `{kind: "enum", options}`。候補外の実行値は CCP0302。
  combo widget の候補集合が enum の候補を包含すれば接続できる (`spec.rs`)。
  診断: 存在しないバリアント CCP0306、重複 CCP0206、非 pub enum の
  モジュール参照 CCP0205 / 存在しない enum CCP0202。
- **`include_str("...")` (#62)**: プロジェクトローダが読み込み時に
  呼び出し元 `.chanpuru` ファイル基準の相対パスで解決し、UTF-8 テキストの
  文字列リテラルへ置き換える (1 MiB 以下。絶対パスとディレクトリ外へ抜ける
  パスは拒否。失敗はすべて CCP0204)。単一ファイル解析 (プロジェクト
  ディレクトリの無い WASM エディタ) では CCP0204。`.chanpuru` 間の値共有は
  従来どおり `use` + `pub const`、プロンプト等のテキスト資源は `include_str`。
- **否決**: #50 (struct) — 名前付きパッケージはレコードリテラル/レコード型で
  足り、struct 型の graph パラメータは UI 入力にできない (CCP0315)。
  #60 (`#[...]` 属性) — v2 は `@attr(...)` 単一形式と決めており、
  `@ui(slider, step = 8)` + `int<1..=100>` で例示は既に書ける。

## 絞り込み型の廃止と範囲の `@ui` 集約 (Issue #60 再オープン、2026-12-31)

前節の「#60 否決」を置き換える。

- **調査結果**: 絞り込み型 (`int<...>` / `float<...>` / `str<len...>`) は
  `graph` パラメータ以外での実用例がなかった (配布サンプルでは widget の
  ドメイン指定としてのみ使用。内部用途は合成テストのみで、1件は平たい
  `int` パラメータの受け渡しをむしろ妨げていた)。内部専用として残すのでなく
  記法ごと廃止した。
- **除去**: CST/AST の `Refined` と `Refinement`/`NumLit`/`CmpOp`、
  typeck の `Ty::Refined*` (代入可能性・包含・値域検査)、graph の
  `param_declared_range`、fmt/LSP の型表示。旧綴りは構文エラー (CCP0101)。
  widget スキーマ範囲の検査 (CCP0307) は不変。
- **`@ui(range = min..=max)`**: 新しい `@ui` 引数。typeck で解析し
  (不正形・非数値境界・数値型以外は CCP0317)、comfyc-graph で
  `ui_param_range` → `Param.min/max/max_exclusive` へ低下し、既存の
  descriptor 交差と実行値検証に合流する。`@ui(slider)` は `range = ...`
  必須。範囲外の既定値は CCP0307。examples (recipe_params / ui_showcase と
  再生成した workflow) と各テストを移行済み。
- **採らなかったもの**: #60 提案の `#[widget(...)]` 綴り。v1 の第2形式は
  無引数の `#[name]` のみで、v2 の `@attr(...)` 単一形式は維持し、範囲と
  step の設定だけを `@ui` に集約した。

## 固定ディレクトリ・アクセス制限・コンテナ・WASM エディタ（2026-12-16）

設計記録: [`design/12-dirs-sandbox-containers.md`](design/12-dirs-sandbox-containers.md)、
ユーザー向け資料: [`../human/deployment.md`](../human/deployment.md)。

- **固定ディレクトリ** (`comfyc-dirs`、CLI/Web/LSP 共通): ユーザー directory に
  `lib/` (既定のモジュール探索)、`inputs/` (再利用する入力アセット)、
  `outputs/` (ローカル保存する run 結果) を追加。全ディレクトリは
  フラグ > `COMFYC_*_DIR` 環境変数 > `config.json` キー > OS 標準既定 で解決され、
  解決元が記録される。Settings には全パスと Open ボタンが表示され、
  ライブラリ/レシピ/入力/出力を即時変更できる (`GET`/`POST /api/dirs`、
  `GET /api/open-directory`)。Generate のファイルパラメータに入力アセット
  選択肢が付き、Editor の結果と Generate の履歴に「出力先へ保存」が追加され、
  `comfyc run` の既定出力先が固定 outputs になり、`comfyc dirs [--open <種別>]` で
  表示・開けるようになった。
- **アクセス制限レイヤー1** (`comfyc-web --restrict-fs` /
  `COMFYC_RESTRICT_FS=1`): 読み書きを設定済みディレクトリのみに、
  ComfyUI サーバを loopback + 設定済みのみに制限し、ポリシー外の
  プロジェクト/lib リクエストは拒否または設定済み値へ戻す。監査修正として
  ext API 一時クリーンアップの包含チェックと、指紋走査の symlink 循環ガード。
- **アクセス制限レイヤー2 (実験的)**: `--mxc` でプロセス自身を
  Microsoft Execution Containers (MXC) 配下で再起動する
  (任意の `mxc-sdk` feature、Windows)。強制できないホストでは起動せず
  (fail-closed)、逃げ道は明示的な `--mxc-fallback` のみ。同じポリシーは
  MXC スキーマ 1.0.0 JSON として書き出せる (`AccessPolicy::to_mxc_policy_json`)。
- **Docker**: `Dockerfile` (マルチステージのソースビルド)、
  `Dockerfile.distroless` (CI musl バイナリを Distroless へ)、
  `compose.yaml` (GHCR イメージ・データボリューム・トークン必須)、
  `.github/workflows/container.yml` (`release.yml` がテストゲート通过后に
  呼ぶリリース専用ワークフロー。musl → GHCR へ attestation 付きでプッシュし、
  ソース版イメージは実行ごとにスモークテスト。PR/main ではビルドしない)。
- **GitHub Pages WASM エディタ**: `crates/comfyc-wasm` は依存ゼロの
  `extern "C"` コンパイラモジュールで、通常の `wasm32-unknown-unknown`
  ビルドだけで済む。`webapp/` + `pages.yml` で単一ファイルの
  `.chanpuru` → `workflow.json` エディタを Pages へデプロイする。

## ユーザーディレクトリとカラーピッカー v3、タブ操作（2026-12-15）

feedback 対応:

- **ユーザー directory**: `comfyc-web` の設定・状態の基点として OS 標準の
  per-user 領域を用意する（`--user-dir` / `$COMFYC_USER_DIR`、既定は Windows
  `%APPDATA%\ComfyChanpuru`、macOS `~/Library/Application Support/ComfyChanpuru`、
  Linux `$XDG_CONFIG_HOME/ComfyChanpuru`）。配下に `config.json`（設定ファイル）、
  `object_info.json`（同期済みスキーマ）、`data/`（generate ストア）、
  `projects/`（基本プロジェクト）、`recipes/`（ユーザーの recipe・widget）
  を起動時に用意する。既定プロジェクトは `--project-dir` →
  `$COMFYC_PROJECT_DIR` → `config.json` の `projectDir` → `projects/` の順。
  `POST /api/project` の変更は `config.json` へ保存され再起動で復元される。
  旧 `./.comfyc-web/generate-store.json` があればそれを優先（移行で履歴を失わない）。
- **カラーピッカー v3** (`recipes/widgets/color-picker.js`): 既定面を HSV の
  彩度×明度スクエアにし、Oklch 面は CSS Color 4 の chroma reduction
  （同じ明度・色相のまま彩度を二分探索で sRGB gamut 内へ寄せる独立実装）で
  表示色とクリック結果を一致させた。表示中の面だけを描画し、色相帯・色相環の
  土台をキャッシュ、ドラッグ再描画を rAF に寄せた。数値欄はコミット時適用、
  最近使った色の行、alpha 用チェッカーボード、実測サイズでの配置、
  `#rgba`・スペース区切り `rgb()/hsl()`・`oklch()` の受理を追加。
  設計参考は MDN / CSS Color 4 / oklch.com（コード転用なし）。
- **Editor タブ**: ミドルクリック（mousedown button===1）でタブを閉じるように
  した（従来の auxclick のみではオートスクロールで発火しない環境があった）。
  最後のタブを閉じたときに作る Untitled が旧バッファを引き継ぐ不具合を修正
  （`activateTab` のバッファ同期が新タブへ旧内容を書き写していた）。

## スコープ・`if` 式・`const` の導入（2026-12-14）

言語のスコープ規則を字句スコープに統一した (実用性優先の Rust 流):

- すべてのブロックがスコープであり、`let` は現在のブロックに束縛する
  (シャドーイング)。従来の「定数条件の `if` 枝が外側へ漏れる」「再束縛が
  最も近い外側の束縛を更新する」という規則は廃止。`for` 本体も反復ごとに
  新しいスコープになる (反復をまたぐ累積はできない)。
- 条件に応じた値の差し替えは `if` 式で書く (`let x = if c { ... } else { ... };`。
  `else` 必須、`else if` 連鎖可、枝の末尾式が値)。
- 反復をまたぐ累積は Rust 流の `let mut` + 代入文 (`x = ...;` は `let mut`
  束縛のみ、違反は CCP0107)。リスト累積は結合 `+` (`acc = acc + [elem];`)。
- グローバル変数は持たず、ファイル共有値は不変 `const` で表す
  (初期化式はコンパイル時定数のみ。`pub const` はモジュール修飾参照可)。
- `examples/recipe_toggle.chanpuru` / `helpers.chanpuru` と関連テスト・ドキュメントを移行済み。

## Round 29 の成果と一方向化（その後）

Round 29 では、実在 workflow フィクスチャ 15 件
（blueprint 14 件＋default_workflow）の decompile → compile 往復が通った。
その後、**往復（decompile）は不要**という判断により撤去し、
`.chanpuru` → JSON の一方向コンパイルに単純化した（詳細は下記「一方向化について」）。
往復検証で得られた知見のうち、言語側に残したものは次の通り。

1. **AUTOGROW / DYNAMICCOMBO / socketless のスキーマ表現**（`comfyc-schema`）
   - `COMFY_AUTOGROW_V3` は言語の `list<要素型>` として扱い、
     lowering で `images.image0` 等の展開名へ変換する。
   - `COMFY_DYNAMICCOMBO_V3` は選択肢キーの Enum として扱う。
   - `socketless`（CURVE/COLOR 等の JS エディタ入力）はウィジェットとして扱い、
     表現できない既定オブジェクトは省略してサーバ既定に委ねる。
2. **空候補 Enum の扱い**
   - 候補が空の COMBO（CustomCombo の choice、ファイル未配置のローダ等）は
     動的候補として値検査をスキップする（CCP0306 を出さない）。

## 一方向化について

- `comfyc decompile` コマンドと `comfyc-decompile` クレート、往復テストを撤去した。
  既存 workflow の移行は LLM 等が `.chanpuru` を書く想定で、製品は
  `.chanpuru` → JSON の一方向コンパイルに特化する。
- デバッグ用途として `compile --debug-map` を追加した。
  トポロジカル順の step ごとにノード id・クラス・ソース変数名・入力の出所を
  並べた対応表（`<stem>.debug-map.json`）を出力し、疑似 step 実行で追跡できる。
- 複数行文字列として raw string（`r"..."` / `r#"..."#`）を実装した。
  詳細は [`human/faq.md`](../human/faq.md) を参照。

## 既知の制限・残課題

- **DYNAMICCOMBO / DYNAMICGROUP のサブ入力はドット付き引数名で表現可能。**
  `size_mode.width = 512`、`loras.0.strength = 0.8` の形で書け、必須サブ入力の
  欠落は CCP0508/CCP0511（`@allow` で抑制可能）、既定値のあるサブ入力は emit 時に
  補完される。recipe ではサブ入力 param に `variant` 条件が付き、生成フォームは
  親 param の選択肢で表示を切り替える。MATCHTYPE 出力は連携入力の型に追随する。
- **AUTOGROW の検証は GLSLShader 中心。** フィクスチャ全体で 60 ノード以上に
  AUTOGROW/DYNAMICCOMBO が現れるが、明示的に検証しているのは
  GLSLShader 形式（list 引数）のコンパイルのみ。
- **socketless のオブジェクト既定値（CURVE 等）は省略される。**
  サーバ側既定値が使われるため、元の workflow と値が食い違う可能性がある。
- **言語にファイル読み込みは無い。** 読み込みは ComfyUI ノード側で行う（FAQ 参照）。
- **M2 完了条件は未達成。** 実在の実行可能 workflow 20 本の移植と実サーバ実行同値が
  本来の条件であり、検証はまだ途上にある。
- **LSP の残り**: salsa による増分パース、code action、実エディタでの確認。
- **アプリの残り**: seed 制御の完全対応。編集内容の永続化は localStorage
  （ソース・サーバ URL）で対応済み。シンタックスハイライト・hover・補完は
  Web エディタに実装済み（下記「Web エディタ/generate 改善」参照）。

## Web エディタ（comfyc-web）の追加

`comfyc-web` に ComfyChanpuru Editor を追加した（技術選定: Node なしで動くよう、
ビルド不要の単一 HTML を Rust バイナリに埋め込み配信する構成）。

- `/` — エディタ: 編集 → `/api/check` で debounced 型検査（診断クリックでジャンプ）、
  `/api/compile` で prompt/workflow/recipe プレビュー、`/api/format` で整形、
  **Run** は `/api/run` がサーバ側でコンパイル→`comfyc-client` で投入し、
  ジョブ (`GET /api/jobs/<id>`) の進捗と結果画像を表示する。**Open ComfyUI ↗**
  で ComfyUI サーバを別タブで開ける。
- `/generate` — recipe 生成フォーム（`/api/patch`）。投入は `/api/submit`
  経由のサーバ側ジョブ（結果画像も `/api/view` プロキシ）に統一し、
  ブラウザ直叩きで発生する ComfyUI の Origin/Host チェック 403 を回避する。
  recipe はライブラリとして保存して切り替えられ（file / paste（ページ上への
  Ctrl+V・drop）/ Editor の **Send to Generate ↗** からの handoff で投入可）、
  前回 recipe と recipe ごとの入力値は自動復元される。生成成功時は入力値・
  prompt・画像参照が履歴に残り、ギャラリーで拡大表示・入力確認・再利用ができる
  （画像実体は保持せず ComfyUI の `/view` を都度取得。ストアは
  `--data-dir` / `$COMFYC_WEB_DATA_DIR` / `./.comfyc-web/generate-store.json`）。
- スキーマは `--schema` / `$COMFYC_OBJECT_INFO` /
  `./comfyui.object_info.json` / リポジトリ内フィクスチャの順に探索し、
  起動後の `POST /api/nodes/sync`（サーバから取得）や
  `POST /api/schema`（object_info アップロード）で差し替え可能。
- 左サイドバーの **Node Library**: ノードクラス検索＋詳細（`/api/node`）＋
  呼出し挿入。表示は Category（スラッシュ階層）/ Provider
  （`python_module`、comfyc-schema で保持）/ Flat のツリー切替対応。
  入力中の補完は `comfyc-lsp` の `features` を lib 化して共有し、
  `/api/completion` 経由で LSP と同一ロジックの候補を出す。
- サンプルは `examples/` のトップレベル 11 本（classical_upscale / txt2img /
  img2img / helpers / recipe_* / ui_showcase / custom_widget / batch_list）と、
  CLI 統合テストで担保する `multi_file/`・`shared_lib/` ツリー。
  11 本は `/api/samples` で配信され、エディタの Samples メニューから読める。
  全サンプルのコンパイル可否は統合テスト（明示リストの検証を含む）で担保する。
- generate フォーム化の条件は全機能リファレンスの Web UI 節に明記した
  （宣言パラメータであること、widget 入力への使用箇所があること、
  列挙 widget へは `DynamicEnum` 宣言、等）。

## Web エディタ / generate 改善（2026-12-10 追加）

subagent 2件との検討（editor: overlay ハイライト＋hover、recipe: 実ユーザーの
ワークフロー想定）の結果を採用し、以下を実装した。

- **エディタのシンタックスハイライト**: 透明 textarea＋overlay `<pre>` 方式。
  クライアント側トークナイザが lexer 規則を鏡写しし、型位置・`alias.Class`・
  引数名・宣言名等を文脈分類する。診断範囲は波下線、カーソル単語の全出現を
  ハイライト。Highlight チェックで切替可（localStorage 記憶）。
- **Hover（型・定義情報）**: `POST /api/hover` が LSP `hover_at` を再利用。
  従来のクラス・引数に加え、変数使用箇所（パラメータ宣言型・let の推論型・
  初期化式）、`ckpt.model` 等のフィールド出力型、fn/graph シグネチャ、
  use エイリアスにも対応。**Ctrl+クリック / F12** で定義ジャンプ
  （`POST /api/definition`）。座標変換は mirror レイアウト方式。
- **recipe の範囲情報**: `comfyc-graph::Param` が宣言の絞り込み範囲
  （`int<64..=2048>` 等）と `list<T>` 要素型を保持し、emit が widget 側の
  `min`/`max`/`step`（全使用箇所で交差）・`tooltip`・`multiline`（従来常時
  false だった bug を修正）・`upload` を descriptor に載せる。
- **generate フォーム**: 数値 slider＋範囲検証、🎲 ボタンと random seed の
  入力書き戻し、色パラメータ（hex/`rgb()`/RGB リスト）のカラーピッカー＋
  HSV スライダ、list 編集器、enum の ↻ options 、画像パラメータの
  upload（選択/drag&drop/クリップボード貼り付け→`POST /upload/image` 中継）と
  サムネイル、「直前の生成画像を入力にする」chain（`/use-as-input`）。
- **Batch / sweep / 自動生成**: 単発生成を `runOne` に切り出し、繰り返し
  （seed 毎回変更）・数値/enum/文字列の sweep（リスト指定または範囲ステップ）・
  上限付き自動生成を逐次実行するキューを実装。履歴には batch 情報を記録。
  recipe ごとのプリセット（localStorage）と値の Copy/Paste JSON も追加。

## 定数四則演算の整備（2026-12-10 追加）

コンパイル時定数の四則演算（`+ - * / %`・単項 `-`）の穴を埋めた。

- 評価意味論を `comfyc-graph` の共有評価器に一本化し、型検査と低下で一致させた。
  0 除算・整数オーバーフロー・非有限な浮動小数結果は CCP0316 として
  `check` 時点で報告する（従来は `check` を通り compile 時のみ CCP0314 になっていた）。
- `fn` 本体中のパラメータ演算を定義時点では CCP0314 にせず、定数引数で呼べば
  結果の定数まで伝播する（widget レンジ検査も折り込み後の値で効く）。
  実行時引数で呼ぶと呼び出し側で CCP0314 になる。実行時値の演算は
  `ComfyMathExpression` 等の math ノードへ誘導する文面にした。
- 範囲式 `..` の優先順位を二項演算より弱く修正（`0..2 * 2` = `0..(2 * 2)`）。
  整形器も範囲を被演算子にする場合に括弧を残す。
- 浮動小数リテラルの指数表記（`1e3` / `1.5e-3`）に対応（Web エディタの
  トークナイザは対応済みだった）。
- プリミティブ名のノード出力（`INT`/`FLOAT`/`STRING`/`BOOLEAN`）を言語の
  プリミティブ型として扱い、`ComfyMathExpression` の出力をウィジェットへ
  繋げられるようにした。あわせて `names` 形式の autogrow
  （`values.a` 等の展開名）にも対応した。

仕様は `design/01-language.md` §5.9、FAQ の四則演算 Q を参照。

## 基本 math ライブラリ (`comfy.math`) の追加（2026-12-10 追加）

実行時値の四則演算を、基本ライブラリ関数として提供するようにした。

```chanpuru
use comfy.math as math
let wide = math.mul(a = width, b = 2)   // 実行時 → ComfyMathExpression ノード
let tall = math.div(a = 40, b = 2)      // 定数 → 20 に折り込み
```

- 提供関数: `add` / `sub` / `mul` / `div` / `mod`（引数 `a`/`b`）、`neg`（引数 `a`）。
  エイリアス名ではなく `use` パスで解決するコンパイラ組み込み名前空間として実装
  （型検査・低下・LSP 補完に対応。定数オペランドは折り込み、実行時値は
  `ComfyMathExpression` ノードへ低下し int/float の結果スロットを選ぶ。
  ノードがスキーマに無い場合は CCP0503）。
- `%` の意味論を Python の floor-mod（除数の符号）に統一した
  （定数折り込みと実行時ノードで一致させるため。前節の「被除数の符号」から変更）。
- ComfyUI 依存への判断（定数経路は無依存、依存先はコアノードのみ、
  欠落時は CCP0503、生ノード直接呼び出しのエスケープハッチ維持）は
  `design/06-stdlib.md` §6 に記録した。
- math 関数は位置引数でも書けるようにした（`math.add(width, 768)`、
  キーワードとの混在可）。位置引数の禁止判定（CCP0106）は呼び出し先依存の
  ため型検査層へ移し、ノード／ユーザー関数呼び出しでは従来通り禁止。
  おまけで組み込み `fixed(42)` の位置引数も通るようになった。

## 実行時演算子の解禁（2026-12-10 追加）

数値四則演算 (`+ - * / %`・単項 `-`) の被演算子に実行時値
（グラフ引数・ノード出力）も使えるようにした。実行時オペランドを含む
演算は `ComfyMathExpression` ノードへ低下する（math ライブラリ関数と
共通の lowering 経路）。定数が片側でも混ぜてよい（`width * 2 + 768` は
2ノードに連なる）。

注意点として、**コンパイル時定数が必須の文脈では従来通り CCP0314** になる:
`for` の反復対象・範囲式の辺（ループ回数）・`if` 条件・f-string 補間。
比較・論理演算・文字列結合も定数専用のまま。定数 0 での除算は
実行時オペランドでも CCP0316 を出す。

## エディタ hover 修正と generate 改善（2026-12-10 追加）

- **hover の境界バグ修正**: `n.CLIPTextEncode` のクラス名など単語頭オフセットで
  hover を呼ぶと、境界を含む範囲で左側の `.` トークンを掴んで情報が返らなかった。
  `token_at` を半開区間優先 (末尾はフォールバック) に直し、クラス名・引数名の
  頭位置でも詳細が返るようにした (LSP / Web エディタ共通)。
- **generate 画面**:
  - 現在の recipe バナーと recipe 選択カードを1つのカードに統合。
  - 履歴を折りたたみ可能なサイドペインにした (開閉状態は localStorage に保持)。
    最新の生成結果は履歴とは別枠の **Last output** カードにも表示される
    (履歴にも従来通り残る)。複数画像出力は全てサムネイル表示される
    (サーバ側も全出力ノードから画像を集めている)。
  - `list<str>` の画像パラメータ (複数入力画像) に、要素ごとのファイル選択
    (サーバの入力ファイル一覧)・アップロード・サムネイル・ドロップ対応を追加。
    生成画像を入力に使う操作もリストへ追記できる。
  - 履歴カードから **Copy prompt** (prompt 系の入力値をそのままコピー) ができる
    ようにした (Copy values / Reuse inputs は従来通り)。

## generate レイアウト再構成・editor 改善（2026-12-10 追加）

- **generate レイアウト**: recipe 関連（現在バナー＋ライブラリ選択＋ファイル/貼付）を
  画面上段フル幅のコンパクトな1行に統合。出力（Last output）は右側カラムに置き、
  履歴はその上に重なるオーバーレイ（History ボタンで開閉、状態を保存）になった。
  パラメータは個別カードとして表示する。
- **複数 Raw\<str\> 画像の候補・プレビュー修正**: `populateFileSelects` を
  要素再利用（select は入れ替えず選択肢だけ更新）＋パラメータごとの即時
  サムネイル更新に書き換え、アップロード／Use as input の後に全画像候補を
  リフレッシュするようにした（従来は2つ目以降の候補が古いままだった）。
- **editor カーソルずれ対策**: ハイライト層の同期を scroll から transform に変更し、
  スクロールバー幅の違いによるクランプ差を排除。font/margin/ligature を
  textarea と厳密に一致させた。ライブラリ（CodeMirror 等）への置換は行わない
  （単一ファイル・ビルド不要の構成を維持）。
- **vim モード（部分集合）**: トグル付きで提供。Esc/i・hjkl・w/b/e・0/$/^・
  gg/G・x/dd/yy/p/u に対応し、補完ポップアップ表示中と Ctrl/Meta 組み合わせは
  従来ショートカットに委ねる。状態は localStorage に保存。
- **サンプル追加**: `examples/recipe_params.chanpuru`（param 型カタログ）と
  `examples/recipe_images.chanpuru`（Raw\<str\> 複数画像入力）を追加し、
  Samples メニューに登録した。

## DynamicEnum / Unchecked\<T\> の導入（2026-12-10 追加）

値検査を放棄するエスケープハッチ `Raw<T>` の命名を見直した。

- **`DynamicEnum`**（新設）: graph 引数として enum widget（ファイルパス系 COMBO や
  sampler 等の列挙）へ接続するための型。候補集合はコンパイル時に閉じず、
  recipe では enum プルダウンになる。従来の `Raw<str>` 引数の主用途を置き換える。
- **`Unchecked<T>`**: 汎用の値検査バイパス（数値範囲の逸脱など）の正規名。
  旧名 `Raw<T>` は別名として引き続き受理する（表示名は Unchecked に統一）。

## ファイル入力の一般化（メディア種別対応）（2026-12-10 追加）

generate のファイルパラメータ判定・候補取得・アップロード・プレビューを
画像専用からメディア種別対応（image / audio / video）に一般化した。

- 検出は使用先クラス・入力名（LoadImage / LoadAudio / LoadVideo 系や
  `audio` / `video` 等の入力名）、パラメータ名、既定値・選択肢の拡張子から
  種別を推定する。カスタムノードのファイル入力も対象になる
  （checkpoint 等の非メディア候補は従来通りプレーンな enum のまま）。
- サーバの `/api/generate/input-files` は `kind` クエリで種別を指定でき、
  全クラスの COMBO 選択肢から拡張子で集める（LoadImage 系は従来通り全件）。
- アップロードは種別ごとの `accept`・ドロップ/貼り付け判定・サーバ側の
  拡張子許可（画像＋音声＋動画）に対応。プレビューは種別ごとに
  `<img>` / `<video>` / `<audio>` 要素を使う。
- あわせて、tiny_http が 32KB 超の応答を chunked 転送に切り替えチャンク境界が
  多バイト UTF-8 文字を分断する問題を修正した（`with_chunked_threshold(usize::MAX)`
  で Content-Length 固定にする）。ページ肥大化に伴い顕在化した不具合。

## コンパイル前ソースの同梱と復元（2026-12-11 追加）

`comfyc compile --workflow/--recipe` が既定でコンパイル元の `.chanpuru` 全文と
メタ情報（ベース名・graph 名・スキーマ fingerprint・全文 sha256・バイト数）を
実行に影響しない場所へ同梱する（形式 `comfyc-source/1`、03 §3.3/§4）。

- workflow: フロントエンド専用 `Note` ノード（`isVirtualNode` のため prompt
  変換で除外される。GUI で目視可能）＋ `extra.comfyc.source` の正本の二重化。
  `properties.comfyc_source` にはメタのみを載せる。
- recipe: `source` フィールド＋ `meta.source_*`。`graph` 自体は prompt と同一に保つ。
- `prompt.json` には入れない（未知クラスはサーバ検証で落ちる）。
  JSON へのコメント埋め込み（JSONC 化）も不採用: ComfyUI フロントエンドは
  素の `JSON.parse` で読み込むためコメントは構文エラーになる
  （`parseJsonWithNonFinite` のフォールバックもコメント除去はしない）。
  recipe 側の消費系もすべて厳格 JSON。
- 省略は `compile --no-embed-source`。復元は `comfyc extract <workflow|recipe.json>`
  （既定の出力先はメタの filename、既存ファイルは `--force` 無しに上書きしない。
  sha256 不一致時は警告）。GUI 保存で `extra` が落ちた場合は `Note` ウィジェットからも復元できる。
- Web エディタの compile 応答（workflow/recipe）にも同じ同梱を行う。

## generate 用 input widget の明示化（2026-12-11 追加）

recipe descriptor に `widget`（checkbox / color / file / select / slider /
number / text / seed / list）と `on`/`off`・`media`・`element_widget` を
コンパイラ側で明示し、generate が名前・拡張子 heuristic ではなく使用先
widget の仕様からコントロールを選ぶようにした（設計:
[`design/08-generate-widgets.md`](design/08-generate-widgets.md)）。

- **checkbox**: `bool` param（BOOLEAN widget / bool-enum 吸収済み widget）は
  checkbox。bool-enum は on/off 語（enable/disable 等）をラベルに表示し、
  prompt では文字列へ変換する（従来は param 既定値が真偽値のまま出力され
  サーバの combo 検証で落ちる問題があった）。
- **color / color chart**: COLOR widget（socketless）への `str` param は
  色コントロールに、色文字列リスト（`list<str>` の既定値が全て色）は
  要素ごとのスウォッチ列（color chart）になる。schema が `WidgetSpec.color`
  を保持する。
- **image / file**: メディア判定（使用先クラス・入力名・拡張子・upload）を
  Rust 側で行い `widget:"file"` + `media` として descriptor に載せる。
  list 要素のファイル選択も `element_widget:"file"` で明示される。
- **list**: `list<bool>` は要素ごとに checkbox。実行時の patch は
  `apply_params` が list 値を `{"__value__": [...]}` で包むようになり、
  素の配列がリンクとして解釈される問題も修正（旧 recipe にも効く）。
- workflow.json との互換性: `widgets_values` は位置依存のため、generate の
  ウィジェットは「1 param = 1 widget 入力」の表示形式に限定し、要素数・順序は
  変えない。CURVE 等のオブジェクト widget は位置を空けて占める既存方針のまま
  未対応（08 §4）。

## 明示 widget 型の追加（2026-12-11 追加）

コントロール判定が名前・既定値・使用先からの推定に依存していたため、言語側に
明示 widget 型を追加した（設計: [`design/08-generate-widgets.md`](design/08-generate-widgets.md) §6）。

- 書式: `widget.checkbox<bool>` / `widget.color` / `widget.color_chart` /
  `widget.image` / `widget.audio` / `widget.video` / `widget.file` /
  `widget.select` / `widget.slider<float<0.0..=1.0>>` / `widget.number<int>` /
  `widget.text` / `widget.list<T>`（省略形も可）。ドット区切り型名を文法に追加。
- 値は内側の型として透過的に使え、`.get()` も恒等として受理する。
  種別と内側の型・既定値の不一致は CCP0317 でコンパイル時に弾く。
- lowering が種別を `Param.widget` に記録し、emit は推定より優先して
  descriptor を決める。推定は明示の無いパラメータと旧 recipe のフォールバック。

## 推定の撤廃と色形式の chanpuru 側決定（2026-12-11 追加）

未リリースのため後方互換性は持たず、名前・既定値・使用先からの推定を全て撤去した。

- emit のメディア/色推定（detect_media 等）と schema の COLOR 保持を削除。
  descriptor は明示 widget 型か宣言型からの写像だけで決まる。
- generate 側の heuristic（名前・拡張子・既定値パース）と HSV 自動変換ツール
  （HSV/RGB 形式の自動書き戻し）を削除。色ピッカーは正規化 hex を編集するだけ。
- 色値型 `widget.color` を導入し、出力形式は `.to_str(fmt = ...)` で使用箇所が
  決める（hex / hex_alpha / 0x / 0x_alpha / rgb / rgba / hsv / hsva）。
  lowering が形式を記録し、emit と `apply_params` が変換する。
  同一パラメータの形式が食い違う場合は CCP0317。
- ファイルリストは `widget.image_list` 等の明示種別で宣言する。

## エディタのメンバー補完とメソッドヒント（2026-12-11 追加）

「`tint.get().to_str()` のような複雑な書き方は分かるが、打っている途中の
ヒントが無い」という声を受け、`.` の後のメンバー補完を追加した
（実装は `comfyc-lsp` の `features`)。LSP と Web エディタ
（`/api/completion`）で同一ロジックが効く。

- **メンバ変数**: レシーバの型を推論し、複数出力ノードのフィールド
  （`ckpt.clip` 等）、レコード型パラメータ／`fn` 戻り値のフィールド、
  ノード呼び出し直後（`n.Foo(...).`）にも候補を出す。パーサ回復で
  レシーバが消える位置（ブロック末尾の `tint.` 等）はテキスト走査で拾う。
- **メンバ関数**: `widget.*` には `.get()`、`widget.color` / 色値には
  `.to_str(fmt = ...)` を提案する。`tint.get().` のチェーンでも段ごとの
  型を追って次のメソッドを出す。Web エディタではメソッド確定で `(` が続く。
- **引数・形式名**: `.to_str(` → `fmt` 引数、`.to_str(fmt = "` → 形式名
  （`hex` / `0x` / ...、文字列内のプレフィックスで絞り込み）。
  `.get()` の中には候補を出さない。
- **hover / signature help**: `.get` / `.to_str` のメソッド名、`fmt` 引数名、
  形式値の文字列に hover 説明を追加。LSP の signature help はメソッド・
  math 関数・ユーザー `fn` にも対応（スキーマ無しでも出る）。
- LSP の補完トリガ文字に `(` / `,` / `=` を追加。

言語仕様は [`design/01-language.md`](design/01-language.md) §5.10、
よくある疑問は [`human/faq.md`](../human/faq.md)「`.` の後に何が書けるか」を参照。

## 言語仕様 v2.0 の確定（2026-12-11 追加）

「Rust 風なのにセミコロン不要で widget が特殊扱い」という指摘を受け、
形式言語として整備し直した。**後方互換は持たない。** 規範は [`reference/README.md`](../reference/README.md)
（文法 EBNF・意味論・診断表・[チュートリアル](../human/tutorial.md)）。

- **文の終端を統一**: `let` 文・式文・`use` は `;` 必須 (CCP0108)、末尾式と
  `for`/`if` 文は `;` を取らない、空文なし。整形器は欠落した `;` / `let` を補える。
- **`widget.*` 型を廃止**: 型は素の型に戻し、UI 種別は `@ui(...)` ヒント
  (slider/number/checkbox/text/color/color_chart/select/file/file_list) に分離した。
  `.get()` は削除。色はプリミティブ型 `color` となり、`.to_str(fmt = ...)` が唯一の変換点。
  recipe descriptor の形式は不変で、`Param.widget` はヒントから合成される。
- **二重仕様の解消**: 属性は `@attr(args)` 一形式 (`#[...]` 廃止)、真理値は
  `true`/`false` のみ、`Raw[T]` 別名と `DynamicEnum<...>` 綴りを廃止、
  ドット区切り型名を廃止。未知の型コンストラクタは CCP0318、未知の属性は CCP0209。
- **意味論の修正**: 絞り込み型の排他上限を型検査でも尊重する。平たい
  `int`/`float`/`str` から絞り込み型への暗黙代入を禁止。裸のノード呼び出しを
  CCP0203 (修飾必須)。死に枝内の出力ノードを CCP0401 判定から除外し、
  `fn` 内の出力ノードは呼び出し側の根として数える。宣言の再帰閉路を CCP0208。
- 全テスト・同梱例・FAQ・README を v2 記法へ移行済み (`cargo test --workspace` 全通過)。

## 色の数値出力・カラーピッカー・UIサンプル（2026-12-11 追加）

- **`.to_int(fmt = ...)` を追加**: 色を整数として出力する変換点。形式は
  `rgb24` (既定、0xRRGGBB) / `rgba32` (0xRRGGBBAA) / `argb32` (0xAARRGGBB)。
  descriptor の `format` には `int:rgba32` の形で記録され、emit (prompt/workflow) と
  `apply_params` が数値 JSON へ変換する。同一パラメータでの文字列形式との混在は CCP0317。
- **generate のカラーピッカーを自作実装に置換**: ネイティブの色入力を廃止し、
  Oklch の Lightness × Chroma 面 (sRGB ガマット外を減彩表示) ＋色相バーと
  RGB / HSL / Oklch / CMYK のグラデーション付きスライダー＋数値入力、Alpha、
  hex 入力、スポイト (EyeDropper API) を持つポップオーバーにした (設計参考: oklch.com)。
  値は従来通り正規化 hex で保持され、出力形式への変換はグラフ側の指定どおり。
- **`@ui(toggle)` を追加**: `bool` パラメータをスイッチ表示にできる (on/off 符号化は
  checkbox と同一)。descriptor の `widget` は `toggle`、生成UIはスイッチとして描画する。
- **UI確認用サンプル `examples/ui_showcase.chanpuru` を追加**: 全コントロール種別
  (slider/number/checkbox/bool-enum/select/seed/色・数値色/ファイル/画像リスト/
  色見本/list\<bool\>) を宣言する総合例。コンパイル成果物
  (`.prompt.json` / `.workflow.json` / `.recipe.json`) を同梱し、Web エディタの
  Samples 一覧にも登録した。ブラウザで /generate に読み込み、ピッカーの
  表示・HSL/Oklab 切替・hex 反映を実機確認済み。

## generate 画面の改善と bool トグル分岐（2026-12-11 追加）

- **generate レイアウト**: recipe 領域を折りたたみ可能なパネルにした
  （読み込み後は1行サマリに畳まれ、widget 領域が最大になる。開閉状態は保存）。
  左の入力欄を独立にスクロールする pane にし、右の Last output / History とは
  独立にスクロールする（デスクトップ幅のみ。モバイルは従来の縦積み）。
  Parameters の見出し＋Generate ボタンは左 pane 上部に sticky 固定した。
  入力/出力の境界はドラッグ（キーボード ←/→、ダブルクリックでリセット）で
  調整でき、幅は保存される。dice ボタンは seed 専用にした。
- **editor の自動コンパイル**: Send to Generate は常に最新ソースを
  コンパイルしてから送り（編集済みの古い recipe を送らない）、Run も
  先にコンパイルして Output / 診断を最新化する（失敗時は実行しない）。
- **batch の説明**: モードごとに何をするかの動的ヘルプ（`#batchModeHelp`）と、
  実行モデル（逐次実行・History 消費・Stop の意味・各モードの詳細）を
  batch パネル下部の固定文にした。あわせて bool の ON/OFF を比較する
  「Sweep bool」モードを追加した。
- **bool トグル分岐（`if` 条件の bool param）**: 既定値つき bool param の
  `if` 条件を recipe トグルとして許可した。コンパイルは宣言既定値で
  決定的に1グラフを生成し、recipe に `variants`（トグル値ごとの
  graph/params/outputs）を同梱する。`apply_params` がトグル値に一致する
  バリアントを選んでパッチし、generate ではトグル param がスイッチ表示になる。
  既定値なしは CCP0314（案内付き）、トグルは最大4つ。サンプル
  `examples/recipe_toggle.chanpuru` を追加。

## 複数ファイルと共有ライブラリ（2026-12-12 追加）

`pub` 宣言を「定義の流用」として実用化した。従来 `pub` は構文上だけ存在し、
複数ファイルや共有ライブラリの仕組みが無かった。

- **モジュール**: `use` パスが `comfy.*` でなければユーザー モジュールとして
  `.chanpuru` ファイルへ解決される（探索順: 取り込み元 → エントリ →
  `--lib-path` / `$COMFYC_LIB_PATH`。`<path>.chanpuru` と `<path>/mod.chanpuru`）。
  呼び出しは `ops.scale_by(...)` の修飾形のみ。
- **可視性**: 他モジュールから呼べるのは `pub fn` / `pub graph` のみ。
  private へのアクセスは CCP0205、モジュール未発見は CCP0204
  （いずれも元のファイルへ帰属して表示される）。
- **実装** (`comfyc-project` crate): 全モジュールを読み込んで1つの合成 File へ
  マージする（依存宣言のリネーム・修飾呼び出しの書き換え・Span シフト）。
  型検査・低下・ノード id 生成は従来 API のままで、id はエントリの graph 名基準。
  CLI の `check` / `compile` / `run` が `--lib-path`（繰り返し可）に対応し、
  診断はファイルごとに描画される。推移依存・循環読み込み・
  ライブラリ内 `pub graph` の `--graph` 直接コンパイルにも対応。
- **同梱と復元**: workflow/recipe の `comfyc-source/1` に依存モジュールも
  相対パス付きで同梱し、`comfyc extract` がツリーごと書き戻す
  （復元後にそのまま再コンパイル可能）。`extract` の出力先親ディレクトリも自動作成するようになった。
- **サンプル**: `examples/multi_file/`（app → pipeline → image_ops の推移依存と
  libpath_app）＋ `examples/shared_lib/prompt_ops.chanpuru`（配布用ライブラリ）。
  コンパイル可否は統合テストで担保する。
- **制限**: LSP / Web エディタは単一バッファのためモジュールを読めない（CCP0204 で案内）。
  `comfyc fmt` はファイル単位。re-export (`pub use`) は無く、ラッパー `pub fn` で代替する。

仕様は [`reference/language.md`](../reference/language.md) §11、入門は
[`human/tutorial.md`](../human/tutorial.md) §11、Q&A は [`human/faq.md`](../human/faq.md) を参照。

## Web / LSP のプロジェクト対応（2026-12-12 追加）

単一バッファだった Web エディタと LSP でも複数ファイルプロジェクトを読めるようにした。

- **Web**: プロジェクトディレクトリを起動時 `--project-dir` /
  `$COMFYC_PROJECT_DIR`、実行時 `POST /api/project` または Editor の
  **Project** 入力で決めると、編集バッファをそのディレクトリのエントリとして
  依存モジュールを読み込んで検査・コンパイル・実行できる（`comfyc-project` の
  `load_project_from_source` を使用）。探索パスは `--lib-path` /
  `$COMFYC_LIB_PATH` / `libPaths` で追加可。診断は依存ファイル側にも
  ファイル名つき（`external: true`）で返り、バッファの行には付けない。
  workflow/recipe への依存モジュール同梱も CLI と同形式。
- **LSP**: ドキュメントの実パスをエントリとして解決し、診断を各ファイルの
  URI へ公開する（依存が外れたら空診断で消去）。探索ルートはドキュメントの
  ディレクトリ・ワークスペースルート・`$COMFYC_LIB_PATH`。
  補完・hover・定義ジャンプは単一ファイル解析のまま。

## bundle → recipe への改名と Recipe ツリー管理（2026-12-12 追加）

生成アプリ用の成果物を `bundle` から **recipe** へ改名した（未リリースのため
旧形式の互換受けはしない）。運用は Pack/Profile の2段セレクトを廃し、
ディレクトリ階層をそのままツリー表示する形にした。

- **Recipe**: 旧 `*.bundle.json` → `*.recipe.json`（`comfyc compile --recipe`、
  `to_recipe_json`、API は `/api/generate/recipes`、履歴・ストアの項目も
  `recipeId` / `recipeName` へ）。サーバ側ストアの保存・読み込みは
  `/api/generate/library` に分離した。`pub graph` 直前の連続コメント行が
  `meta.description` になる
- **Recipe ツリー**: モデル・用途ごとに階層フォルダへ recipe 群＋`README.md`＋
  生成例（`examples/<stem>-<label>.<画像>` + `.values.json`）を置く。
  `comfyc-web --recipe-dir` / `$COMFYC_RECIPE_DIR`（既定 `./recipes`）配下を
  再帰走査し、`/generate` の左サイドバー（折りたたみ式）のツリーから葉を選んで
  生成例も適用できる。保存済みライブラリも同サイドバーに一覧表示する。
  サンプルは `recipes/image-basic/`
- **Preset**: recipe ごとの入力値セット（従来どおり。生成例の values も同じ形式）

## レコードリテラルと Generate UX 改善（2026-12-12 追加）

- **レコードリテラル**: `{field: 式, ...}` の式を新設。`fn` はレコード型を注釈して
  複数の値を返せるようになった（例: `-> {image: IMAGE, path: str}`）。
  重複フィールドは CCP0206、未知フィールド参照は CCP0313
- **コピー表示**: Editor の Output Copy と Generate の Copy 系ボタンで、
  成功時にボタンへ「Copied ✓」、失敗時に「Copy failed」と一時表示する
- **画像の投入先選択**: 履歴からの Use as input やファイルの貼り付け/ドロップで、
  画像パラメータが複数ある場合は投入先を選ぶダイアログを出す
- **カラーピッカー**: Oklch 面に加えて円環＋三角（HSV）面を切替で選べるようにした
  （選択は localStorage に記憶）

## Subagent 実使用レビューと診断・一貫性改善（2026-12-14 追加）

3 名の subagent に実際に CLI / DSL を使わせて批判的レビューを集め、
検証済みの指摘を修正した（branch `feat/subagent-dsl-review-ux`）。

- **bool トグル複合条件を有効化（仕様 §5.2 の未実装分）**: `if a && b` / `!a` /
  `a || b` / `a == true` 等が CCP0314 で弾かれていた（条件検査中の二項・単項演算が
  先に診断するため）。トグル式として認識できる場合は条件側の診断を巻き戻し、
  recipe バリアント生成まで通すようにした。
- **`check` と `compile` の一致**: (a) color param の出力形式競合を型検査層でも
  CCP0317 として検出（従来は低下層のみで `check` が通った）。(b) autogrow への
  実行時 `list<T>` パラメータは `check` でも CCP0314（従来は compile でのみ失敗。
  仕様 §6.2 を実装に合わせて修正）。(c) `fn` テンプレート内の文字列結合など
  定数専用演算を、graph から実行時引数で呼んだときに呼び出し側で CCP0314 とする
  （従来は compile で定義位置にだけ出た。テンプレート検査中は誤診断しない）。
- **診断の候補提示**: クラス名・入力名・パラメータ名・変数名・列挙値・フィールド・
  名前空間への「did you mean」を追加。列挙値エラー（CCP0306）は候補一覧（少ないとき）
  または総数も併記する。`--graph` の未指定名は黙って先頭 graph に落とさず、
  利用可能名と候補を示して終了コード 2 で失敗する。
- **診断の重複・カスケード抑制**: 位置引数時の必須入力欠落（CCP0303）の重ねがけを
  抑制し、同一診断の二重発行を型検査層で畳む。
- **範囲表示の修正**: `Some(16)..=Some(16384)` のような Rust Debug 漏れを
  `16..=16384` 形式に置換。絞り込み文字列型の表示 `str<len in 1..=>` も
  `str<len>=1>` 形式に直した。
- **未使用警告 CCP0403（新規・警告）**: 使われない `let` 束縛と graph/fn
  パラメータを警告する（`_` 始まりは抑制。再束縛での判定はスコープ終了時）。
  未使用 param が recipe に死んだコントロールとして残るのを防ぐ。
- **バリアント専用ノードの CCP0402 を抑制**: 既定グラフで到達不能でも
  recipe バリアントに現れるノードへの「到達不能」警告を取り下げる。
- **仕様同期**: tuple リテラル・定数添字・`.N` 位置アクセスを
  `spec/grammar.md` / `spec/language.md` / FAQ に追記（実装済みだが規範仕様に
  「存在しない構文」とあった）。

検証: `cargo test --workspace` 全通過。レビューで挙がった残課題（実行時文字列結合・
型変換メソッド・コンテナ用語（`.len` 等）・パーサ回復の連鎖・空スキーマの検証）は
未着手で、本セクションの「次の作業順序」以降の課題として残す。

## 残課題の実装（2026-12-14 追加）

前節のレビューで残した項目から、検証済みで高価値なものを実装した
（branch `feat/subagent-dsl-review-ux` の続き）。

- **実行時文字列結合**: `str + str` の実行時オペランドを許可し、`StringConcatenate`
  ノードへ低下する（無い場合は CCP0503）。f-string 補間は定数専用のまま
  （`StringFormat` 経由の実行時補間は真理値の表記が Python と食い違うため見送り）。
- **数値変換メソッド**: `int`/`float` に `.to_int()` / `.to_float()` / `.to_str()`、
  `seed` に `.to_int()` を追加。定数は折り込み、実行時は `ComfyMathExpression` の
  結果スロット選択で低下する。実行時数値→文字列は変換ノードが無いため CCP0314。
  LSP の補完・signature help・hover にも対応（数値レシーバでは `fmt` 候補を出さない）。
- **コンテナ `.len`**: 定数リスト・文字列・タプルの `.len` を定数として折り込む。
  実行時 list パラメータの `.len` は CCP0314（長さがコンパイル時に決まらない）。
- **16 進整数リテラル** `0x...`（`_` 区切り可、字句・パーサ・絞り込み境界で受理）。
- **文・式 span の修正**: 裸の式文など CST ノード先頭のトリビアを含めていたため、
  診断範囲が前の文の末尾から始まっていたのを、先頭の有意トークンから始めるよう修正。
- **逆範囲の診断**: `5..2` を「展開上限超過」ではなく CCP0316「reversed range」として報告。
- **`comfy.*` 名前空間の検証**: `comfy.std` / `comfy.math` 以外の `use comfy.foo` を
  CCP0203 で診断する（従来は黙って通った）。
- **スキーマ検証の改善**: ノードを含まない（空・別形状の）スキーマ JSON を CCP0501 で
  早めに弾く。JSON 不正時とファイル不在時で案内文を分けた。
- **`comfyc check --format json`**: 診断を機械可読 JSON で標準出力に出す
  （CI / エージェント向け。終了コードは通常モードと同じ）。

検証: `cargo test --workspace` 全通過。実 ComfyUI（CPU）で文字列結合を含む
古典処理グラフを実行し、`StringConcatenate` ノードの実行と 32×32 出力を確認
（モデル実行なし）。残課題は実行時 f-string 補間・実行時比較/論理・分割代入・
パーサ回復の連鎖抑制など。

## ユーザー定義ウィジェット基盤 (2026-12-14 追加)

widget 入力の拡充として、固定種別に無いコントロールを JS plugin で
差し込める基盤を入れた (branch `feat/custom-widgets`、設計:
[`design/10-custom-widgets.md`](design/10-custom-widgets.md))。

- **方針**: ComfyUI カスタムノードのフロントエンド JS の直流用は
  LiteGraph 互換層とバージョン追随が重く不採用とし、DOM widget の契約を
  LiteGraph 非依存に切り出した plugin API (`ComfycWidgets.register(id, mount)`)
  を採用した。plugin は値の編集だけを行い (API/ネットワークなし)、
  値は常に宣言型の recipe レベルの値なので prompt / workflow の形は不変
  (既定値を入力として扱う従来の互換性規則のまま)。LLM にこの契約と
  テンプレートを渡せば、Rust の変更なしに同等 UI を作れる位置づけである。
  plugin が無い環境では値を直接編集できるフォールバック入力が残る。
- **言語**: `@ui(custom, plugin = "<id>", ...)` を追加 (plugin 必須・id 形式
  `[a-z0-9][a-z0-9_-]{0,63}`・option は定数リテラルのみ・重複禁止、いずれも
  CCP0317)。あわせて宣言的種別 `@ui(textarea)` / `@ui(radio)` / `@ui(tags)` を追加。
- **descriptor**: `widget: "custom"` + `plugin` / `options` を追加し、
  `kind`・範囲・`on`/`off`・`format` は従来通り。`apply_params` の符号化変換は
  kind 駆動のままなので custom でも効く (テストで担保)。
- **配信**: plugin は recipe-dir ルート直下または Recipe 置き場直下の
  `widgets/<id>.js` sidecar。`GET /api/generate/widgets` (一覧) と
  `GET /api/generate/widgets/<id>.js` (配信。サイズ上限 1MiB・nosniff・no-store)。
  recipe への JS 埋め込みは信頼境界の都合で見送り (sandbox iframe + オプトインが前提の将来拡張)。
- **generate**: plugin script の遅延読み込みと `ctx.onChange` の kind 検証、
  textarea / radio / tags の描画を実装。実例として canvas カーブエディタ
  `recipes/widgets/xy-curve.js` (平たい `list<float>` 点列を編集) と
  `examples/custom_widget.chanpuru` (Samples 登録済み) を追加。
- **未対応**: `socketless` オブジェクト入力 (CURVE 等) そのものの言語表現、
  plugin へのホスト API 橋渡し (画像プレビュー等)、Editor での plugin 定義補完、
  recipe 埋め込み plugin。いずれも 10 §9 の拡張候補として残す。

## plugin 前提の固定・ホスト API bridge・色ピッカー移行 (2026-12-14 追加)

前節の基盤に対する決定と追随実装 (branch `feat/custom-widgets` 続き、設計:
[`design/10-custom-widgets.md`](design/10-custom-widgets.md) §5/§10/§11):

- **recipe 埋め込みは却下**: plugin は利用者が plugin directory へ自分の意志で
  インストールしたものだけを実行する前提に固定した。共有される recipe を
  開いただけで JS が実行される経路は作らない (sandbox iframe での埋め込みもしない)。
- **ホスト API bridge (`ctx.api`) v1 を実装**: `server()` / `listInputFiles(kind)` /
  `comboOptions(class, input)` / `viewUrl(file, subfolder, type)` / `notify(msg)`。
  対応先は既存の comfyc-web プロキシに限定し、汎用 fetch と prompt 投入・
  アップロードの権限は渡さない (追加候補は 10 §10.2)。
- **色ピッカーを plugin へ移行**: generate 本体の popover 実装
  (Oklch 面・円環+三角・RGB/HSL/Oklch/CMYK・Alpha・EyeDropper) を
  `recipes/widgets/color-picker.js` へ抽出し、`{mount, openPicker}` エントリとして登録。
  `color` 型パラメータはこの plugin の mount を試み、色見本は
  `hostOpenColorPicker` 経由で `openPicker` に委譲する。plugin directory に
  無い場合は hex テキスト入力へフォールバックする。ホスト側に残した色ヘルパーは
  検証・スウォッチ表示用の最小限 (`parseColorString` / `hexOf` / `setColorSwatch`) のみ。

## 名前空間の整理と math / string 拡充 (2026-12-14 追加)

調査メモ [`research/official-stdlib-candidates.md`](research/official-stdlib-candidates.md)
§2.4/§4.0 の検討を実装した。未リリースのため後方互換は持たない。

- **名前空間の改名**: `comfy.std` → **`comfy.nodes`**（サーバの `/object_info` の鏡映で、
  ComfyUI コアだけでなくカスタムノードパックのノードも含む。公式ノードの精選ではない）、
  `comfy.math` → **裸の予約名 `math`**、新設の **`string`** も裸の予約名。
  `comfy.*` は ComfyUI 直結専用の予約接頭辞とし、裸の `math` / `string` は
  ユーザー モジュール名に使えない（`math.foo` 等の配下も CCP0203）。
  旧名 `comfy.std` / `comfy.math` は CCP0203 で明示診断する。
- **math 拡充**: `abs` / `min` / `max` / `clamp` (引数 `a`/`b`/`c`) / `sqrt` /
  `floor` / `ceil` / `round` (ties-to-even、Python と一致) / `pow` (常に float) /
  `log` / `log2` / `log10` / `sin` / `cos` / `tan` を追加。実行時は
  `ComfyMathExpression` の式言語 (simpleeval の関数群) へ低下し、結果スロットは
  関数の結果型で選ぶ (`sqrt(int)` は FLOAT)。`gcd` / `lcm` は int 専用・定数専用
  （式言語に無いため、実行時オペランドは CCP0314）。
- **string 新設**: `concat` / `format` / `substring` / `length` / `trim` /
  `convert_case` / `replace` / `contains` / `compare` / `join` /
  `regex_match` / `regex_extract` / `regex_replace`。定数は共有評価器で折り込み
  （Python スライス・コードポイント数等、低下先ノードの意味論に一致）、
  実行時は `comfy_extras.nodes_string` のノードへ低下する（無い場合は CCP0503）。
  `format` / `join` の `values` はリストリテラル必須（長さをコンパイル時に解決）。
  `format` は文字列値のみを受け付け（真理値・数値の実行時変換の食い違いを回避）、
  正規表現系は常にノード低下（Python 構文のため定数畳み込みはしない）。
  定数 `mode` は語彙検証し、語彙外は CCP0306。
- **LSP / Web**: 補完・引数名補完・signature help・型推論を新組み込みに対応
  （math の結果型規則、string のパラメータ表）。プロジェクト解決では
  `math` / `string` をファイル解決対象から外した。
- ゴールデン出力（`examples/classical_upscale.*`、`ui_showcase.*`、
  `recipes/image-basic/*`）は名前変更に合わせて再生成した。
- 仕様は [`reference/language.md`](../reference/language.md) §5.3/§6.1/§11.1、
  設計判断は [`design/06-stdlib.md`](design/06-stdlib.md) §6 に記録。

## 次の作業順序（提案）

1. （完了）DYNAMICCOMBO/DYNAMICGROUP のサブ入力表現を取り込んだ
   （ドット付き引数名＋`@allow`＋recipe variant 条件＋MATCHTYPE 型追随）。
   残りは実サーバでの実行検証のみ。
2. 実行可能 workflow をさらに収集し、20 本規模でコンパイル＋実行同値を検証する。
3. M3 仕上げ（salsa 増分・code action）とアプリ永続化へ進む。

## リポジトリ運用

- 2026-12-09 に `git init`（ブランチ `main`）。
- 変更は小さく区切ってコミットする（スキーマ / 型検査 / テスト / ドキュメント等）。
- `.gitignore` で `tmp/` と `target/` を除外。ビルド出力は Cargo 標準の
  `target/`（`.cargo/config.toml` は何も設定しない。README 開発節参照）。
  旧 `C:\comfyc-target` / `C:\cfl-target` のキャッシュがあれば使われなくなる（削除可）。
- 行末は `.gitattributes` で LF に統一する。
## ドキュメント再編と多言語化（2026-12-16 追加）

- `docs/` を読み手別 × 言語別に再編した。英語を主言語とし、日本語版を同じ構造で併置する。
  - `docs/en/human/`・`docs/ja/human/` — 利用者向け (user guide / FAQ / tutorial / licensing)
  - `docs/en/agent/`・`docs/ja/agent/` — エージェント・貢献者向け (convert guide / design / research / progress)
  - `docs/en/reference/`・`docs/ja/reference/` — 規範となる言語仕様 (grammar / language)
  - 図版は `docs/assets/`、実スキーマ等のフィクスチャは `docs/fixtures/` (旧 `docs/research/fixtures/` から移動。コード・テスト内の参照も更新済み) に言語非依存で置く。
- ルート README は英語主 (`README.md`) + 日本語版 (`README.ja.md`) で、準備中のお知らせを含む簡潔版にした。詳細な以前の README は `docs/en/README.full.md` / `docs/ja/README.full.md` に置く。索引は `docs/README.md` / `docs/README.ja.md`。
- Web UI (Editor / Generate) は英語既定 + 上部 EN/JA セレクタ (localStorage `comfyc-ui-lang`) で日本語に切替可能にした。静的テキストは完全対応し、従来日本語だった動的メッセージは `t()` 経由の辞書に移した。従来から英語の動的メッセージは日本語モードでも英語のまま (既知の制限)。
- スクリーンショット (`docs/assets/user-guide/`) は多言語化前の UI で撮影したまま。再撮影は将来課題。
- すべての `.md` は UTF-8 (BOM なし) 前提。Windows の pwsh では読み書き時に `-Encoding UTF8` を明示すること (Shift_JIS と混ざると文字化け・エラーになる)。
# ComfyFlow 進捗まとめ

> 最終更新: 2026-12-09（Round 29）
> 言語仕様は [`design/01-language.md`](design/01-language.md)、
> ロードマップは [`design/07-roadmap.md`](design/07-roadmap.md) を参照。

## プロジェクト概要

ComfyUI のノードグラフ（workflow.json）を、型付きプログラミング言語 `.cfl`
で記述し、LSP で型検査しながら `prompt.json` / `workflow.json` /
`bundle.json` へコンパイルするツールチェーン。

- 言語名: **ComfyFlow**、拡張子 `.cfl`、CLI `cfl`
- トップレベル宣言は `pub graph`（エントリ）と `fn`（ヘルパ）の 2 種
- 出力は暗黙ルート（出力ノード呼び出しの収集）＋末尾式 return の併用
- 最終目標: 言語を内蔵した非グラフ型の生成アプリケーション

## リポジトリ構成

| クレート | 役割 |
|---|---|
| `cfl-schema` | `/object_info` 正規化（型モデル、fingerprint、bool-enum 吸収） |
| `cfl-syntax` | lexer / rowan CST / AST 低下、範囲式 `a..b`、raw string |
| `cfl-typeck` | 型検査＋定数評価（単一パス）、診断コード CF0xxx |
| `cfl-graph` | AST → GraphIR 低下（CSE、到達不能剪定）、autogrow 展開 |
| `cfl-emit` | prompt.json / workflow.json / bundle.json 出力 |
| `cfl-fmt` | AST プリンタによる整形（冪等） |
| `cfl-cli` | `cfl` バイナリ（check/compile/run/fmt/nodes sync） |
| `cfl-lsp` | LSP サーバ（診断・補完・hover・定義ジャンプ・整形） |
| `cfl-client` | ComfyUI API クライアント（submit/history/WS 進捗） |
| `cfl-app` | bundle からフォームを自動生成する Web アプリ v0 |

フィクスチャ:

- `docs/research/fixtures/object_info.json` — 実 ComfyUI から取得したスキーマ（1114 クラス）
- `docs/research/fixtures/workflows/` — 実 workflow 15 件（blueprint 14 件＋default_workflow）
- `examples/classical_upscale.cfl` — 実サーバ検証済みの古典処理グラフ例

## 検証済みの到達点

- **M0〜M5 の基盤が実装済み。** 詳細は [`design/07-roadmap.md`](design/07-roadmap.md)。
- 実 ComfyUI（CPU、embeddable Python）で古典的処理グラフを実行し、
  32×32 出力と workflow.json 形状の完全一致を確認（ブロッカー A 解消）。
- `cfl run` の WebSocket 進捗表示を実サーバで確認（接続失敗時は履歴ポーリングへフォールバック）。
- ワークスペース全体テストが通過する（`cargo test --workspace`、100 テスト）。

## Round 29 の成果と一方向化（その後）

Round 29 では、実在 workflow フィクスチャ 15 件
（blueprint 14 件＋default_workflow）の decompile → compile 往復が通った。
その後、**往復（decompile）は不要**という判断により撤去し、
`.cfl` → JSON の一方向コンパイルに単純化した（詳細は下記「一方向化について」）。
往復検証で得られた知見のうち、言語側に残したものは次の通り。

1. **AUTOGROW / DYNAMICCOMBO / socketless のスキーマ表現**（`cfl-schema`）
   - `COMFY_AUTOGROW_V3` は言語の `list<要素型>` として扱い、
     lowering で `images.image0` 等の展開名へ変換する。
   - `COMFY_DYNAMICCOMBO_V3` は選択肢キーの Enum として扱う。
   - `socketless`（CURVE/COLOR 等の JS エディタ入力）はウィジェットとして扱い、
     表現できない既定オブジェクトは省略してサーバ既定に委ねる。
2. **空候補 Enum の扱い**
   - 候補が空の COMBO（CustomCombo の choice、ファイル未配置のローダ等）は
     動的候補として値検査をスキップする（CF0306 を出さない）。

## 一方向化について

- `cfl decompile` コマンドと `cfl-decompile` クレート、往復テストを撤去した。
  既存 workflow の移行は LLM 等が `.cfl` を書く想定で、製品は
  `.cfl` → JSON の一方向コンパイルに特化する。
- デバッグ用途として `compile --debug-map` を追加した。
  トポロジカル順の step ごとにノード id・クラス・ソース変数名・入力の出所を
  並べた対応表（`<stem>.debug-map.json`）を出力し、疑似 step 実行で追跡できる。
- 複数行文字列として raw string（`r"..."` / `r#"..."#`）を実装した。
  詳細は [`FAQ.md`](FAQ.md) を参照。

## 既知の制限・残課題

- **DYNAMICCOMBO のサブ入力は未表現。** `size_mode = "custom"` の width/height は
  言語に落とせない（キーの Enum のみ）。
- **AUTOGROW の検証は GLSLShader 中心。** フィクスチャ全体で 60 ノード以上に
  AUTOGROW/DYNAMICCOMBO が現れるが、明示的に検証しているのは
  GLSLShader 形式（list 引数）のコンパイルのみ。
- **socketless のオブジェクト既定値（CURVE 等）は省略される。**
  サーバ側既定値が使われるため、元の workflow と値が食い違う可能性がある。
- **言語にファイル読み込みは無い。** 読み込みは ComfyUI ノード側で行う（FAQ 参照）。
- **M2 完了条件は未達成。** 実在の実行可能 workflow 20 本の移植と実サーバ実行同値が
  本来の条件であり、検証はまだ途上にある。
- **LSP の残り**: salsa による増分パース、code action、実エディタでの確認。
- **アプリの残り**: 見た目・永続化、seed 制御の完全対応。

## 次の作業順序（提案）

1. DYNAMICCOMBO のサブ入力表現を言語に取り込むか判断する。
2. 実行可能 workflow をさらに収集し、20 本規模でコンパイル＋実行同値を検証する。
3. M3 仕上げ（salsa 増分・code action）とアプリ永続化へ進む。

## リポジトリ運用

- 2026-12-09 に `git init`（ブランチ `main`）。
- 変更は小さく区切ってコミットする（スキーマ / 型検査 / テスト / ドキュメント等）。
- `.gitignore` で `tmp/` と `target/` を除外。ビルド出力はプロジェクト専用
  `C:\cfl-target`（`.cargo/config.toml`）を使う。
- 行末は `.gitattributes` で LF に統一する。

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
| `cfl-syntax` | lexer / rowan CST / AST 低下、範囲式 `a..b` |
| `cfl-typeck` | 型検査＋定数評価（単一パス）、診断コード CF0xxx |
| `cfl-graph` | AST → GraphIR 低下（CSE、到達不能剪定）、autogrow 展開 |
| `cfl-emit` | prompt.json / workflow.json / bundle.json 出力 |
| `cfl-fmt` | AST プリンタによる整形（冪等） |
| `cfl-decompile` | prompt/workflow JSON → `.cfl`、意味的同値判定、サブグラフ展開 |
| `cfl-cli` | `cfl` バイナリ（check/compile/run/fmt/decompile/nodes sync） |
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
- ワークスペース全体テストが通過する（`cargo test --workspace`、101 テスト）。

## Round 29 の成果（実在 workflow 往復）

`crates/cfl-cli/tests/roundtrip_real.rs` が、フィクスチャ **15 件すべて**で
decompile → compile → 再 decompile → compile → 意味的同値を満たすようになった。

この過程で入ったもの:

1. **サブグラフ展開**（`crates/cfl-decompile`）
   - `definitions.subgraphs` のインスタンス（UUID 型トップノード）を再帰展開する。
   - 境界入力（`inputNode` -10）は外側 links で解決し、境界出力（`outputNode` -20）は
     インスタンス出力スロットとして書き換える。
2. **blueprint への合成端末（設計A）**
   - 出力ノードを持たない blueprint は、未接続の境界入力に LoadImage、
     境界出力に SaveImage を合成して実行可能なグラフにする。
   - 既に出力ノードがある通常ワークフローには何も足さない。
3. **AUTOGROW / DYNAMICCOMBO / socketless のスキーマ表現**（`cfl-schema`）
   - `COMFY_AUTOGROW_V3` は言語の `list<要素型>` として扱い、
     lowering で `images.image0` 等の展開名へ変換する。
   - `COMFY_DYNAMICCOMBO_V3` は選択肢キーの Enum として扱う。
   - `socketless`（CURVE/COLOR 等の JS エディタ入力）はウィジェットとして扱い、
     表現できない既定オブジェクトは省略してサーバ既定に委ねる。
4. **空候補 Enum の扱い**
   - 候補が空の COMBO（CustomCombo の choice、ファイル未配置のローダ等）は
     動的候補として値検査をスキップする（CF0306 を出さない）。
5. **テスト用スキーマ補完**
   - フィクスチャの object_info はモデル未配置環境で取得したため、
     roundtrip テストではコピーに default_workflow が参照するモデル名を補完する。
     製品の型検査自体は変更していない。

## 既知の制限・残課題

- **DYNAMICCOMBO のサブ入力は未表現。** `size_mode = "custom"` の width/height は
  言語に落とせない（キーの Enum のみ）。blueprint では `from_input` が使われている。
- **サブグラフ出力マップは暫定実装。** インスタンス出力のキー付けが
  ハックなエンコーディングで、ネストしたインスタンスや同一定義の複数インスタンスで
  衝突しうる。blueprint の単一インスタンス形は検証済み。
- **AUTOGROW の汎用検証は GLSLShader 中心。** フィクスチャ全体で 60 ノード以上に
  AUTOGROW/DYNAMICCOMBO が現れるが、往復検証済みなのは blueprint 経由のもののみ。
- **socketless のオブジェクト既定値（CURVE 等）は省略される。**
  サーバ側既定値が使われるため、元の workflow と値が食い違う可能性がある。
- **blueprint の実サーバ実行は未検証。** 往復は構造同値までで、
  合成 LoadImage（`cfl_test.png`）＋SaveImage を付けた prompt の実行確認はしていない。
- **M2 完了条件は未達成。** 実在の実行可能 workflow 20 本の移植と実サーバ実行同値が
  本来の条件であり、現在の 15 件往復はその補助検証にすぎない。
- **LSP の残り**: salsa による増分パース、code action、実エディタでの確認。
- **アプリの残り**: 見た目・永続化、seed 制御の完全対応。

## 次の作業順序（提案）

1. blueprint を実サーバで実行確認する（合成端末の妥当性検証）。
2. DYNAMICCOMBO のサブ入力表現を言語に取り込むか判断する。
3. サブグラフ出力マップを汎用実装に置き換える（複数インスタンス対応）。
4. 実行可能 workflow をさらに収集し、20 本規模で往復＋実行同値を検証する。
5. M3 仕上げ（salsa 増分・code action）とアプリ永続化へ進む。

## リポジトリ運用

- 2026-12-09 に `git init`（ブランチ `main`）。
- 変更は小さく区切ってコミットする（スキーマ / 型検査 / decompile / テスト / ドキュメント等）。
- `.gitignore` で `tmp/` と `target/` を除外。ビルド出力はプロジェクト専用
  `C:\cfl-target`（`.cargo/config.toml`）を使う。
- 行末は `.gitattributes` で LF に統一する。

# 07. ロードマップ

> ステータス: M0〜M5 の基盤が実装済み。ブロッカー A (実サーバ) は
> CPU ComfyUI の実機検証で解消し、B (構文) と C (クレート) も解消。
> 残作業は M2 完了条件 (実ワークフロー20本)、M3 仕上げ (salsa 増分、
> code action) とアプリの見た目・永続化。
>
> 進捗の詳細は [`progress.md`](../progress.md) を参照。
> Round 29 で実在 workflow 15 件 (blueprint 14 件 + default_workflow) の
> decompile → compile 往復が通った (サブグラフ展開・autogrow 対応)。

---

## 前提となる未解決事項

| # | 事項 | 影響 | 暫定対応 |
|---|---|---|---|
| A | ローカルに ComfyUI が無い (`/object_info` 取得不可) → **解消**: CPU 版 ComfyUI を実機検証に使用 (2026-12-09) | — | — |
| B | 構文 3 案の未決定 → **解消**: 案 A 採用 (2026-12-09) | — | — |
| C | クレートの実バージョン未確定 → **解消**: ピン留め済み (`../research/rust-stack.md`) | — | — |

---

## M0: スキーマ基盤と手書き IR (1 週間相当)

**目的**: `/object_info` を型モデルに変換し、手書きのグラフ IR から
正しい `prompt.json` が出ることを確認する。言語はまだ無い。

- [x] `comfyc-schema`: `object_info.json` → `SchemaSet` への正規化
  - combo 旧形式/新形式、multi-type、`forceInput`、`hidden`、レンジ
- [x] `comfyc-schema`: fingerprint 計算 (構造の sha256)
- [x] `comfyc-graph`: `Graph` / `Node` / `InputValue` の定義
- [x] `comfyc-emit`: `Graph` → API 形式 JSON (id 決定性含む)
- [x] `comfyc-emit`: `Graph` → UI 形式 JSON (`widgets_values` 順序はフィクスチャで検証)
- [x] テスト: 既知の小さな古典処理グラフが実サーバで実行され、
  workflow.json の形状が実物と完全一致すること (ImageScaleBy の例で検証済み。
  txt2img はモデル未導入のため未実施)

**完了条件**: 手書き IR から出した JSON を ComfyUI に投げて画像が出る
(実サーバで達成。古典的処理グラフで確認)

**リスク**: UI 形式の `widgets_values` 順序。ここは実機でしか確証が得られない。

---

## M1: 字句解析・構文解析・型検査 (2〜3 週間相当)

- [x] `comfyc-syntax`: トークン定義、手書き lexer (診断付き)
- [x] `comfyc-syntax`: rowan による lossless CST (ビルダ＋AST低下への切替完了)
- [x] `comfyc-syntax`: 再帰下降 + Pratt パーサ、エラー回復 (簡易同期版)
- [x] `comfyc-hir`: 名前解決 (use / 変数 / 関数) — `comfyc-typeck` に統合して先行実装 (独立クレート化は後続)
- [x] `comfyc-typeck`: 型検査 + 定数評価 (相互再帰の単一パス)
- [x] `comfyc-typeck`: レンジ/列挙の定数検査
- [x] `comfyc-cli check`: 診断を `codespan-reporting` で表示 (byte-span のため ariadne から変更)
- [ ] テスト: `//~ ERROR CCP03xx` 形式のテーブル駆動

**完了条件**: 20 本程度のサンプルで、型エラーを正しく検出し、
正しいサンプルはエラーなしで通る。

**ここが山場**。型検査と定数評価の相互再帰設計を最初に固める。

---

## M2: コード生成の完成 (1〜2 週間相当)

- [x] `comfyc-graph`: HIR → GraphIR (ノード発行、インライン展開、DCE) — AST直通の `lower` モジュールで先行実装
- [x] `comfyc-graph`: 到達可能性検査 (CCP0402) — 剪定 + 警告
- [x] `comfyc-emit`: API 形式 / UI 形式 (recipe は M5)
- [x] `comfyc-cli compile` (prompt.json + `--workflow`)
- [x] `comfyc-fmt` — ASTプリンタによる整形 (コメント保持は rowan CST 移行時に)
- [x] 往復テスト基盤 (02 §9.1 の意味的同値比較) — **廃止済み** (一方向化で撤去し、compile のゴールデン比較に置換)

**完了条件**: 実在の workflow 20 本を手で `.chanpuru` に移植し、
compile 結果が元と意味的同値になる。

---

## M3: LSP (1〜2 週間相当)

- [x] `comfyc-lsp`: サーバ骨格 (initialize / didOpen / didChange / publishDiagnostics)
- [ ] 増分パース (salsa で CST をキャッシュ)
- [x] 診断のデバウンス (150ms)
- [x] completion: ノード名 / 引数名 / 列挙値 / 変数名
- [x] hover: ノード説明、引数の型とレンジ、出力名
- [x] signature help: required/optional の区別 (引数名の途中入力にも追随)
- [x] formatting (documentFormatting) — `comfyc-fmt` を呼ぶ形で実装済み
- [x] go-to-definition: 変数、use エイリアス、graph/fn 宣言、パラメータ
      (単語途中ジャンプ・宣言そのものからのジャンプ含む。フラット近似解決)
- [x] document symbols — use→NAMESPACE、graph→MODULE、fn→FUNCTION、
      パラメータ・let・for 変数は階層化して出力
- [ ] code action: did-you-mean、型変換ノード挿入、必須引数の追加

**完了条件**: Neovim (または VSCode) で、補完と診断が実用的な速度で動く。
Typing 中に 100ms 以内に診断が出ること。

---

## M4: 逆変換 (1 週間相当) — 廃止

> 注 (2026-12-09): 逆変換は廃止し、一方向コンパイルに単純化した。
> デバッグは `compile --debug-map` の対応表で行う。以下は履歴として残す。

- [x] `comfyc-decompile`: API 形式 / UI 形式 → `.chanpuru` (+ `comfyc decompile`) （廃止済み）
- [x] 変数名の自動生成 (意味のある名前: `ckpt`, `pos`, `latent`, `image`) — 役割→消費元入力名→出力型の順で推測
- [x] 到達不能ノードのコメント化 — 末尾に `//` コメント行として残す
- [x] 往復テスト (decompile → compile → 同値) — prompt / workflow 両経路をテスト済み

**完了条件**: 世に出ている workflow.json を 10 本程度変換し、
再コンパイルで同値になる。

---

## M5: recipe と生成アプリ (2〜3 週間相当)

- [x] `comfyc-emit`: descriptor (params + outputs + meta。issue #40 で recipe.json は廃止)
- [x] `comfyc-client`: `/prompt`, `/history`, `/view` のクライアント
- [x] アプリ: recipe からパラメータフォーム自動生成 (`comfyc-web` Web版 v0)
- [x] アプリ: 進捗表示 (WS の `executing` 等。`comfyc run` に実装、未接続時はポーリングへフォールバック)
- [x] アプリ: ギャラリー (生成結果グリッド。永続化は将来)
- [ ] アプリ: seed の `control_after_generate` (fixed/randomize/increment/decrement)

**完了条件**: ノードを一切触らずに、テキストで定義したワークフローで
連続生成できる。

---

## M6 以降 (構想)

- グラフのプレビュー (compile 結果を Mermaid / canvas で可視化)
- 差分ビルド的な「1 ノードだけ差し替えて再実行」
- バッチ / グリッド生成 (パラメータの直積)
- カスタムノードのスキーマ拡張 (Python 側ヘルパ)
- パッケージ管理 (`comfyc.toml`)
- ブラウザ内エディタ (WASM 化したコア + Monaco/CodeMirror)

---

## 工数感

| M | 概算 | 累積 |
|---|---|---|
| M0 | 1w | 1w |
| M1 | 2–3w | 3–4w |
| M2 | 1–2w | 4–6w |
| M3 | 1–2w | 5–8w |
| M4 | 1w | 6–9w |
| M5 | 2–3w | 8–12w |

**M2 完了時点で「JSON を書かずにワークフローを作れる」価値が出る。**
M3 で LSP が付くと「GUI より速い」体験になる。

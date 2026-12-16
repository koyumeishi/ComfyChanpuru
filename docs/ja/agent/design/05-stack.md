# 05. 実装スタック選定

> ステータス: **暫定決定 (Rust コア)**。crates の実バージョンはリサーチ結果で確定する。

---

## 1. 制約 (実測)

| 項目 | 実測値 |
|---|---|
| OS | Windows (PowerShell 5.1) |
| 導入済み | **git 2.56.0 / cargo+rustc 1.100.0** のみ |
| 未導入 | node, npm, pnpm, python, deno, bun, go, choco/scoop/uv |
| ComfyUI サーバ | ローカルに無し (8188/8189/8000/3000 応答なし) |

→ 「追加インストール無しで今日から動く」選択肢は **Rust のみ**。

---

## 2. 言語候補の比較

| 観点 | Rust | Python | Go |
|---|---|---|---|
| 即時性 (現環境) | ◎ 導入済み | △ 要導入 | △ 要導入 |
| LSP 部品 | ◎ tower-lsp / lsp-types | ◎ pygls | ○ glsp (薄い) |
| 増分パース (CST/インクリメンタル) | ◎ rowan + salsa (rust-analyzer 実績) | △ 自作 or tree-sitter 依存 | △ 自作 |
| 単一バイナリ配布 | ◎ | △ (要 embed) | ◎ |
| ブラウザ内 (WASM) でコア再利用 | ◎ | × (実質不可) | ○ (TinyGo のみ / 通常は不可) |
| パーサ/型検査の記述コスト | ○ (ADT + enum で相性良) | ◎ (短い) | ○ |
| 生成アプリ (GUI) | ◎ (Tauri/egui) | ○ (PySide) | ○ (Wails) |
| カスタムノード型抽出 (Python 側) | ○ (JSON 経由) | ◎ (直接 import 可) | ○ (JSON 経由) |

### 判断: **Rust**

- 決定打 1: 現環境で即ビルドできる (他は導入待ち)。
- 決定打 2: コア (parse→typeck→emit) を **WASM 化してアプリ内エディタに再利用**できる。
  Python を選ぶとこの道が閉じる。
- 決定打 3: rowan + salsa という「LSP のための増分計算」の完成品がある。
  LSP が本命要件なので、ここは譲れない。

### Python を併用する箇所

カスタムノードの型情報は **Python 側でしか完全に取れない** 場合がある
(`INPUT_TYPES` が動的、`VALIDATE_INPUTS` が Python 述語)。
そのため任意の補助ツールとして:

```
ComfyUI 上で動く小さな拡張 (custom_nodes/comfyc_schema_dump/)
  → /object_info を拡張した「詳しいスキーマ」を HTTP で公開
```

を将来用意する。ただし v0 は素の `/object_info` で進める (依存を増やさない)。

### Go を選ばない理由

- LSP ライブラリ (glsp) が薄く、増分パースの既製品が無い。
- WASM 対応が TinyGo 限定で、実用上制約が大きい。
- 利点 (ビルド速度・並行性) がこの問題では効かない。

---

## 3. Rust ワークスペース構成

```
Cargo.toml (workspace)
crates/
  comfyc-syntax/      lexer, CST (rowan), parser, AST, 構文エラー
  comfyc-schema/      object_info → 型モデル、正規化、fingerprint、フィクスチャ
  comfyc-db/          salsa データベース定義 (入力: ソース・スキーマ / 派生: CST, HIR, 型)
  comfyc-hir/         AST → HIR (名前解決)
  comfyc-typeck/      型検査 + 定数評価 + 診断
  comfyc-graph/       HIR → GraphIR (ノード発行, DCE, トポロジカル整列, id 決定)
  comfyc-emit/        GraphIR → prompt.json / workflow.json / recipe.json
  comfyc-fmt/         フォーマッタ
  comfyc-cli/         `comfyc` バイナリ
  comfyc-lsp/         LSP サーババイナリ
  comfyc-wasm/        wasm-bindgen ラッパ (ブラウザ用)
  comfyc-client/      ComfyUI HTTP/WS クライアント (将来)
  comfyc-web/         生成アプリ (将来)
xtask/             開発用タスク (スナップショット更新など)
editors/vscode/    薄い LSP クライアント (将来)
```

**依存方向は一方向**: syntax ← hir ← typeck ← graph ← emit。
`comfyc-db` は salsa のクエリ定義で、上位クレートが実装を提供する
(rust-analyzer と同じ「DB はインタフェース、実装は別」パターン)。

---

## 4. 主要クレート (確定)

実バージョンと根拠は `docs/ja/agent/research/rust-stack.md`。

| 用途 | 採用 | バージョン | 備考 |
|---|---|---|---|
| 損失なし CST | `rowan` | 0.17.0 | 0.18.0-alpha.2 は取らない (edition 2021 の安定版) |
| 増分計算 | `salsa` | 0.28.5 | `default-features=false, features=["macros","accumulator"]` |
| LSP | `tower-lsp-server` | 0.23.0 | 本家 tower-lsp は 2023 年から停滞。0.24.0-rc は型クレート変更で危険 |
| 字句解析 | **手書き** | — | 診断品質のため。`logos` は不採用 |
| 構文解析 | **再帰下降 + Pratt** | — | エラー回復のため。`chumsky` は不採用 |
| 診断描画 | `codespan-reporting` | 0.13.1 | `ariadne` でも可 |
| スナップショット | `insta` + `expect-test` | 1.49.0 / 1.5.1 | |
| シリアライズ | `serde_json` | 1.0.154 | **`preserve_order` 必須** |
| CLI | `clap` | 4.6.9 | |
| エラー | `thiserror` / `anyhow` | 2.0.21 / 1.0.104 | |
| ファイル監視 | `notify` | 8.2.2 | native のみ |
| WASM | `wasm-bindgen` | 0.2.130 | wasm ビルドのみ |

### 4.1 `serde_json` の `preserve_order` は必須

`/object_info` の入力宣言順が `widgets_values` の順序を決めるため、
`BTreeMap` にすると UI 形式出力が壊れる。`indexmap` feature を有効化する。

### 4.2 salsa の wasm 対応

`salsa` の既定 feature は `salsa_unstable, rayon, macros, inventory, accumulator`。
`inventory` は linker constructor section を使うため **wasm32-unknown-unknown で動かない**。
→ `default-features = false, features = ["macros", "accumulator"]` にして
salsa の手動登録パスを使う (salsa CI に "Manual Registration" ジョブがある)。

### 4.3 LSP 型の隔離

`tower-lsp-server` 0.24.0-rc.1 は型クレートを `ls-types` → `gen-lsp-types` に
切り替える予定。次の stable で import が壊れるので、
**LSP 型は `comfyc-lsp/src/adapter.rs` の 1 ファイルに閉じ込める**。

### 4.4 MSRV

- salsa 0.28.5 が `rust-version = "1.88"` / edition 2024、CI 下限 1.95。
- rowan 0.17.0 は edition 2021。
- 手元の **Rust 1.100 で満たす**。`rust-version = "1.95"` を workspace に書く。

---

## 5. ビルドと配布

```powershell
cargo build --release                 # 初回は 5〜10 分程度
cargo test --workspace
cargo insta review                    # スナップショット承認
```

- バイナリ: `comfyc.exe` (CLI) / `comfyc-lsp.exe` (LSP)。
- VSCode 拡張は LSP クライアントのみ (TypeScript 20 行程度)。
  ただし現環境に node が無いため、**拡張のビルドは後回し**。
  まずは Neovim / Emacs / Helix など、`comfyc-lsp` を直接叩けるクライアントで動作確認する。
- デバッグ用に `comfyc lsp --stdio` を手で叩けるようにする。

---

## 6. 未確定事項

- [x] `salsa` の現行バージョンと API 形 → 0.28.5 / `#[salsa::input]` `#[salsa::tracked]` `#[salsa::db]`
- [x] LSP クレートの推奨 → `tower-lsp-server` 0.23.0
- [x] rowan の最新版と edition 要件 → 0.17.0 / edition 2021 / MSRV 1.95 (salsa 起因)
- [x] WASM サイズの見積り → 300–600 KB (gzip 120–250 KB)
- [ ] 実ワークフローでの UI 形式 `widgets_values` 順序の実機確認 (ComfyUI サーバ必要)

→ リサーチ結果は `docs/ja/agent/research/rust-stack.md`。

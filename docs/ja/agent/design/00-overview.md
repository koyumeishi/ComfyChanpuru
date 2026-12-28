# 00. ComfyChanpuru — 概要とロードマップ
<!-- 改名注記は §6 相当の決定事項 (01-language.md §6) とPROGRESS.md を参照 -->

ComfyUI のノードグラフを **テキストで書く** ための、型付き言語 + LSP + コンパイラ。
最終的には、この言語を内蔵した「ノードを触らない画像生成アプリ」を作る。

> 言語名: **ComfyChanpuru** / 拡張子 `.chanpuru` / CLI 名 `comfyc`
> (2026-12-10 改名確定。当初は ComfyFlow / `.cfl` / `cfl`、2026-12-09 確定。
> 拡張子選定理由は [01-language.md](01-language.md) §6 を参照)

---

## なぜ作るか

ComfyUI のワークフローは本質的に **型付きのデータフロー DAG** であり、
JSON にシリアライズして HTTP API に投げているだけである。
それなら「型付きのテキスト言語」で書けるはずで、そうすれば:

| GUI の痛点 | 言語で解決 |
|---|---|
| ノードが増えると読めない | `let` 束縛・関数・モジュール |
| 型の合わない接続が実行時まで分からない | **LSP が保存時に即指摘** |
| 同じ処理のコピペ (hires fix 等) | 関数 + ループで 1 箇所に |
| combo の選択肢をいちいち探す | 補完・タイポ修正 |
| 差分が読めない (JSON) | テキスト diff |
| パラメータを外に出せない | `param` で明示的に公開 → アプリの UI になる |

既存の ComfyScript (Python) は「動的言語の実行時ライブラリ」なので
静的検査ができない。**グラフ構築 (コンパイル時) と グラフ実行 (生成時) を分離** すれば、
構築側に完全な静的型を与えられる — これが本プロジェクトの核。

---

## 成果物

| 種別 | 内容 |
|---|---|
| `comfyc` (CLI) | `check` / `compile` / `extract` / `fmt` / `nodes sync` / `run` |
| `comfyc-lsp` | 診断・補完・hover・定義ジャンプ・整形 |
| `*.prompt.json` | ComfyUI API 形式 (`POST /prompt`) |
| `*.workflow.json` | GUI で開ける UI 形式 |
| descriptor (JSON) | 生成アプリ用 (graph を含まない params + outputs + meta。必要時に応答で返す) |
| 生成アプリ | `.chanpuru` を開き、descriptor からパラメータ UI を作り、入力値で再 compile して実行 |

---

## ドキュメント

| ファイル | 内容 |
|---|---|
| [01-language.md](01-language.md) | 言語仕様 (型システム・構文・意味論) |
| [02-architecture.md](02-architecture.md) | クレート構成・パイプライン・LSP 機能 |
| [03-json-format.md](03-json-format.md) | 出力 JSON の仕様 |
| [04-diagnostics.md](04-diagnostics.md) | 診断コード一覧と文面 |
| [05-stack.md](05-stack.md) | 実装言語・クレート選定 |
| [06-stdlib.md](06-stdlib.md) | 標準ライブラリ (ヘルパ関数) の方針 |
| [07-roadmap.md](07-roadmap.md) | マイルストーン |
| [11-external-rest-api.md](11-external-rest-api.md) | 外部ソフト向け REST API (recipe 生成 POST → 結果 buffer) の設計案 |
| [13-compile-per-run.md](13-compile-per-run.md) | 値つき再 compile・recipe.json 廃止・preset 管理 (Issue #40。実装済み) |
| `../research/` | 調査メモ (先行事例・API 実体・型規則) |

---

## ロードマップ (要約)

| M | 内容 | 完了条件 |
|---|---|---|
| **M0** | スキーマ取得とグラフ IR の骨格 | `/object_info` → 型モデル化、手書き IR → prompt.json |
| **M1** | パーサ + 型検査 | テキスト → 型エラー検出 (LSP 無し、CLI のみ) |
| **M2** | JSON 出力の完成 | 実在ワークフロー 20 本が compile → 実行で同結果 |
| **M3** | LSP | VSCode/Neovim で補完・診断・hover が動く |
| **M4** | 逆変換 — **廃止** | 一方向化に伴い撤去 (デバッグは `--debug-map` で代替) |
| **M5** | recipe + 生成アプリ | パラメータ UI 自動生成で画像生成できる |

---

## 現状

- [x] 環境調査 (Rust のみ / ComfyUI サーバ無し)
- [x] 言語設計ドラフト (構文 3 案、型システム、意味論)
- [x] アーキテクチャ設計
- [x] JSON 出力仕様
- [x] 診断カタログ
- [x] 先行事例の詳細調査 ([priorart-comfyscript.md](../research/priorart-comfyscript.md))
- [x] クレート確定 ([rust-stack.md](../research/rust-stack.md) — バージョンピン済み)
- [x] スキーマ実体の検証 ([object-info-schema.md](../research/object-info-schema.md) —
      master の server.py / nodes.py / execution.py を直接検証)
- [ ] 実サーバでの object_info / workflow.json 突き合わせ
      (**M0 blocker A**: 実サーバ検証で代替済み。実ワークフロー20本の
      compile→実行同結果の完全確認のみ残る)
- [x] 構文の最終決定 — 案A (Rust風+キーワード引数)、ComfyFlow/.cfl、
      graph+fn 2種、暗黙ルート+末尾式return (01 §6、2026-12-09。
      名称は 2026-12-10 に ComfyChanpuru/.chanpuru へ改名)
- [x] M0 骨格 — Cargo workspace + `comfyc-schema` (object_info 正規化 + fingerprint) /
      `comfyc-graph` (グラフ IR) / `comfyc-emit` (prompt.json + UI形式 workflow.json)。
      テスト 100 件通過 (ワークスペース全体。examples の
      prompt/workflow 出力とのドリフト検知テストを含む)
- [x] 実サーバでの検証 (ブロッカーA 解消) — CPU ComfyUI を実機検証に使用。
      実スキーマ1114クラスで正規化・compile が成功し、古典的処理グラフの
      実行 (POST /prompt → 32×32 出力) と workflow.json 形状の完全一致を確認
      ([object-info-schema.md](../research/object-info-schema.md) §9)
- [x] M1 途中 — `comfyc-syntax` lexer + ASTパーサ (12テスト)、
      `comfyc-typeck` 型検査+定数評価 (12テスト)、
      `comfyc-cli check` (codespan表示、統合テスト3件)。
      rowan CST 全面移行済み (ビルダ＋AST低下。サンプル20本検証は実機で実施中)
- [x] M2 完了条件以外すべて — `comfyc-graph::lower` (展開/パスID/CSE/剪定) +
      `comfyc compile` (prompt.json + UI形式) + `comfyc-fmt`。
      往復テスト基盤は一方向化に伴い撤去し、compile のゴールデン比較に置換。
      M2完了条件 (実在workflow 20本の移植) は実サーバ突き合わせと合わせて実施
- [x] M4 は廃止 — 逆変換 (decompile) は一方向化に伴い撤去。
      デバッグは `compile --debug-map` の対応表で代替する
- [x] `comfyc nodes sync` — ureq (rustls) で `/object_info` 取得・保存・
      fingerprint 差分表示 (統合テスト2件)
- [x] M3 ほぼ完了 — `comfyc-lsp` サーバ骨格 + 診断公開 (150msデバウンス) +
      formatting + completion + hover + signature help + 定義ジャンプ +
      document symbols。
      残りは salsa による増分パースとエディタ実機確認
- [x] M5 基盤 — `comfyc-client` (submit / history / download / WebSocket 進捗) +
      `comfyc run` (WS 進捗表示、接続失敗時は履歴ポーリングへ自動フォールバック) +
      Web アプリ `comfyc-web` (descriptor → フォーム自動生成 → values → 再 compile → 実行 → 結果表示)。
      実サーバでE2E検証済み。issue #40 で recipe.json を廃止して値つき再 compile に一本化し、
      library を preset 管理へ転用した。残りはアプリの見た目・永続化

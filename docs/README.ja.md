# ComfyChanpuru ドキュメント

このリポジトリの主言語は英語です。`docs/en/` 配下のすべてのドキュメントには、同じ構造で
`docs/ja/` 配下に対応する日本語版があります。読みやすい方を選んでください。ルートの
[README](../README.md) も英語が主で、日本語版は [README.ja.md](../README.ja.md) です。

## ドキュメントの構成

ドキュメントはまず**読み手**で分け、言語ごとに鏡像させています。

| セクション | 読み手 | 内容 |
|---|---|---|
| [`ja/human/`](ja/human/) | ツールチェーンの利用者 | ユーザーガイド・FAQ・チュートリアル・ライセンス/配布 |
| [`ja/agent/`](ja/agent/) | LLM エージェントと貢献者/開発者 | エージェント向け変換ガイド・設計ドキュメント・調査メモ・進捗まとめ |
| [`ja/reference/`](ja/reference/) | 共有 (`.chanpuru` を書く利用者と実装者) | 規範となる言語仕様 (文法 + 意味論) |
| [`assets/`](assets/) | 共有・言語非依存 | ユーザーガイドで使うスクリーンショット |
| [`fixtures/`](fixtures/) | 共有・言語非依存 | テスト/例の入力として使う実 `/object_info` スキーマと公式 blueprint workflow (`--schema docs/fixtures/object_info.json`) |

英語のツリーは [`en/`](en/)
([`en/human/`](en/human/)、[`en/agent/`](en/agent/)、[`en/reference/`](en/reference/)) が正確に対応します。

## ドキュメント一覧

### ユーザー (human) 向け

| 日本語 | English | 内容 |
|---|---|---|
| [ユーザーガイド](ja/human/user-guide.md) | [User guide](en/human/user-guide.md) | インストール → 最初のグラフ → Web Editor / Generate をスクリーンショット付きで案内 |
| [全機能リファレンス](ja/README.full.md) | [Full feature reference](en/README.full.md) | CLI・Web UI・recipe・Generate の詳細（以前のルート README） |
| [FAQ](ja/human/faq.md) | [FAQ](en/human/faq.md) | 言語とツールチェーンに関する想定疑問とその答え |
| [チュートリアル](ja/human/tutorial.md) | [Tutorial](en/human/tutorial.md) | 動く例を読みながら `.chanpuru` の基本を学ぶ |
| [ライセンスと配布](ja/human/licensing.md) | [Licensing & Distribution](en/human/licensing.md) | MIT ライセンス・同梱依存ライセンス・リリースバンドル手順 |
| [デプロイ](ja/human/deployment.md) | [Deployment](en/human/deployment.md) | OS 標準の固定ディレクトリ・環境変数/config 上書き・Docker/GHCR イメージ・`--restrict-fs` と MXC のアクセス制限・GitHub Pages の WASM エディタ |

### エージェントと貢献者向け

| 日本語 | English | 内容 |
|---|---|---|
| [変換ガイド (LLM agent 用)](ja/agent/convert-workflow.md) | [Workflow conversion guide](en/agent/convert-workflow.md) | ComfyUI workflow JSON を `.chanpuru` へ変換するための単一ファイル契約 |
| [進捗まとめ](ja/agent/progress.md) | [Progress log](en/agent/progress.md) | 開発の現在地・検証済みの到達点・既知の制限 |
| [設計ドキュメント](ja/agent/design/00-overview.md) | [Design documents](en/agent/design/00-overview.md) | 概要 (00)・言語設計 (01)・アーキテクチャ (02)・JSON 形式 (03)・診断 (04)・スタック選定 (05)・stdlib 方針 (06)・ロードマップ (07)・generate widget (08)・Editor UI (09)・custom widget (10)・外部 REST API (11)・固定ディレクトリ/アクセスポリシー/コンテナ/WASM (12)・値つき再 compile/recipe 廃止/preset 管理 (13) |
| [調査メモ](ja/agent/research/object-info-schema.md) | [Research memos](en/agent/research/object-info-schema.md) | ComfyUI `/object_info` スキーマの実体検証・先行事例 (ComfyScript)・Rust スタックのバージョン・`COMFY_DYNAMICCOMBO_V3` 対応・公式 stdlib 候補 |

### リファレンス (規範仕様)

| 日本語 | English | 内容 |
|---|---|---|
| [言語仕様](ja/reference/README.md) | [Language specification](en/reference/README.md) | 規範仕様の索引。位置づけと設計原則 |
| [文法 (EBNF)](ja/reference/grammar.md) | [Grammar (EBNF)](en/reference/grammar.md) | 字句規則・EBNF 文法・優先順位・文の終端規則 |
| [型と意味論](ja/reference/language.md) | [Types & semantics](en/reference/language.md) | 型・名前の正規化・スコープ・定数評価・呼び出し・パラメータ/UI ヒント・属性・診断コード・モジュール |

ドキュメント間で矛盾がある場合、`reference/` 配下の規範仕様が優先します。`agent/design/` は
設計の経緯と判断理由を残す資料です。

## Web UI の言語

Web Editor と Generate ページは英語が既定で、上部の **EN/JA セレクタ**から日本語に切り替えられます。
選択は `localStorage` (`comfyc-ui-lang`) に保存され、そのブラウザ内で保持されます。静的な UI テキストは
すべて多言語化されています。もともと英語だった一部の動的なログ/ステータスメッセージは、日本語モードでも
英語のまま表示されます (英語が基本言語のため)。

## リポジトリ構成に関する補足

ルートの [README](../README.md) (日本語版 [README.ja.md](../README.ja.md)) がプロジェクトの簡潔な玄関です。
詳細な機能リファレンスは [ja/README.full.md](ja/README.full.md) / [en/README.full.md](en/README.full.md)
（以前のルート README）にあります。
`recipes/` 配下のレシピバンドルには、必要に応じて `README.md` (英語) / `README.ja.md` (日本語) が
付属します。

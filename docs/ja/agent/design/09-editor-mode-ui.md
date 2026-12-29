# ComfyChanpuru Editor Mode — UI 設計と実装対応

ComfyChanpuru Editor は ComfyUI を操作するフロントエンドではなく、DSL から
再利用可能な Recipe を開発する IDE として設計する。

- **Editor は作る場所。Generate は使う場所。**
- DSL Editor がワークフロー定義の中心。Node Canvas / 双方向編集は導入しない。
- Editor の主要な成果物は `.chanpuru` そのもの (issue #40 で `recipe.json` は廃止)。
  Generate は descriptor からフォームを作り、実行ごとにソースを再 compile する。
  `prompt.json` は Run 用、`workflow.json` は ComfyUI Web app への手貼り用。
- ComfyUI はバックエンドとして扱い、日常的な導線には置かない。

実装は `crates/comfyc-web/src/editor.html` / `editor.css` / `editor.js`
（起動時に1つのHTMLへインライン化される）。

## レイアウト

```text
┌──────────────────────────────────────────────────────────────────────┐
│ ComfyChanpuru  Project / workflow.chanpuru   [Build & Open in Generate] │
├────┬───────────────┬──────────────────────────────────────────────────┤
│ ◧  │ Explorer      │  workflow.chanpuru                              │
│ ◨  │ API Reference │  1  let model = ...                             │
│    │               │                                                  │
├────┴───────────────┴──────────────────────────────────────────────────┤
│ Problems  Console  Artifacts  Results                [⛶] [⌄] │
├──────────────────────────────────────────────────────────────────────┤
│ LSP Ready · ComfyUI Connected                     Ln 28, Col 12│
└──────────────────────────────────────────────────────────────────────┘
```

| 領域 | 役割 | 初期表示 |
|---|---|---|
| Header / Toolbar | プロジェクト情報と主要操作 | 常時 |
| Activity Bar + Left Sidebar | Explorer / API Reference | API Reference を表示（切替・折畳み可） |
| Main Editor | DSL 編集（最大領域、複数ファイルをタブで同時編集。ファイルオープン／サンプル読込でタブが増える） | 常時 |
| Bottom Panel | Problems / Console / Artifacts / Results | 非表示（高さドラッグ可・Results は最大化可） |
| Status Bar | DSL / LSP / Backend 状態、カーソル位置 | 常時 |

## 操作の意味

| 操作 | 意味 |
|---|---|
| **Build & Open in Generate**（Primary） | 最新ソース (`{source, graph, server, projectDir}`) を handoff して Generate mode で開く。Generate 側で descriptor からフォームを作り毎回再 compile する（Editor の作業フローはこれ1本） |
| **Build** | `prompt.json` / `workflow.json` の生成だけを行う（実行・遷移なし）。前回ビルドから変更がなければ再ビルドしない |
| **Run**（Secondary） | DSL をコンパイルして `prompt.json` を ComfyUI API へ POST し `.chanpuru` の動作確認をする |
| **Copy Workflow** | `workflow.json` を Clipboard へコピー |
| **Open in ComfyUI** | `workflow.json` をコピーしてから ComfyUI Web app を開く（貼り付けはユーザー側） |
| Format / Check | 編集補助（LSP 診断は Problems パネルへ） |

公開される入力フォームの確認は Generate mode 自体で行うため、Editor 内に
Recipe Preview（右 Inspector）は置かない。Artifacts には `prompt.json` と
`workflow.json` だけを出し、recipe JSON タブは削除した (issue #40)。

Results タブは Generate の出力ペイン構成に合わせた (issue #46)。上段に
進捗 / ステータス / キュー、**Last output** カードに選択中 run の代表出力を
領域に収まる大きさで表示（メタ情報と出力ごとの保存ボタン付き）、下段に
セッションの **Run history** を置く — 固定サイズのアイコンボタンで開閉、
境界ドラッグで比率変更（保存・ダブルクリックでリセット）、テキスト絞り込み、
ページ送りに対応する。タブバーのボタンでパネル全体をエディタ領域いっぱいに
最大化でき（Generate の出力最大化に対応）、結果の拡大表示は画面端クリックの
ページ移動と zoom 率表示の meta 行に対応する。

## Backend の配置

Backend URL / Sync Nodes / Schema File / Project Directory は Settings
ダイアログ（歯車アイコン）へ集約する。Status Bar には接続状態だけを表示する
（`LSP Ready · ComfyUI Connected` — LSP は comfyc-web 内蔵機能、
ComfyUI はバックエンドサーバの接続状態）。接続状態は 5 秒間隔の死活確認
（`GET /api/backend` → ComfyUI の `/system_stats`）で更新され、サーバ停止時には
速やかに「ComfyUI Unavailable」へ切り替わる。comfyc-web 自体への通信エラーも
Problems パネルに表示される（握りつぶさない）。「Open in ComfyUI」は
ヘッダーの ComfyUI ボタンから行う（生成物をコピーして Web app を開く）。

## Recipe の description（doc comment）

`pub graph` の直前にある連続したコメント行は、descriptor の
`meta.description` になり、Generate mode の画面に説明として表示されます。
doc comment として `///` を推奨します（Rust の慣習に合わせたもの）。
互換のため `//` で始まるコメント行も同じように拾われます。

```chanpuru
/// テキストから画像を生成します。
pub graph txt2img(prompt: str = "...") -> Image { ... }
```

生成フローは「Build & Open in Generate」で完結します。公開パラメータ
（Exposed Parameters）は Generate mode のフォームそのもので、DSL 内で
固定される値（Internal Parameters）はフォームには現れません。

## Visual Design System

Dark-first。Deep Charcoal `#171A21` / Charcoal `#202631` /
Muted Slate `#303A49` / Accent Blue `#4C8DFF` / Success `#42C99A` /
Primary Text `#DCE3ED`。角丸は 4–6px、UI フォントは Inter 系、
コードは JetBrains Mono 系（いずれもシステムフォントへフォールバック）。

## 実装フェーズ対応

- **Phase 1**（情報設計とレイアウト）: 中央 Editor 主役化、右 Output 廃止 →
  Bottom Panel、Backend 設定を Settings へ移動。
- **Phase 2**（Recipe 中心の開発体験）: 「Build & Open in Generate」を主導線に
  一本化（フィードバックにより右 Inspector の Recipe Preview は置かない）、
  Artifacts 内での生成物切替（prompt / workflow）。
- **Phase 3**（IDE 体験）: LSP Hover/Completion/Diagnostics は従来どおり
  エディタ内＋Problems、サイドバー / パネルのリサイズと状態保存。

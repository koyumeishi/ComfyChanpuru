# ComfyChanpuru Editor Mode — UI 設計と実装対応

ComfyChanpuru Editor は ComfyUI を操作するフロントエンドではなく、DSL から
再利用可能な Recipe を開発する IDE として設計する。

- **Editor は作る場所。Generate は使う場所。**
- DSL Editor がワークフロー定義の中心。Node Canvas / 双方向編集は導入しない。
- Editor の主要な成果物は Recipe（`recipe.json`）。`prompt.json` は Debug Run 用、
  `workflow.json` は ComfyUI Web app への手貼り用。
- ComfyUI はバックエンドとして扱い、日常的な導線には置かない。

実装は `crates/comfyc-web/src/editor.html` / `editor.css` / `editor.js`
（起動時に1つのHTMLへインライン化される）。

## レイアウト

```text
┌──────────────────────────────────────────────────────────────────────┐
│ ComfyChanpuru  Project / workflow.chanpuru        [Build Recipe]     │
├────┬───────────────┬──────────────────────────────────────────────────┤
│ ◧  │ Explorer      │  workflow.chanpuru                              │
│ ◨  │ API Reference │  1  let model = ...                             │
│    │               │                                                  │
├────┴───────────────┴──────────────────────────────────────────────────┤
│ Problems  Debug Console  Artifacts  Results                [⌄]     │
├──────────────────────────────────────────────────────────────────────┤
│ DSL · LSP Ready · Backend Connected                     Ln 28, Col 12│
└──────────────────────────────────────────────────────────────────────┘
```

| 領域 | 役割 | 初期表示 |
|---|---|---|
| Header / Toolbar | プロジェクト情報と主要操作 | 常時 |
| Activity Bar + Left Sidebar | Explorer / API Reference | API Reference を表示（切替・折畳み可） |
| Main Editor | DSL 編集（最大領域） | 常時 |
| Right Inspector | Recipe Preview | 非表示（Build Recipe 後に開く） |
| Bottom Panel | Problems / Debug Console / Artifacts / Results | 非表示（高さドラッグ可） |
| Status Bar | DSL / LSP / Backend 状態、カーソル位置 | 常時 |

## 操作の意味

| 操作 | 意味 |
|---|---|
| **Build Recipe**（Primary） | DSL → `recipe.json` を生成し Recipe Preview を開く |
| **Debug Run**（Secondary） | DSL をコンパイルして `prompt.json` を ComfyUI API へ POST し動作確認 |
| **Copy Workflow** | `workflow.json` を Clipboard へコピー |
| **Open in ComfyUI** | `workflow.json` をコピーしてから ComfyUI Web app を開く（貼り付けはユーザー側） |
| **Preview in Generate** | 最新ソースから Recipe をビルドし Generate mode で開く |
| Format / Check | 編集補助（LSP 診断は Problems パネルへ） |

## Backend の配置

Backend URL / Sync Nodes / Schema File / Project Directory は Settings
ダイアログ（歯車アイコン）へ集約する。Status Bar には接続状態だけを表示する
（`DSL · LSP Ready · Backend Connected`）。接続状態は Sync 成功・Debug Run
成功で「Connected」、失敗で「Unavailable」と表示する。

## Recipe Preview（右 Inspector）

Build Recipe 後、Generate mode で公開される入力を確認できる。

- Recipe 名・説明・ソースファイル名、公開パラメータ数、ノード数
- **Exposed Parameters**: 名前・型（kind/widget）・既定値・範囲・選択肢・toggle
- **Internal Parameters**: DSL 内で固定される値の概要（ノード数 / 出力数）
- 編集が入ると古いプレビューである旨のバナーと `Build Recipe *` 表示で知らせる

## Visual Design System

Dark-first。Deep Charcoal `#171A21` / Charcoal `#202631` /
Muted Slate `#303A49` / Accent Blue `#4C8DFF` / Success `#42C99A` /
Primary Text `#DCE3ED`。角丸は 4–6px、UI フォントは Inter 系、
コードは JetBrains Mono 系（いずれもシステムフォントへフォールバック）。

## 実装フェーズ対応

- **Phase 1**（情報設計とレイアウト）: 中央 Editor 主役化、右 Output 廃止 →
  Bottom Panel、Build Recipe を Primary / Debug Run を Secondary に整理、
  Backend 設定を Settings へ移動。
- **Phase 2**（Recipe 中心の開発体験）: Recipe Preview、Generate プレビュー
  導線、Artifacts 内での生成物切替（recipe / prompt / workflow）。
- **Phase 3**（IDE 体験）: LSP Hover/Completion/Diagnostics は従来どおり
  エディタ内＋Problems、サイドバー / パネルのリサイズと状態保存。

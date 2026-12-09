# ComfyFlow

ComfyUI のノードグラフ（workflow）を、**型付きプログラミング言語 `.cfl` で記述**し、
LSP で型検査しながら実行可能な JSON へコンパイルするツールチェーンです。

ComfyUI のワークフローは本質的に「型付きノードの入出力を繋いだグラフ」であり、
JSON にシリアライズして API に投げているだけです。ComfyFlow はそのグラフを
テキストで書き、編集時に型エラーや接続ミスを即座に検出できるようにします。

```cfl
use comfy.std as n

// 古典的画像処理だけのグラフ (モデル不要・CPU 実行用)。
pub graph classical_upscale() -> Image {
    img = n.LoadImage(image = "cfl_test.png")
    up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0)
    n.SaveImage(images = up, filename_prefix = "cfl_upscaled")
    up
}
```

> 上記は [examples/classical_upscale.cfl](examples/classical_upscale.cfl) の内容です。
> `n.SaveImage` のような出力ノードの呼び出しがグラフの根になり、
> ブロック末尾の式が戻り値になります。

## 特徴

- **静的型検査** — `/object_info` から生成されるスキーマで、入力名・型・数値範囲・
  COMBO 候補をコンパイル前に検査します（診断コード CF0xxx、`codespan-reporting` 表示）
- **テキストの diff** — JSON ではなく `.cfl` ソースでワークフローを管理できます
- **関数とループ** — `fn` ヘルパとコンパイル時 `for` / `if` 展開で、
  コピペの重複を排除できます
- **パラメータ公開** — グラフ引数を `param` として宣言すると bundle に記録され、
  生成アプリ側でフォームを自動生成できます
- **逆変換** — 既存の `workflow.json` / `prompt.json` を `.cfl` へ戻せます
  （サブグラフ展開、意味的同値判定付き）
- **LSP** — 診断・補完・hover・signature help・定義ジャンプ・整形
- **実サーバ検証済み** — 実 ComfyUI（CPU）で古典的処理グラフの実行と
  workflow.json 形状一致、WebSocket 進捗表示まで確認しています

## 必要環境

- Rust（Cargo workspace。依存はバージョンをピン留め済み）
- ComfyUI サーバ（任意。`nodes sync` と `run` のために必要）
- モデルファイル（任意。画像生成系の実行時に必要）

## セットアップ

```powershell
# ビルド
cargo build --workspace

# ComfyUI からノードスキーマを取得する (初回のみ)
cargo run -p cfl-cli -- nodes sync --server http://127.0.0.1:8188
```

スキーマ（`object_info` JSON）は次の順で探します。

1. `--schema <パス>` オプション
2. 環境変数 `$CFL_OBJECT_INFO`
3. `./comfyui.object_info.json`

リポジトリ内のフィクスチャをそのまま使う場合は、たとえば
`--schema docs/research/fixtures/object_info.json` を指定してください。

## 使い方

### 型検査だけする

```powershell
cargo run -p cfl-cli -- check examples/classical_upscale.cfl --schema docs/research/fixtures/object_info.json
```

終了コードは `0`（正常）/ `1`（型・構文エラー）/ `2`（入出力・スキーマ読み込み失敗）です。

### コンパイルする

```powershell
cargo run -p cfl-cli -- compile examples/classical_upscale.cfl `
  --schema docs/research/fixtures/object_info.json `
  --workflow --bundle
```

出力:

| ファイル | 内容 |
|---|---|
| `*.prompt.json` | ComfyUI API 形式（`POST /prompt` に投げる本体） |
| `*.workflow.json` | GUI で開ける UI 形式（`--workflow` 時） |
| `*.bundle.json` | 生成アプリ用（グラフ＋パラメータスキーマ、`--bundle` 時） |

### サーバで実行する

```powershell
cargo run -p cfl-cli -- run examples/classical_upscale.cfl `
  --server http://127.0.0.1:8188 `
  --schema docs/research/fixtures/object_info.json
```

コンパイル → 送信 → WebSocket 進捗表示（接続できない場合は履歴ポーリングへ
フォールバック）→ 出力画像のダウンロードまでを一括で行います。
完了待ちタイムアウトは既定 600 秒で、`--timeout` により変更できます。

### 整形する

```powershell
cargo run -p cfl-cli -- fmt examples/classical_upscale.cfl
cargo run -p cfl-cli -- fmt --check examples/classical_upscale.cfl  # 差分のみ検出
```

### 既存ワークフローを .cfl へ戻す

```powershell
cargo run -p cfl-cli -- decompile my_workflow.workflow.json --schema docs/research/fixtures/object_info.json
```

サブグラフ定義（blueprint 形式）も展開して逆変換します。
出力ノードを持たない blueprint は、入力側に `LoadImage`、
出力側に `SaveImage` を合成して実行可能なグラフとして生成します。

### LSP

`cfl-lsp` バイナリが stdio 上で LSP を提供します。

```powershell
cargo run -p cfl-lsp
```

対応機能: 診断公開（150ms デバウンス）、補完（ノード名・引数名・列挙値・変数名）、
hover、signature help、定義ジャンプ、document symbols、formatting。

## 言語の概要

- 宣言は `pub graph`（エントリ）と `fn`（ヘルパ、コンパイル時にインライン展開）の 2 種
- 呼び出しは名前空間 `n`（`use comfy.std as n`）越しのノードクラスで、
  引数はすべてキーワード引数（位置引数は禁止。誤接続の早期検出のため）
- 型はソケットの公称型（`IMAGE`, `MODEL`, ...）、プリミティブ
  （`int` / `float` / `str` / `bool` / `seed`）、絞り込み型
  （`int<64..=2048>`）、列挙型、`list<T>`、タプル、レコード
- `for` / `if` はすべてコンパイル時展開される（上限 256 件、範囲式 `0..3` も使用可）
- 出力表現は暗黙ルート（出力ノード呼び出しの収集）＋末尾式 return の併用

詳細は [docs/design/01-language.md](docs/design/01-language.md) を参照してください。

## リポジトリ構成

| クレート | 役割 |
|---|---|
| `cfl-schema` | `/object_info` 正規化（型モデル、fingerprint、bool-enum 吸収、AUTOGROW/DYNAMICCOMBO） |
| `cfl-syntax` | lexer / lossless CST（rowan）/ AST 低下 |
| `cfl-typeck` | 型検査＋定数評価（診断コード CF0xxx） |
| `cfl-graph` | AST → GraphIR 低下（CSE、到達不能剪定、autogrow 展開） |
| `cfl-emit` | prompt.json / workflow.json / bundle.json 出力 |
| `cfl-fmt` | AST プリンタによる整形 |
| `cfl-decompile` | JSON → `.cfl` 逆変換、意味的同値判定、サブグラフ展開 |
| `cfl-cli` | `cfl` バイナリ |
| `cfl-lsp` | LSP サーバ |
| `cfl-client` | ComfyUI API クライアント（submit / history / WS 進捗） |
| `cfl-app` | bundle からフォームを自動生成する Web アプリ v0 |

## 開発

```powershell
# 全テスト (101 テスト)
cargo test --workspace

# 実在 workflow の往復検証 (15 件: blueprint 14 + default_workflow)
cargo test -p cfl-cli --test roundtrip_real -- --nocapture
```

- ビルド出力先は `.cargo/config.toml` で `C:\cfl-target` を指定しています
  （グローバル設定の共有 target と分離するため）。
- 変更は小さく区切ってコミットします（スキーマ / 型検査 / decompile / テスト / ドキュメント等）。

## ドキュメント

| ファイル | 内容 |
|---|---|
| [docs/PROGRESS.md](docs/PROGRESS.md) | 現在の到達点・既知制限・次の作業順序 |
| [docs/design/00-overview.md](docs/design/00-overview.md) | 概要とロードマップ要約 |
| [docs/design/01-language.md](docs/design/01-language.md) | 言語仕様 |
| [docs/design/02-architecture.md](docs/design/02-architecture.md) | アーキテクチャ・クレート構成 |
| [docs/design/03-json-format.md](docs/design/03-json-format.md) | JSON 出力仕様と逆変換 |
| [docs/design/04-diagnostics.md](docs/design/04-diagnostics.md) | 診断コード一覧 |
| [docs/design/07-roadmap.md](docs/design/07-roadmap.md) | マイルストーン |
| [docs/research/](docs/research/) | 先行事例・API 実体の調査メモ |

## 現在のステータスと制限

M0〜M5 の基盤は実装済みで、実 ComfyUI での実行検証も行っています。
一方で、次の制限があります（詳細は [docs/PROGRESS.md](docs/PROGRESS.md)）。

- `COMFY_DYNAMICCOMBO_V3` のサブ入力（例: `size_mode = "custom"` の width/height）は未表現
- サブグラフ出力マップは暫定実装（ネストした複数インスタンスで衝突しうる）
- `socketless` ウィジェット（CURVE 等）のオブジェクト既定値は省略され、サーバ既定が使われる
- blueprint の実サーバ実行は未確認（構造往復まで）
- M2 完了条件（実行可能 workflow 20 本の移植と実行同値）は未達成

## ライセンス

未定です。

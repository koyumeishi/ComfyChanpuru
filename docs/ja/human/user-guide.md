# ComfyChanpuru ユーザーガイド

> ComfyUI のノードグラフを型付き言語 `.chanpuru` で書き、型検査しながら
> ComfyUI が実行できる JSON へコンパイルするツールチェーンの利用者向けガイドです。
> 言語仕様の全文は [言語仕様](../reference/README.md)、詳細な手順は
> [チュートリアル](tutorial.md) と [FAQ](faq.md) を参照してください。
> 本ガイドは「インストールから最初の生成まで」を実画面のスクリーンショットとともに案内します。

![ComfyChanpuru Web エディタで classical_upscale を編集している画面](../../assets/user-guide/web-editor.png)

*図 1: Web エディタ（`comfyc-web`）でサンプル `classical_upscale` を開いたところ。
左がノードリファレンス、右上がソース、下部ステータスに「LSP Ready / ComfyUI Connected /
schema: 1114 classes / no diagnostics」と表示されています（撮影環境は §9）。*

## 0. 全体像

ComfyChanpuru には 3 つの使い方があります。

| 方法 | 何をするものか | 向いている用途 |
|---|---|---|
| CLI（`comfyc`） | `.chanpuru` を検査・コンパイル・実行するコマンドライン | スクリプト化、CI、既存ファイルの一括処理 |
| Web エディタ（`comfyc-web` の `/`） | ブラウザで編集し、その場で型検査とコンパイル結果を確認する | 書きながらエラーを見て直す学習・試作 |
| Generate（`comfyc-web` の `/generate`） | `.chanpuru` の descriptor から自動生成されるフォームで画像生成する | プロンプトや seed を変えて繰り返し生成する |

処理の流れは一貫して次の 1 本です。

```text
.chanpuru ソース
  └─ check（型検査・診断）→ compile ─┬─ *.prompt.json   （ComfyUI API 形式。そのまま POST /prompt できる）
                                      ├─ *.workflow.json （ComfyUI GUI で開ける形式）
                                      └─ descriptor     （Generate ページのフォーム定義。実行ごとに再 compile）
  └─ run（コンパイルして ComfyUI サーバで実行し、出力をダウンロード）
```

コンパイルは **一方向**（`.chanpuru` → JSON）です。既存の workflow.json を
`.chanpuru` へ戻す変換（decompile）はありません。既存ワークフローの移行は、
`.chanpuru` で書き直す形になります。

## 1. 必要環境

- **Rust**（`cargo`）… 本体（CLI / LSP / Web）のビルドに必要です
- **ComfyUI サーバ**（任意）… `nodes sync`（ノード情報の取得）と `run`（実行）のために必要です。
  型検査・コンパイルだけならサーバ無しでも行えます（§2.2）
- **モデルファイル**（任意）… 画像生成系グラフの実行時に必要です。
  画像処理だけのグラフ（§3）はモデル不要で、CPU だけでも実行できます

このガイドのスクリーンショットと実行結果は、CPU のみの ComfyUI
（portable 版、`--cpu` 起動）で実際に取得したものです。環境の詳細は §9 にまとめています。

## 2. セットアップ

### 2.1 ビルドする

```powershell
cargo build --workspace
# できたバイナリ: comfyc（CLI）/ comfyc-lsp / comfyc-web
```

以下では `cargo run -p comfyc-cli -- ...` の形で書きますが、ビルド済みなら
`comfyc ...` と直接実行しても同じです（バージョンは `comfyc 0.1.0-beta.2`）。

### 2.2 ノードスキーマを取得する

型検査は「その ComfyUI が持つノードの一覧と入出力定義」（`/object_info`）に対して行われます。
初回は ComfyUI サーバから取得してください。

```powershell
# ComfyUI を起動しておく（例: http://127.0.0.1:8188）
cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188
# → ./comfyui.object_info.json に保存される（1114 クラス、sha256 の fingerprint 付き）
```

スキーマは次の順に探します。

1. `--schema <パス>` オプション
2. 環境変数 `$COMFYC_OBJECT_INFO`
3. `./comfyui.object_info.json`

サーバが無い環境では、リポジトリ同梱のフィクスチャをそのまま使えます。

```powershell
--schema docs/fixtures/object_info.json
```

フィクスチャは撮影時点の実 ComfyUI から取得したもので、サンプルすべての
型検査・コンパイルに使うことができます。ただし自分の ComfyUI とノード構成が
異なる場合は、型検査結果が食い違うことがあります。実行する環境では
`nodes sync` で実サーバのものを取得するのが確実です。

## 3. 最初のグラフ（モデル不要・CPU 実行）

サンプル [examples/classical_upscale.chanpuru](../../../examples/classical_upscale.chanpuru) は、
画像を読み込んで 2 倍に拡大し、保存するだけのグラフです。モデルを使わないため、
CPU のみの ComfyUI でもそのまま実行できます。

```chanpuru
use comfy.nodes as n;

// 古典的画像処理だけのグラフ (モデル不要・CPU 実行用)。
pub graph classical_upscale() -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");
    up
}
```

読み方の要点だけ押さえておきます（詳細は [チュートリアル §1](tutorial.md)）。

- `use comfy.nodes as n;` で標準ノードの名前空間を `n` に束縛します（`;` 必須）
- `pub graph` がエントリポイント、`let` が束縛、`n.LoadImage(...)` の引数はすべて名前付きです
- `img.image` は `LoadImage` の出力フィールド（2 出力のうち画像側）へのアクセスです
- `n.SaveImage(...)` のような出力ノードがグラフの根になり、ブロック末尾の式が戻り値です

> **準備:** `LoadImage` の `image = "cfl_test.png"` は ComfyUI の `input/` フォルダ内の
> ファイル名です。手元の画像を使う場合は、ComfyUI の `input/` へ画像をコピーし、
> この名前を実ファイル名に書き換えてください（ComfyUI 同梱の `example.png` でも構いません）。

### 3.1 型検査する

```powershell
cargo run -p comfyc-cli -- check examples\classical_upscale.chanpuru --schema docs\research\fixtures\object_info.json
# → examples\classical_upscale.chanpuru: ok   （終了コード 0）
```

終了コードは `0`（正常）/ `1`（型・構文エラー）/ `2`（入出力・スキーマ読み込み失敗）です。
エラー時は診断コード（CCP0xxx）と行列つきの位置表示が出ます（§7）。

### 3.2 コンパイルする

```powershell
cargo run -p comfyc-cli -- compile examples\classical_upscale.chanpuru `
  --schema docs\research\fixtures\object_info.json --workflow
```

出力はソースと同じディレクトリに作られます（`--out-dir` で変更可）。

| ファイル | 内容 |
|---|---|
| `*.prompt.json` | ComfyUI API 形式。`POST /prompt` にそのまま投げられます |
| `*.workflow.json` | ComfyUI GUI で開ける UI 形式（`--workflow` 時） |
| (descriptor) | Generate ページ用: 既定値 compile から `GET /api/generate/recipes/<id>` が返す。ファイルは書かない (issue #40) |

`prompt.json` の中身はノードの連なりだけです。ノード id は
`<graph名>/<Class>#<番号>` の形で決定的に生成され、リンクは
`[<id>, <出力スロット番号>]` の 2 要素配列になります。

```json
{
  "classical_upscale/LoadImage#0": {
    "class_type": "LoadImage",
    "inputs": { "image": "cfl_test.png" },
    "_meta": { "title": "LoadImage" }
  },
  "classical_upscale/ImageScaleBy#0": {
    "class_type": "ImageScaleBy",
    "inputs": {
      "image": ["classical_upscale/LoadImage#0", 0],
      "scale_by": 2.0,
      "upscale_method": "nearest-exact"
    },
    "_meta": { "title": "ImageScaleBy" }
  },
  "classical_upscale/SaveImage#0": { "...": "..." }
}
```

`--workflow` 時は既定で、コンパイル元の `.chanpuru` ソースが
workflow 生成物に同梱されます（次節）。省く場合は `--no-embed-source` を付けます。

### 3.3 ComfyUI で実行する

```powershell
cargo run -p comfyc-cli -- run examples\classical_upscale.chanpuru `
  --server http://127.0.0.1:8188 `
  --schema docs\research\fixtures\object_info.json
```

コンパイル → 送信 → 進捗表示 → 出力画像のダウンロードまでを一括で行います。
進捗は WebSocket で受け取り、接続できない場合は履歴ポーリングにフォールバックします。
完了待ちタイムアウトは既定 600 秒で、`--timeout` により変更できます。

```text
executing node classical_upscale/LoadImage#0
executing node classical_upscale/ImageScaleBy#0
executing node classical_upscale/SaveImage#0
（出力先）comfyc_upscaled_00004_.png   ← 番号は実行のたびに増えます
```

![ComfyUI のジョブキューに残る実行結果](../../assets/user-guide/comfyui-queue.png)

*図 2: ComfyUI のジョブキュー（「今日」）に残った、ComfyChanpuru から投入した実行結果。
上が §5 で生成した `txt2img_00003_.png`（106.81s）、下が本節の `comfyc_upscaled_00004_.png`（0.07s）。
ComfyUI 側の画面にも通常どおり履歴として残ります。*

![classical_upscale の入力と出力](../../assets/user-guide/classical-upscale-before-after.png)

*図 3: 入力 `cfl_test.png`（左、16×16）と出力（右、32×32）。
表示用に最近傍で拡大しています。*

生成した `workflow.json` は ComfyUI の画面へドラッグ＆ドロップすると、
グラフとして読み込んで開くこともできます。

### 3.4 ソースを同梱物から取り出す

`--workflow` の生成物には `.chanpuru` 全文と
メタ情報（ファイル名・graph 名・スキーマ fingerprint・全文の sha256）が同梱されます
（`prompt.json` には入りません）。配布した workflow からソースを復元できます。

```powershell
cargo run -p comfyc-cli -- extract examples\classical_upscale.workflow.json
```

出力先は `--out`、無ければ同梱メタのファイル名です。既存ファイルは
`--force` 無しでは上書きしません。複数ファイルのプロジェクトでは、
依存モジュールも元の相対配置で書き戻されます。

### 3.5 整形とデバッグ対応表

```powershell
cargo run -p comfyc-cli -- fmt examples\classical_upscale.chanpuru
cargo run -p comfyc-cli -- fmt --check examples\classical_upscale.chanpuru  # 差分のみ検出（あれば終了コード 1）

cargo run -p comfyc-cli -- compile examples\classical_upscale.chanpuru `
  --schema docs\research\fixtures\object_info.json --debug-map
```

`--debug-map` は `<stem>.debug-map.json` に対応表を出し、標準出力にも step 一覧を表示します。

```text
debug-map: graph classical_upscale (3 steps)
#0 img = LoadImage [classical_upscale/LoadImage#0]  image="cfl_test.png"
#1 up = ImageScaleBy [classical_upscale/ImageScaleBy#0]  image<-#0.0, scale_by=2.0, upscale_method="nearest-exact"
#2 - = SaveImage [classical_upscale/SaveImage#0] (output)  filename_prefix="comfyc_upscaled", images<-#1.0
```

「どのノードがどの順で何を受け取るか」を step 単位で追跡したいときに使います。

## 4. Web エディタで書く

サーバを起動してブラウザで開きます（ビルド不要の単一ページをバイナリが配信します）。

```powershell
cargo run -p comfyc-web -- --schema docs\research\fixtures\object_info.json
# → http://127.0.0.1:8765/ を開く
```

![Web エディタの Artifacts パネル](../../assets/user-guide/web-editor-build.png)

*図 4: Build 後のエディタ。左下の Artifacts に `prompt.json` /
`workflow.json` が並び、選択中の生成物がプレビューされます（Copy / Download 可）。
(issue #40 で recipe JSON タブは削除し、Generate は descriptor からフォームを作ります。)*

画面の主な要素は次のとおりです（図 1・4 と対応します）。

- **ソースエディタ** … シンタックスハイライト付き（右上の Highlight で切替）。
  編集のたびにサーバ側で型検査され、診断はコード・行列つきで下部に表示されます。
  診断範囲には波下線、行番号ガターにもエラー/警告マーカーが出ます
- **API REFERENCE（左ペイン）** … スキーマ内のノードクラスを検索・階層表示
  （Category / Provider / Flat）する Node Library です。選択すると入出力の詳細が
  表示され、「Insert call」でカーソル位置に `n.<Class>(` を挿入できます
- **上部ボタン** … Format（整形）、Check（型検査）、Run（コンパイルして ComfyUI で実行）、
  Build（prompt/workflow を生成して Artifacts でプレビュー）、
  Build & Open in Generate（ソースを handoff して Generate ページで開く）、
  ComfyUI（ComfyUI サーバを別タブで開く）
- **ステータスバー** … LSP の状態、ComfyUI 接続状態、スキーマのクラス数、診断件数

補完・hover・定義ジャンプもエディタ内で使えます。入力中に候補がポップアップし、
単語にホバーすると型や定義情報が表示され、Ctrl+クリック（または F12）で定義へ
ジャンプします。たとえば `ckpt.` と打てば `model` / `clip` / `vae` が、
`tint.` と打てば `to_str` が候補に出ます。
同梱サンプル（[examples/](../../../examples/)）はエディタから読み込めます。

複数ファイルのプロジェクトは、ヘッダの **Project** 入力にサーバ上の
プロジェクトディレクトリを指定すると、依存モジュールを読み込んで検査できます
（起動時 `--project-dir` / `$COMFYC_PROJECT_DIR` でも指定可。§8）。

## 5. Generate ページで生成する

`pub graph` の宣言パラメータは descriptor の `params` として公開され、
Generate ページ（`/generate`）が自動でフォームを生成します。実行のたびにフォームの値を
param 表へ置換して `.chanpuru` を再 compile してから ComfyUI へ投入します。
サンプルの txt2img では `prompt` / `negative_prompt` / `steps` / `cfg` / `seed` がフォームになります。

![Generate ページで txt2img を実行した結果](../../assets/user-guide/web-generate-result.png)

*図 5: Generate ページ。左サイドバーの Recipes から `image-basic/txt2img` を選び、
プロンプトを入力して Generate したところ。中央がパラメータフォーム、
右が Last output です。撮影時の生成条件は §9。
(descriptor ベースのフォームでは使用先バッジは表示されません。)*

![実際に生成された画像](../../assets/user-guide/example-txt2img-output.png)

*図 6: 図 5 の生成結果そのもの（ComfyUI の `output/txt2img_00003_.png`）。*

フォームの詳細は次のとおりです。

- **数値パラメータ** … widget の範囲と `@ui(range = ...)` 宣言の交差で slider＋数値入力になります（issue #60）
- **seed** … widget で **毎回ランダム / 固定 / 毎回 increment** を切り替えられます。
  初期モードはソースの `random` / `fixed(...)` / `increment(...)` に従います。
  ランダムは Run ごとに新しい seed を使い、実行後にフォームへ使用値を表示します。
  increment は成功後に表示値を 1 増やします。🎲 ボタンは値を振って固定モードにします
- **列挙（COMBO）パラメータ** … プルダウン。選択肢は descriptor のコンパイル時点の
  options から作られます (実行時の再 compile 時にスキーマで再検証されます)
- **画像ファイルパラメータ** … サムネイル表示と Upload（ファイル選択／ドラッグ＆ドロップ／
  貼り付け）ができ、ComfyUI の入力フォルダへ直接アップロードされます

その他、preset の保存・切り替え、履歴ギャラリー
（拡大・Inputs 確認・Reuse inputs 再生成）、同じ入力の繰り返しや
数値・列挙の sweep などの一括生成にも対応しています。
サイドバーの「.chanpuru ソースを開く」からファイルを選ぶか、ソースを直接貼り付け・編集して
フォームを読み込むこともできます。
詳しい機能一覧と「フォームになる条件」は [全機能リファレンスの Web UI 節](../README.full.md) を参照してください。

> **モデル名に注意:** txt2img サンプルは `v1-5-pruned-emaonly.safetensors` を前提に
> 書かれています。自分の ComfyUI にある checkpoint のファイル名に書き換えてください。
> 名前が合わないと、型検査で CCP0306 になります（§7 に実例あり）。

## 6. 言語の基本（最小限）

```chanpuru
use comfy.nodes as n;

pub graph txt2img(
    prompt: str,
    negative_prompt: str = "blurry, low quality",
    steps: int = 20,
    cfg: float = 7.0,
    seed: seed = random,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = negative_prompt, clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model, positive = pos, negative = neg, latent_image = latent,
        seed = seed, steps = steps, cfg = cfg,
        sampler_name = "euler", scheduler = "normal", denoise = 1.0,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "txt2img");
    image
}
```

- `pub graph` の引数が「後から差し替えられる穴」です。既定値つきの引数は
  descriptor のパラメータになり、Generate のフォームになります
- 宣言できるのはプリミティブ・`seed`・`color`・`DynamicEnum`・`list<T>`・ユーザー宣言 enum 型などです。
  ソケット型（`IMAGE` 等の画像そのもの）は宣言できません（CCP0315）。
  画像を入口にする場合はファイル名を受けて `LoadImage` で読みます
- `fn` ヘルパはコンパイル時にインライン展開されます。コンパイル時 `for` / `if` も
  展開され、グラフに現れるのは展開後のノードだけです
- 実行時値（パラメータやノード出力）同士の数値演算も書け、
  `ComfyMathExpression` ノードなどへ自動で低下されます

型・文法・意味論の規範は [言語仕様](../reference/README.md)、例を読みながら進めるなら
[チュートリアル](tutorial.md) がおすすめです。列挙入力への接続
（`DynamicEnum`）、画像リスト、`@ui(...)` ヒントと色、複数ファイルの扱いは
チュートリアルと仕様 §7・§11 にあります。

## 7. よくあるエラー

診断コードの一覧は [言語仕様 §9](../reference/language.md#9-診断コード) にあります。
利用者がよく出会うものだけ紹介します。

| コード | 意味 | 対処 |
|---|---|---|
| CCP0306 | 列挙値が候補に無い | モデル名・ファイル名を、自分の ComfyUI にあるものに合わせる（下の実例） |
| CCP0108 | 文末の `;` が無い | `let` 文・式文の末尾に `;` を付ける（`comfyc fmt` で補完される場合があります） |
| CCP0106 | 位置引数（組込み関数以外） | 引数をすべて名前付きにする（`image = ...` の形） |
| CCP0302 | 型の不一致 | 接続先の型と値の型を確認する。列挙 widget へ渡すパラメータは `DynamicEnum` 型で宣言する |
| CCP0307 | 数値が範囲外 | widget の `min`/`max` の範囲内にする |
| CCP0204 | モジュールが見つからない | `use` のファイル配置、`--lib-path` / `$COMFYC_LIB_PATH` を確認する（§8） |
| CCP0205 | `pub` でない宣言へのアクセス | ライブラリ側の宣言に `pub` を付ける |
| CCP0314 | 定数でなければならない式に実行時値 | `for` の反復対象・条件・f-string 補間にはパラメータを使えない |

CCP0306 の実例（サンプルのモデル名のまま、checkpoint が 1 つだけの環境で検査したとき）:

```text
error[CCP0306]: `CheckpointLoaderSimple.ckpt_name` has no variant `v1-5-pruned-emaonly.safetensors` (available: DreamShaper8_LCM.safetensors)
   ┌─ examples\txt2img.chanpuru:13:53
13 │     let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
```

括弧内の `available:` が、その ComfyUI で選べる候補です。ここから使いたい
ファイル名を選んで書き換えます。スキーマ自体が読めない場合は終了コード 2 になります
（`--schema` のパスと `nodes sync` の実施を確認してください）。

文字列の書き方（raw string・f-string・結合）、デバッグ方法などの疑問は
[FAQ](faq.md) にまとめています。

## 8. 複数ファイルと共有ライブラリ、設定の置き場

宣言をファイルに分けて再利用できます。`pub` を付けた宣言だけを
他ファイルからモジュールとして呼べます。

```chanpuru
// image_ops.chanpuru（ライブラリ）
use comfy.nodes as n;
pub fn scale_by(img: Image, factor: float) -> Image {
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = factor)
}
```

```chanpuru
// app.chanpuru（エントリ）
use comfy.nodes as n;
use image_ops as ops;

pub graph app(factor: float = 2.0) -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = ops.scale_by(img = img.image, factor = factor);
    n.SaveImage(images = up, filename_prefix = "scaled");
    up
}
```

モジュールは「取り込み元と同じディレクトリ → エントリと同じディレクトリ →
`--lib-path` / `$COMFYC_LIB_PATH`」の順に探索されます。
実例は [examples/multi_file/](../../../examples/multi_file/) と
[examples/shared_lib/](../../../examples/shared_lib/) です。

設定・状態の置き場と環境変数のまとめです。

| 対象 | 既定の場所 | 明示する手段 |
|---|---|---|
| ノードスキーマ | `./comfyui.object_info.json` | `--schema` / `$COMFYC_OBJECT_INFO` |
| ライブラリ探索パス | ユーザー directory 配下の `lib/` | `--lib-path`（複数可）/ `$COMFYC_LIB_PATH`、`--lib-dir` / `$COMFYC_LIB_DIR` |
| Web の設定・プロジェクト | ユーザー directory（Windows: `%APPDATA%\ComfyChanpuru`）配下 | `--user-dir` / `$COMFYC_USER_DIR`、`--project-dir` / `$COMFYC_PROJECT_DIR` |
| Generate の保存先 | ユーザー directory 配下の `data/` | `--data-dir` / `$COMFYC_WEB_DATA_DIR` |
| Recipe 探索ルート | ユーザー directory 配下の `recipes/`（+同梱 `./recipes`） | `--recipe-dir`（複数可）/ `$COMFYC_RECIPE_DIR`（探索ルート）、固定 directory は `$COMFYC_RECIPES_DIR` / config の `recipesDir` |
| 入力アセット | ユーザー directory 配下の `inputs/` | `--inputs-dir` / `$COMFYC_INPUTS_DIR` |
| ローカル保存する run 出力 | ユーザー directory 配下の `outputs/` | `--outputs-dir` / `$COMFYC_OUTPUTS_DIR` |

ユーザー directory の中身は `config.json` / `object_info.json` / `data/` /
`projects/` / `lib/` / `recipes/` / `inputs/` / `outputs/` です。
各ディレクトリは フラグ > 環境変数 `COMFYC_*_DIR` > `config.json` のキー >
既定 の順で上書きでき、Settings からも変更できます (Open ボタン付き)。
詳細は [deployment.md](deployment.md) (Docker や `--restrict-fs` / MXC
制限レイヤーを含む) を参照してください。Recipe をディレクトリツリーで管理する方法
（フォルダごとに `.chanpuru`・説明・生成例をまとめる）は
[全機能リファレンスの該当節](../README.full.md) を参照してください。

## 9. スクリーンショットと検証環境

本ガイドの図はすべて実環境で取得したものです。作り直す場合の条件を明記します。

- 撮影日: 2026-12-15
- ComfyUI: portable 版 0.47.0（frontend 1.61.13）、同梱 Python 3.12.4 / PyTorch 2.15.0+cpu、
  `--cpu --listen 127.0.0.1 --port 8188` で起動（`http://127.0.0.1:8188`）
- 用意した checkpoint は `DreamShaper8_LCM.safetensors` のみ。
  スキーマは `nodes sync` で取得（1114 クラス、sha256:e6774aa4…8358e1）。
  そのため図 5・6 の txt2img はモデル名を上記に書き換え、CPU 撮影のため
  `steps` の既定値を 20 → 8 に下げて生成しています（cfg 7.0、512×512、seed randomize）。
  プロンプトは `a cute cat sitting on a windowsill, looking outside, soft light, digital illustration`、
  生成には約 107 秒かかりました
- Web 画面は `comfyc-web`（v0.0.1 系ビルド）を上記スキーマと
  上記の txt2img recipe で起動して撮影（図 1・4・5）。
  なお撮影は英語既定 UI（EN/JA セレクタ）より前のもので、画面上の表記が
  日本語のままの場合がある。レイアウト・動作は変わっていない（再撮影は今後の課題）。
- 図 2 は ComfyUI のジョブキューを拡大した切り出しです（実行結果のパネル部分）。
  図 3 は入力・出力 PNG を表示用に最近傍拡大し並べたもので、原寸は 16×16 → 32×32 です

### 制限事項

- コンパイルは一方向のみです（workflow.json → `.chanpuru` の逆変換はありません）
- `socketless` ウィジェット（CURVE 等）のオブジェクト既定値は省略され、
  サーバ側の既定値が使われます
- 言語にファイル読み込みはありません。ファイルの読み込みは ComfyUI ノード側で行います
- 現在の到達点と既知の制限の詳細は [PROGRESS.md](../agent/progress.md) を参照してください

## 10. 次に読むもの

| 資料 | 内容 |
|---|---|
| [全機能リファレンス](../README.full.md) | 全機能の索引（CLI 全コマンド、Web UI の詳細、recipe の条件表） |
| [チュートリアル](tutorial.md) | 例を読みながら言語の基本を押さえる入門 |
| [言語仕様](../reference/README.md) | 文法（EBNF）と意味論の規範 |
| [FAQ](faq.md) | 文字列・複数出力・デバッグなどのよくある疑問 |
| [examples/](../../../examples/) | 動作するサンプル集（`check` / `compile` 可能なものばかりです） |

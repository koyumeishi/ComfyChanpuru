# ComfyChanpuru

> [簡潔版 README](../../README.ja.md) | [English](../en/README.full.md) | 日本語

> **全機能リファレンス。** 以前のルート README を詳細版として残したものです。
> プロジェクト概要と現在の準備中のお知らせは[簡潔版 README](../../README.ja.md) を参照してください。

ComfyUI のノードグラフ（workflow）を、**型付きプログラミング言語 `.chanpuru` で記述**し、
LSP で型検査しながら実行可能な JSON へコンパイルするツールチェーンです。

ComfyUI のワークフローは本質的に「型付きノードの入出力を繋いだグラフ」であり、
JSON にシリアライズして API に投げているだけです。ComfyChanpuru はそのグラフを
テキストで書き、編集時に型エラーや接続ミスを即座に検出できるようにします。
初めての方は、下記のクイックスタートから入り、実画面のスクリーンショットつきで
インストールから最初の生成までを案内する
[ユーザーガイド](human/user-guide.md) へ進むのがおすすめです。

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

> 上記は [examples/classical_upscale.chanpuru](../../examples/classical_upscale.chanpuru) の内容です。
> `n.SaveImage` のような出力ノードの呼び出しがグラフの根になり、
> ブロック末尾の式が戻り値になります。

## クイックスタート: Web UI エディタ (`comfyc-web`)

ComfyChanpuru のおすすめの使い方は Web UI エディタです。ブラウザで `.chanpuru` を編集し、
リアルタイムの型検査を受けながらコンパイルし、ComfyUI で実行でき、`/generate` では
パラメータフォームから生成できます。コマンドラインは上級者向け（自動化・他エディタ連携
等）で、Web UI 節の後半「上級者向け: コマンドラインと LSP」にまとめてあります。

```powershell
# ビルド
cargo build --workspace

# (任意) ComfyUI からノードスキーマを先に取得する。
# エディタの「Sync nodes」でも取り込めます
cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188

# Web UI エディタを起動する (同梱のフィクスチャ・スキーマをそのまま使う例)
cargo run -p comfyc-web -- --schema docs/fixtures/object_info.json
# → http://127.0.0.1:8765/ を開く
```

ブラウザで http://127.0.0.1:8765/ を開き、ツールバーの **Samples** から同梱サンプルを
読み込む（または上記の[サンプル](../../examples/classical_upscale.chanpuru)を貼る）かして、
**▶ Run** を押してください。エディタ / `/generate` の詳細は後述「Web UI エディタ」節と
[ユーザーガイド](human/user-guide.md)を参照してください。

## 特徴

- **Web UI エディタ (`comfyc-web`)** — ブラウザで `.chanpuru` を編集でき、リアルタイムの
  型検査診断・ハイライト・hover / 定義ジャンプ・Node Library が使えます。エディタから
  コンパイルして ComfyUI で実行でき、`/generate` では自動生成したパラメータフォームから
  生成できます（詳細は後述「Web UI エディタ」節）
- **静的型検査** — `/object_info` から生成されるスキーマで、入力名・型・数値範囲・
  COMBO 候補をコンパイル前に検査します（診断コード CCP0xxx、`codespan-reporting` 表示）
- **テキストの diff** — JSON ではなく `.chanpuru` ソースでワークフローを管理できます
- **関数とループ** — `fn` ヘルパとコンパイル時 `for` / `if` 展開で、
  コピペの重複を排除できます
- **複数ファイルと共有ライブラリ** — `pub fn` / `pub graph` を別ファイルから
  モジュールとして再利用できます（`use image_ops as ops; ops.scale_by(...)`）。
  共有ライブラリは `.chanpuru` ファイル群のまま配布し、利用側は
  `--lib-path` / `$COMFYC_LIB_PATH` で探索パスへ加えます
  （[examples/multi_file/](../../examples/multi_file/)、
  [examples/shared_lib/](../../examples/shared_lib/)）
- **パラメータ公開** — グラフ引数を `param` として宣言すると recipe に記録され、
  生成アプリ側でフォームを自動生成できます
- **一方向コンパイル** — `.chanpuru` → `prompt.json` の一方向に特化しています。
  既存 workflow の移行は LLM 等に `.chanpuru` を書かせる想定で、逆変換は持ちません
- **LSP** — 診断・補完（`.to_str(fmt = ...)` 等のメンバーも提案）・
  hover・signature help・定義ジャンプ・整形
- **言語仕様** — 形式文法 (EBNF) と意味論は [docs/ja/reference/](reference/README.md) が規範。
  入門は [チュートリアル](human/tutorial.md) を参照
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
cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188
```

スキーマ（`object_info` JSON）は次の順で探します。

1. `--schema <パス>` オプション
2. 環境変数 `$COMFYC_OBJECT_INFO`
3. `./comfyui.object_info.json`

リポジトリ内のフィクスチャをそのまま使う場合は、たとえば
`--schema docs/fixtures/object_info.json` を指定してください。

## Web UI エディタ（comfyc-web）

ブラウザで `.chanpuru` を編集し、検査・コンパイル・ComfyUI への投入まで行える
小型エディタです（ビルド不要の単一 HTML をバイナリに埋め込み配信します）。

```powershell
cargo run -p comfyc-web -- --schema docs/fixtures/object_info.json
# → http://127.0.0.1:8765/ を開く
```

- 左ペインで編集（`.chanpuru` の開く/保存＝Ctrl+S、編集内容は localStorage に自動保存）
- **複数ファイルプロジェクト** — ヘッダの **Project** 入力にサーバ上の
  プロジェクトディレクトリを指定すると、編集バッファをそのエントリとして
  依存モジュール（`use` のユーザー・パス）を読み込んで検査・コンパイル・実行できます。
  依存ファイル側の診断はファイル名つきで診断一覧に表示されます
  （起動時 `--project-dir` / `$COMFYC_PROJECT_DIR` でも指定可。仕様 §11）
- 編集するたびにサーバ側で型検査し、診断をコード・行列つきで表示
  （クリックで該当行へジャンプ、行番号ガターにもエラー/警告を表示）
- **シンタックスハイライト** — 透明テキストの textarea に重ねた overlay で
  キーワード・型・ノードクラス・引数名・文字列・数値・コメント等を色分けし、
  診断範囲には波下線を表示（右上の **Highlight** チェックで切替・記憶）。
  カーソル位置の単語の全出現箇所もハイライトされます
- **Hover で型・定義情報** — 単語にホバーすると型や定義を表示
  （ノードクラス・引数名・パラメータ・let 変数（推論した型つき）・
  `ckpt.model` のようなフィールド出力型・fn シグネチャ・use エイリアス）。
  **Ctrl+クリック**（または F12）で定義箇所へジャンプします
- **Compile** で prompt.json / workflow.json をプレビュー
  （コピー・ダウンロード可能。Copy したときはボタンに「Copied ✓」と表示されます）
- **Open ComfyUI ↗**（タブ列右端）で ComfyUI サーバ（ヘッダの URL）を
  別タブで開きます。コンパイル済み workflow を読み込みたい場合は、Output の
  workflow.json をダウンロードして ComfyUI へドラッグ&ドロップしてください
- **Sync nodes** で ComfyUI サーバの `/object_info` を取得してスキーマを更新。
  代わりに object_info JSON ファイルを直接読み込むこともできます
- **▶ Run**（Ctrl+Enter）でコンパイル → サーバ経由で ComfyUI へ投入し、
  進捗バーと結果画像を表示（WebSocket 優先、不可時は履歴ポーリング）。
  実行中にもう一度 Run（または Ctrl+Enter）を押すと実行がキューに追加され、
  現在の実行が終わったら enqueue 時のソースで FIFO 順に実行されます。
  実行待ちは Results パネルに一覧表示され、各行のキャンセルボタンで任意の 1 件だけ
  取り消せます (実行中のものには影響しません)。
  各実行の処理時間はステータスと Console ログに表示されます

`.chanpuru` の descriptor からパラメータフォームで生成するページは
`/generate` にあります。実行のたびに入力値を param 表へ置換して `.chanpuru` を再 compile してから投入します
(issue #40 で recipe.json は廃止)。

`/generate` の機能:

- **プリセット** — recipe ごとの名前つき入力値セットをサーバ側ストア (store v2) に保存し、
  セレクトで切り替えて使えます（保存・更新・削除つき）。同梱 preset (`presets/*.values.json`) も
  同じピッカーに出ます。前回開いた recipe、入力値、seed mode の選択は次回起動時に自動で復元されます
- **Recipe ツリー（ディレクトリ管理）** — モデル・用途ごとに階層フォルダへ置いた
  `.chanpuru` 群・説明・同梱 preset を、`/generate` のツリー表示で切り替えて使えます
  （詳細は後述「Recipe をディレクトリツリーで管理する」）
- **ソースの直接入力** — Generate サイドバーから `.chanpuru` ファイルを開くか、ソースを貼り付け・編集してフォーム化できます。graph 名と project directory も任意指定できます
- **recipe の読み込み** — recipe ツリーの葉、保存済み preset、Editor からの handoff で開きます。
  recipe JSON の file / paste 読み込みは issue #40 で廃止しました（正本は `.chanpuru`）
- **Editor からのリダイレクト** — Editor の主要ボタン **Build & Open in Generate**（ビルドして Generate で開く）が
  最新の `.chanpuru` ソースをサーバの一時ハンドオフ（1回だけ取得可）に預け、`Generate` ページを別タブで開きます。
  handoff は `{source, graph, server, projectDir}` で recipe JSON は渡しません
- **パラメータの slider と範囲** — 数値パラメータには、使用先 widget の範囲と
  宣言した `@ui(range = ...)`（`@ui(slider, range = 64..=2048)` 等）を交差させた `min`/`max`/`step`
  （descriptor の `type` に記録）で slider＋数値入力が生成され、範囲外の入力は
  送信前に検証されます。seed mode は毎回ランダム / 固定 / 毎回 increment から選べ、🎲 ボタンは値を振って固定に切り替えます。数値にはツールチップが表示されます。
  color 型のパラメータにはカラーピッカー＋HSV スライダも出ます。
  ピッカ面は Oklch 面と円環＋三角（HSV）の2種類を切り替えられ、選択は記憶されます
- **Seed mode** — seed widget で「毎回ランダム / 固定 / 毎回 increment」を切り替えられます。初期選択はソースの `random` / `fixed(...)` / `increment(...)` に従い、履歴と preset には実際に使った数値 seed を保存します
- **画像の入出力まわり** — 画像ファイルパラメータにはサムネイルと
  **Upload**（ファイル選択／ドラッグ＆ドロップ／クリップボード貼り付け＝
  スクリーンショット）があり、ComfyUI の入力フォルダへ直接アップロード
  できます。画像パラメータの **Use latest output** で直前の生成画像を
  入力に回す（img2img の繰り返し）ことができます。履歴側の Use as input は
  投入先が分かりにくいため廃止しました。
  画像パラメータが複数あるときは、投入先を選ぶダイアログが出ます。
- **Batch / sweep / 自動生成** — 同じ入力の繰り返し（seed 毎回変更可）、
  数値パラメータや enum・文字列/ファイル値の sweep（1項目ずつ変えて連続生成）、
  上限付きの自動生成モード（間隔・エラー停止つき）に対応。毎回現在の値で再 compile するため、
  `if` に使う bool はグラフの形も変えます。各実行は履歴に
  batch タグつきで1件ずつ残ります。preset の保存・適用と
  値の Copy/Paste JSON、`Ctrl+Enter` 生成、ランダム seed の入力への書き戻し
  （再現性確保）もあります。履歴カードからは **Copy values**・**Download** もできます。
  保存済み prompt をそのまま再投入する Re-run は seed が変わらないため廃止し、
  **Reuse inputs** から Generate し直す形に統一しました。
  生成中に ▶ Generate（または Ctrl+Enter）を押すと、その時点の入力値と recipe を
  スナップショットしてキューに追加（FIFO）できます。待ち件数は一覧表示され、
  各行のキャンセルボタンで任意の1件だけ取り消せます
- **履歴ギャラリー** — 生成が成功するたびに入力値・投入した prompt・生成先サーバ・
  処理時間・
  画像ファイルの参照が履歴に残り、サムネイル一覧で振り返れます。画像の実ファイルは
  保存せず、表示時に ComfyUI サーバの `/view` をプロキシ取得します
  （comfyc-web を再起動しても、履歴からは取得し直せます）。
  サムネイルをクリックすると拡大表示（前後移動・クリックで原寸ズーム・ダウンロード）が開きます。
  **Details** で使用した入力値の個別コピーと prompt JSON の確認、
  **Reuse inputs** で recipe へその値を流し込んで再生成できます（値つきで再 compile）。
  **Compact** を押すと recipe 名・パラメータ・操作を隠して出力だけにフォーカスします。
  Compact 時の代表出力は graph の return value 由来の sink（PreviewImage / PreviewAudio）を
  優先し、他の出力は **Details** をワンクッションはさんで参照できます。
  履歴は recipe 名・入力値・ファイル名で絞り込めます。
  履歴は **Last output**（右側）の上に一時的に重なるオーバーレイとして
  表示され、閉じることができます。最新の生成結果は Last output にも
  表示されます（代表出力をペインいっぱいに大きく表示し、他の出力は下に小さな
  サムネイルとして並べます。Compact 時は代表出力のみ。拡大表示では前後移動できます）。
  recipe の選択・保存・読み込みは画面上段の1行にコンパクトにまとまっています
  画像リスト型パラメータ（複数入力画像）には要素ごとのファイル選択・
  アップロード・サムネイルがあります
- 保存先は `--data-dir`（環境変数 `$COMFYC_WEB_DATA_DIR`、既定はユーザー
  directory 配下の `data/generate-store.json`。旧レイアウト
  `./.comfyc-web/generate-store.json` が残っていればそちらを優先します）です。
  上限は recipe 100 件・履歴 200 件で、超過時は古いものから間引きます

### ユーザー directory

`comfyc-web` の設定・状態は OS 標準のユーザー directory
（`--user-dir` / `$COMFYC_USER_DIR` で明示可。既定は Windows の
`%APPDATA%\ComfyChanpuru`、macOS の `~/Library/Application Support/ComfyChanpuru`、
Linux の `$XDG_CONFIG_HOME/ComfyChanpuru`）配下にまとまります:

```text
ComfyChanpuru/
  config.json       設定ファイル (projectDir、inputsDir、outputsDir など。ディレクトリ上書きはここ)
  object_info.json  Sync nodes / upload で取り込んだスキーマ
  data/             generate ストア (generate-store.json)
  projects/         基本プロジェクト directory (既定の --project-dir)
  lib/              ユーザー library モジュール (.chanpuru、既定で探索される)
  recipes/          ユーザーの recipe / widget plugin 置き場
  inputs/           入力アセット (よく使う画像・音声・動画)
  outputs/          Editor / Generate から「出力先へ保存」した run 結果
```

各ディレクトリは `--*-dir` フラグ、環境変数 `COMFYC_*_DIR`
(Docker ではこちらが推奨)、または `config.json` のキーで変更できます
(優先順位: フラグ > 環境変数 > config > 既定)。Settings からも変更でき、
config.json へ保存されます。詳細なレイアウト・Docker イメージ・
`--restrict-fs` のアクセス制限レイヤー（第2レイヤーの MXC は実験的・Windows のみ）は
[docs/ja/human/deployment.md](human/deployment.md) を参照してください。

### Recipe をディレクトリツリーで管理する

生成用の recipe は、サーバ側ストアのほか、ディレクトリツリーでも管理できます。
「動画用」「あのモデル用」「i2i 用」のように用途・モデル系統の階層フォルダを切り、
各所に `.chanpuru`（正本）・説明・生成例を一緒に git 管理・配布します。
`/generate` では左サイドバーに階層ツリーとして表示され（折りたたみ可）、
葉をクリックして切り替えます。ユーザー preset も同サイドバーから参照します。

```text
recipes/
  image/
    basic/                     # カテゴリ階層 (任意の深さ)
      README.md                # この置き場の説明 (先頭段落がツリーの要約になる)
      txt2img.chanpuru         # Recipe の正本 (直下の *.chanpuru が1 Recipe)
      img2img.chanpuru
      presets/
        txt2img-portrait.png   # プレビュー画像 (任意)
        txt2img-portrait.values.json  # 同梱 preset の入力値
  video/
    ltx-i2v.chanpuru           # ルート直下も置き場になる
```

- 探索ルートは `--recipe-dir`（繰り返し可）/ `$COMFYC_RECIPE_DIR`、既定はカレント
  ディレクトリの `./recipes` です。同梱サンプルは [recipes/image-basic/](../../recipes/image-basic/) です
- `pub graph` の直前にある連続コメント行は recipe の `meta.description` になり、
  generate 画面に説明として表示されます（doc comment として `///` 推奨。
  Rust の慣習に合わせたもので、`//` でも互換として拾われます）
- 同梱 preset は `presets/<recipe名>-<label>.<画像拡張子>` と同じベース名の
  `<recipe名>-<label>.values.json` のペアで表します。画像なしの values だけでも
  一覧に出て、クリックで入力値に適用されます。issue #40 で `examples/` を `presets/` に改名し、
  コミット済み `*.recipe.json` は削除しました
- Recipe はディレクトリから毎回発見・コンパイルされるため、`.chanpuru` の
  編集は再起動なしで反映されます。現在の入力をユーザー preset として残すには
  **プリセットを保存** を押します

エディタの左サイドバーにはスキーマ内のノードクラスを検索できる
**Node Library** があり、選択すると入出力の詳細が表示され、
「Insert call」でカーソル位置に `n.<Class>(` を挿入できます。
表示は **Category**（カテゴリのスラッシュ階層）/ **Provider**
（提供元モジュール `python_module` の階層）/ **Flat** の3モードを
切り替えられ、ツリーは開閉できて件数を表示します。
入力中は LSP と同じ補完ロジック（`comfyc-lsp` の `features`）を
`/api/completion` 経由で呼び、クラス名・引数名・列挙値・変数名に加えて
**メンバ**（`.` の後のフィールド／メソッド）もポップアップ表示します
（`n.` の後、変数や呼び出しの後の `.`、`(` の後、Ctrl+Space）。
`ckpt.` なら出力の `model` / `clip` / `vae`、`tint.` なら `to_str` が出て、
メソッドを選ぶと `(` が続きます。
`.to_str(fmt = "` の後は形式名の候補も出ます
ツールバーの **Samples** から同梱サンプル
（[examples/](../../examples/)）を読み込むこともできます。

### generate ページで入力フォームになる条件

`.chanpuru` の既定値 compile から作る descriptor の `params` がフォームになります。
実行時はサーバが入力値を param 表へ置換してソースを再 compile します。
条件は以下のとおりです（言語仕様は [docs/ja/reference/language.md](reference/language.md) §7）。

1. **`pub graph` の宣言パラメータ**であること。`fn` ヘルパの引数は
   インライン展開されるためフォームにはなりません。
2. **型は primitive / combo / 名前付き enum / list のみ**。ソケット型（`IMAGE` / `MODEL` 等）や
   レコード・タプル型のパラメータは CCP0315 エラーになります。
   宣言型ごとの対応は次のとおりです（画像などのソケット値を直接引数に取ることは
   できません。画像は `str` 系パラメータでファイル名を受けて `LoadImage` 等で読む形になります）:

   | 宣言した型（`pub graph` 引数） | recipe の種別 | `/generate` のフォーム |
   |---|---|---|
   | `str` | `str` | テキスト入力（使用先 widget が multiline の場合は複数行）。ファイル選択＋アップロード＋プレビューにしたい場合は `@ui(file, media = "image")` を付けます |
   | `DynamicEnum`（COMBO widget へ渡す場合） | `enum` | プルダウン。選択肢は descriptor のコンパイル時点の options から作ります（画像ファイル名の受け渡しはこちら。具体例: [examples/img2img.chanpuru](../../examples/img2img.chanpuru)） |
   | `int` / `float` | `int` / `float` | 数値入力。範囲（widget の `min`/`max`/`step` と宣言の `@ui(range = ...)` の交差）が recipe にある場合は slider 併設 |
   | `bool` | `bool` | チェックボックス。enable/disable 等の bool-enum widget へ渡す場合は on/off ラベル付きになり、生成時は `"enable"` 等の文字列に変換されます |
   | `seed` | `seed` | 数値入力＋モード選択（`random` / `fixed` / `increment`）。初期モードはソース宣言に従います |
   | 列挙型（名前付き enum: `enum Style { Pop, Anime }`） | `enum` | プルダウン。選択肢は宣言したバリアント（値は `Style.Pop` 等） |
   | `list<T>` | `list` | 要素ごとの入力欄（追加・削除つき）。`list<bool>` は要素ごとのチェックボックス、`list<color>` は色見本になります（画像リストは `@ui(file_list, media = "image")` と明示します） |
   | `color` | `color`（`format` は `.to_str(fmt = ...)` 由来） | カラーピッカー（同梱 plugin `color-picker`。plugin directory に無い場合は hex テキスト入力）。文字列への変換は `.to_str(fmt = "hex" / "0x" / "rgb" / "hsv" 等)` で使用箇所ごとに決めます（暗黙変換なし） |
   | `@ui(...)` ヒント付きパラメータ | 宣言型（種別は descriptor の `widget`） | ヒントで宣言した種別のコントロール（推定なし）。値は宣言型のまま使います（具体例: [examples/recipe_widgets.chanpuru](../../examples/recipe_widgets.chanpuru)、仕様: [docs/ja/reference/language.md](reference/language.md) §7.4） |
   | `@ui(textarea)` / `@ui(radio)` / `@ui(tags)` | `str` / `DynamicEnum` / `list<str 等>` | 複数行テキスト / セグメント状のラジオボタン群 / チップ入力 |
   | `@ui(custom, plugin = "<id>", ...)` | 宣言型（任意） | ユーザー定義ウィジェット。実体は recipe-dir の `widgets/<id>.js` sidecar plugin で、値は宣言型のまま（prompt / workflow の形は不変）plugin が無い場合は直接編集できる入力欄にフォールバックします（設計: [docs/ja/agent/design/10-custom-widgets.md](agent/design/10-custom-widgets.md)、実例: [examples/custom_widget.chanpuru](../../examples/custom_widget.chanpuru) と [recipes/widgets/xy-curve.js](../../recipes/widgets/xy-curve.js)） |
   | `IMAGE` / `MODEL` 等のソケット型、レコード、タプル | — | 宣言できません（CCP0315） |
3. **ノードの widget 入力へ渡されること**。descriptor には宣言パラメータ全件が
   `params` として載ります。未使用のパラメータはフォーム欄だけ出て、値を変えても
   グラフに反映されません（descriptor は使用箇所を持たないため `unused` バッジはありません）。
4. **コントロールの種別**:
   - 最初の使用箇所の widget が COMBO 列挙型なら **プルダウン（enum）**。
     選択肢はその widget の定義から来ます。通常の `str` 型パラメータを
     列挙 widget へ渡すと CCP0302 になるため、列挙へ渡すパラメータは
     **`DynamicEnum` 型で宣言**します（候補は実行時に解決され、recipe では enum になります）。
   - それ以外は宣言型で決まります: `str` → テキスト、`int` / `float` → 数値入力、
     `bool` → チェックボックス、`seed` → 数値入力。
     seed widget では **毎回ランダム / 固定 / 毎回 increment** を切り替えられます。
     初期モードはソースの `random` / `fixed(...)` / `increment(...)` に従い、
     ランダムは Run ごとに再抽選、increment は成功後に表示値を進めます。
5. **既定値**: パラメータ宣言の `= 値` がフォームの初期値になります。
   宣言に既定値が無いパラメータは、prompt.json ではその入力自体が
   省略されます（ComfyUI サーバ側の既定値が使われます）。
6. 既定値つきのパラメータは const context (`if` 条件 / `for` の反復・範囲 / 定数演算 /
   f-string / `.len`) に使えます。check・editor は宣言既定値で決定的に compile し、
   実行時は入力値で置換して再 compile するため構造も変わります。
   既定値の無いパラメータを const context で使うと CCP0314 になります。

具体例は [examples/txt2img.chanpuru](../../examples/txt2img.chanpuru)（prompt / steps / cfg / seed が
フォームになる）を参照してください。

## 言語の概要

- 宣言は `pub graph`（エントリ）と `fn`（ヘルパ、コンパイル時にインライン展開）の 2 種。
  `pub` は「他ファイル（モジュール）から再利用できる公開宣言」の意味も持ちます（§11）
- 呼び出しは名前空間 `n`（`use comfy.nodes as n;`）越しのノードクラスで、
  引数はすべてキーワード引数（位置引数は組込み関数だけ。誤接続の早期検出のため）
- 文は `;` で終わる（`let` 文・式文・`use`）。末尾式だけが `;` を取らない
- 型はソケットの公称型（`IMAGE`, `MODEL`, ...）、プリミティブ
  （`int` / `float` / `str` / `bool` / `seed` / `color`）、`DynamicEnum`、
  ユーザー宣言 enum 型、`list<T>`、レコード型（注釈専用）。
  数値パラメータの範囲は `@ui(range = ...)` で宣言する（issue #60）
- `for` / `if` はすべてコンパイル時展開される（上限 256 件、範囲式 `0..3` も使用可）
- 四則演算はコンパイル時定数同士で折り込まれる（`512 * 2` 等）。
  入力値依存の計算は基本 math ライブラリ（`use math` の
  `math.add(width, 768)` 等。実態は `ComfyMathExpression` ノード）で行う
- 出力表現は暗黙ルート（出力ノード呼び出しの収集）＋末尾式 return の併用

詳細は言語仕様 [docs/ja/reference/](reference/README.md)（文法・型・意味論）と
[チュートリアル](human/tutorial.md) を参照してください。`docs/ja/agent/design/` は設計の経緯資料です。

## 上級者向け: コマンドライン (`comfyc`) と LSP

> 通常は上記の Web UI エディタで使うのがおすすめです。この節は自動化・スクリプト・
> 他エディタ連携など上級者向けの内容で、通常利用では不要です。

### 型検査だけする

```powershell
cargo run -p comfyc-cli -- check examples/classical_upscale.chanpuru --schema docs/fixtures/object_info.json
```

終了コードは `0`（正常）/ `1`（型・構文エラー）/ `2`（入出力・スキーマ読み込み失敗）です。

### コンパイルする

```powershell
cargo run -p comfyc-cli -- compile examples/classical_upscale.chanpuru `
  --schema docs/fixtures/object_info.json `
  --workflow
```

出力:

| ファイル | 内容 |
|---|---|
| `*.prompt.json` | ComfyUI API 形式（`POST /prompt` に投げる本体） |
| `*.workflow.json` | GUI で開ける UI 形式（`--workflow` 時） |
| (descriptor) | 生成アプリ用: `GET /api/generate/recipes/<id>` が返す（ファイルは書かない。issue #40） |

compile 後の出力例（[examples/classical_upscale.prompt.json](../../examples/classical_upscale.prompt.json)）：

```json
{
  "classical_upscale/LoadImage#0": {
    "class_type": "LoadImage",
    "inputs": {
      "image": "cfl_test.png"
    },
    "_meta": {
      "title": "LoadImage"
    }
  },
  "classical_upscale/ImageScaleBy#0": {
    "class_type": "ImageScaleBy",
    "inputs": {
      "image": [
        "classical_upscale/LoadImage#0",
        0
      ],
      "scale_by": 2.0,
      "upscale_method": "nearest-exact"
    },
    "_meta": {
      "title": "ImageScaleBy"
    }
  },
  "classical_upscale/SaveImage#0": {
    "class_type": "SaveImage",
    "inputs": {
      "filename_prefix": "comfyc_upscaled",
      "images": [
        "classical_upscale/ImageScaleBy#0",
        0
      ]
    },
    "_meta": {
      "title": "SaveImage"
    }
  }
}
```

ノード id は `<graph名>/<Class>#<番号>` のパスベースで決定的に生成されます。
リンクは `[<id>, <出力スロット番号>]` の 2 要素配列です。

同じコンパイルで `--workflow` を付けると、GUI で開ける UI 形式の
[examples/classical_upscale.workflow.json](../../examples/classical_upscale.workflow.json)
も出力されます（ノード・リンク・`widgets_values` を含む完全なファイルです）。

### コンパイル前ソースを同梱する / 取り出す

`--workflow` 時は既定で、コンパイル元の `.chanpuru` 全文と
メタ情報（ファイル名・graph 名・スキーマ fingerprint・全文の sha256）を
実行に影響しない場所へ同梱します（`prompt.json` には入れません）。
workflow ではフロントエンド専用の `Note` ノード（GUI で目視できる）と
`extra.comfyc.source` です。
JSON へのコメント埋め込みは ComfyUI が素の `JSON.parse` で読み込むため使えません
（[03-json-format.md §3.2/§3.3](agent/design/03-json-format.md)）。
同梱を省く場合は `--no-embed-source` を付けます。

```powershell
# workflow.json から .chanpuru を復元する (issue #40 で recipe.json は廃止)
cargo run -p comfyc-cli -- extract examples/classical_upscale.workflow.json
```

出力先は `--out`、無ければ同梱メタのファイル名です（既存ファイルは `--force` 無しでは上書きしません）。
複数ファイルプロジェクトでは依存モジュールも元の相対配置で書き戻されます。

### 複数ファイルと共有ライブラリ

宣言をファイルに分けて再利用できます。`pub` を付けた宣言だけが
他ファイルから呼べ、モジュールとして取り込みます
（言語仕様 [docs/ja/reference/language.md](reference/language.md) §11）。

```chanpuru
// examples/multi_file/image_ops.chanpuru (ライブラリ)
use comfy.nodes as n;

pub fn scale_by(img: Image, factor: float) -> Image {
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = factor)
}
```

```chanpuru
// examples/multi_file/app.chanpuru (エントリ)
use comfy.nodes as n;
use image_ops as ops;

pub graph app(factor: float = 2.0) -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = ops.scale_by(img = img.image, factor = factor);
    n.SaveImage(images = up, filename_prefix = "scaled");
    up
}
```

```powershell
cargo run -p comfyc-cli -- compile examples/multi_file/app.chanpuru `
  --schema docs/fixtures/object_info.json --workflow
```

- モジュール探索順: 取り込み元と同じディレクトリ → エントリと同じディレクトリ →
  `--lib-path` / `$COMFYC_LIB_PATH`。見つからないモジュールは CCP0204、
  `pub` でない宣言へのアクセスは CCP0205 です
- 別ディレクトリの共有ライブラリを使う場合は `--lib-path` を付けます
  （例: [examples/multi_file/libpath_app.chanpuru](../../examples/multi_file/libpath_app.chanpuru)
  × [examples/shared_lib/](../../examples/shared_lib/)）
- ライブラリ同士の依存（推移読み込み）、ライブラリ内 `pub graph` の
  直接コンパイル（`--graph <name>`）にも対応します
- Web エディタはプロジェクトディレクトリを決めればモジュールを読めます
  （Editor の **Project** 入力、起動時 `--project-dir` / `$COMFYC_PROJECT_DIR`、
  ユーザー directory の `config.json`、または `POST /api/project`）。
  どれも無いときの基本プロジェクトとして、ユーザー directory 配下の
  `projects/` が使われます。LSP は開いたファイルの場所から自動解決します。
  モジュールが見つからない場合は CCP0204 で案内されます
  （`comfyc fmt` はファイル単位）

### サーバで実行する

```powershell
cargo run -p comfyc-cli -- run examples/classical_upscale.chanpuru `
  --server http://127.0.0.1:8188 `
  --schema docs/fixtures/object_info.json
```

コンパイル → 送信 → WebSocket 進捗表示（接続できない場合は履歴ポーリングへ
フォールバック）→ 出力画像のダウンロードまでを一括で行います。
完了待ちタイムアウトは既定 600 秒で、`--timeout` により変更できます。

### 整形する

```powershell
cargo run -p comfyc-cli -- fmt examples/classical_upscale.chanpuru
cargo run -p comfyc-cli -- fmt --check examples/classical_upscale.chanpuru  # 差分のみ検出
```

### 疑似 step 実行用の対応表を出す

```powershell
cargo run -p comfyc-cli -- compile examples/classical_upscale.chanpuru `
  --schema docs/fixtures/object_info.json `
  --debug-map
```

`<stem>.debug-map.json` が生成され、同時に step 一覧が標準出力にも表示されます。
トポロジカル順（実行順の近似）の各 step に、ノード id・クラス・ソースの変数名
（binding）・入力の出所（定数 / リンク元 step / param）・出力ノードかどうかが
並ぶ対応表です。「どのノードがどの順で何を受け取るか」を step 単位で追跡する
デバッグ（疑似 step 実行）に使えます。リンク入力は `<入口><-#<元step>.<スロット>`
の形で表示されます（例: `image<-#0.0` は step 0 の出力スロット 0）。

```text
debug-map: graph classical_upscale (3 steps)
#0 img = LoadImage [classical_upscale/LoadImage#0]  image="cfl_test.png"
#1 up = ImageScaleBy [classical_upscale/ImageScaleBy#0]  image<-#0.0, scale_by=2.0, upscale_method="nearest-exact"
#2 - = SaveImage [classical_upscale/SaveImage#0] (output)  filename_prefix="comfyc_upscaled", images<-#1.0
```

生成される JSON の実例は
[examples/classical_upscale.debug-map.json](../../examples/classical_upscale.debug-map.json)
です（詳細は [docs/ja/human/faq.md](human/faq.md) のデバッグ節）。

### LSP

`comfyc-lsp` バイナリが stdio 上で LSP を提供します。

```powershell
cargo run -p comfyc-lsp
```

対応機能: 診断公開（150ms デバウンス）、補完（ノード名・引数名・列挙値・変数名・
メンバ）、hover、signature help、定義ジャンプ、document symbols、formatting。
メンバ補完はレシーバの型から候補を出し、チェーンにも効きます。たとえば
`tint.` と打てば `to_str`、
`ckpt.`（CheckpointLoaderSimple の結果）と打てば `model` / `clip` / `vae` が
出て、`to_str(fmt = "` の後は形式名（`hex` / `0x` / `rgb` …）を選べます
（詳細は [docs/ja/reference/language.md](reference/language.md) §6.3）。

## リポジトリ構成

| クレート | 役割 |
|---|---|
| `comfyc-schema` | `/object_info` 正規化（型モデル、fingerprint、bool-enum 吸収、AUTOGROW/DYNAMICCOMBO） |
| `comfyc-syntax` | lexer / lossless CST（rowan）/ AST 低下 |
| `comfyc-typeck` | 型検査＋定数評価（診断コード CCP0xxx） |
| `comfyc-graph` | AST → GraphIR 低下（CSE、到達不能剪定、autogrow 展開） |
| `comfyc-emit` | prompt.json / workflow.json / descriptor 出力 |
| `comfyc-fmt` | AST プリンタによる整形 |
| `comfyc-cli` | `comfyc` バイナリ |
| `comfyc-lsp` | LSP サーバ |
| `comfyc-client` | ComfyUI API クライアント（submit / history / WS 進捗） |
| `comfyc-web` | Web UI（ComfyChanpuru エディタ＋実行 `/`、recipe 生成フォーム `/generate`） |
| `comfyc-project` | 複数ファイルプロジェクトの読み込みと合成（モジュール解決・`pub` 可視性・共有ライブラリ） |
| `comfyc-dirs` | 固定ユーザーディレクトリ＋アクセスポリシー（`--restrict-fs`、実験的な MXC レイヤー） |
| `comfyc-wasm` | GitHub Pages エディタ（`webapp/`）向け WebAssembly モジュール |
| `comfyc-licenses` | バイナリ配布用サードパーティライセンス収集（通知＋SBOM） |
| `recipes/` | generate 用 Recipe のサンプル（モデル・用途ごとに recipe 群＋説明＋生成例をまとめるディレクトリツリー） |

## 開発

```powershell
# 全テスト
cargo test --workspace
```

- ビルド出力先は Cargo 標準の `target/` です（`.cargo/config.toml` に固定指定はなし）。
- 変更は小さく区切ってコミットします（スキーマ / 型検査 / テスト / ドキュメント等）。

## ドキュメント

| ファイル | 内容 |
|---|---|
| [docs/ja/human/user-guide.md](human/user-guide.md) | 利用者向けガイド（セットアップから CLI / Web エディタ / Generate の使い方まで。実 ComfyUI での検証スクリーンショットつき） |
| [docs/ja/human/tutorial.md](human/tutorial.md) | チュートリアル（最初の `.chanpuru` グラフ、コンパイル、実行） |
| [docs/ja/human/deployment.md](human/deployment.md) | デプロイメント: 固定ディレクトリ、`--restrict-fs` / MXC アクセス制限、Docker/GHCR イメージ、GitHub Pages WASM エディタ |
| [docs/ja/agent/progress.md](agent/progress.md) | 現在の到達点・既知制限・次の作業順序 |
| [docs/ja/human/faq.md](human/faq.md) | よくある疑問（文字列・複数出力・ファイル読み込み・debug 等） |
| [docs/ja/agent/design/00-overview.md](agent/design/00-overview.md) | 概要とロードマップ要約 |
| [docs/ja/reference/](reference/README.md) | 言語仕様 v2.0（文法 EBNF・意味論。規範） |
| [docs/ja/agent/design/01-language.md](agent/design/01-language.md) | 言語設計の経緯（v1。現行仕様は [docs/ja/reference/](reference/README.md)） |
| [docs/ja/agent/design/02-architecture.md](agent/design/02-architecture.md) | アーキテクチャ・クレート構成 |
| [docs/ja/agent/design/03-json-format.md](agent/design/03-json-format.md) | JSON 出力仕様 |
| [docs/ja/agent/design/04-diagnostics.md](agent/design/04-diagnostics.md) | 診断コード一覧 |
| [docs/ja/agent/design/07-roadmap.md](agent/design/07-roadmap.md) | マイルストーン |
| [docs/ja/agent/research/](agent/research/) | 先行事例・API 実体の調査メモ |
| [docs/ja/human/licensing.md](human/licensing.md) | ライセンス整理・依存ライセンス自動収集・リリース（証明付き配布）の仕組み |
| [CHANGELOG.md](../../CHANGELOG.md) | バージョンごとの変更履歴と既知の制限 |
| [SECURITY.md](../../SECURITY.md) | 脆弱性の報告方法とデプロイ時のセキュリティ留意点 |

## 現在のステータスと制限

M0〜M5 の基盤は実装済みで、実 ComfyUI での実行検証も行っています。
一方で、次の制限があります（詳細は [docs/ja/agent/progress.md](agent/progress.md)）。

- `socketless` ウィジェット（CURVE 等）のオブジェクト既定値は省略され、サーバ既定が使われる（言語で表現すること自体も未対応）
- 言語にファイル読み込み（read file）は無い。読み込みは ComfyUI ノード側で行う（FAQ 参照）
- M2 完了条件（実行可能 workflow 20 本の移植と実行同値）は未達成
- AUTOGROW/DYNAMICCOMBO の検証は主に GLSLShader テンプレートが中心で、DYNAMICCOMBO/DYNAMICGROUP の例の実サーバでの実行検証はまだ残っている
- LSP の残作業: salsa によるインクリメンタルパース、コードアクション、実エディタでの確認。seed 制御（`control_after_generate`）も未完成
- エディタ/generate API にはトークン認証が無い（トークンが守るのは外部 REST API `/api/ext/v1/*` のみ）。Web UI は既定で loopback バインドし Host/Origin チェックを持つが、信頼できないネットワークへ露出させないこと。非 loopback 公開時は認証付きリバースプロキシを前段に置くこと。recipe の widget プラグインは同一オリジン JS として実行されるためコードとして扱うこと

## ライセンス

MIT License（[LICENSE](../../LICENSE) 参照）。

バイナリ配布時に同梱される依存クレートのライセンス全文集・SBOM の自動生成と
GitHub Actions によるリリース（チェックサム＋出所証明付き）の仕組みは
[docs/ja/human/licensing.md](human/licensing.md) を参照してください。

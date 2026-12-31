# ComfyChanpuru チュートリアル

ComfyChanpuru は、ComfyUI のノードグラフをテキストで書くための型付き言語です。
プログラムは「グラフを構築するビルダー」であり、コンパイル時に評価されて
`prompt.json` (ComfyUI API 形式) になります。画像生成時に走るのは生成された
グラフであり、言語コードそのものではありません。

仕様の全文は [文法](../reference/grammar.md) と [言語仕様](../reference/language.md) を参照してください。
このチュートリアルでは、実際に動く例を読みながら基本を押さえます。

## 0. 準備

```powershell
cargo build --workspace

# ComfyUI サーバからノードスキーマを取得する (初回のみ)
cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188
```

サーバが無い場合は、リポジトリ同梱のフィクスチャをそのまま使えます
(`--schema docs/fixtures/object_info.json`)。
型検査はスキーマに対して行われます。ノード名・入力名・型・数値範囲・
列挙候補はすべてスキーマから来ます。

## 1. 最初のグラフ

```chanpuru
use comfy.nodes as n;

// 古典的画像処理だけのグラフ (モデル不要・CPU実行用)。
pub graph classical_upscale() -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");
    up
}
```

読み方のポイント:

- `use comfy.nodes as n;` で標準ノードの名前空間を `n` として束縛します (文末の `;` が必須です)。
- `pub graph name(...) -> Image { ... }` がエントリポイントです。
- `let img = ...;` が束縛です。文は `;` で終わります。
- `n.LoadImage(...)` の引数はすべて名前付きです (`image = ...`)。位置引数は組込み関数以外で禁止です。
- `img.image` はレコードのフィールドアクセスです。`LoadImage` は `IMAGE` と `MASK` の
  2 つの出力を返し、フィールド名は出力名を小文字化したものになります。
- `n.SaveImage(...)` のような **出力ノード** の呼び出しがグラフの根になります。
- ブロック末尾の式 (`up`、`;` 無し) が戻り値で、`-> Image` と型検査されます。

型検査だけ行う:

```powershell
cargo run -p comfyc-cli -- check examples/classical_upscale.chanpuru --schema docs/fixtures/object_info.json
```

コンパイルして実行可能にする:

```powershell
cargo run -p comfyc-cli -- compile examples/classical_upscale.chanpuru `
  --schema docs/fixtures/object_info.json --workflow
cargo run -p comfyc-cli -- run examples/classical_upscale.chanpuru --server http://127.0.0.1:8188
```

## 2. パラメータを穴にする

`graph` の引数は「後から差し替えられる穴」です。既定値を持つ引数は
descriptor の `params` として公開され、生成アプリがフォームを自動生成します
(実行のたびに値を置換して `.chanpuru` を再 compile します)。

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
    // ...
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = steps,
        cfg = cfg,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    // ...
}
```

- 宣言できる型はプリミティブ・`seed`・`color`・`DynamicEnum`・`list<T>`・ユーザー宣言 enum 型です。
  ソケット型 (`IMAGE` 等) は宣言できません (CCP0315)。画像を入口にする場合は
  ファイル名を受けて `LoadImage` で読みます (§8)。
- `seed` 型の値は `random` / `fixed(42)` / `increment(0)` です。
- パラメータ参照は実行時値であり、定数ではありません。そのため `for` の反復対象や
  `if` の条件には使えません (§5)。

完全な例は [examples/txt2img.chanpuru](../../../examples/txt2img.chanpuru) です。

## 3. 束縛と再束縛

変数は `let` で束縛します。ブロックは字句スコープであり、内側の `let` は
外側の同名を一時的に隠す (シャドーイングする) だけで、外側の束縛を更新したり
外に漏れたりはしません。右辺は新しい束縛が入る前に評価されるため、
同じ名前の旧い値を参照できます。

```chanpuru
let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
// 同じブロックでの再束縛 (KSampler の入力に旧い latent を渡す定番の形)
let latent = n.KSampler(model = ckpt.model, latent_image = latent, seed = seed, steps = 20, cfg = 8.0, sampler_name = "euler", scheduler = "normal", denoise = 1.0);
```

- 型注釈は任意です: `let steps: int = 20;`。注釈があると代入可能性が検査されます。
- 代入文 `名前 = 式;` が書けるのは `let mut` で宣言した束縛だけです
  (`let mut last = img.image;` の後に `last = ...;`)。通常の `let` や
  パラメータへの代入は CCP0107 です。反復をまたぐ累積はこの代入で書きます (§5)。
- 文末の `;` が無い場合は CCP0108 です。`comfyc fmt` は欠落した `let` と `;` を補って整形できます。
- ファイルの複数の宣言で共有する不変値は `const` で宣言します (可変の
  グローバル変数はありません): `const CKPT = "v1-5-pruned-emaonly.safetensors";`。
  初期化式はコンパイル時定数だけです。ローカルの `let` やパラメータが
  同名ならそちらが優先されます (仕様 §4)。

## 4. ヘルパー関数 `fn`

```chanpuru
pub fn scale_by(img: Image, factor: float) -> Image {
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = factor)
}
```

`fn` は再利用可能なヘルパで、コンパイル時にインライン展開されます。
末尾式が戻り値になります。再帰呼び出し (直接・相互) は CCP0208 です。

引数は名前付きで渡します: `scale_by(img = last, factor = factor)`。
ユーザー関数の呼び出しでも位置引数は CCP0106 です。

## 5. コンパイル時 `for` / `if`

`for` と `if` はコンパイル時に展開されます。グラフには展開後のノードだけが現れます。

```chanpuru
for factor in [1.5, 2.0] {
    let scaled = scale_by(img = img.image, factor = factor);
    n.SaveImage(images = scaled, filename_prefix = f"scaled_{factor}");
}
```
(上の例は各反復が独立です。前の反復の結果を引き継ぐ場合は下記の `let mut` を使います。)

- 反復対象はコンパイル時に確定するリストだけです (`0..3`、`0..=2` の範囲式も使えます)。
- 展開上限は既定 256 件です (`for` 文に `@limit(unroll = 128)` を付けると引き下げられます。
  上限は 256 に丸められます)。
- `for` 本体は反復ごとのスコープです。本体で束縛した名前は次の反復にも
  ループの後にも見えません。前回の結果を畳み込む累積は、`let mut` の変数への
  代入で書きます:

  ```chanpuru
  let mut last = img.image;
  for factor in [1.5, 2.0] {
      last = scale_by(img = last, factor = factor);
      n.SaveImage(images = last, filename_prefix = f"scaled_{factor}");
  }
  ```
- `if` の条件もコンパイル時定数だけです。枝も字句スコープであり、
  枝で束縛した名前は枝の外では見えません。条件に応じた値を外へ出す場合は
  `if` 式を使います (`else` 必須。末尾式が値になります):

  ```chanpuru
  let latent = if hires {
      n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 1.5)
  } else {
      latent
  };
  ```

- 例外として、既定値つき `bool` パラメータの条件（`if flag`、`if a && !b` のような
  複合式も可）は recipe のトグルとして許可され、ON/OFF でグラフ自体が切り替わる
  バリアントが生成されます（[言語仕様 §5.2](../reference/language.md#52-定数必須の文脈)）。

## 6. 定数式と実行時計算

コンパイル時定数同士の四則演算はそのまま書け、折り込まれます。

```chanpuru
let base = 256;
let latent = n.EmptyLatentImage(
    width = base * 2 + 512 / 2,
    height = (512 + 256) * 2 - 512,
    batch_size = 1,
);
```

実行時値 (パラメータやノード出力) を含む数値演算も書けます。その場合、
`ComfyMathExpression` ノードへ低下されます。

```chanpuru
use math;

let wide = width * 2 + 768;          // 演算子でも
let wide2 = math.mul(width, 2);      // ライブラリ関数でも (位置引数可)
let wf = width.to_float();           // 変換メソッド (int->float)
let iw = wf.to_int();                // float->int (0 方向 trunc)
let text = prompt + ", detailed";    // 実行時文字列結合 (StringConcatenate)
let n = [256, 512, 1024].len;       // 定数リストの長さ (3)
let seed_hex = 0x1F;                 // 16 進リテラルも書けます
```

比較・論理・文字列結合は定数専用です。実行時値を定数文脈に置くと CCP0314 になります。

## 7. 文字列

```chanpuru
let a = "line1\nline2";                       // 通常文字列 (エスケープ可、実改行不可)
let b = r#"contains "quotes" and \n literally"#;  // raw 文字列 (複数行可)
let c = f"scaled_{factor}";                   // f-string (補間は定数のみ)
let d = "a cat" + ", sitting";                // 定数同士の結合
```

ファイル読み込み (include_str 的なもの) は言語にありません。テキストはリテラルで埋め込むか、
`str` 型パラメータで渡します。画像などの読み込みは `LoadImage` 等のノードで行います。

## 8. 型と入力の受け方

画像ファイル名をパラメータで受ける`img2img` の例:

```chanpuru
pub graph img2img(
    prompt: str,
    image: DynamicEnum = "example.png",
    denoise: float = 0.6,
    seed: seed = random,
) -> Image {
    let img = n.LoadImage(image = image);
    // ...
}
```

`LoadImage.image` は列挙 (combo) 入力です。通常の `str` パラメータを渡すと CCP0302 になります。
候補が実行時に決まる列挙接続には `DynamicEnum` 型を使います。

型の基本規則:

- ソケット型 (`IMAGE`、`MODEL`、`CLIP` ...) は公称型で、暗黙変換はありません。
  型が合わない接続は保存時に CCP0302 として検出されます。
- 数値パラメータの受け付け範囲は `@ui` ヒントに書きます: `@ui(slider, range = 64..=2048)`。(旧絞り込み型 `int<64..=2048>` は廃止)
- `Unchecked<T>` は値検査 (範囲・列挙) を放棄する明示的なエスケープハッチです。

## 9. UI ヒントと色

コントロールの種別は宣言型だけで決まります (推定はありません)。
例外だけを `@ui(...)` ヒントで上書きします。ヒントは型ではなく提示情報であり、
値は宣言型のまま使います (`.get()` のようなラッパーはありません)。

```chanpuru
pub graph g(
    tint: color = "#ffffff",                              // 色ピッカー
    @ui(checkbox) add_noise: bool = true,                 // checkbox (明示)
    @ui(slider, range = 0.0..=1.0) level: float = 0.5,     // slider (範囲必須)
    @ui(file, media = "image") src: DynamicEnum = "photo.png",
    pal: list<color> = ["#ff0000", "#00ff00"],            // 色見本
) -> Image {
    let overlay = n.TextOverlay(
        color = tint.to_str(fmt = "0x"),
        outline = add_noise,
        // ... 他の入力
    );
    // ...
}
```

- `color` はプリミティブ型です。値は色文字列リテラルで書き、文字列への変換は
  `.to_str(fmt = ...)` だけです (暗黙変換なし)。`fmt` は `hex` / `0x` / `rgb` /
  `hsv` 等から使用箇所ごとに決めます。
- 整数として出したい場合は `.to_int(fmt = "rgb24" | "rgba32" | "argb32")` を使います
  (戻り値は `int`。24bit の `0xRRGGBB` や 32bit の `0xRRGGBBAA` へ変換されます)。
- 生成ページの色欄は、Oklch の面＋色相バーと RGB / HSL / Oklch / CMYK の
  グラデーション付きスライダー＋数値入力、Alpha、hex 入力を持つピッカーです。
  値は hex で保持され、出力形式への変換はグラフ側の指定どおりに行われます。
  また `bool` パラメータは `@ui(toggle)` でスイッチ表示にもできます。
- `@ui` と型が合わない組み合わせや、色でない既定値、媒体と拡張子の不一致は CCP0317 です。
- 複数行テキストは `@ui(textarea)`、選択肢をボタン状に並べる場合は
  `@ui(radio)` (セグメント表示)、文字列の集合は `@ui(tags)` (チップ入力) で宣言できます。
- 固定種別に無い描画が要る場合は `@ui(custom, plugin = "<id>", ...)` で
  ユーザー定義ウィジェットを指定できます。実体は generate ページで読み込まれる
  JS plugin (`widgets/<id>.js`) で、値は宣言型のままなので prompt の形は変わりません。
  plugin は利用者が plugin directory へ入れたものだけが実行され、recipe への埋め込みはしません。
  plugin が無い環境では、値を直接編集できる入力欄が残ります。
  設計と API は [10-custom-widgets.md](../agent/design/10-custom-widgets.md)、実例は
  [examples/custom_widget.chanpuru](../../../examples/custom_widget.chanpuru) と
  [recipes/widgets/xy-curve.js](../../../recipes/widgets/xy-curve.js) です。

完全な例は [examples/recipe_widgets.chanpuru](../../../examples/recipe_widgets.chanpuru) です。

## 10. 整形・LSP・デバッグ

```powershell
cargo run -p comfyc-cli -- fmt examples/txt2img.chanpuru
cargo run -p comfyc-cli -- compile examples/txt2img.chanpuru --schema docs/fixtures/object_info.json --debug-map
```

- `comfyc fmt` は決定的に整形します (文末の `;`、引数の折り返し、コメント保持)。
- LSP (`comfyc-lsp`) は診断・補完・hover・signature help・定義ジャンプを提供します。
  `.` の後ではレシーバの型から候補が出ます (`ckpt.` → `model` / `clip` / `vae`、
  `tint.` → `to_str`)。
- `--debug-map` はコンパイル後のノードとソースの対応表を出します。

エラーが出たらコードを確認してください。一覧は
[言語仕様 §9](../reference/language.md#9-診断コード) にあります。よくあるもの:

| コード | 意味 |
|---|---|
| CCP0108 | 文末の `;` が無い |
| CCP0107 | `let` 無しの束縛 |
| CCP0106 | 位置引数 (組込み関数以外) |
| CCP0302 | 型の不一致 |
| CCP0306 | 列挙値の候補に無い |
| CCP0307 | 数値が範囲外 |
| CCP0314 | 定数でなければならない式に実行時値を置いた |
| CCP0317 | `@ui` ヒントと型・既定値の不一致 |
| CCP0401 | 出力ノードが無い graph |

## 11. 複数ファイルと共有ライブラリ

宣言をファイルに分けて再利用できます。`pub` を付けた宣言だけが
他のファイルから呼べます (仕様 §11)。

```chanpuru
// image_ops.chanpuru (ライブラリ)
use comfy.nodes as n;

fn scale_nearest(img: Image, factor: float) -> Image {   // private (このファイルだけ)
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = factor)
}

pub fn scale_by(img: Image, factor: float) -> Image {     // 公開 API
    scale_nearest(img = img, factor = factor)
}
```

```chanpuru
// app.chanpuru (エントリ)
use comfy.nodes as n;
use image_ops as ops;        // 兄弟ファイル image_ops.chanpuru を取り込む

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

- 呼び出しは修飾形のみです (`ops.scale_by(...)`、引数は名前付き)。
  `pub` でない宣言を他ファイルから呼ぶと CCP0205、モジュールが見つからないと CCP0204 です。
- ライブラリ同士の依存 (推移) も同じ `use` で書けます。
  [examples/multi_file/](../../../examples/multi_file/) の
  `app` → `pipeline` → `image_ops` がその例です。
- 別ディレクトリに置いた共有ライブラリは `--lib-path <dir>` (または環境変数
  `$COMFYC_LIB_PATH`) で探索パスへ加えます:
  [examples/multi_file/libpath_app.chanpuru](../../../examples/multi_file/libpath_app.chanpuru) と
  [examples/shared_lib/](../../../examples/shared_lib/) を参照してください。
- ライブラリ内の `pub graph` は、エントリからヘルパとして呼ぶことも、
  そのファイルを `--graph <name>` で直接コンパイルすることもできます。
- `--workflow` には依存モジュールも同梱され、
  `comfyc extract` でファイルツリーごと復元できます。
- Web エディタでもプロジェクトディレクトリを決めればモジュールを読めます
  (Editor の **Project** 入力にサーバ上のディレクトリパスを書くか、起動時に
  `--project-dir <dir>` を渡します)。LSP は開いたファイルの場所から自動で解決します。
  どちらも未指定の場合は CCP0204 で案内されます。

次は [examples/](../../../examples/) の他の例 (`recipe_params`、`recipe_images`) を読むと、
パラメータ公開と画像リストの扱いが分かります。言語の詳細は
[文法](../reference/grammar.md) と [言語仕様](../reference/language.md) が規範です。

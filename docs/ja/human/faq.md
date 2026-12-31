# ComfyChanpuru FAQ — 想定疑問とその答え

> 言語仕様は [`reference/language.md`](../reference/language.md)（文法は [`reference/grammar.md`](../reference/grammar.md)）、
> 現在の到達点は [`agent/progress.md`](../agent/progress.md) を参照。

## 文字列について（一番よく使う型のはず）

### Q. 文字列リテラルはどう書きますか？

通常の文字列です。エスケープは次の通りです。

```chanpuru
"a cat"                    // 通常の文字列
"line1\nline2"             // \n で改行 (実改行は文字列の中に入れられません)
"a \"quoted\" word"        // ダブルクォートをエスケープ
"C:\\path\\file.png"        // バックスラッシュは \\
"smiling \u{1F600}"        // Unicode 文字は \u{...}
```

通常の文字列の中に**実改行を入れることはできません**（CCP0103: unterminated string literal）。
改行は `\n` で書くか、raw string を使います。

### Q. 複数行を取れる raw string はありますか？

あります。Rust 形式の raw string です。

```chanpuru
r"plain \n literal"          // エスケープなし (\n は2文字のまま)
r#"contains "quotes" here"#  // 引用符を含めたいときは # を挟む
r##"also "# inside"##        // "# を含むときは数を増やす
```

- 実改行を含められます（プロンプトやシェーダーコードの埋め込みに最適です）
- バックスラッシュもエスケープされません。そのままの文字列になります
- 終端は `"` の後に開きと同じ数の `#` が続くものです。
  本文中にその並びが現れないよう、必要に応じて `#` を増やしてください

```chanpuru
let text = r#"first line
second line with "quotes""#;
```

### Q. 文字列を埋め込む（f-string）はありますか？

`f"..."` 形式があります。

```chanpuru
for scale in [1.5, 2.0] {
    n.SaveImage(images = image, filename_prefix = f"x{scale}");
}
```

ただし補間できるのは**コンパイル時定数**（リテラル、`for` 変数など）だけです。
`param`（後から recipe で差し替えられる値）は埋め込めません（CCP0314）。
パラメータ化したい文字列は、f-string で組み立てずに引数そのものを
`param` にしてください（例: `text = prompt`）。

また f-string も通常の文字列と同じく実改行は入れられません
（CCP0103 になります）。複数行＋補間が必要な場合は、定数文字列同士を
`+` で繋ぐ形にしてください（例: `f"a{x}" + "\n" + "b"`）。
raw string には補間機能がありません。

### Q. 文字列を結合したいです

定数同士の `+` は使えます。

```chanpuru
"a cat" + ", sitting"
```

定数同士ならコンパイル時に折り込まれます。`param` を含む実行時同士の
結合も書け、その場合は `StringConcatenate` ノードへ低下します
（スキーマに無い場合は CCP0503）。

```chanpuru
let text = prompt + " quality";   // 実行時結合 (StringConcatenate)
```

f-string 補間は定数専用のままです（補間に `param` を書くと CCP0314）。
実行時文字列を作る場合は `+` 結合を使ってください。

### Q. 四則演算はできますか？

コンパイル時定数同士なら `+` `-` `*` `/` `%` と単項 `-` がそのまま使えます
（型検査時に定数へ折り込まれ、折り込み後の値で widget のレンジ検査も効きます）。

```chanpuru
let base = 256;
let latent = n.EmptyLatentImage(
    width = base * 2 + 512 / 2,              // 768
    height = (512 + 256) * 2 - 512,          // 1024
    batch_size = 1,
);
let steps = 10 * 2;                           // 20
```

- `int` 同士の `/` は 0 方向への trunc 除算（`7 / 2 == 3`、`-7 / 2 == -3`）、
  `%` は除数の符号に合わせた剰余です（`-7 % 2 == 1`。Python の `%` と同じ）。
  片側でも `float` があれば `float` になります。
- 被演算子にできるのは、リテラル、`let` で縛った定数、`for` 変数、
  既定値式、定数引数で呼んだ `fn` の戻り値です。
  範囲式の辺も定数式でよく、`0..2 * 2` は `0..(2 * 2)` と解釈されます
  （`..` は二項演算より弱く結合します）。
- 浮動小数リテラルに指数表記（`1e-3`、`1.5e2`）も使えます。
- 0 除算・オーバーフロー・非有限になる浮動小数演算は CCP0316 になります。

グラフ引数（`param`）やノード出力のような**実行時値**も、数値四則演算の
被演算子にできます。実行時オペランドを含む演算は自動で
`ComfyMathExpression` ノードへ低下されます（`int` 系同士なら `int` 型の
結果としてそのままウィジェットに繋げられます）。

```chanpuru
let wide = width * 2 + 768;
```

ただしコンパイル時定数が必須の文脈では実行時演算は使えません（CCP0314）:
`for` の反復回数（範囲式の辺）・`if` 条件・f-string 補間などです。
比較・論理演算・文字列結合も定数専用のままです。

### Q. bool で機能を ON/OFF 切り替えたい（`if` 分岐を generate のトグルにしたい）

既定値つき `bool` param を `if` 条件に書くと、その param は recipe の
「グラフを切り替えるトグル」になります。コンパイル結果は常に宣言既定値の
グラフで決定的に1つ生成され、recipe にはもう一方の分岐のグラフも
バリアントとして同梱されます。生成アプリではトグルスイッチとして表示され、
ON/OFF で値の差し替えではなくグラフ自体が切り替わります（再コンパイル不要）。

```chanpuru
pub graph g(hires: bool = true) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = if hires {
        n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 1.5)
    } else {
        latent
    };
    // ...
}
```

- 書ける条件は param・`!`・`&&` / `||` / `==` / `!=` の組み合わせと、
  param そのものの `let` エイリアスのみです（複合式の束縛や関数呼び出しは不可）。
- 既定値の無い bool param を条件に書くと CCP0314 です（既定値を付けてください）。
- トグルは最大4つまで（全組み合わせを recipe に同梱するため）。
- 枝は字句スコープであり、枝の中で作った変数は枝の外に漏れず、外側の束縛も
  更新しません。条件に応じた値を外へ出す場合は上のように `if` 式で書きます
  （`else` 必須で、枝の末尾式が値になります）。

詳細は [`reference/language.md`](../reference/language.md) §5.2 と
[`agent/design/03-json-format.md`](../agent/design/03-json-format.md) §4 を参照してください。

明示的に切りたい場合は基本 math ライブラリ
（`use math;`）の `add` / `sub` / `mul` / `div` / `mod`
（引数は `a` と `b`。二項演算なので位置引数でも書けます）と単項の `neg`、
`abs`、`min` / `max`、`clamp`、`sqrt`、`floor` / `ceil` / `round`、`pow`、
三角関数・対数、そして int 専用の `gcd` / `lcm`（定数専用）も
使えます。定数オペランドだけの呼び出しは折り込まれます。
文字列の実行時操作は `use string;` の `trim` / `replace` / `contains` /
`format` / `join` 等が使えます（詳細は仕様 §5.3）。

```chanpuru
use comfy.nodes as n;
use math;

pub graph g(width: int = 512) -> Image {
    let wide = math.mul(width, 2);
    let latent = n.EmptyLatentImage(width = wide, height = 512, batch_size = 1);
    // ...
}
```

生の `n.ComfyMathExpression(expression = "a * 2", values = [width])` を
直接書くこともできます（現在はライブラリ経由が推奨です）。
`div` の `int` 結果は trunc 除算、`%` は除数の符号に合わせた剰余で、
定数折り込みと実行時ノードで意味は一致します。
math ライブラリの ComfyUI 依存についての考え方は
[`agent/design/06-stdlib.md`](../agent/design/06-stdlib.md) §6 を参照してください。

### Q. ファイルを読み込めますか？（read file / include_str 的なもの）

言語組み込みのファイル読み込みはありません。
`.chanpuru` の意味論はコンパイル時完結で、ファイルシステムへの副作用を持ちません
（再現性とサンドボックスのためです）。

代わりに、読み込みは ComfyUI ノード側で行います。

| 読み込みたいもの | 使うノード |
|---|---|
| 画像 | `LoadImage`（ComfyUI の `input` フォルダにあるファイルを名前で指定） |
| マスク | `LoadImageMask` |
| 音声 | `LoadAudio` |
| 動画 | `LoadVideo` |
| latent | `LoadLatent` |

テキストファイル専用の読み込みノードはコアにありません。
プロンプト等のテキストは次のいずれかで渡します。

1. リテラル／raw string として `.chanpuru` に埋め込む
   （LLM やスクリプトが生成する場合は、ファイル内容をそのまま埋め込むのが現実解です。
   埋め込みを行う専用の CLI ヘルパは現状ありません）
2. `str` 型のグラフ引数（param）として宣言し、生成アプリ／recipe 経由で渡す

## 複数出力を持つノードはどう表現しますか？

### Q. 複数出力を bind するにはどう書きますか？

出力が **1 つ**のノードは、そのまま変数に bind できます。

```chanpuru
let up = n.ImageScaleBy(image = img.image, ...);   // IMAGE を直接受け取る
```

出力が **複数**のノードはレコード（record）として返ります。
フィールドアクセスで各出力を取り出します。フィールド名は
スキーマの `output_name` を小文字化したものです。

```chanpuru
let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
// CheckpointLoaderSimple の出力: MODEL, CLIP, VAE → フィールドは model / clip / vae
let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
```

`LoadImage`（出力 IMAGE, MASK）も同じで、`img.image` / `img.mask` です。

ポイント:

- **分解代入（destructuring）はありません。**
  `let (model, clip, vae) = ckpt` のような書き方はできません。
  必要なフィールドを都度 `ckpt.model` のように参照してください。
  ノード自体は 1 回しか生成されません（フィールド参照は同じノードへのリンクになります）。
- **添字アクセスは list / tuple の定数位置のみです。** `widths[1]` や
  タプルの `t[0]` はコンパイル時定数の添字で書けます（実行時値での添字は
  CCP0314 です）。レコード出力には `ckpt[0]` ではなくフィールド名
  （`ckpt.model`）を使うのが基本ですが、位置アクセス `ckpt.0` も
  宣言順フィールドの別名として使えます。
- フィールド名はスキーマの `output_name` を小文字化したものが基本ですが、
  参照側は大小文字を区別しません（`ckpt.Model` でも解決されます）。
- 出力が **0 個**のノード（`SaveImage` 等）は値を持ちません（Unit）。
  変数に bind せず、式文として呼び出します。

```chanpuru
n.SaveImage(images = image, filename_prefix = "out");
```

### Q. 引数の順序は関係ありますか？

引数の順序は無意味です。ノード呼び出しとユーザー関数はすべてキーワード引数で書きます
（位置引数は禁止で、CCP0106 になります。誤接続を防ぐためです。
ただし組込み関数だけは位置引数で書けます: math ライブラリ関数
（`math.add(width, 768)` 等）と組み込みの `fixed(42)` / `increment(0)`）。

```chanpuru
// どちらも同じ意味
n.KSampler(model = m, seed = 42, steps = 20);
n.KSampler(seed = 42, model = m, steps = 20);
```

### Q. `.` の後に何が書けるか分かりません。補完でヒントは出ますか？

出ます。Web エディタ／LSP で変数や呼び出しの後に `.` を打つ（または
Ctrl+Space）と、レシーバの型に応じたメンバーが候補に出ます。
メソッドを選ぶと `(` が続きます。

- `ckpt.`（`CheckpointLoaderSimple` の結果）→ `model` / `clip` / `vae`
  （出力フィールド。ノード呼び出し直後の `n.CheckpointLoaderSimple(...).` でも同じ）
- `tint.`（`color` 型パラメータ）→ `to_str` / `to_int`
- レコード型のパラメータ／`fn` 戻り値 → そのフィールド名

`.to_str(` の後は引数名 `fmt`、`.to_str(fmt = "` の後は形式名
（`hex` / `hex_alpha` / `0x` / `0x_alpha` / `rgb` / `rgba` / `hsv` / `hsva`）が
候補に出ます。`.to_int(` の後は整数形式（`rgb24` / `rgba32` / `argb32`）が候補に出ます。
`.to_str` / `.to_int` / `fmt` / 形式値にホバーしても説明が出て、
LSP では `(` の後に signature help も表示されます（仕様は
[`reference/language.md`](../reference/language.md) §6.3）。

なお単一出力ノードの値（`IMAGE` 等のソケット値そのもの）や `int` 等の
プリミティブにはメンバーが無いため、候補は出ず、書けば CCP0313 になります。

## graph / fn / 出力について

### Q. `graph` と `fn` の違いは何ですか？

- `pub graph` はエントリポイントです。グラフ引数（param）を宣言でき、
  出力ノードの呼び出しがグラフの根になります。
- `fn` は再利用可能なヘルパで、コンパイル時にインライン展開されます。
  グラフには現れません。末尾式が戻り値になります。

### Q. 末尾式（return）と出力ノードの関係は？

```chanpuru
pub graph classical_upscale() -> Image {
    let up = n.ImageScaleBy(...);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");  // ← グラフの根
    up                                                           // ← 戻り値 (宣言型がある場合)
}
```

- 出力ノード（`SaveImage` 等、スキーマで `output_node` のもの）の呼び出しが
  自動でグラフの根になります。
- ブロック末尾の式は戻り値です。宣言に `-> Image` のような戻り値型がある場合は
  型検査されます（CCP0310）。
- **出力ノードが 1 つも無い `graph` はコンパイルエラーになります（CCP0401）。**
  末尾式だけでは不十分です。これは ComfyUI 側でも「出力なしの prompt は
  拒否される」ことに対応します。

### Q. 引数（param）には何が宣言できますか？

`graph` の引数はアプリ側で差し替えられる「穴」です。

```chanpuru
pub graph txt2img(
    prompt: str,
    negative: str = "",
    @ui(slider, range = 64..=2048) width: int = 512,
    seed: seed = random,
) -> Image { ... }
```

- 宣言できるのはプリミティブ／列挙／`seed` 型などです。
  ソケット型・レコード・タプルは宣言できません（CCP0315）。
  画像のようなソケット値を入口にしたい場合は、
  `fn` の引数にするか `LoadImage` のようなノードで読み込んでください。
- 既定値のある引数は descriptor に param として公開され、
  生成アプリがフォームを自動生成します。実行のたびに値を差し替えて
  `.chanpuru` を再 compile します（issue #40 で recipe.json は廃止）。
- `seed` 型は `random` / `fixed(42)` / `increment(0)` を指定できます。
- 宣言できる型と `/generate` のフォーム対応の一覧は README の
  「generate ページで入力フォームになる条件」の表を参照してください。

### Q. 画像を graph の引数として受け取れますか？

`IMAGE` 型のまま引数にすることはできません（CCP0315）。代わりにファイル名を
文字列で受けて `LoadImage` で読む形になります。`LoadImage.image` は COMBO 型のため、
通常の `str` 引数を渡すと CCP0302 になります。**`DynamicEnum` で宣言**してください
（[examples/img2img.chanpuru)](../../../examples/img2img.chanpuru) が具体例です）:

```chanpuru
pub graph img2img(image: DynamicEnum = "example.png", ...) -> Image {
    let img = n.LoadImage(image = image);
    ...
}
```

recipe では enum パラメータになり、`/generate` ではプルダウンで選べます。
選択肢は表示時に ComfyUI サーバの入力フォルダから取得し直すので、
コンパイル後にサーバへ入れた画像も選べます。文字列の入力欄でファイルパスを
直接書きたい場合は、widget が STRING 型のノードへ `str` 引数を渡す形になります。

### Q. 宣言を複数ファイルに分けて再利用できますか？（共有ライブラリ）

はい。`pub fn` / `pub graph` が他ファイルから再利用できる公開宣言です
（仕様 §11、具体例は [examples/multi_file/](../../../examples/multi_file/)）。

```chanpuru
// image_ops.chanpuru
pub fn scale_by(img: Image, factor: float) -> Image { ... }

// app.chanpuru
use image_ops as ops;
let up = ops.scale_by(img = img, factor = 2.0);
```

- 取り込みは `use` のパスで書きます。兄弟ファイルが既定で見つかり、
  別ディレクトリの共有ライブラリは `--lib-path <dir>`
  （または `$COMFYC_LIB_PATH`）で探索パスへ加えます
  （[examples/shared_lib/](../../../examples/shared_lib/) が配布ライブラリの例）。
- `pub` の無い宣言は自分のファイルからしか呼べません（CCP0205）。
  モジュールが見つからない場合は CCP0204 です。
- Web エディタではプロジェクトディレクトリを決めると読めます（Editor の
  **Project** 入力、起動時 `--project-dir` / `$COMFYC_PROJECT_DIR`、または
  `POST /api/project`）。LSP は開いたファイルの実パスから解決します。
  どちらも未指定なら CCP0204 で案内されます。CLI の
  `comfyc check|compile|run --lib-path ...` も従来どおり使えます。
  `comfyc fmt` はファイル単位です。

### Q. ライブラリを配るにはどうしますか？

`.chanpuru` ファイル群をそのまま渡し、利用側で `--lib-path` を指定してもらうか、
プロジェクト内へコピーして相対モジュールとして取り込んでもらう形です
（ビルド成果物はありません）。依存ライブラリがある場合は推移で読み込まれるため、
依存先も一緒に配る（または探索パスへ入れてもらう）必要があります。
他ライブラリの `pub fn` を自分の公開 API として再公開する構文（re-export）は無く、
ラッパーの `pub fn` を書きます（[examples/multi_file/pipeline.chanpuru](../../../examples/multi_file/pipeline.chanpuru)）。

## 動的入力（AUTOGROW / DYNAMICCOMBO / socketless）

### Q. `GLSLShader` の `images` / `floats` はどう書きますか？

これらは `COMFY_AUTOGROW_V3` 型の動的入力で、言語では `list<要素型>` として書きます。

```chanpuru
let image = n.GLSLShader(
    fragment_shader = r#"..."#,
    size_mode = "from_input",
    images = [img.image],
    floats = [strength],
);
```

lowering で `images.image0`, `floats.u_float0` のような展開名に変換されます。
`min` が 0 の autogrow（`floats` 等）は省略できます。

### Q. `size_mode = "custom"` の width/height は書けますか？

はい。ドット付き引数名で書けます（サーバへの出力キーも同じドット名です）。

```chanpuru
let out = n.GLSLShader(
    size_mode = "custom",
    size_mode.width = 640,
    size_mode.height = 480,
    images = [img.image],
);
```

既定値を持つサブ入力は省略しても大丈夫で、emit 時に既定値で補完されます。
既定値のない必須サブ入力（ソケットなど）が欠けると CCP0508 になりますが、
意図的に欠かしたまま compile したい場合は `@allow(CCP0508)` を文の上に付けます
（サーバで弾かれる可能性があることは自己責任になります）。

### Q. `LoadLoraModel` の `loras` のような行リストはどう書きますか？

`COMFY_DYNAMICGROUP_V3` の入力は、行インデックス付きドット名で書けます
（サーバ側のキー形式も同じです）。

```chanpuru
let m = n.LoadLoraModel(
    model = ckpt.model,
    loras.0.lora_name = "style.safetensors",
    loras.0.strength = 0.8,
    loras.1.lora_name = "detail.safetensors",
);
```

`strength` のように既定値のあるフィールドは省略でき、emit 時に補完されます。
既定値のない必須フィールドが欠けたり行数が範囲外だと CCP0511 になります。

### Q. `CurveEditor` の curve のようなオブジェクト入力は？

`socketless` ウィジェット（CURVE / COLOR 等）は JS エディタ専用入力で、
言語にはオブジェクトリテラルがありません。
表現できない既定値は省略され、サーバ側の既定値が使われます。
`ColorToRGBInt.color` のような文字列で表せるものは通常通り書けます
（`color = "#45edf5"`）。
generate のフォームにカーブエディタを置くこと自体は、宣言型の値
（例: `list<float>` の平たい点列）を編集するユーザー定義ウィジェットで
可能です（次項）。ただし `socketless` 入力そのもののオブジェクト値を
言語で表現できるようになるわけではありません。

### Q. generate フォームの入力欄をカスタム UI にできますか？

`@ui(custom, plugin = "<id>", ...)` をパラメータに付けると、その値の
編集を JS plugin (`ComfycWidgets.register(id, mount)`) に委ねられます。
plugin の実体は comfyc-web の recipe-dir 配下の `widgets/<id>.js`
（ルート直下または Recipe 置き場直下）で、値は宣言型のままなので
prompt.json / workflow.json の形は変わりません。plugin が見つからない
場合は値を直接編集できる入力欄にフォールバックします。
plugin は利用者が plugin directory へ自分の意志でインストールしたものだけを
実行し、配布成果物への埋め込みはしません（共有される recipe を開いただけで
JS が実行される経路を作らないため）。色ピッカーも同梱 plugin です。
組み込みの新しい種別として `@ui(textarea)` / `@ui(radio)` / `@ui(tags)` もあります。
設計と plugin API は [10-custom-widgets.md](../agent/design/10-custom-widgets.md)、
実例は [examples/custom_widget.chanpuru](../../../examples/custom_widget.chanpuru) と
[recipes/widgets/xy-curve.js](../../../recipes/widgets/xy-curve.js) です。

## デバッグについて

### Q. コンパイル後のノードを step 順に追いたいです

`compile --debug-map` で対応表が出力されます。

```powershell
cargo run -p comfyc-cli -- compile my.chanpuru --schema docs/fixtures/object_info.json --debug-map
```

`<stem>.debug-map.json` の各 step には、実行順（トポロジカル順）・
ノード id・クラス・ソース変数名（binding）・各入力の出所
（定数 / リンク元の step / param）・出力ノードかどうかが並びます。
出力ノードの step から `from_step` を辿れば、疑似 step 実行として追跡できます。
同じ対応表は標準出力にもテキストで表示されます（例は README 参照）。

JSON の形は以下の通りです（`format` は `"comfyc-debug-map/1"`）。

| トップレベル | 内容 |
|---|---|
| `graph` / `schema_fingerprint` | graph 名 / 使用したスキーマの指紋 |
| `outputs` | 出力ノードの id 一覧 |
| `steps[].step` / `id` / `class` | step 番号（0 起点の連番）/ ノード id / クラス名 |
| `steps[].binding` | ソースの変数名（式文の場合は `null`） |
| `steps[].output_node` | 出力ノードかどうか |
| `steps[].inputs.<名>` | 入力ごとの出所。下表の `kind` を持つ |

| `inputs.<名>.kind` | 意味 |
|---|---|
| `const` | 定数（`value`。長い文字列・長いリストは切詰め表示） |
| `link` | 他ステップへのリンク（`from` / `from_step` / `slot`） |
| `param` | graph 引数（`index` / `name` / `default`） |
| `defaulted` | 省略されサーバ側既定値に委ねられた入力 |

実例: [examples/classical_upscale.debug-map.json](../../../examples/classical_upscale.debug-map.json)

注意: binding の対応付けはクラス出現順によるベストエフォートです。
CSE で統合されたノードは代表ノード側に寄ります。

### Q. decompile（逆変換）はありますか？

ありません。一方向（`.chanpuru` → JSON）に特化しています。
既存 workflow を `.chanpuru` 化したい場合は、JSON とスキーマを元に
LLM 等で `.chanpuru` を書くのが想定経路です。
対応表は `--debug-map` で代替します。

## スキーマ・環境について

### Q. `CCP0306: has no variant` がモデル名で出ます

スキーマ取得時点でそのモデルファイルがサーバに無かった場合に起きます
（候補リストが空、または該当ファイルが含まれない）。
サーバの models フォルダにファイルを置いて `comfyc nodes sync` し直すか、
存在するファイル名を指定してください。候補リストが空自体の場合は
動的候補として検査をスキップします。

### Q. スキーマはどこから読まれますか？

次の順です。

1. `--schema <パス>`
2. 環境変数 `$COMFYC_OBJECT_INFO`
3. `./comfyui.object_info.json`

### Q. カスタムノードのクラスは使えますか？

はい。`/object_info` に現れるクラスであれば、`n.<ClassName>(...)` で
同じように使えます（名前空間は `use comfy.nodes as n;` の `n` です）。

### Q. 終了コードと主な診断コードは？

終了コード: `0` 正常 / `1` 構文・型エラー / `2` 入出力・スキーマ失敗。

| コード | 意味 |
|---|---|
| CCP0103 | 文字列リテラルの終端が無い（改行を含む場合は raw string を使う） |
| CCP0106 | 位置引数（組込み関数以外） |
| CCP0107 | `let` 無しの変数束縛 |
| CCP0108 | 文末の `;` が無い |
| CCP0202 | 未定義のノードクラス |
| CCP0203 | 未定義の名前空間 / 未知の `comfy.*` 組み込み名前空間 |
| CCP0209 | 未知の属性 |
| CCP0302 | 型の不一致（ソケット型の食い違い等） |
| CCP0303 | 必須入力が欠けている |
| CCP0304 | 存在しない入力名 |
| CCP0306 | 列挙値の候補に無い値 |
| CCP0307 | 数値レンジ外 |
| CCP0314 | コンパイル時定数でなければならない式（f-string 補間、演算子等） |
| CCP0315 | graph 引数にソケット型等を指定した |
| CCP0316 | 定数演算の失敗（0 除算・整数オーバーフロー・非有限な浮動小数） |
| CCP0317 | `@ui` ヒントと型・既定値の不一致、色の形式の競合 |
| CCP0318 | 未知の型コンストラクタ |
| CCP0401 | 出力ノードが無い graph（または graph 宣言が無い） |
| CCP0403 | 未使用の束縛（警告。`_` 始まりの名前は抑制される） |

診断には、名前・クラス・入力名・列挙値の typo に対する「did you mean」候補が
付くことがあります（例: ``undefined node class `LoadImages`; did you mean `LoadImage`?``）。
列挙値（CCP0306）では候補が少ない場合に一覧も併記されます。

CI やエージェントから機械的に読みたい場合は `comfyc check --format json` を
使ってください。診断が JSON（`file` / `code` / `severity` / `message` /
`span` の一覧と `errors` / `warnings` の総数）で標準出力に出ます
（入出力エラーは従来通り stderr のテキストで、終了コードは通常と同じです）。

## その他

### Q. コメントは書けますか？

`//` の行コメントが使えます。

```chanpuru
// これはコメント
let img = n.LoadImage(image = "cfl_test.png");  // 行末コメントも可
```

コメントは `comfyc fmt`（Web editor の Format）でも保持されます。
独立行のコメントは次の文の手前に、行末コメントは行末に寄せて残ります。

### Q. 変数束縛に `let` は必要ですか？型注釈は付けられますか？

はい、`let` が必須です。束縛はすべて `let x = ...` の形で書きます
（再束縛も `let` で書きます。裸の `x = ...` は CCP0107 エラーになりますが、
`comfyc fmt` は `let` を補って整形できます）。同名への再束縛は既存の束縛を置き換えます。

型注釈も `let` 形式で書けます（例: `let steps: int = 20;`）。注釈があると右辺との
代入可能性が検査され（CCP0301）、束縛の型は注釈側になります。注釈が無ければ右辺から
推論します。`graph` / `fn` のパラメータは常に型を書き、戻り値型 (`-> T`) は任意です。

### Q. 同じ変数名への再代入はできますか？

できます。再束縛も `let` で書きます（例: `let latent = n.KSampler(..., latent_image = latent, ...);`
のように右辺で旧い `latent` を参照してから置き換えます）。
裸の `latent = ...` は CCP0107 になります。

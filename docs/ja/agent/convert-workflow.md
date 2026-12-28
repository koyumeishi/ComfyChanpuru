# ComfyUI workflow → `.chanpuru` 変換ガイド（LLM agent 用・単一ファイル）

> **使い方**: このファイルの全文を LLM agent に読ませ、その後に変換したい
> ComfyUI の workflow（JSON）を貼り付ける。agent は §0 の契約に従って
> `.chanpuru` ファイルを生成・検証し、変換報告を返す。
> このファイル単体で変換に必要な言語仕様の要約を含む（リポジトリが手元にある
> 場合は `docs/ja/reference/language.md` と `docs/ja/human/tutorial.md` が規範だが、
> 無くても §4 と §6 で通常の workflow は変換できる）。

---

## 0. agent への契約（最優先で守ること）

目的は **「貼り付けられた既存 workflow を、意味を変えずに `.chanpuru` へ写すこと」**。
最適化やリファクタリングは目的ではない。

1. **出力物**: `.chanpuru` ファイル1つ（単一ファイルが既定。ファイル名は
   `<graph名>.chanpuru`）＋ §9 の書式による変換報告。
2. **スキーマがある場合**: ノードのクラス名・入力名・出力名・選択肢は、必ず
   スキーマ（object_info）と元の JSON で確認してから書く。スキーマに無い
   クラスや入力を「たぶんこうだろう」で補わない（§1.2）。
3. **スキーマがない場合**: object_info が完全に利用できない場合は、
   入力値の型や数からノードクラスを推定する。例:
   - 入力が `["<id>", 0]` というリンク形式なら、接続先ノードのクラスを参照
   - 入力値が画像ファイル名なら `LoadImage`、モデル名なら `CheckpointLoaderSimple`、
     文字列なら `CLIPTextEncode` などの型推論を行う
   - スキーマに無い custom node のクラスにも同じく適用する: `class_type` が
     object_info に未知でも、停止や省略はせず、入力の形と値から推定して
     通常どおり変換する（報告に『推定・未検証』と明記）
   - 推定結果は報告に明記し、可能な限り検証（check/compile）を試みる
4. **元の値を変えない**: 全パラメータの既定値は元の workflow の値と一致させる。
   値を丸める・読み替える・つじつま合わせで変えない（変えざるを得ない場合は
   報告に明記する）。
5. **検証する**: 生成後、必ず `check`（可能なら `compile`）まで通し、
   §7 の同値確認を行う。検証できない環境でも、その旨を報告に書く。
6. **サーバ実行はしない**: `comfyc run` で ComfyUI を実行しない（ユーザーが
   明示的に頼んだ場合を除く）。`check` / `compile` / `fmt` までで止める。
7. **判断は fidelity 優先**: 迷ったら「元のグラフを最も素直に写した形」を選び、
   判断と理由を報告に残す。質問は、変換を続行できないブロッカー
   （JSON が壊れている、入力が読めない等）があるときだけ行う。
   スキーマが一切得られない場合も質問で止めず、§0.3 の推定で続行する。

---

## 1. 入力の形式とスキーマ

### 1.1 入力 JSON の判定

貼り付けられる JSON は次のいずれか。まず形式を判定する。

| 形式 | 判定方法 | 変換の容易さ |
|---|---|---|
| **API 形式（prompt.json）** | トップレベルが `{ "<id>": {"class_type": ..., "inputs": {...}}, ... }` | 最も変換しやすい。ComfyUI の「Save (API Format)」や Dev mode の出力 |
| **UI 形式（workflow.json）** | `nodes` / `links` / `last_node_id` を持つ | §2.2 の正規化が必要（widgets_values の割り付け等） |
| **descriptor（旧 recipe.json）** | `params` ＋ `outputs` ＋ `meta` を持つ（graph なし。issue #40 で recipe.json は廃止） | param は §3 のパラメータとして引き継げるが graph は無い（`.chanpuru` ソースがあればそちらを使う） |

UI 形式で subgraph（`definitions.subgraphs`）に全体が包まれている場合は、
§2.3 の通り **subgraph を `fn` として展開する**（subgraph の入力を fn の引数、
出力を戻り値にする）。API 形式の JSON も併記されている場合はそちらを正とし、
結果を報告に明記する。

### 1.2 スキーマ（object_info）と、無い場合の扱い

`.chanpuru` の型検査はスキーマに対して行われる。ノードの入力名・型・
必須/任意・数値範囲・COMBO 候補・出力名はすべてスキーマが権威である。
入手順は次のとおり:

1. ユーザーが一緒に渡した object_info JSON
2. このリポジトリ内での作業なら、ユーザーの ComfyUI サーバから取得:
   `cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188`
   （`./comfyui.object_info.json` に保存される）
3. 上記が無い場合のみ、リポジトリ同梱フィクスチャ
   `docs/fixtures/object_info.json` を暫定使用する。
   これはスナップショットであり、カスタムノードが欠けることがある。
4. いずれも得られない場合は**変換を止めない**: §0.3 の通り入力値の形から
   ノードクラスを推定して進め、推定したクラスを報告の
   「近似・未検証事項」に明記する（§2.3）。

スキーマ探索順（CLI 共通）: `--schema <パス>` → `$COMFYC_OBJECT_INFO` →
`./comfyui.object_info.json`。

object_info の読み方（クラス名 → エントリ）:

- `input.required` / `input.optional`: 入力名 → `["TYPE", {options}]` または `"TYPE"`
- `input.hidden`: サーバが注入する入力（`unique_id` 等）。**変換対象外**（捨てる）
- `input_order`: グループごとの入力名の宣言順（UI 形式の widgets_values の割り付け順）
- `output`: 出力タイプの配列、`output_name`: 出力名の配列（同じ順序）
- `output_node: true`: 出力ノード（`.chanpuru` ではグラフの根になる）

**widget 入力かソケット入力かの判定**:

| スキーマの TYPE | 種別 |
|---|---|
| `INT` / `FLOAT` / `STRING` / `BOOLEAN` / `COMBO`（および `COMFY_*_V3` 系の一部） | widget 入力（値で渡す） |
| 上記以外（`IMAGE`, `MODEL`, `LATENT`, `CLIP` …） | ソケット入力（リンクで渡す） |
| `forceInput: true` の入力 | widget だがソケットとしても接続可能（`.chanpuru` ではソケット扱い） |

---

## 2. JSON の正規化（変換の土台）

変換は「元の workflow を中間テーブルに落としてから書く」手順で行う。
いきなり `.chanpuru` を書き始めないこと。

### 2.1 中間テーブル

ノードごとに次の形で整理する:

```
元 id | クラス | 入力: 名前 → 定数値 / リンク(元 id, スロット) | 出力: スロット → 型名/出力名 | output_node か
```

整理の過程で次を解決する（§2.3）: Reroute の素通し、Primitive ノードの
インライン化、subgraph の展開、mute/bypass の処理、到達不能ノードの剪定。

### 2.2 API 形式 / UI 形式の読み方

**API 形式（prompt.json）**:

- 各ノード: `class_type` がクラス名、`inputs` が入力の辞書
- 値が `[ "<id>", <スロット番号> ]`（2要素配列）ならリンク
- 値が `{"__value__": [...]}` ならリテラルリストの定数（アンラップする）
- それ以外（数値・文字列・真理値・素の配列）は定数
- `_meta` は捨てる。`hidden` 入力は元々含まれないので無視

**UI 形式（workflow.json）**:

- `nodes[]` の `type` がクラス名、`id` がノード id
- リンクは `links[]` の `[link_id, 元id, 元スロット, 先id, 先スロット, 型]` で表される。
  先ノードのどの入力かは `nodes[].inputs[先スロット].name` で分かる
  （`links` の先スロットは「inputs 配列の位置」であり、名前ではない）
- 定数（widget 値）は `widgets_values` に入っている。割り付け規則は次:
  - スキーマの `input_order`（required → optional の順）を走査し、
    **widget 入力だけ**が宣言順に並ぶ（ソケット入力は含まれない）
  - `control_after_generate: true` の widget（主に seed 系）の直後には
    `"randomize"` / `"fixed"` 等の制御用文字列が1要素余分に入る（捨てる。
    ただし §3 の seed 判定に使うので記録しておく）
  - `COMFY_DYNAMICCOMBO_V3` は「キー値の直後に選択中選択肢の sub-input の
    widget 値」が続く（§6）
  - `COMFY_AUTOGROW_V3` / `COMFY_DYNAMICGROUP_V3` は widgets_values に含まれない
    （値は `nodes[].inputs` の展開名に現れる。§6）
  - widget 入力がリンクで接続されている場合、その widgets_values の要素は
    プレースホルダ（既定値）なので捨て、リンクを正とする
  - 要素数が合わない場合は後ろから合わせたり推測したりせず、
    `nodes[].inputs` の名前とスキーマで再確認する
- `mode`: `0` = 通常、`2` = mute、`4` = bypass（§2.3）
- `pos` / `size` / `order` / `groups` / `flags` 等は捨てる（レイアウト情報）
- `title`（または `properties["Node name for S&R"]` のクラス名以外）は
  変数名やコメントのヒントになる

### 2.3 特殊ノード・特殊状態の処理

| ケース | 処理 |
|---|---|
| `Note` / `MarkdownNote` 等の仮想ノード | 捨てる（任意で `.chanpuru` のコメントに変換してよいが、意味を持たせない） |
| `Reroute` / `Reroute (rgthree)` | 解決して消す。リンクを辿って実ノード同士を直接繋ぐ |
| `PrimitiveNode` 系（PrimitiveInt / PrimitiveFloat / PrimitiveString / PrimitiveBoolean 等） | インライン化する。受け先が widget 入力なら定数値として書く。パラメータ化する場合は §3 のルールで `graph` 引数に昇格させる。ソケット入力へ定数を直接渡す書き方は `.chanpuru` に無い（CCP0606 の警告対象）ため、Primitive 経由の定数は「その widget への定数」として書き直す |
| mute（`mode: 2`）のノード | ComfyUI が API 形式へ変換するときの挙動に合わせ、**ノードごと除外**する（依存先も到達不能になれば剪定）。除外したことは報告に書く |
| bypass（`mode: 4`）のノード | `.chanpuru` では **comment out 状態で残す**: ノードの定義と元の接続をコメント化しつつ、下流のリンクは入力側へ付け替えて素通しする（実際の出力はそのまま渡す）。切り替えトグルとして残したい場合のみ `@bypass(if = true)` を使う（§4.7）。comment out にしたことは報告に書く |
| subgraph（UI 形式、`definitions.subgraphs`） | **`fn` として展開する**: subgraph 定義内の `nodes` / `links` を `fn` ヘルパとして抽出し、subgraph 境界の `inputs` を fn の引数、`outputs` を戻り値にする。本体グラフ側は境界への外部リンクを fn 呼び出しの引数／戻り値へ付け替えて fn を呼ぶ。境界の対応付けに確信が持てなければ推測せず、報告に「要確認」として書く |
| 到達不能ノード（どの出力ノードからも辿れない） | 捨てる（`.chanpuru` に残すと警告 CCP0402 の対象）。捨てたノード（id とクラス）を報告に列挙する |
| スキーマに無いクラス | 変換を止めない。入力値の形（リンク先・ファイル名・文字列等）からノードクラスを推定して（§0.3）そのまま変換し、報告の「近似・未検証事項」に『推定・未検証』として明記する。推定が不能な場合のみコメント行として残す。勝手に意味の違う別ノードで代替しない |

---

## 3. パラメータ化の方針（`graph` 引数にするか定数のままか）

`.chanpuru` の `pub graph` 引数は recipe の「穴」になり、生成アプリの
入力フォームになる。変換の既定方針は **recipe 化**であり、次に従う。

### 3.1 原則

1. **全パラメータに既定値を付け、既定値は元の値と一致させる。**
   既定値のないパラメータはコンパイル後の prompt でその入力自体が省略され、
   サーバ既定値が使われてしまうため、変換では使わない。
2. パラメータ名は原則として元の入力名（`prompt`, `steps`, `cfg`, …）。
   衝突する場合のみ文脈を付ける（例: `ckpt_name` → `model_name` 等）。
3. 同じ意味の値を複数ノードが共有している場合（例: width を複数ノードで使用）
   は1つのパラメータにまとめ、すべての使用箇所をその引数参照にする。
   逆に同値でも別概念（width=512 と height=512）は分けてもよい。
4. パラメータは sketch ではなく型付きで宣言する: `name: 型 = 既定値`。

### 3.2 パラメータにする候補（既定でパラメータ化）

- プロンプト系: `text`（ポジティブ/ネガティブ）、キャプション等の STRING
- 乱数: seed 系 INT（§3.3）
- 生成条件: `width` / `height` / `steps` / `cfg` / `denoise` 等の主要な数値
- モデル・LoRA 等のファイル名 COMBO（`ckpt_name`, `lora_name`, `vae_name` …）
- 入力メディアのファイル名（`LoadImage.image` 等）
- sampler / scheduler 等の COMBO（`sampler_name`）

### 3.3 パラメータにしないもの（定数のまま）

- 構造を決める列挙値: `upscale_method`, `size_mode` のようなモード選択、
  `batch` のような分岐セレクタ
- ノード固有の内部定数・魔法数（例: `KSamplerAdvanced` の `start_at_step = 0`,
  `end_at_step = 10000`, 除算用の定数など）。主要ノブかどうか迷ったら定数のまま
  にし、「パラメータ候補」として報告に列挙する
- `filename_prefix` は原則定数（変えたい場合はパラメータ化してよいが、その旨を報告）

迷った値の判定基準: 「ユーザーが生成のたびに変えるか」。変えるものは
パラメータ、変えないものは定数。

### 3.4 widget 型 → パラメータ型の写像

| 元の widget | パラメータ型 | 既定値 |
|---|---|---|
| `INT` | `int`（スキーマに min/max 両方あれば `int<min..=max>` を推奨） | 元の整数 |
| `FLOAT` | `float`（両端があれば `float<min..=max>`） | 元の浮動小数 |
| `STRING` | `str` | 元の文字列 |
| `BOOLEAN` | `bool` | 元の真理値 |
| 2値 COMBO で bool 的ペア（`enable`/`disable`, `enabled`/`disabled`, `on`/`off`, `true`/`false`, `yes`/`no`） | `bool`（emit 時に元の文字列ペアへ逆変換される） | `enable` 側なら `true` |
| `COMBO`（ファイル名・モデル名・sampler 等、候補がサーバ依存） | `DynamicEnum` | 元の選択文字列 |
| `COMBO`（候補が閉じた固定リスト） | 定数のままなら文字列リテラル。パラメータ化する場合のみ `DynamicEnum` | 元の選択文字列 |
| seed 系 INT（`control_after_generate` または名前が `seed` / `noise_seed` 等） | `seed`（§3.5） | §3.5 |
| 色を表す STRING（`display: "color"` 等） | 原則リテラルのまま。カラーピッカー化したい場合のみ `color` 型＋ `.to_str(fmt = ...)`（§4.5） | 元の色文字列 |

補足:

- COMBO の候補が空（モデル未導入時など動的候補）でも、元の値をそのまま書けば
  値検査はスキップされる。候補に無いことを理由に書き換えない。
- `DynamicEnum` パラメータは文字列相当として列挙・文字列 widget の両方へ
  渡せるが、数値 widget へは渡せない（型エラー）。
- 絞り込み型（`int<64..=2048>`）のパラメータを widget へ渡すのは合法。
  定数でない素の `int` パラメータも widget へはそのまま渡せる。

### 3.5 seed の扱い

`seed` 型の値は `random` / `fixed(<整数>)` / `increment(<整数>)` のいずれか。

- UI 形式で制御文字列 `"randomize"` が付いていた widget → `seed = random`
- UI 形式で制御文字列 `"fixed"` だった場合、または API 形式の場合 →
  `seed = fixed(<元の値>)`（再現性を保つ既定。`random` への変更は報告に提案として書く）
- `increment` は元の workflow にその情報が無い限り使わない

---

## 4. `.chanpuru` 最小仕様（単一ファイルで完結する範囲）

### 4.1 スケルトン

```chanpuru
use comfy.nodes as n;

// グラフの説明（pub graph 直前の連続コメントは recipe の説明文になる）。
pub graph my_workflow(
    prompt: str = "a cat sitting on a roof",
    negative_prompt: str = "blurry, low quality",
    width: int<64..=2048> = 1024,
    seed: seed = random,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = negative_prompt, clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = width, height = 512, batch_size = 1);
    let sampled = n.KSampler(
        model = ckpt.model, positive = pos, negative = neg,
        latent_image = latent, seed = seed, steps = 20, cfg = 7.0,
        sampler_name = "euler", scheduler = "normal", denoise = 1.0,
    );
    let image = n.VAEDecode(samples = sampled, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "my_workflow");
    image
}
```

### 4.2 宣言と文法の骨格

- ファイルは `use` 宣言と宣言（`graph` / `fn`）の列。エントリは最初の `graph`。
  変換では原則 `pub graph <名前>(...) -> <戻り値型> { ... }` とする
- 戻り値型は任意。単一の主要出力がある場合は `-> T` を付け、末尾式でその値を返す
  （末尾式には `;` を付けない）。主要出力が無い場合は戻り値型も末尾式も省略してよい
- 文は `;` で終わる（`let` 文・式文・`use`）。`for` / `if` 文は `}` で終わり `;` を取らない
- 束縛はすべて `let 名前 = 式;`（型注釈 `let x: int = ...;` も可）。
  裸の `名前 = 式` はエラー（CCP0107）。同じ名前への再束縛は
  既存の束縛を更新するので `let latent = n.KSampler(..., latent_image = latent, ...);`
  のようなチェーンが書ける。右辺は更新前に評価される
- 識別子は ASCII のみ（`[A-Za-z_][A-Za-z0-9_]*`）。キーワード
  （`pub use as graph fn let for in if else true false`）は束縛名に使えない
- コメントは `//` のみ

### 4.3 ノード呼び出し

- 呼び出しは名前空間修飾形のみ: `n.<ClassName>(<名前> = <値>, ...)`
  （`use comfy.nodes as n;` が必須。裸のクラス名は CCP0203）
- **引数はすべて名前付き**（位置引数は組込みの math 関数と `fixed` / `increment`
  だけが許可。違反は CCP0106）。引数の順序は無関係
- 必須入力を欠くと CCP0303、未知の入力名は CCP0304、重複指定は CCP0305
- 必須だが既定値のある入力（AUTOGROW の min=0 等）は省略できる。
  省略された入力はサーバ既定値が使われる。元の JSON に無い入力は原則書かない
  （書くと元のグラフと差分になる）。ただし §6 の DYNAMICCOMBO のように
  emit が既定値を補完するケースがある

### 4.4 出力と変数

- **単一出力**のノード結果はそのまま変数に束縛できる:
  `let image = n.VAEDecode(...);` → `image` の型は `IMAGE`
- **複数出力**のノード結果はレコードになる。フィールドアクセスで取り出す:
  `ckpt.model` / `ckpt.clip` / `ckpt.vae` / `img.image` / `img.mask`
  フィールド名はスキーマの `output_name` を小文字化したものが基本で、
  参照時は大小無視（`ckpt.Model` でも解決される）
- 分解代入（`let (a, b) = ...`）と添字（`x[0]`）は無い。
  ノード自体は1回だけ生成され、フィールド参照は同じノードへのリンクになる
- **出力なし**のノード（`SaveImage` 等、`output_node: true` のもの）は
  値を持たないので変数に束縛せず、式文として書く:
  `n.SaveImage(images = image, filename_prefix = "out");`
- **出力ノードの呼び出しがグラフの根**になる。根が1つも無い `graph` は
  コンパイルエラー（CCP0401）。末尾式だけでは不十分
- 変数名は元のノードの `title` や下流の入力名から意味のある名前を付け、
  衝突時は `_2` 等の接尾辞で区別する。単一使用のノードも原則 `let` で束縛する
  （可読性とデバッグ対応表のため）。明らかな素通しだけインライン化してよい

### 4.5 型・マップ概略

- プリミティブ（小文字で完全一致）: `int` `float` `str` `bool` `seed` `color`
- ソケット型: スキーマの型名の大文字正規化（`IMAGE`, `MODEL`, `LATENT`, …）。
  公称型で暗黙変換は無い（`int` → `float` の昇格のみ例外）
- `list<T>`: 定数リスト、および AUTOGROW 入力の値
- 絞り込み型: `int<64..=2048>`, `float<0.0..=1.0>`, `str<len>=1>`
- `Unchecked<T>`: 値検査（範囲・列挙）を放棄する逃げ道。通常は使わず、
  使う場合は理由を報告に書く
- `color`: 色文字列リテラル（`#rrggbb` 等）でのみ作れる。
  文字列化は `.to_str(fmt = "hex")`、整数化は `.to_int(fmt = "rgb24")` のみ（暗黙変換なし）。
  変換では色リテラルをそのまま文字列として書くのが既定で、`color` パラメータ化は
  ユーザーが明示した場合のみ

### 4.6 式・定数・制御構文

- リテラル: 整数 `42`、浮動小数 `1.5` / `1e-3`、文字列 `"..."`、真理値 `true` / `false`、
  リスト `[1, 2, 3]`、レコードリテラル `{field: 式, ...}`（主に `fn` の複数戻り値用）
- 文字列: 通常文字列に実改行は入れられない（改行は `\n`）。
  複数行や引用符を含む場合は raw string: `r#"..."#`
  （エスケープなし・補間なし）。`\u{1F600}` で Unicode コードポイントも書ける
- コンパイル時定数同士の四則演算は折り込まれる（`512 * 2` 等）。
  実行時値（param・ノード出力）を含む数値演算も書け、
  `ComfyMathExpression` ノードへ自動低下される:
  `let wide = width * 2 + 768;`（明示形は `use math;` の `math.mul(width, 2)` 等）
- **比較・論理・文字列結合・f-string 補間は定数専用**。param を条件や補間に
  置くと CCP0314。f-string は `f"scaled_{factor}"` の形で、補間できるのは定数のみ
- `for` / `if` はすべてコンパイル時展開。反復対象は定数リストまたは範囲式
  （`0..3`, `0..=2`）、上限は既定256件。param を反復対象・条件にはできない
  （例外: 既定値つき `bool` パラメータのみ `if` 条件にでき、recipe の
  グラフ切替トグルになる。最大4つまで。元の workflow に
  「ノードの有無を切り替えたい」ことが読み取れる場合のみこの形を提案し、
  既定では使わない）
- リテラルの型はスキーマの入力型に合わせる: FLOAT 入力には `7.0` のように
  浮動小数リテラルを書き、INT 入力には整数を書く（`int` → `float` 昇格はあるが、
  元の JSON の `8` と `8.0` の違いで迷わないため）

### 4.7 `fn` ヘルパと属性

- `fn` はコンパイル時にインライン展開されるヘルパ。再帰呼び出しは不可（CCP0208）。
  呼び出しも名前付き引数のみ。複数値を返す場合はレコード型を注釈する:
  `fn load(f: DynamicEnum) -> {image: IMAGE, path: str} { {image: ..., path: f} }`
- 変換の初回では `fn` 抽出は不要（例外: subgraph は §2.3 の通り `fn` として
  展開する）。同じ部分グラフの繰り返しがあり、明らかに部品化できる場合のみ
  抽出し、抽出しなかった場合は報告に残す
- 属性（文の直前に書く）:
  - `@no_cse` — 同一入力のノード併合（CSE）を止める。元の workflow に同一ノードが
    意図的に複数ある場合のみ付ける
  - `@bypass(if = true)` — 同型入力を素通ししてノードを生成しない（§2.3 の bypass 用）
  - `@mute(if = true)` — ノードを消す
  - `@allow(CCP0508)` — 指定した診断だけをその文で抑制する（§6 の逃げ道）
  - `@ui(...)` — `graph` パラメータの UI ヒント。例:
    `@ui(file, media = "image") image: DynamicEnum = "a.png"`、
    `@ui(slider) level: float<0.0..=1.0> = 0.5`、`@ui(toggle) hires: bool = true`
  - `@limit(unroll = 128)` — `for` の展開上限

---

## 5. 変換手順

1. **形式判定**（§1.1）と **スキーマ入手**（§1.2）を行う。使ったスキーマの
   出所を記録する（報告用）。
2. **正規化**（§2）: ノード表を作り、Reroute / Primitive / Note / subgraph /
   mute / bypass / 到達不能ノードを解決する。解決内容を記録する。
3. **全ノードのスキーマ照合**: すべてのクラスがスキーマにあるか、すべての
   入力名・リンク先スロットが実スキーマ通りかを確認する。
   見つからないクラスがあれば §2.3 に従って扱い、報告に書く。
4. **パラメータ選定**（§3）: 候補（主要ノブ・プロンプト・ファイル名・seed）と
   定数（構造・内部定数）を仕分ける。パラメータは元の値を既定値にして宣言する。
5. **グラフ名とファイル名を決める**: 元ファイル名や workflow タイトルから
   ASCII の snake_case を作る（`pub graph <graph名>`、ファイルは `<graph名>.chanpuru`）。
   日本語タイトル等は transliterate するか `converted_workflow` とし、その旨を報告する。
6. **トポロジカル順に書き出す**: 入力ノード（リンク元）が必ず使用箇所より前に
   `let` されるよう、依存順に並べる。変数名は §4.4 の方針で付ける。
7. **出力ノードを式文として書く**。主要出力が1つに定まる場合は末尾式で返す。
8. **整形して検証する**: `comfyc fmt` → `comfyc check` → `comfyc compile`
   （§7）。診断が出たら §7.2 の表に従って直し、検証が通るまで繰り返す。
9. **同値確認**（§7.1）を行う。
10. **報告する**（§9）。

---

## 6. 特殊入力リファレンス

| 入力の種類 | `.chanpuru` での書き方 |
|---|---|
| **AUTOGROW**（`COMFY_AUTOGROW_V3`、例: `GLSLShader.images` / `floats`） | ベース名に `list<要素型>` を渡す。API 形式では `images.image0` のような展開名で来るが、`[img1, img2]` のように書く（展開はコンパイラがする）。min=0 のものは省略可 |
| **DYNAMICCOMBO**（`COMFY_DYNAMICCOMBO_V3`、例: `GLSLShader.size_mode`） | キーは文字列定数、選択中選択肢の sub-input はドット付き引数名で書く: `size_mode = "custom", size_mode.width = 640`。既定値のある sub-input は省略可（emit が補完）。選択中の必須 sub-input が欠けると CCP0508、別選択肢の sub-input を書くと CCP0510。到達不能な欠落を意図的に残す場合のみ `@allow(CCP0508)` を付けて報告に書く。キーがパラメータ参照など定数でない場合は sub-input を検査できない（CCP0509 警告） |
| **DYNAMICGROUP**（`COMFY_DYNAMICGROUP_V3`、例: `LoadLoraModel.loras`） | 行インデックス付きドット名: `loras.0.lora_name = "a.safetensors", loras.0.strength = 0.8, loras.1.lora_name = "b.safetensors"`。行は 0 から連続。既定値のあるフィールドは省略可。必須フィールド欠落・行数範囲外・単一値指定は CCP0511 |
| **MATCHTYPE**（`COMFY_MATCHTYPE_V3` 入力、`"*"` 型） | 普通に接続する。警告 CCP0601 が出るのは仕様通りで問題ない |
| **socketless widget**（CURVE 等、オブジェクト既定値を持つ JS エディタ入力） | 言語にオブジェクトリテラルは無い。表現できない既定値は**省略**し、サーバ既定値に委ねたことを報告に書く。文字列で表せるもの（色など）は通常通り書ける |
| **remote COMBO**（候補をサーバから動的に引く） | リテラル文字列として書く（値検査はスキップされる） |
| **multiselect COMBO** | 現行仕様では通常の enum として扱われる。値がリストで来る場合は素直に変換せず、まず変換形を試して検証し、失敗する場合は報告に残す |
| **bool-enum**（`enable`/`disable` 等の2値 COMBO） | `.chanpuru` では `bool` リテラル／`bool` パラメータで書き、emit が元の文字列へ戻す（§3.4）。文字列リテラルで書くと型不一致になる |
| **力ずくの回避** | 値検査（範囲・列挙）だけを放棄したい場合に限り `Unchecked<T>` 型の注釈付き束縛を使う（例: `let steps: Unchecked<int> = 0;` のあと `steps = steps` と渡す）。安易に使わず、使う場合は理由を報告に書く |

---

## 7. 検証手順

### 7.1 コマンドと同値確認

リポジトリ環境（PowerShell、カレントはリポジトリルート）:

```powershell
cargo run -p comfyc-cli -- fmt <name>.chanpuru
cargo run -p comfyc-cli -- check <name>.chanpuru --schema <object_info.json>
cargo run -p comfyc-cli -- compile <name>.chanpuru `
  --schema <object_info.json> --workflow --debug-map
```

- 終了コード: `0` 正常（警告のみ含む場合も 0）/ `1` 構文・型エラー / `2` 入出力・スキーマ失敗
- `compile` で `<name>.prompt.json` が生成される。元の API 形式と
  **意味的同値**を確認する（ノード id は変わるので文字列比較はしない）:
  1. クラスごとのノード数（重複ノードが CSE で併合される場合は差分理由を特定する）
  2. 各ノードの定数入力（`__value__` はアンラップして比較。`7` と `7.0` は同等）
  3. リンク構造: 出力ノードから逆向きに辿り、`(クラス, スロット番号)` の列が一致すること
  4. パラメータ化した値: 既定値の組み立て結果が元と一致すること
     （seed が `random` のパラメータは生成時に決まるため比較から除外し、その旨を書く）
  5. 差分が「良性」なものか判定する: 到達不能ノードの剪定、既定値入力の省略、
     DYNAMICCOMBO 既定値の補完、bool-enum の bool 化（emit で戻る）は良性。
     それ以外（定数値・構造の差分）は変換ミスとして直す

### 7.2 診断が出たら（よくあるもの）

| コード | 意味と対処 |
|---|---|
| CCP0108 | 文末の `;` が無い（末尾式に `;` を付けた場合も） |
| CCP0107 | `let` 無しの束縛（`x = ...` → `let x = ...`） |
| CCP0106 | 位置引数（組込み関数以外で `f(1, 2)` の形）。全て `名前 = 値` にする |
| CCP0202 | 未定義のノードクラス（スキーマが古い／カスタムノード未導入）。§0.3 で推定して書いたクラスなら、スキーマ同期まで check が通らないことを報告に書く。勝手に別ノードへ書き換えない（§2.3） |
| CCP0203 | 修飾されていないノード呼び出し（`n.` の付け忘れ）または未定義の名前空間 |
| CCP0204 | モジュールが見つからない（単一ファイル変換では起きないはず。`use` を書き間違えた疑い） |
| CCP0301 / CCP0302 | 型不一致。複数出力ノードでフィールドアクセスを忘れた（`img` ではなく `img.image`）、定数をソケット入力へ渡した、bool-enum へ文字列を書いた、等が典型 |
| CCP0303 | 必須入力の欠落（スキーマの required を再確認。元の JSON に無い場合は §6 のケースか確認） |
| CCP0304 | 存在しない入力名（スキーマで綴りを確認。JSON の展開名 `images.image0` をそのまま書いていないか） |
| CCP0306 | 列挙値が候補に無い（スキーマ取得時点のサーバにファイルが無かった等。値そのものは書き換えず、スキーマ再同期を報告に書く） |
| CCP0307 | 数値が範囲外（スキーマの min/max と元の値を再確認） |
| CCP0313 | 存在しないフィールド（`output_name` の小文字化を再確認） |
| CCP0314 | 定数でなければならない式に param 等を置いた（`for` 反復対象・`if` 条件・f-string 補間・比較・文字列結合） |
| CCP0315 | `graph` パラメータにソケット型等を宣言した（画像は `DynamicEnum` ファイル名＋`LoadImage` で受ける） |
| CCP0401 | 出力ノードが無い `graph`（`output_node: true` のノードが式文として無い） |
| CCP0508 / CCP0511 | DYNAMICCOMBO / DYNAMICGROUP の必須 sub-input 欠落（§6。意図的なら `@allow`） |
| CCP0601 / CCP0606 | 警告: `*` 型への接続 / ソケット入力への定数。CCP0606 は Primitive の置換漏れを疑う |

---

## 8. 変換例

入力（API 形式の一部。LoadImage → ImageScaleBy → SaveImage）:

```json
{
  "1": {"class_type": "LoadImage", "inputs": {"image": "photo.png"}},
  "2": {"class_type": "ImageScaleBy", "inputs": {
      "image": ["1", 0], "upscale_method": "nearest-exact", "scale_by": 2.0}},
  "3": {"class_type": "SaveImage", "inputs": {
      "images": ["2", 0], "filename_prefix": "comfyc_upscaled"}}
}
```

出力（§3 の方針で `image` と `scale_by` をパラメータ化した例）:

```chanpuru
use comfy.nodes as n;

// 入力画像を拡大する古典的処理グラフ。
pub graph classical_upscale(
    image: DynamicEnum = "photo.png",
    scale_by: float = 2.0,
) -> Image {
    let loaded = n.LoadImage(image = image);
    let upscaled = n.ImageScaleBy(
        image = loaded.image,
        upscale_method = "nearest-exact",
        scale_by = scale_by,
    );
    n.SaveImage(images = upscaled, filename_prefix = "comfyc_upscaled");
    upscaled
}
```

読み方の要点:

- `LoadImage` は2出力（IMAGE/MASK）なので `loaded.image` とフィールドアクセスする
- `LoadImage.image` は COMBO 入力のため、パラメータは `str` ではなく `DynamicEnum`
- `SaveImage` は出力ノードなので式文としてグラフの根になり、変数に束縛しない
- 末尾式 `upscaled` が戻り値（`-> Image` と型検査される）

---

## 9. 変換報告の書式

変換完了後、次をユーザーに報告する:

```markdown
## 変換結果
- 生成ファイル: <path>
- 入力形式: API / UI / recipe の別、使ったスキーマの出所
- 検証: check / compile の成否、終了コード、同値確認の結果と良性差分の内訳

## パラメータ化したもの
- <名前>: <元の値>（<根拠: どこで使われているか>）…

## 定数のまま（意図的にパラメータ化しなかった主要ノブ）
- ...

## 除外・置換したもの
- Reroute / Primitive / Note: …
- mute ノード（除外）: …
- bypass ノード（comment out で残し、リンクを付け替え）: …
- 剪定した到達不能ノード: <id とクラス> …

## 近似・未検証事項
- スキーマ無く入力値から推定したノードクラス（『推定・未検証』として一覧）
- socketless widget を省略したもの、subgraph の fn 展開の境界対応、
  random 化した seed 等の、元と異なる可能性のある点
```

---

## 付録: リポジトリ環境でのコマンド早見

```powershell
# ビルド（初回のみ）
cargo build --workspace

# ユーザーのサーバからスキーマ取得（初回のみ・サーバがある場合）
cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188

# 型検査 / コンパイル / 整形
cargo run -p comfyc-cli -- check <name>.chanpuru --schema docs/fixtures/object_info.json
cargo run -p comfyc-cli -- compile <name>.chanpuru --schema docs/fixtures/object_info.json --workflow
cargo run -p comfyc-cli -- fmt <name>.chanpuru
```

ビルド済みバイナリがある場合は `cargo run -p comfyc-cli --` の代わりに
`comfyc` コマンドを直接使う。

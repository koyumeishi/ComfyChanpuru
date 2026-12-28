# 01. 言語設計 (ComfyChanpuru)

> **v2.0 以降の規範仕様は [`reference/README.md`](../../reference/README.md) である。本書は v1 の設計経緯資料であり、
> 以下の点で現行仕様と異なる: 文の終端 (`;` 必須化)、`widget.*` 型の廃止
> (`@ui(...)` ヒント + プリミティブ型 `color` へ移行)、属性の一形式化、真理値リテラル、
> `Raw[T]` 別名、`DynamicEnum<...>` 綴り、絞り込み型の排他上限の意味、
> 平たい値から絞り込み型への代入。矛盾する場合は `docs/ja/reference/` が優先する。**
>
> ステータス: ドラフト (構文・名称・主要様式は決定済み — 2026-12-09 ユーザー判断、§6)
> 前提: ComfyUI の API 形式 prompt JSON を出力する、型付き静的検証可能な言語。

---

## 0. 位置づけ

ComfyUI のノードグラフは本質的に **型付きのデータフロー DAG** である。
したがって言語も「データフロープログラム」として設計する。

| 概念 | ComfyUI (GUI) | 本言語 |
|---|---|---|
| ノード | キャンバス上の箱 | 関数呼び出し |
| ソケット | ポート | 型付きの値 |
| リンク | ドラッグで接続 | 変数束縛 (let) |
| ウィジェット | 入力欄 | リテラル / 定数 |
| サブグラフ | (GUI 側で実験的) | 関数呼び出しをインライン展開 |
| グループ / 整理 | グループ | モジュール / 関数 |
| Bypass / Mute | 右クリック | コンパイル時デコレータ |
| 出力ノード | 出力ノード | 出力ノード call をルートとして収集 |

**最重要の設計判断: 言語はステージング (staged) であり、プログラムは「グラフを構築する純粋なビルダー」である。**
実行時 (= 画像生成時) に走るのは言語コードではなく、生成された JSON グラフである。
したがって:

- `if` / `for` / 変数 / 文字列補間 / 関数は **すべてコンパイル時に評価**される。
- 実行時に変化させたい値は **`param` (型付きの穴)** として宣言し、グラフに差し込む。
- これにより「型は静的に完全に分かる」という性質が保たれる (LSP と相性が良い)。

これは ComfyScript (Python の実行時ライブラリ) との決定的な違いである。
ComfyScript は Python の動的実行なので型検査ができない。本言語は
「グラフ構築」と「グラフ実行」を分離することで、構築側に完全な静的型を与える。

---

## 1. ゴール / 非ゴール

### ゴール (v0)

1. `.chanpuru` テキスト → ComfyUI API 形式 prompt JSON にコンパイルできる。
2. 型エラー・引数エラー・列挙値エラー・数値レンジ違反を **保存時 (LSP) に** 検出する。
3. (廃止) 当初は `workflow.json` → `.chanpuru` 逆変換をゴールに含めていたが、
   一方向コンパイルに特化する判断で撤去した。移行は LLM 等が `.chanpuru` を書く想定。
4. 生成アプリに埋め込める: コンパイル成果物は「グラフ」+「型付きパラメータスキーマ」。
5. 出力される node id は **決定的** (同一ソース → 同一 JSON)。キャッシュ再利用率を保つ。

### 非ゴール (v0)

- Python の全機能 (クラス、例外、I/O)。グラフ構築に不要。
- 実行時ループ / 再帰。グラフは DAG なので再帰は静的に禁止。
- カスタムノードの `VALIDATE_INPUTS` (Python 述語) の完全再現。→ 警告に留める。
- GUI の完全再現 (ノード位置、色、個人設定)。

---

## 2. 実行モデル (ステージング)

```
ソース (.chanpuru)
   │  parse
   ▼
AST ──(build-time eval)──► グラフ IR (ノード列 + エッジ + パラメータ穴)
   │                                  │
   │                                  ├─► prompt.json        (API / 実行用)
   │                                  ├─► workflow.json      (UI 形式 / 目視確認用)
   │                                  └─► descriptor         (アプリ用: graph を含まない params + outputs + meta)
   ▼
型検査 (静的) — eval と同時に、または eval 前に HIR 上で
```

- 評価順は **データフロー依存** で自動決定 (トポロジカルソート)。書いた順序に依存しない。
- 値には 2 種類しかない:
  - **定数 (Const)**: コンパイル時に確定する値 (int / float / str / bool / tuple / record / list)。
  - **ハンドル (Handle)**: ノード出力を指す。型はソケット型。
- 同じ定数が widget 入力に渡れば **インライン値** になり、ソケット入力に渡れば
  **PrimitiveNode を自動挿入**してリンクする (GUI と同じ挙動)。
- ノード出力は 1 回だけ生成される (let 束縛で共有 = ファンアウト)。

---

## 3. 型システム

### 3.1 型の種類

| 種別 | 例 | 由来 |
|---|---|---|
| ソケット型 | `MODEL` `CLIP` `VAE` `CONDITIONING` `LATENT` `IMAGE` `MASK` … | `/object_info` の `output` / 入力型 |
| プリミティブ | `int` `float` `str` `bool` | widget 入力 |
| 列挙型 (combo) | `"euler" \| "dpmpp_2m" \| …` | `[[...]]` 形式の選択肢 |
| 絞り込み型 | `int<1..=10000>` `float<0.0..=100.0>` `str<len>=1>` | `min` / `max` / `step` |
| タプル | `(MODEL, CLIP, VAE)` | 複数出力ノード |
| レコード | `{model: MODEL, clip: CLIP, vae: VAE}` | 名前付き複数出力 (`output_name`) |
| リスト | `list<IMAGE>` | `output_is_list` / `INPUT_IS_LIST` |
| ワイルドカード | `any` | `"*"` 型 |

列挙型は **名前付き型として自動生成** する (例: `SamplerName`, `Scheduler`, `CkptName`)。
これにより補完・タイポ修正 (did-you-mean) が効く。これが GUI に対する最大の優位点。

注 (実装): ノードの複数出力は常に **レコード** で返る
(フィールドは `output_name` を小文字化したもの。分解代入・添字 `[0]` は無い)。
タプル型は型注釈で明示した場合にのみ生まれ、ノード呼び出しがタプルを返すことはない。
文字列リテラルの仕様は §5.8 を参照。

#### コンテナ型の詳解

- **`list<T>`**:
  - リテラル `[a, b]` で作る。定数だけのリストはコンパイル時定数になり、
    `for x in [1.5, 2.0] { ... }` のような反復に使える。
  - ノードのハンドルを含むリストは、AUTOGROW 入力 (可変長入力) への受け渡しと、
    グラフの戻り値 (`list<Image>` 等) に使える。
  - 要素へのアクセスは定数インデックス `xs[1]` (範囲外はエラー)。
    実行時に決まるインデックスでは引けない (コンパイル時展開のため)。
  - `pub graph` のパラメータ `list<T>` は Generate mode のリスト入力
    (要素ごとの入力欄) になる。要素型は `list<color>` のように色なども選べる。
  - **戻り値が `list<Image>` / `list<Audio>` の場合、要素ごとに
    `PreviewImage` / `PreviewAudio` が自動シンクとして合成され、複数画像の
    出力として扱われる** (出力ノードの明示呼び出しは不要)。
    `list<Video>` / `list<Text>` などは自動シンクされず、従来どおり
    `SaveVideo` / `SaveText` 等の明示シンクが必要 (CCP0401)。
  - 入れ子リスト (`list<list<Image>>`) の戻り値は自動シンクの対象外。
  - なお単一の `IMAGE` 値自体が ComfyUI ではバッチ (テンソル) であり、
    バッチサイズ分の画像が1つの出力に含まれ得る。`list<Image>` は
    「要素ごとの出力」を明示するもので、要素がバッチならファイル数は
    要素数 × バッチサイズになる。list とバッチの相互変換はノードで行う:
    list → バッチは `BatchImagesNode` の autogrow 入力に list リテラルを
    渡して畳み (旧 `ImageBatch` は非推奨)、バッチ → list は
    `ImageFromBatch` をインデックス分だけ呼ぶ
    (例: `examples/batch_list.chanpuru`)。
- **タプル `(A, B)`**: 型注釈で明示した場合にのみ生まれる。ノード呼び出しが
  タプルを返すことはなく、複数出力はレコードで受け取る。値としての
  タプルリテラル `(a, b)` も書け、`.0` / `.1` の位置アクセス (Rust 流) と
  `pair[0]` の添字アクセスができる。戻り値がタプルの場合も要素ごとに
  自動シンクされる (`list` と同じ扱い)。
- **レコード**: 複数出力ノードの戻り値 (例: `ckpt.model` / `ckpt.clip` /
  `ckpt.vae`、フィールド名は `output_name` 小文字化で大文字小文字無視)。
  レコードリテラル `{model: ..., clip: ...}` も書け、`fn` の戻り値にもできる。
  添字アクセスは無い。`pub graph` の戻り値がレコードの場合も、`IMAGE` /
  `AUDIO` フィールドごとに自動シンクされ、シンクされない型のフィールド
  (例: `LATENT`) は出力に現れない (内部配線専用)。

### 3.2 代入可能性 (subtyping) の方針

- ソケット型は **公称型 (nominal)**。`IMAGE` と `MASK` は別。暗黙変換しない。
  - GUI が許す緩い接続 (例: `IMAGE`→`MASK`) は **明示変換ノード** を要求する。
    `n.ImageToMask(image)` のようなヘルパを標準ライブラリに用意する。
- `any` (`*`) は双方向に代入可能だが、**警告を出す** (`#allow(any)` で抑制)。
- 定数の昇格: `int` リテラルは `float` 入力に渡せる (Python と同じ)。逆は不可。
- 列挙型はリテラル文字列の集合。列挙型 → `str` は可、`str` → 列挙型は不可 (実行時検証が必要)。
- レンジ型は包含関係で判定: `int<1..=100>` は `int<1..=10000>` に代入可。
  **定数なら値そのもので判定**し、範囲外はコンパイルエラー。

### 3.2.1 語彙レジストリ (canonical vocabulary)

ComfyScript は「値集合が一致する任意の enum を流用」し、さらに
全 combo 引数を `Enum | str` に緩めている。これだと
「ノード A の sampler と B の sampler が偶然同じだから同じ型」になり、
`| str` が唯一の検査を消してしまう (→ `docs/ja/agent/research/priorart-comfyscript.md` §7)。

本言語では **正準語彙レジストリ** を明示的に持つ:

```rust
// 語彙 = 名前 + 値集合。スキーマの combo はここへ「束ねられる」
vocab SamplerName  { euler, euler_ancestral, heun, dpm_2, ... }
vocab SchedulerName { normal, karras, exponential, sgm_uniform, ... }
vocab CkptName      { ... }   // 動的 (ファイル一覧) — @dynamic
```

- スキーマ同期時に「値集合が既知語彙と一致する combo 入力」を自動で束ねる。
- 一致しない combo は **匿名列挙型** として per-input に生成する
  (`KSampler.sampler_name` 用の `enum#KSampler.sampler_name`)。
- **`| str` のような暗黙の緩和はしない。** 列挙 widget へ接続するグラフ引数には
  `DynamicEnum` 型を使い、汎用の値検査バイパスには `Unchecked[T]` を明示的に使う:
  ```rust
  pub graph g(image: DynamicEnum = "photo.png", sampler: DynamicEnum = "euler") -> Image { ... }
  let steps: Unchecked<int> = 0   // スキーマ範囲外の数値を意図的に渡す
  ```
  これは CCP0306 等を抑制するのではなく、**型として別物** にして
  「検査を放棄した／候補は実行時に解決する」ことをコード上に残す。
  旧名 `Raw[T]` も当面の間は別名として受理する。

### 3.2.2 bool-enum の吸収

`[False, True]` や `{enable/disable, on/off, true/false, yes/no}` という
combo は遍在する。これを `Literal` にすると使いにくいので、
スキーマ正規化時に **`bool` へ潰し、逆写像を保持する**:

```
Widget { ty: bool, bool_map: Some(BoolMap { on: "enable", off: "disable" }) }
```

- ソースでは `True` / `False` を書く。
- emit 時に `bool_map` で `"enable"` へ変換する。
- (逆変換は廃止したため、decompile 側の扱いは無い。)

### 3.3 型推論

- 束縛はすべて `let x = e` の形で書く（再束縛も `let` で書く）。
  裸の `x = e` は CCP0107 エラー。同名への再束縛は既存の束縛を置き換える。
- `let` の型注釈は省略可能。右辺から推論する。注釈があると代入可能性を検査し、
  束縛の型は注釈側になる。
- ジェネリクスは v0 では導入しない (ノードは具体型のみ)。ヘルパ関数は
  モノモルフィゼーションで十分。`fn first<T>(xs: list<T>) -> T` 程度は将来。

---

## 4. 構文 (候補と採用決定)

3 案を比較した結果、**案 A (Rust 風 + キーワード引数) を正式採用**する
(2026-12-09 決定 — §6)。案 B はインデント解析の複雑さ、案 C は多入力ノードでの
可読性低下のため見送る。案 C のパイプラインは将来の糖衣として再検討可能。

### 案 A: Rust 風 + キーワード引数 (採用)

Rust の型注釈・ブロック・`fn` を使いつつ、グラフ記述に必須の
キーワード引数だけ Python 風の `name=value` にする。

```rust
use comfy.nodes as n

/// 2 パス txt2img
pub graph txt2img(
    prompt: str,
    negative: str = "",
    width: int<64..=2048> = 512,
    height: int<64..=2048> = 512,
    seed: seed = random,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")

    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip)
    let neg = n.CLIPTextEncode(text = negative, clip = ckpt.clip)

    let latent = n.EmptyLatentImage(width = width, height = height, batch_size = 1)
    let latent = n.KSampler(
        model = ckpt.model, positive = pos, negative = neg, latent_image = latent,
        seed = seed, steps = 20, cfg = 8.0,
        sampler_name = "euler", scheduler = "normal", denoise = 1.0,
    )

    // hires fix
    let up = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 2.0)
    let up = n.KSampler(model = ckpt.model, positive = pos, negative = neg, latent_image = up,
                    seed = seed, steps = 12, cfg = 8.0,
                    sampler_name = "dpmpp_2m", scheduler = "karras", denoise = 0.55)

    let image = n.VAEDecode(samples = up, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "hires")
    image
}
```

- 末尾の式が戻り値。
- `ckpt.clip` はレコードのフィールドアクセス (複数出力ノードの出力名)。
- `n.SaveImage` は出力ノード。呼ぶだけでグラフの根になる。

### 案 B: Python 風 (インデント) — 見送り

```python
from comfy.nodes import *

graph txt2img(prompt: str, negative: str = "", width: int = 512, seed: seed = random) -> Image:
    ckpt = CheckpointLoaderSimple(ckpt_name="v1-5-pruned-emaonly.safetensors")
    pos = CLIPTextEncode(text=prompt, clip=ckpt.clip)
    neg = CLIPTextEncode(text=negative, clip=ckpt.clip)
    latent = EmptyLatentImage(width=width, height=height, batch_size=1)
    latent = KSampler(model=ckpt.model, positive=pos, negative=neg, latent_image=latent,
                      seed=seed, steps=20, cfg=8.0,
                      sampler_name="euler", scheduler="normal", denoise=1.0)
    image = VAEDecode(samples=latent, vae=ckpt.vae)
    SaveImage(images=image, filename_prefix="txt2img")
    return image
```

### 案 C: パイプライン記法 (`|>`) を併用 — 見送り (将来の糖衣候補)

```rust
pub graph hires(prompt: str, seed: seed = random) -> Image =
    n.CheckpointLoaderSimple(ckpt_name = "...")
        |> (ckpt => n.CLIPTextEncode(text = prompt, clip = ckpt.clip))
        // …
```

パイプラインは線形な変換には綺麗だが、KSampler のように 4 本の入力を
持つノードでは可読性が落ちる。**案 A の糖衣** として後付け可能なので v0 では見送り。

---

## 5. 意味論の詳細

### 5.1 ノード呼び出し

`n.KSampler(...)` の解決手順:

1. クラス名 `KSampler` をスキーマ DB (`/object_info`) から引く。無ければエラー。
2. 引数を入力名で照合。未知の入力名 → エラー (did-you-mean 付き)。
3. `required` で未指定かつデフォルト無し → エラー。`optional` は省略可。
4. 値の型を入力型に照らして検査 (定数なら値域・列挙値も)。
5. 引数の順序は意味を持たない (全てキーワード引数)。位置引数は禁止 (誤接続防止)。
   - 例外: 支配的な入力 1 個だけを取る糖衣は将来検討。

### 5.2 定数 vs リンクの決定

```
input が widget 入力 (primitive / combo) のとき
  ├─ 値が Const  → JSON に値をインライン
  └─ 値が Handle → リンク [node_id, slot]
input が ソケット入力のとき
  ├─ 値が Handle → リンク
  └─ 値が Const  → PrimitiveNode を挿入してリンク (警告: 型が合わない場合はエラー)
```

### 5.3 制御構文 (すべてコンパイル時)

```rust
// 静的に展開される (グラフには 3 ノード現れる)
for scale in [1.5, 2.0] {
    let up = n.LatentUpscaleBy(samples = latent, scale_by = scale)
    n.SaveImage(images = n.VAEDecode(samples = up, vae = ckpt.vae),
                filename_prefix = f"x{scale}")
}

// 条件もコンパイル時定数のみ。条件に応じた値は `if` 式で受け渡す
// (枝は字句スコープであり、枝内の `let` は外側を更新しない。現行仕様は spec §4・§5.2)
let image = if color_grade {
    n.ColorCorrect(image = image, saturation = 1.1, ...)
} else {
    image
};
```

- `for` の反復対象は **コンパイル時に確定するコレクション** のみ。
  `param` を回すことはできない (その場合はアプリ側で複数回キューする)。
- 整数範囲 `0..3` / `0..=2` も反復対象として使える。これは sugar ではなく
  `list<int>` の定数式として型検査・低下される (上限 256 件まで)。
  型の絞り込み `int<64..=2048>` とは別物 (型注釈側の表記)。
- 無制限ループは展開上限 (`#limit(unroll=256)`) を超えるとエラー (暴走防止)。

### 5.4 param / seed

- `param` はグラフの穴。型は primitive / combo / list のみ。**ソケット型は不可**。
- `seed` は専用型。`random` / `fixed(n)` / `increment(from)` を指定でき、
  アプリ側の `control_after_generate` 相当として manifest に記録する
  (JSON には送らない — フロントエンド専用機能のため)。
- generate のコントロール種別を宣言で明示する **widget 型** (`widget.*`) がある
  (詳細は [`08-generate-widgets.md`](08-generate-widgets.md) §6):
  `widget.checkbox<bool>` / `widget.color` / `widget.color_chart` /
  `widget.image` / `widget.audio` / `widget.video` / `widget.file` /
  `widget.select` / `widget.slider<float>` / `widget.number<int>` /
  `widget.text` / `widget.list<T>` / `widget.image_list` 等。
  値としては内側の型そのものとして使え、`.get()` で取り出すこともできる
  (どちらも同じ値)。種別と内側の型・既定値が合わない組み合わせは CCP0317。
- 色値 (`widget.color`) は文字列への暗黙変換を持たない。出力形式は
  `.to_str(fmt = "hex" | "0x" | "rgb" | "hsv" | ...)` で使用箇所ごとに決める。

### 5.5 Bypass / Mute の表現

```rust
@bypass(if = use_hires)   // コンパイル時に解決。bypass 時は同型の入力を素通し
@mute(if = false)         // mute 時はノードごと削除
```

GUI の bypass は「型が一致する入力を出力へ素通し」という暗黙の挙動なので、
言語では **明示的に型検査** できる (これは GUI に対する明確な優位点)。

### 5.6 モジュールと名前空間

- `use comfy.nodes as n` → 標準ノード。
- カスタムノードは配布元 (python_module / category) で名前空間を切る:
  `use pack.impact as impact` → `impact.FaceDetailer(...)`。
- 名前衝突はこれで解決。エイリアス必須。

### 5.7 node id の決定性と CSE

API JSON の id は文字列。**ソース上のパスから決定的に生成**する:

```
<graph名>/<呼び出しの字句パス>#<展開インデックス>
例: txt2img/KSampler#1, txt2img/for[2]/LatentUpscaleBy#0
```

- 同一ソース → 同一 id (再現性・キャッシュ効率)。
- 無関係な箇所の編集で他の id が変わらない (ハッシュではなくパス)。
- id 衝突時はサフィックス。

**CSE (共通部分式除去) は id とは別レイヤで行う。**
ComfyScript は object identity で重複排除するため「同一呼び出しを 2 回書くと 2 ノード」
になる (→ `docs/ja/agent/research/priorart-comfyscript.md` §7)。本言語では:

```
パス id を振る (ソースの同一性)
  ↓
(class_type, resolved_inputs) のハッシュが一致するノードを 1 つに併合
  ↓
代表 id = 最初に現れたパスの id。他はエイリアスとして記録 (hover で表示)
```

- **既定で CSE 有効**。`#[no_cse]` で個別に無効化できる (意図的に重複させたい稀なケース)。
- CSE 後も `origin: Span` を全エイリアス分保持し、LSP のホバーで
  「このノードは 3 箇所から共有されています」を出せるようにする。
- 併合は **定数まで含めた完全一致のみ**。`param` を含むノードは併合しない
  (実行時に別値になり得るため)。

### 5.8 文字列リテラル

最もよく使う型は `str` (プリミティブ。`STRING` 入力には定数として入る) で、
書式は Rust 風に揃えている。詳細な Q&A は [`human/faq.md`](../../human/faq.md) を参照。

- 通常文字列 `"..."`: エスケープ可 (`\n` `\"` `\\` `\u{...}` 等)。
  **実改行は入れられない** (CCP0103)。改行は `\n` で書く。
- raw string `r"..."` / `r#"..."#` / `r##"..."##`:
  エスケープなしでそのままの文字列。**実改行 (複数行) を含められる**ため、
  プロンプトやシェーダー等の長文埋め込みに使う。終端は `"` + 開きと同じ数の `#`。
  引用符を含めたい場合は `#` を挟む。raw string に補間は無い。
- f-string `f"..."`: 補間できるのはコンパイル時定数のみ
  (`for` 変数やリテラル)。`param` は埋め込めない (CCP0314)。
  実改行も不可。通常文字列と同じ。
- 結合 `+`: コンパイル時定数同士のみ (CCP0314)。実行時文字列演算は無い。

ファイル読み込み (read file / `include_str` 的なもの) は言語組み込みとして**無い**。
`.chanpuru` の意味論はコンパイル時完結で副作用を持たない。ファイルの読み込みは
ComfyUI ノード側 (`LoadImage` 等) で行い、テキストはリテラル埋め込みか
`str` 型 `param` で渡す (FAQ 参照)。

### 5.9 数値の四則演算 (コンパイル時定数)

`+` `-` `*` `/` `%` と単項 `-`、比較 (`==` `!=` `<` `<=` `>` `>=`) と
論理 (`&&` `||` `!`) は、**コンパイル時定数同士** でそのまま書け、
コンパイル時に定数へ折り込まれる (§5.8 の `str + str` 連結も同じ枠組み)。

- 被演算子になれるのは、リテラル、`let` で束縛した定数、`for` 変数、
  宣言の既定値式、定数引数で呼んだ `fn` の戻り値。
  例: `width = 256 * 2 + 512 / 2`、`fn doubled(x: int) -> int { x * 2 }` を
  `doubled(x = 512)` と呼ぶと `1024` に折り込まれる
  (`fn` 本体中のパラメータ演算はインライン展開時に判定されるため、
  実行時の引数で呼ぶと呼び出し側で CCP0314 になる)。
- 型規則: `int op int` は `int` (`/` は 0 方向への trunc 除算、
  `%` は除数の符号に合わせた剰余 — Python の `%` と同じ)。
  片側でも `float` があれば `float` に昇格する。
  浮動小数リテラルには指数表記 (`1.5e-3`、`1e3`) も使える。
- 折り込み後の値で widget のレンジ・列挙値検査を行う
  (`steps = 10000 * 2` は CCP0307 になる)。
- 範囲式の各辺も定数式でよい。`..` は二項演算子より弱く結合する
  (`0..2 * 2` は `0..(2 * 2)`、`0..n + 1` は `0..(n + 1)`)。
- **実行時値** (グラフ引数やノード出力) も数値四則演算 (`+` `-` `*` `/` `%` と
  単項 `-`) の被演算子にできる。実行時オペランドを含む演算は
  `ComfyMathExpression` ノードへ低下される (math ライブラリ関数と同じ経路):

```chanpuru
use comfy.nodes as n

let wide = width * 2 + 768
let latent = n.EmptyLatentImage(width = wide, height = 512, batch_size = 1)
```

  ただしコンパイル時定数が必須の文脈では実行時演算は使えない (CCP0314):
  `for` の反復対象・範囲式の辺・`if` 条件・f-string 補間など。
  比較 (`<` 等)・論理 (`&&` `||` `!`)・文字列結合 (`str + str`) も
  定数専用のまま (実行時値は CCP0314)。
  一方、基本 math ライブラリ (`math`) を明示的に使うこともできる:

  提供関数は `add` / `sub` / `mul` / `div` / `mod` (引数は `a` と `b`) と
  単項の `neg` (引数は `a`)。二項演算のため位置引数でも書ける
  (`math.mul(width, 2)`、キーワードとの混在も可)。オペランドは数値プリミティブ型のみ
  (`seed` 型は不可)。戻り値は両オペランドが `int` 系なら `int`、
  片側でも `float` 系なら `float` (`div` の `int` 結果は trunc 除算)。
  定数オペランドだけの呼び出しは折り込まれノードを作らず、実行時値を
  含む場合は `ComfyMathExpression` ノードへ低下される (スキーマに
  当該ノードが無い場合は CCP0503)。生の `n.ComfyMathExpression(...)`
  呼び出しも従来通り可能 (エスケープハッチ)。依存の考え方は
  [`06-stdlib.md`](06-stdlib.md) §6 を参照。
- 0 での除算・剰余、整数オーバーフロー、非有限 (inf / NaN) になる
  浮動小数演算は CCP0316 (定数評価の失敗) として報告される。

### 5.10 メンバーアクセスとメソッド

`.` の後に書ける名前はレシーバの型で決まる。エディタ (LSP / Web) は
`.` を打った時点で推論したレシーバ型から候補を提案し、メソッド名・
`fmt` 引数・形式値には hover と signature help も付く
(`tint.get().to_str(fmt = "0x")` のようなチェーンでも、各段の型を追う)。

| レシーバ | `.` の後に書けるもの |
|---|---|
| 複数出力ノードの戻り値（レコード） | フィールド（`output_name` 小文字化）。例: `ckpt.model` / `ckpt.clip` / `ckpt.vae` |
| レコード型の値（パラメータ・`let` 注釈・`fn` 戻り値） | フィールド名。例: `pt.x` |
| `widget.*` 型の値 | `.get()` のみ。内側の型をそのまま返す恒等メソッド（§5.4） |
| `widget.color` の値 / 色値（`color` 型） | `.to_str(fmt = ...)`。`widget.color` では `.get()` も可で、`tint.get().to_str(...)` と連鎖できる |

- `.to_str()` の引数は `fmt` のみで、値は定数文字列
  (`hex` / `hex_alpha` / `0x` / `0x_alpha` / `rgb` / `rgba` / `hsv` / `hsva`、
  未指定は `hex`)。形式の決め方は [`08-generate-widgets.md`](08-generate-widgets.md) §6。
- フィールド参照は大小文字を区別しない（`ckpt.Clip` でも解決する）。
- 単一出力ノードの値やプリミティブ型等にメンバーは無く、
  フィールドアクセスは CCP0313 になる。

---

## 6. 決定事項 (2026-12-09 ユーザー判断)

1. **構文: 案 A (Rust 風 + キーワード引数)** を採用。案 B / C は見送り (§4)。
2. **言語名と拡張子: 当初は ComfyFlow / `.cfl`** (Comfy Flow Language) で確定し、
   CLI 名は `cfl` とした。**2026-12-10 に ComfyChanpuru へ改名**:
   言語名 **ComfyChanpuru** / 拡張子 **`.chanpuru`** / CLI `comfyc`
   (LSP は `comfyc-lsp`、Web は `comfyc-web`、診断コードは `CCP0xxx`、
   環境変数は `$COMFYC_OBJECT_INFO`。旧 `$CFL_OBJECT_INFO` も移行用に受理する)。
   拡張子 `.chanpuru` を選んだ理由は衝突の少なさ: 旧 `.cfl` は IMVU の製品ファイル
   (FileInfo.com) として既に使用中で、`comfyc` の略として考えた `.ccp` も
   CopperCube / RIB iTWO / CodeCharge Studio の 3 用途で使用中だった。
   `.chanpuru` は FileInfo.com・File.org ともに既知の用途が無く、
   本地レジストリにも未登録だった。短い候補 (`.cmfy` / `.cpuru`) も未登録だが、
   固有名詞そのものの長い拡張子の方が将来の衝突確率が低く、識別性も高い。
3. **`graph` と `fn` の 2 種を置く。** `pub graph` はエントリポイント
   (param を宣言でき、グラフの根となる)、`fn` は再利用可能なヘルパ
   (コンパイル時にインライン展開される)。
4. **出力表現: 暗黙ルート + 末尾式 return の併用。** 出力ノード
   (`SaveImage` 等) の呼び出しが自動でグラフの根となり、ブロック末尾の式が
   `graph` / `fn` の戻り値になる。`pub graph` で出力ノードの呼び出しが一切無く、
   戻り値が `IMAGE` / `AUDIO` の場合は、対応する `PreviewImage` /
   `PreviewAudio` が自動でシンクとして合成される (`SaveImage` の明示呼び出しは
   不要)。それ以外の型では従来どおりシンクの明示が必要 (CCP0401)。

### 残る未決事項

5. エディタ内プレビュー: グラフをどう可視化するか (Mermaid / 自前 canvas)。
   M5 (生成アプリ) の検討時に判断する。

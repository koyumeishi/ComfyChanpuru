# 調査メモ: chanpuru 公式標準ライブラリ候補

> ステータス: 調査・検討(2026-12-14)。その後、§2.4 の名前空間整理
> (`comfy.nodes` 採用、`math`/`string` 裸の予約名)と §4.0 の拡充は
> 決定・実装済み。残りの候補は未着手の提案として残す。
> なお §4.1 の `comfy.size` 案は **不採用**(2026-12-14 決定): サイズ計算のような
> ドメインヘルパを `comfy.*` 配下の公式っぽい位置に置くこと自体が不適切であり、
> 必要なら言語標準 `math` のプリミティブの上に利用者側で組む形が前提となる。
> 関連: [`../design/06-stdlib.md`](../design/06-stdlib.md)(標準ライブラリ方針)、
> [`../spec/language.md`](../spec/language.md)(規範仕様)、
> [`priorart-comfyscript.md`](priorart-comfyscript.md)(ComfyScript 調査)。

---

## 1. 目的と前提

「chanpuru で便利になりそうな関数」を公式ライブラリとして何を提供すべきか。
ComfyUI でよく使われるワークフローの繰り返しパターンを根拠にする。
例として挙がった「画像サイズ比(aspect ratio)と解像度からピクセルサイズを
出力する関数」を中心に掘り下げ、周辺候補まで広げて優先順位を付ける。

前提として、現在の実装・仕様で確定していることは次の通り。

| 項目 | 現状 |
|---|---|
| ノードの再輸出 | `use comfy.nodes as n` の層1(`n.KSampler(...)` 等)は実装済み (旧名 `comfy.std` から 2026-12-14 改名) |
| 実行時四則演算 | `use math;`(`add/sub/mul/div/mod/neg` 等、§4.0 で拡充)が実装済み。定数は折り込み、実行時は `ComfyMathExpression` へ低下 |
| 合成関数ライブラリ | **まだ無い**。`.chanpuru` 配布の仕組み(モジュール解決・`pub`)は実装済み(spec §11)だが、同梱する公式合成関数は未着手 |
| 言語のステージング | `if`/`for`/文字列結合はコンパイル時定数のみ(例外: bool param の recipe トグル)。ノード出力・graph param は実行時値 |
| 展開 | `fn` はインライン展開(CSE・剪定あり)。サブグラフは増えない |
| 依存方針 | 06 §6 の判断: 依存は ComfyUI コアノードに限る。無い場合は CCP0503 |

つまり本メモの問いは「**どの合成関数を公式 `.chanpuru` モジュールとして同梱するか**」と、
「**言語に足りない純定数プリミティブ(`sqrt` 等)をどうするか**」の 2 つである。

---

## 2. エビデンス

### 2.1 リポジトリ内フィクスチャ(実 workflow 17 本・147 ノード)

`docs/research/fixtures/workflows/` を集計すると、内訳は大きく 3 系統だった。

| 系統 | 本数 | ノード | 備考 |
|---|---|---|---|
| 画像後処理ブループリント(明るさ・色調・ぼかし等) | 14 | 各 2〜12 | `GLSLShader` チェーン + `PrimitiveFloat` の exposer が中核 |
| LTX-2.3 画像→動画 | 1 | 46 | `SamplerCustomAdvanced`×2、`ComfyMathExpression`×4、`PrimitiveInt`×4 等 |
| default(AuraFlow txt2img) | 1 | 10 | `UNETLoader`+`CLIPLoader`+`VAELoader`+`ModelSamplingAuraFlow`+`KSampler` |

頻出ノード上位は `PrimitiveFloat`(39)、`GLSLShader`(14)、`CustomCombo`(7)、
`ComfyMathExpression`(6)、`PrimitiveInt`(5)、`CurveEditor`(4)、`CLIPTextEncode`(4)。
ただしこのフィクスチャ群は「公式ブループリント寄り」で、**ユーザーの定番
ワークフロー(SDXL txt2img+hires、inpaint、ControlNet、LoRA スタック等)の
分布としては偏っている**。本メモでは、フィクスチャの実測と、一般に知られた
定番ワークフローの知識(CLI のサンプル `txt2img`/`img2img`/`recipe_toggle` も含む)を
突き合わせて候補を出す。

### 2.2 object_info(1114 クラス)の内訳

`python_module` 別の主な内訳:

- `nodes`(コア基盤)65、`comfy_extras.nodes_custom_sampler` 37、
  `nodes_dataset` 35、`nodes_images` 23、`nodes_audio` 21、…(以下 `comfy_extras.*`)
- `comfy_api_nodes.*`(Kling 25、Tripo 25、Bria 24、ByteDance 22、Wan 20、BFL 20…)は
  パートナー API ノード群。これを公式合成関数の依存先にすると、API キーや
  プロバイダ都合が標準ライブラリに漏れるため **対象外** とする(06 §6 の原則の拡張)。

カテゴリでは `model/loaders` 38、`text` 29、`image` 22、`image/detection` 18、
`model/latent` 19、`image/transform` 15、`image/mask` 13、`video` 14 等が厚い。
つまり「ローダ」「テキスト符号化」「latent 操作」「画像変換」「マスク」が
コア側で最も整備されている領域であり、合成関数の置き場として素直に重なる。

### 2.3 決定的な既存ノード: `ResolutionSelector`

要望の例「アスペクト比と解像度からピクセルサイズを出す」は、実は ComfyUI コアに
既存のノードがある。

```
ResolutionSelector(comfy_extras.nodes_resolution)
  aspect_ratio: COMBO = "1:1 (Square)"
    options: 1:1 (Square), 2:3 (Portrait Photo), 3:2 (Photo),
             3:4 (Portrait Standard), 4:3 (Standard),
             9:16 (Portrait Widescreen), 16:9 (Widescreen), 21:9 (Ultrawide)
  megapixels: FLOAT = 1.0
  multiple: INT = 8
  -> INT width, INT height
```

説明文も "Calculate width and height from aspect ratio and megapixel target.
Useful for setting up Empty Latent Image dimensions." と明記されている。
これは「GUI ワークフローでこの計算が繰り返し必要だった」ことの証拠であり、
同時に公式ライブラリの設計方針を示唆する。

- **実行時値の経路**はこのノードに委譲すればよい(1 ノードで済む)。
- **定数経路**は `ResolutionSelector` を経由させずコンパイル時折り込みにしたい。
  GUI でも「512×512, 832×1216 のような定数寸法」が大半であり、折り込めれば
  ノード 0 個で `EmptyLatentImage` に直結する。

定数経路の式は `width ≒ sqrt(megapixels×10^6 × aw/ah)` を `multiple` の倍数に丸める
ものだが、**現在の chanpuru 定数演算には `sqrt` が無い**(§6 参照)。これが
本候補を「便利な小関数」から「言語プリミティブの検討を伴う案件」に変える。

関連して、サイズ周りには他にもコアノードが揃っている。

| ノード | 用途 | 備考 |
|---|---|---|
| `ImageScaleToTotalPixels` | 画像を総画素数(メガピクセル)目標にリサイズ | `resolution_steps` で丸め幅 |
| `ResizeImagesByLongerEdge` / `...ShorterEdge` | 長辺/短辺を基準にリサイズ | LTX ワークフローでも使用 |
| `GetImageSize` / `GetLatentSize` | 実行時に寸法を取り出す | `width,height,count` 等を返す |
| `ImageScale` / `ImageScaleBy` / `LatentUpscale` / `LatentUpscaleBy` | 寸法指定/倍率指定の拡大縮小 | 合成関数の下請け |

---

### 2.4 `comfy.std` の実態と名前空間の整理(追加検討)

前提をコードで確認したところ、`comfy.std` は「公式ノードの精選カタログ」ではない。

| 名前空間 | 実態 |
|---|---|
| `comfy.std` | **サーバの `/object_info` の鏡映**。`comfyc-schema::normalize_object_info` はマップの全エントリを無差別に正規化し(`python_module` は保持するだけ)、コンパイラはスキーマにある任意のクラスを `n.<Class>(...)` で受理する。したがって **カスタムノードパック(例: `custom_nodes.impact_pack`)も、パートナー API ノードも、ユーザーのサーバに載っていればそのまま `comfy.std` から呼べる**。フィクスチャの 1114 クラスに custom が無いのは、取得元サーバにカスタムパックが無かったためである |
| `comfy.math` | ノードではなく **コンパイラ組み込み**(`MATH_BUILTINS` 表)。意味論(floor-mod 等)は言語側で固定し、定数は折り込み、実行時は `ComfyMathExpression` へ低下する。つまり実態は「ComfyUI のもの」ではなく **言語独自の標準ライブラリ** |
| `comfy.*` 予約 | `comfy.std`/`comfy.math` 以外の `use comfy.foo` は CCP0203。`comfy.` 接頭辞自体がユーザー モジュール名に使えない |

この非対称性が名前の混乱の元である。整理の方向性として次を提案し、**2026-12-14 に
すべて決定・実装した**(いずれも未リリースのため破壊的変更が可能、というプロジェクトの
既存方針に乗る)。

1. **ComfyUI と直接関係のない言語独自の項目は `comfy.*` の下に置かない。**【実装済み】
   `math` は裸の予約名 `use math;` とし、`string` も同様に `use string;` とした。
   裸の予約名はユーザー モジュール名として使うことを禁止する(従来の `comfy.*` 予約と同方式)。
   エイリアス省略時の規則(最終要素がエイリアス)により `use math;` でそのまま `math.add(...)` と書ける。
2. **`comfy.*` は「ComfyUI 直結のもの」専用に残す。**
   ノード鏡映と、`comfy.size` のような ComfyUI ドメイン同梱ヘルパ(§4.1)を置く場所として接頭辞を維持する。
3. **`comfy.std` の改名。**【決定: `comfy.nodes` を採用し実装済み】
   実態が「サーバの全ノードの鏡映」である以上、`std`(精選された標準ライブラリという含意)は誤解を招くため、
   実態に正直な `comfy.nodes` を採用した。旧名は CCP0203 で明示診断する。

```chanpuru
use comfy.nodes as n;      // ノード鏡映(custom 含む。旧名 comfy.std)
use math;                  // 言語標準(組み込み)。旧 comfy.math
use string;                // 言語標準(§4.0)。新規
use comfy.size as size;    // 【不採用】公式っぽい位置への配置自体が不適切(§4.1)
```

---

## 3. 分類の枠組み: 提案する 3 層

候補を一律に並べるのではなく、**依存と評価タイミング**で層を分ける。

### 層 L0: 純定数・純計算(ノード 0 個)

コンパイル時定数だけで完結する関数。定数引数で呼べば結果も定数に折り込まれ、
`for` の上限・範囲式・寸法の検証など「定数必須の文脈」にもそのまま使える。
主な中身: サイズ計算、プリセット表、プロンプト文字列の組み立て、定数リスト処理。

- 実装形態: 純粋な `.chanpuru` の `fn`(ただし `sqrt` 等の不足プリミティブは §6 の通り
  コンパイラ組み込みが必要)。
- 価値: GUI では「毎回ノードを置いて値を埋める」作業が、テキストでは
  `let s = size.preset(aspect = "16:9", megapixels = 1.0);` で終わる。

### 層 L1: コアノード合成(インライン展開)

`comfy.nodes` のノード呼び出しを束ねる `pub fn`。展開後に見えるのは通常のノード群で、
コストは 0(06 §3 の原則通り)。「よくある subgraph の形」を関数として固定するのが役割。

- 実装形態: 同梱モジュールの `.chanpuru`(`pub fn`)。新しい Rust コードは原則不要。
- 対象ノードは `nodes` / `comfy_extras.*` のみに限る(§2.2 の原則)。
- 重要な制約: `fn` 引数は recipe の穴にならない。graph param を素通しさせる設計にしないと、
  「ライブラリ化したら generate 画面のフォームが出てこない」という事故が起きる。
  つまり L1 関数は **building block** として薄く保ち、パラメータは呼び出し側の
  graph param から渡せる形(既定値は持ってよいが上書き可能)が必須。

### 層 L2: パック(コミュニティ/カスタムノード依存)

Impact Pack の FaceDetailer、KJNodes、controlnet_aux 前処理、IPAdapter 等、
ComfyUI ユーザーの定番ワークフローはカスタムパック依存が避けられない部分が多い。
これらは公式同梱には入れず、将来のパッケージ機構(06 §4「将来: パッケージ」)で
配布する別レイヤとする。`.chanpuru` モジュールとして書けること自体は同じなので、
設計(関数シグネチャ)は L1 と共通の流儀でよい。

```
L0  純定数関数          ── ノードなし(折り込み)
L1  コアノード合成 pub fn ── nodes / comfy_extras.* のみ
L2  パック                 ── カスタムノード依存(公式同梱外)
```

---

## 4. 候補カタログ(優先順位付き)

評価軸: ①定番ワークフローでの頻出度 ②削減できるボイラープレートの量
③定数折り込みの可否 ④コアのみで完結するか ⑤型で安全化できるか。

### P0: 最初に同梱すべきもの

#### 4.0 `math` / `string` の拡充(最優先)

§2.4 の整理どおり、言語独自の標準ライブラリを先に固める。どちらも「定数では折り込み、
実行時はコアノードへ低下」という現行 `math` の方式を踏襲する。

**`math` 拡充候補**(現行: `add/sub/mul/div/mod/neg` の 6 関数、Rust の `MATH_BUILTINS` 表で管理):

| 関数 | 定数 fold | 実行時低下先(候補) | 備考 |
|---|---|---|---|
| `abs` / `min` / `max` / `clamp` | 可 | `ComfyMathExpression`(式言語の対応は要検証#1) | 06 §6 が「当面入れない」としたもの。サイズ計算・サンプリング共通の需要がある |
| `sqrt` | 可 | 同上(要検証#1) | `comfy.size` の定数経路に必須 |
| `floor` / `ceil` / `round` | 可 | 同上 | `round_to_multiple` 等の土台 |
| `gcd` / `lcm` | 可 | 無い可能性が高い → 実行時は CCP0314 | 整数専用。比の約分等 |
| `pow` | 可 | 同上 | 必要性は低め、ついで |

隣接候補として、現在「定数専用」の比較・論理演算の実行時化がある。
`ComfyMathExpression` は BOOLEAN 出力を持ち(`a > b` のような式が書ければ)、
`comfy_extras.nodes_logic` には `ComfyAndNode`/`ComfyOrNode`/`ComfyNotNode` が既存である。
実行時の比較結果を widget へ繋ぐ需要はあるが、`if` 条件には使えない(staged の原則は維持)ため、
優先度は上の純数値関数より下げる。また数値変換 `.to_int()`/`.to_float()` の低下先は現行
`ComfyMathExpression` の結果スロット選択だが、`ComfyNumberConvert`(`comfy_extras.nodes_number_convert`)
という専用ノードもあり、拡充時に併せて再検討するとよい。

**`string` 新設候補**(現行: 実行時文字列結合 `+` → `StringConcatenate` のみ。f-string は定数のみ):

`comfy_extras.nodes_string` には 15 ノードの文字列操作が揃っており、低下先は不足していない。

| 関数(提案名) | 下請けノード | 備考 |
|---|---|---|
| `join(list, delimiter)` | (定数 fold のみ) | 実行時リストは長さ不明のため対象外。定数リストは `for` + 結合で fold する |
| `format(f_string, values...)` 系 | `StringFormat` | 実行時 f-string の受け皿。ただし真理値の表記が Python 側(`True`)と食い違う問題があり、現行は見送り中。要否の判断が要る |
| `substring` / `length` / `trim` / `case` / `replace` | `StringSubstring` / `StringLength` / `StringTrim` / `CaseConverter` / `StringReplace` | 1 対 1 の薄いラッパで足りる。`.len` は現行定数専用だが、実行時版は `StringLength` で取れる |
| `contains` / `compare` | `StringContains` / `StringCompare` | BOOLEAN を返す。現行言語では実行時比較が無いため、文字列に関する述語として価値がある |
| 正規表現系 | `RegexMatch` / `RegexExtract` / `RegexReplace` | 強力だが、パターン検証の型付けが絡むため後回し |
| `split` | (コアにノード無し) | 定数文字列のみ fold で実装可能。実行時版は見送り |

実装形態は、純粋な同梱 `.chanpuru` ラッパで足りる部分が多い(定数引数での fold は
モジュール関数でも効く)。一方で `format` のように言語の意味論(真理値表記)を
決める必要があるものは `math` と同様にコンパイラ組み込み寄りの判断になる。
「どこまでを組み込み、どこからを同梱 `.chanpuru` とするか」の線引き自体も設計課題である。

#### 4.1 `comfy.size` — サイズ計算(**不採用**: 2026-12-14 決定)

> 本節は調査時点の検討記録として残す。結論として `comfy.size` は不要であり、
> 実装しない。理由: サイズ計算 (aspect 比と解像度からピクセルサイズ) は
> 汎用的な数値計算であって ComfyUI 公式の既存機能ではなく、`comfy.*` 配下に
> 置いて公式ライブラリであるかのような位置づけにするのは不適切。
> `ResolutionSelector` を使いたい場合は `comfy.nodes` 経由で直接呼び、
> 定数計算は言語標準 `math` (`sqrt` 等、§4.0 で実装済み) の上で利用者が組む。

要望例の深化版。3 つの入口を持つ。

要望例の深化版。3 つの入口を持つ。

```chanpuru
use comfy.size as size;

// (a) 定数プリセット: 折り込み。aspect は ResolutionSelector の語彙を再利用
let s = size.from_aspect(aspect = "16:9", megapixels = 1.0, multiple = 8);
// s.width / s.height はコンパイル時定数 -> EmptyLatentImage へ直接

// (b) 自由な比: aw:ah を数値で渡す。定数なら折り込み、実行時なら ResolutionSelector/数式へ
let t = size.from_ratio(aw = 3, ah = 4, megapixels = 1.5, multiple = 16);

// (c) 既存寸法の丸め・収まり: SD 系 latent の「8/16 の倍数」制約を吸収
let u = size.fit_within(max_w = 1024, max_h = 1024, aw = 16, ah = 9, multiple = 8);
let v = size.round_to_multiple(w = width, h = height, multiple = 8);
```

| 関数 | 入力 | 戻り値 | 定数時 | 実行時(provisional) |
|---|---|---|---|---|
| `from_aspect(aspect, megapixels, multiple=8)` | `str, float, int` | `{width: int, height: int}` | 折り込み(要 `sqrt`) | `ResolutionSelector` へ委譲 |
| `from_ratio(aw, ah, megapixels, multiple=8)` | `int,int,float,int` | 同上 | 折り込み(要 `sqrt`) | 数式ノード列(`sqrt` の可否に依存)または aspect 文字列化 |
| `from_pixels(w, h, multiple)` / `round_to_multiple` | `int,int,int` | 同上 | 折り込み(整数演算のみ) | `ComfyMathExpression` で可 |
| `fit_within(max_w, max_h, aw, ah, multiple)` | `int×4,int` | 同上 | 折り込み | 比が定数なら løs |
| `preset/family` (§4.10) | `str` | 寸法レコード | 表引き | — |

設計メモ:

- 戻り値はレコード(`{width, height}`)が自然。`ResolutionSelector` の出力名も
  `width,height` なので、そのまま受け渡せる。
- `aspect` の語彙は `ResolutionSelector` の選択肢文字列を正準とし、型検査でも
  候補として検証できる(列挙値エラー CCP0306 が効くのは文字列リテラルを渡す場合)。
- 「実行時 aspect」を graph param にしたい場合は、form 側で aspect を `DynamicEnum`
  にすれば `ResolutionSelector` に直接接続できる。`from_ratio` の数値実行時版は
  `sqrt` を `ComfyMathExpression` が受け付けるかに依存するため、まず `from_aspect` を本命にする(§6 の要検証事項)。
- 丸め方向(切り捨て/最近傍)と「総画素数が目標以下に収まるか」は
  `ResolutionSelector` の実挙動と突き合わせる必要がある(§7)。

#### 4.2 `math` 拡充の位置づけ

§4.0 に統合した。要点だけ再掲する: `comfy.size` の定数経路には `sqrt` と丸めが必須であり、
「**定数 fold 専用の組み込みとして追加**し、実行時低下は `ComfyMathExpression` の式言語が
対応する場合に限る(非対応なら CCP0314 に倒す)」という方針を提案する。
これにより「定数では速く、実行時は正直に失敗する」という一貫した意味論になる。
式言語の対応関数は object_info だけでは分からないため、本体 `nodes_math.py` の確認が前提(§7 #1)。

#### 4.3 `comfy.loader` — ローダのレコード化

ワークフローの頭部は「何をどうロードするか」でモデルファミリごとに形が違う
(default の UNET+CLIP+VAE、SD1.5 の `CheckpointLoaderSimple` 等)。
レコード型(`{model, clip, vae}`)で統一すると後続が書きやすくなる。

```chanpuru
pub fn from_checkpoint(ckpt_name: DynamicEnum)
    -> {model: MODEL, clip: CLIP, vae: VAE} { n.CheckpointLoaderSimple(...) }

pub fn flux(unet_name: DynamicEnum, clip_l: DynamicEnum, clip_t5: DynamicEnum, vae_name: DynamicEnum)
    -> {model: MODEL, clip: CLIP, vae: VAE} { /* UNETLoader + CLIPLoader(type="flux") + VAELoader */ }

pub fn auraflow(...) -> ...   // 上記 + ModelSamplingAuraFlow(model, shift=3.0)
```

価値は「ファミリごとの配線ミス(CLIP の type 間違い等)をライブラリ側に閉じ込める」こと。
型はレコードで明示し、呼び出し側は `ckpt.model` のようにフィールドアクセスする
(既存の複数出力レコードと同流儀)。

#### 4.4 `comfy.sample` / `comfy.text` — 符号化とサンプリングの基本骨格

`examples/txt2img.chanpuru` と `default_workflow` の共通骨格。

```chanpuru
pub fn encode_pair(clip: CLIP, positive: str, negative: str)
    -> {positive: CONDITIONING, negative: CONDITIONING}

pub fn sample(model: MODEL, positive: CONDITIONING, negative: CONDITIONING,
              latent: LATENT, seed: seed,
              steps: int = 20, cfg: float = 7.0,
              sampler_name: str = "euler", scheduler: str = "normal",
              denoise: float = 1.0) -> LATENT   // KSampler の薄いラッパ

pub fn decode(latent: LATENT, vae: VAE) -> IMAGE        // VAEDecode
pub fn decode_tiled(latent: LATENT, vae: VAE, tile_size: int = 512, overlap: int = 64) -> IMAGE
```

単独では「ただの別名」に見えるが、価値は 3 つある。

1. 既定値の置き場が 1 箇所になる(20/euler/normal/1.0 等の「普通の初期値」)。
2. `encode_pair` のような複合は、far 側で毎回 2 ノード書く手間と接続ミスを消す。
3. ファミリ別プリセット(§4.10)と組み合わせる入口になる。

注意: `sample` は引数が多いので、ファミリプリセットを「既定値表」として持たせ、
「`txt2img` メガ関数」は作らない(§3 の building block 原則)。

#### 4.5 `comfy.latent` — 空 latent と変換

```chanpuru
pub fn empty(width: int, height: int, batch_size: int = 1) -> LATENT
    // EmptyLatentImage を基本とし、family 引数で EmptySD3/EmptyFlux2 に切替(定数分岐)

pub fn from_image(image: IMAGE, vae: VAE) -> LATENT          // VAEEncode
pub fn from_image_tiled(image: IMAGE, vae: VAE, tile_size: int = 512, overlap: int = 64) -> LATENT
pub fn upscale_by(latent: LATENT, scale_by: float, method: str = "nearest-exact") -> LATENT
pub fn upscale_to(latent: LATENT, width: int, height: int, crop: str = "disabled") -> LATENT
pub fn repeat(latent: LATENT, amount: int) -> LATENT         // RepeatLatentBatch
pub fn concat(a: LATENT, b: LATENT) -> LATENT                // LatentBatch
```

06 §3.3 が既に「型変換ヘルパ」として `latent_to_image` / `image_to_latent` 等を
挙げており(LSP の修正候補生成と接続する構想)、本メモの `from_image` 等は
その具体化である。命名は 06 の表に合わせて調整するとよい。

#### 4.6 hires fix(`comfy.sample` の合成関数)

06 §3.2 のスケッチが既にある通り、定番中の定番。1 パス目 → latent 拡大 →
2 パス目(denoise 低下)という形を関数化する。

```chanpuru
pub fn hires_fix(model: MODEL, positive: CONDITIONING, negative: CONDITIONING,
                 latent: LATENT, seed: seed,
                 steps: int = 20, cfg: float = 7.0, denoise: float = 0.55,
                 scale: float = 2.0) -> LATENT
```

`examples/recipe_toggle.chanpuru` は「bool トグルで LatentUpscaleBy を出し入れする」
形で既にこのパターンを graph レベルで実現しており、関心は高いことがうかがえる。
画像拡大 + 再エンコード版やモデル拡大版は P1(§4.11)とし、latent 版を本命とする。

#### 4.7 img2img の往復(`comfy.sample`)

`examples/img2img.chanpuru` の骨格(encode→sample(denoise)→decode)を関数化する。
「入力画像 + vae + prompt + denoise → 画像」という形は、inpaint の下準備や
upscale 後の再描画にも使い回せる。

#### 4.8 `comfy.image` — 画像の基本操作と保存

```chanpuru
pub fn load(path: DynamicEnum) -> {image: IMAGE, mask: MASK}   // LoadImage の素通し
pub fn scale_by(image: IMAGE, factor: float, method: str = "nearest-exact") -> IMAGE
pub fn scale_to(image: IMAGE, width: int, height: int, crop: str = "disabled") -> IMAGE
pub fn scale_to_pixels(image: IMAGE, megapixels: float, steps: int = 1) -> IMAGE  // ImageScaleToTotalPixels
pub fn size_of(image: IMAGE) -> {width: int, height: int, count: int}             // GetImageSize
pub fn save(image: IMAGE, prefix: str) -> IMAGE                                    // SaveImage
pub fn preview(image: IMAGE) -> IMAGE                                              // PreviewImage
```

`examples/helpers.chanpuru` と `examples/multi_file/image_ops.chanpuru` は
既に `scale_by` の `pub fn` 化を実演しており、公式化はその延長で自然。

#### 4.9 `comfy.prompt` — 文字列プリセット(L0)

実行時文字列結合は言語側で `StringConcatenate` へ低下するようになったため
(2026-12-14)、`comfy.prompt` の役割は「結合」ではなく「**正準な断片の表**」である。

- 画質タグのサフィックス/プリフィックス
  (`"high quality, detailed"` 等。`examples/shared_lib/prompt_ops.chanpuru` の実演例がある)
- モデルファミリ別の negative テンプレート(SD 系の定番文、Flux の空文等)
- プロンプト重み付け構文((word:1.2) 等)はエンコーダ依存のため薄く保つ

定数文字列の表として持てば、呼び出し側では `prompt + ", " + quality` のように
言語の `+` と組み合わせられ、引数が定数なら折り込みも効く。

#### 4.10 `comfy.preset` — モデルファミリ別プリセット表(L0)

「ファミリごとに普通の設定」をレコードで返す定数関数群。
GUI ワークフローでは結局ファイルを開いて数値を写す作業が繰り返されている。

```chanpuru
pub fn model(family: str) -> {steps: int, cfg: float, sampler_name: str,
                              scheduler: str, width: int, height: int}
    // "sd15" / "sdxl" / "flux" / "sd3" / "z-image-turbo" 等を定数 if で分岐
```

例: SD1.5 ≒ 512²/20 steps/euler/cfg 7、SDXL ≒ 1024 級/25/dpmpp_2m/karras/cfg 5〜8、
Flux ≒ 1024²/20/euler/cfg 1(+ shift)、turbo 系 ≒ 低 steps/cfg 1。
数値そのものは「出発点」でしかないが、表が 1 箇所にあるだけで
新規ワークフローの書き出しが速くなる。`comfy.size` の寸法表とも接続する。

#### 4.11 `comfy.mask` / inpaint・outpaint 準備

inpaint ワークフローの boilerplate は手順の固定が価値になる。

```chanpuru
pub fn prepare_inpaint(positive: CONDITIONING, negative: CONDITIONING, vae: VAE,
                       image: IMAGE, mask: MASK)
    -> {positive: CONDITIONING, negative: CONDITIONING, latent: LATENT}
    // InpaintModelConditioning の 3 出力をレコードで返す

pub fn grow(mask: MASK, expand: int, tapered: bool = true) -> MASK     // GrowMask
pub fn feather(mask: MASK, left: int, top: int, right: int, bottom: int) -> MASK  // FeatherMask
pub fn from_channel(image: IMAGE, channel: str) -> MASK                // ImageToMask(channel 名の正準化)
pub fn to_image(mask: MASK) -> IMAGE                                   // MaskToImage
pub fn outpaint_pad(image: IMAGE, pad: int, feathering: int = 40) -> {image: IMAGE, mask: MASK}
    // inpaint の前処理として ImagePadForOutpaint
```

06 §3.3 の変換ヘルパ(`image_to_mask`/`mask_to_image`)と重なる部分はそちらに寄せ、
本節は「inpaint の手順固定」に絞る。

#### 4.12 LoRA スタック(定数リスト展開)

```chanpuru
// 定数リスト {name, strength} を for で畳む。実行時リストは長さ不明のため対象外(CCP0314)
pub fn stack_loras(model: MODEL, clip: CLIP,
                   loras: list<{lora_name: str, strength_model: float, strength_clip: float}>)
    -> {model: MODEL, clip: CLIP}
```

GUI では `LoraLoader` を数珠状に繋ぐのが定番で、chanpuru の強み
(定数 `for` 展開 + レコード) が最も効く場面の 1 つ。`@limit(unroll)` の過剰展開に注意。

### P1: 次点

| 候補 | 下請けノード | メモ |
|---|---|---|
| モデル拡大 upscale | `UpscaleModelLoader`+`ImageUpscaleWithModel` | ESRGAN 系の定番手順。2x/4x の区別はモデル側 |
| hires の画像版 | `ImageScaleBy`+`VAEEncode`+2 パス | latent 版と対になる。VRAM と画質のトレードオフを doc に |
| ControlNet 適用 | `ControlNetLoader`+`ControlNetApplyAdvanced` (+`SetUnionControlNetType`) | strength/start/end の既定値(0〜1)を隠す。前処理(canny 抽出等)はカスタムパック(L2) |
| conditioning 変換 | `ConditioningConcat`/`ConditioningAverage`/`ConditioningZeroOut`/`ConditioningSetTimestepRange` | 時刻範囲付きの条件付け(アニメ系ワークフローで頻出)を薄くラップ |
| 画像合成・分割 | `ImageCompositeMasked`、`JoinImageWithAlpha`、`SplitImageChannels`、`ImageStitch` | レコードの `{r,g,b,a}` 等で返すと型が効く |
| クロップ/パッド | `ImageCropV2`(crop_region)、`PadImageNode`、`CenterCropImages` | detailer 系の下準備。L2 の FaceDetailer と接続しやすい形に |
| 後処理の単品 | `ImageBlur`/`ImageSharpen`(MATCHTYPE)、`AdjustBrightness`/`AdjustContrast` | フィクスチャのブループリント群の単品版。MATCHTYPE の型付けは要検証(§7) |
| バッチ操作 | `BatchImagesNode`、`RebatchImages`、`RebatchLatents` | 実行時リストは扱えないため、関数の引数は単体ノード出力が基本 |
| モデル調整 | `FreeU`、`ModelSamplingAuraFlow`(単体としても) | `comfy.loader` の auraflow 版と共通化 |

### P2 / L2(パック候補・公式同梱外)

- **FaceDetailer / Adetailer**(Impact Pack): 顔修復付きワークフローは事実上の定番だが
  カスタムパック依存。パッケージ機構が来たら最有力のパック候補。
- **KJNodes 系**: リサイズ、プロンプトスケジュール、バッチユーティリティ等。
  ただし `ResolutionSelector` 等コアで代替できる部分は L0/L1 に寄せる。
- **controlnet_aux 前処理**(canny/depth/openpose/lineart 等): ControlNet 適用とセットで欲しくなる半分。
- **Ultimate SD Upscale 系タイルアップスケール**: tiled VAE(P0)では代替しきれない高解像度需要。
- **IPAdapter 系**: 画像プロンプト。コアに同等物がないためパック向き。
- **動画パイプライン全体**(LTX の 46 ノード等): モデル固有性が高く、
  公式合成関数にはせず **example recipe** として置くのが妥当(§5)。

---

## 5. 動画(フィクスチャ LTX-2.3)から

LTX ワークフロー(46 ノード)は「2 パス `SamplerCustomAdvanced` + latent アップサンプラ」
という固有構造であり、関数化するなら部品に分解すべきものと、モデル固有で残すべきものが混ざる。

- 部品化に向く: 寸法・尺の計算(`EmptyLTXVLatentVideo(width,height,length,batch)`、
  `length ≒ seconds × fps` の定数/実行時換算)、`CreateVideo`/`SaveVideo` の薄いラッパ、
  `ResizeImagesByLongerEdge` の入口。
- 部品化に向かない: `LTXVImgToVideoInplace`、`LTXVConcatAVLatent` 等のモデル固有配線、
  音声 latent の結合・分離。これらは example recipe に留める。
- 示唆: `ComfyMathExpression` が 4 個、`PrimitiveInt` が 4 個現れることからも、
  動画系では「尺と寸法の計算」が GUI でも繰り返し手書きされている。
  `comfy.size` の実行時経路と `math` がここでも効く(`length = seconds * fps` のような
  素朴な換算は定数なら折り込み、param なら数式ノードで済む)。

結論として動画は P1 の薄いラッパ(`comfy.video`: 空 latent、`create/save`)までを公式とし、
パイプラインは recipe 例として育てる二段構えを提案する。

---

## 6. 前提となる言語側の検討事項

公式ライブラリの話だが、次の 2 点は言語/コンパイラ側の判断が先に要る。
(2026-12-14 時点で **1 は採用・実装済み、2 の (a)(c) も採用・実装済み**。(b) の
同梱解決は `comfy.size` 等のドメインライブラリ着手時に必要になる。)

1. **`math` に定数プリミティブを追加するか**(§4.0)【採用・実装済み】
   ComfyUI 本体の `nodes_math.py` を確認したところ、式言語 (simpleeval) は
   `abs`/`min`/`max`/`sqrt`/`floor`/`ceil`/`round`/`pow`/`log*`/`sin`/`cos`/`tan` 等を
   受け付けるため、定数 fold と実行時低下の両方で提供した。
   `gcd`/`lcm` は式言語に無いため定数専用 (実行時は CCP0314)。
2. **名前空間の整理と同梱モジュールの解決**(§2.4)
   (a) 言語独自項目を裸の予約名(`math`、`string`)へ移す【実装済み】。
   (b) `comfy.*` は ComfyUI 直結専用に残し、同梱 `.chanpuru` 探索ルートとして解決できるようにする
   (`use comfy.size as size;` のため。`comfyc-project` の解決に同梱ディレクトリを 1 つ足す程度)【未着手】。
   (c) `comfy.std` の改名【決定: `comfy.nodes` を採用し実装済み】。

---

## 7. 要検証リスト(着手前に潰すこと)

| # | 項目 | 方法 |
|---|---|---|
| 1 | `ComfyMathExpression` の式言語が `sqrt/abs/min/max/power` 等の関数を受け付けるか【確認済み: simpleeval の `MATH_FUNCTIONS` に全て含まれる】 | ComfyUI 本体 `comfy_extras/nodes_math.py` のソース確認 |
| 2 | `ResolutionSelector` の丸め方向(切り捨て/最近傍)と複数選択時の総画素【確認済み: `total = MP * 1024^2`、`round(ratio*scale/multiple)*multiple` (Python round)] | 本体 `nodes_resolution.py` のソース確認 |
| 3 | `ImageBlur`/`ImageSharpen` の `COMFY_MATCHTYPE_V3` 出力が chanpuru の `fn` シグネチャでどう型付けできるか(IMAGE→IMAGE と MASK→MASK の両対応) | 小さな検証グラフで型検査を通してみる |
| 4 | `EmptyLatentImage`/`EmptySD3LatentImage`/`EmptyFlux2LatentImage` の選択を family 文字列の定数分岐で安全に行えるか | `comfy.latent.empty` の試作 |
| 5 | bool graph param を `fn` に渡して関数内で `if` 分岐した場合、recipe トグルとして認識されるか | §5.2 の例外範囲の確認(認識されなければ graph 側で分岐する設計に寄せる) |
| 6 | LoRA スタックのような定数リスト + レコード要素の `for` 展開の上限とエラー表示 | `@limit(unroll)` との組み合わせ検証 |

---

## 8. 推奨する着手順序

| 段階 | 内容 | 備考 |
|---|---|---|
| Phase 0 | 要検証 #1/#2 を潰す。`math` 拡充と `string` 新設を設計する(§4.0)。名前空間の整理(§2.4/§6-2: 裸の予約名への移行、`comfy.nodes` 改名)【完了・決定済み】 | 以後の土台。言語側の判断が先 |
| Phase 1 | `math`/`string` 拡充の実装【完了(2026-12-14)】。続けて `comfy.size`、`comfy.prompt`、`comfy.preset`(L0)【未着手】 | `comfy.*` 同梱解決(§6-2)の仕組み込みとセット |
| Phase 1.5 | `comfy.loader`、`comfy.latent`、`comfy.sample`(encode/sample/decode/hires/img2img)、`comfy.image`、`comfy.mask` の基本形(L1) | |
| Phase 2 | LoRA スタック、ControlNet、モデル拡大、conditioning 変換、合成・分割、後処理単品(§4.11 P1) | 検証 #3/#6 の結果を反映 |
| Phase 3 | `comfy.video` の薄いラッパ、プリセット表の拡充 | LTX 等の recipe 例と並走 |
| 以後 | パッケージ機構(06 §4)に合わせて L2 パック(Impact/KJ/controlnet_aux/IPAdapter)をコミュニティ配布 | 公式同梱には入れない |

検証方法の提案: 各モジュールに「最小の使用例 `pub graph`」を持たせ、
フィクスチャ `object_info.json`(1114 クラス)で `cargo test` のコンパイルゴールデンに載せる。
既存の `crates/comfyc-cli/tests/templates.rs` の流儀に合わせれば、CI で同梱ライブラリの
ドリフトを検知できる。

---

## 9. まとめ

- 「aspect 比と解像度からピクセルサイズ」要望は局所的な小関数ではなく、
  `ResolutionSelector` というコア既存ノードの存在に裏付けられた、
  **L0(定数折り込み)と実行時委譲を両立させる `comfy.size`** の設計問題である。
  鍵だった `sqrt` は Phase 0 で `math.sqrt` として実装済み
  (`ResolutionSelector` の式は `round(w_ratio * sqrt(MP * 1024^2 / (w_ratio*h_ratio)) / multiple) * multiple`)。
  ただし `comfy.size` というモジュール自体は不採用 (§4.1)。
- 公式ライブラリの本命は「便利関数 100 個」ではなく、
  **ローダ・符号化・サンプリング・latent・hires・inpaint 準備・LoRA スタック**
  という定番ワークフローの骨格を、型付きレコードで返す薄い building block 群である。
- ただし着手順は、ComfyUI 依存の合成関数より先に **言語標準の `math`/`string` 拡充**
  (§4.0) と **名前空間の整理**(§2.4)を置く。`math` は既にコンパイラ組み込みとして
  実装された言語独自ライブラリであり、`string` には `nodes_string` の
  15 ノードという低下先が揃っている。名前は「ComfyUI 直結は `comfy.*`、
  言語独自は裸の予約名(`math`/`string`)」に寄せることを提案し、採用・実装した。
- カスタムパック依存(Impact 等)とモデル固有パイプライン(動画全体)は公式同梱の外に置き、
  パッケージ機構と recipe 例で受ける二段構えが、06 §6 の依存方針とも整合する。

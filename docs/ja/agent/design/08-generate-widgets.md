# 08. generate 用 input widget 設計

> **v2.0 以降、言語側の明示指定は `widget.*` 型ではなく `@ui(...)` ヒント +
> プリミティブ型 `color` である (規範: [`reference/language.md`](../../reference/language.md) §7)。
> 本書 §6 の型コンストラクタ記法と `.get()` は廃止された。descriptor の
> 形式は不変であり、§1〜§5 の descriptor 仕様は現行のまま有効である
> (issue #40 で recipe.json は廃止し、descriptor がその後継)。
> 固定種別に無いユーザー定義ウィジェット (`@ui(custom, ...)`) は
> [`10-custom-widgets.md`](10-custom-widgets.md) を参照。**
>
> ステータス: 実装済み（明示 widget 型による決定的指定 + generate の
> checkbox / list / image / color / color chart 対応。推定は撤去済み）。
> 前提資料: [`03-json-format.md`](03-json-format.md) §4 (descriptor)、
> [`02-architecture.md`](02-architecture.md) §7.2 (param が UI 生成の唯一の情報源)。

---

## 1. 背景と課題

`/generate` ページは descriptor の `params` からフォームを自動生成する。従来は
`type.kind`（str / int / enum / …）から JS がウィジェットを推定し、色・画像に
ついては**パラメータ名・既定値・使用先入力名の heuristic**（色は名前や既定値の
パース、画像は拡張子・クラス名・入力名）に頼っていた。問題点:

1. **推定が名前依存** — `bg: str = "#000000"`（使用先は COLOR widget）のような
   本来色であるはずの欄が、名前が `color` を含まないと色 UI にならない。
2. **checkbox / list の prompt 形状が壊れる** — compile 済みの既定値は
   正しくても、変換せずに素の入力値を patch すると:
   - list: ComfyUI API では素の配列は「リンク `[id, slot]`」を意味するため、
     リテラル list は `{"__value__": [...]}` ラップが必須（03 §2.2-7）。
     JS が集めた配列をそのまま patch すると実行時検証で落ちる。
   - bool-enum（`enable`/`disable` 等の 2 値 COMBO を bool 吸収した widget）:
     言語では `bool`、prompt/workflow では `"enable"` 等の文字列が正
     （01 §3.2.2）。定数リテラルは lowering で変換されるが、**param の既定値・
     generate からの bool 値は変換されず** prompt に `true` が入って
     サーバ検証（combo 値は options に属すること）で落ちる。
3. **workflow.json との互換性** — `widgets_values` は位置依存の配列であり、
   「generate 専用の複合ウィジェット」を足すと順序がずれ、GUI で開いたときに
   全 widget の値が後ろ倒しに割り当てられて壊れる（§4）。

## 2. 方針: 宣言だけで決める（推定はしない）

名前・既定値・使用先クラス名などからの推定は撤去した。コントロール種別は
(a) 明示 widget 型（§6）が最優先、(b) 無ければ宣言型（kind）からの写像だけで
決まる。descriptor param の `type` はそれをそのまま伝える:

| フィールド | 意味 |
|---|---|
| `kind` | 宣言型の種別 (`bool` / `color` / `str` / `int` / `float` / `seed` / `enum` / `list`) |
| `widget` | コントロール種別 (`checkbox` / `color` / `file` / `select` / `slider` / `number` / `text` / `seed` / `list`) |
| `on` / `off` | bool-enum の on/off 文字列（全使用箇所で同一のときだけ。値の符号化のために必要） |
| `format` | color の出力形式（`.to_str(fmt = ...)` の指定。未指定は `"hex"`） |
| `media` | file の種別 (`"image"` / `"audio"` / `"video"` / `"file"`) |
| `element_widget` | list 要素の widget (`"color"` / `"file"`)。要素種別は既存の `element_kind` |

宣言型からの写像（明示 widget 型が無い場合）:

- `bool` → checkbox（`bool_map` が全使用箇所で同一なら `on`/`off` を載せる）
- `enum` → select / `str` → text / `seed` → seed
- `int` / `float` → 範囲（min/max）があれば slider、無ければ number
- `list<T>` → list 編集器（`list<bool>` は要素ごとに checkbox）

明示 widget 型による上書き:

- **checkbox**: `widget.checkbox`（on/off の符号化は宣言型の場合と同じ規則）
- **color**: `widget.color`（色ピッカー。出力形式は §6 の `.to_str()`）
- **file / media**: `widget.image` / `widget.audio` / `widget.video` /
  `widget.file`、リスト版は `widget.image_list` 等
- **color chart**: `widget.color_chart`（要素ごとにスウォッチ入力）
- **slider / number / select / text / list**: 宣言型からの写像の明示版

JS は descriptor の `widget` / `media` / `element_widget` だけを見て表示する
（フォールバック推定は無い）。

## 3. ウィジェット対応表

| language param 型 | descriptor `kind` | `widget` | generate のコントロール | prompt.json の値 | workflow.json の `widgets_values` |
|---|---|---|---|---|---|
| `bool` → BOOLEAN widget | `bool` | `checkbox` | checkbox | `true` / `false` | `true` / `false` |
| `bool` → bool-enum widget | `bool` | `checkbox` + `on`/`off` | checkbox（ラベルに on/off 語） | `"enable"` 等の文字列 | 同じ文字列 |
| `widget.color`（`.to_str()` なしでは接続不可） | `color` + `format` | `color` | テキスト + ネイティブ色ピッカー | `.to_str(fmt)` の形式（既定 hex） | 正規化済み hex（フロントエンドの COLOR widget 形式） |
| `str` → multiline STRING | `str` + `multiline` | `text` | textarea | 文字列 | 文字列 |
| `DynamicEnum` → COMBO | `enum` | `select` | プルダウン | 選択文字列 | 選択文字列 |
| `widget.image` 等 → COMBO / STRING | `enum` / `str` + `media` | `file` | ファイル選択+upload+プレビュー | ファイル名 | ファイル名 |
| `int` / `float`（範囲あり） | `int` / `float` | `slider` | slider + 数値欄 | 数値 | 数値 |
| `int` / `float` / `seed` | `int` / `float` / `seed` | `number` / `seed` | 数値欄（+ 🎲 / randomize） | 数値 | 数値（+ `"randomize"` は control_after_generate 時） |
| `list<T>` → list widget | `list` | `list` | 要素ごとの編集器 | `{"__value__": [...]}` | 素の配列 `[...]` |
| `widget.color_chart` | `list` + `element_widget:"color"` | `list` | color chart（スウォッチ列） | `{"__value__": ["#…", …]}` | 素の配列 |
| `list<bool>` / `widget.list<bool>` | `list` + `element_kind:"bool"` | `list` | 要素ごとの checkbox | `{"__value__": [true, …]}` | 素の配列 |
| `widget.image_list` 等 | `list` + `element_widget:"file"` + `media` | `list` | 要素ごとのファイル選択/upload/プレビュー | `{"__value__": ["a.png", …]}` | 素の配列 |

prompt への変換責任:

- **コンパイル時** (`comfyc-emit`): schema を持つ emit 経路
  （`to_prompt_json_with_schema`）が、使用先 widget の `bool_map` を見て
  param 値（既定値または置換後の入力値）を on/off 文字列へ変換する。
  list は従来通り `__value__` で包む。issue #40 で毎回入力値つき再 compile に
  なったため、既定値 compile と実行の両方をこの経路が担う。
- **values 正規化** (`comfyc-graph::lower::parse_param_values` と Web 実行経路):
  入力値は宣言型・範囲で検証され、color は正規化 hex、list は要素列へ変換され、
  seed の `control:"randomize"` はサーバが採番する。変換は上の compile 経路が
  descriptor に従って行う (JSON patch は無い)。

## 4. workflow.json 互換性の問題点と対策

`widgets_values` は **宣言順の位置依存配列**で、名前が無い。したがって:

1. **要素数を変えてはいけない**。generate 専用ウィジェット（swatch や複合
   入力）を足しても、それは「1 param = 1 widget 入力」の値の**表示形式**で
   あって、エントリの増減ではないこと。color chart（list の要素編集）も
   list 値 1 エントリのまま。
2. **順序を変えてはいけない**。emit は schema の `input_order` 順で組み立てる
   既存規則を維持する（`control_after_generate` の `"randomize"` 挿入を含む）。
3. **値の JSON 型が widget の期待と一致すること**。bool は bool-enum では
   文字列、COLOR は hex 文字列、list は素の配列（workflow ではラップしない）。
   既存の `graph_const_to_widget` の変換規則と表を合わせる。
4. **表現できない widget は位置を空けて占める**。CURVE 等の socketless
   オブジェクト widget は言語・generate とも未対応であり、workflow では
   `null` プレースホルダが入る（位置ずれ防止のための既存方針）。
   フロントエンドが `setValue(null)` を安全に扱うかは未検証の既知リスクであり、
   generate widget の対象外として明記する。
5. **リンク入力（autogrow 展開含む）は param の対象外**。`list<T>` param は
   AUTOGROW 入力へは渡せずリテラルでのみ書ける（言語仕様。list 編集器の
   対象は list 値 widget のみ）。この制約は descriptor でも変えない。

## 5. 互換性について

本プロジェクトは未リリースの開発段階であり、後方互換性のための
フォールバック（旧 recipe 向け heuristic、旧 JS 向けの冗長フィールド等）は
持たない。descriptor のフィールドは現行仕様のみを書き、値は宣言から
決定的に導かれる。

- 同一 param が BOOLEAN widget と bool-enum widget の両方に使われる場合、
  prompt 上の値形式が両立しない（bool か文字列か）。その場合は `on`/`off` を
  載せず bool のままにする（曖昧な変換をしない）。workflow 側は使用箇所ごとに
  変換されるためそちらは正しい。

## 6. 明示 widget 型（決定的指定）

推定は名前・既定値・使用先に依存するため、同じ宣言でも表示が変わりうる。
そこで言語側に明示 widget 型を用意し、**宣言がコントロールをそのまま決める**。
プレーンな型のパラメータも §2 の写像（宣言型のみに依存）で決まり、推定は無い:

```chanpuru
pub graph g(
    outline: widget.checkbox<bool> = true,          // checkbox
    tint: widget.color = "#ffffff",                 // 色コントロール (hex)
    src: widget.image = "photo.png",                //画像ファイル選択
    pal: widget.color_chart = ["#ff0000", "#00ff00"], // 色見本 (スウォッチ列)
    level: widget.slider<float<0.0..=1.0>> = 0.5,   // slider
    count: widget.number<int> = 3,                  // 数値欄
) -> Image { ... }
```

- 書式: `widget.<種別>`（省略形。内側の型は種別から決まる）と
  `widget.<種別><型>` の両対応。種別は `checkbox` / `color` / `color_chart` /
  `image` / `audio` / `video` / `file` / `select` / `slider` / `number` /
  `text` / `list` / `image_list` / `audio_list` / `video_list` / `file_list`。
- widget 型の値は内側の型としてそのまま使え（透過ラッパー）、使用箇所で
  明示したい場合は `.get()` で取り出せる。どちらも同じ値であり、`.get()` は
  恒等（引数不可）。
- 検証（CCP0317）: 種別と内側の型の組み合わせ（例 `widget.checkbox<str>`）、
  `slider`/`number`/`list` の型引数省略、既定値が種別に合わない場合
  （色でない文字列、拡張子の不一致など）をコンパイル時に弾く。
- descriptor では `Param.widget`（種別名）として記録され、emit は宣言型からの
  写像（§2）を種別指定で上書きして `widget` / `media` / `element_widget` /
  `format` を決める。生成側の JS に推定フォールバックは無い。

### 色の出力形式は chanpuru 側で決める

色には `#ffffff` / `0xffffff` / `hsv(...)` など複数の文字列形式がある。
widget 側で形式を推定・自動変換はせず、**使用箇所で `.to_str(fmt = ...)` を
呼んで形式を宣言する**（未指定は `"hex"`）:

```chanpuru
let overlay = n.TextOverlay(color = tint.get().to_str(fmt = "0x"), ...)
```

- `widget.color` の値は色値型であり、文字列への暗黙変換は無い
  （`.to_str()` なしで文字列 widget へ渡すと型不一致になる）。
- 形式名は定数文字列でなければならない。対応形式は
  `hex` / `hex_alpha` / `0x` / `0x_alpha` / `rgb` / `rgba` / `hsv` / `hsva`。
- エディタのヒント: LSP / Web エディタはレシーバの型からメンバーを提案する
  (`tint.` → `get` / `to_str`、`tint.get().` → `to_str`、他の `widget.*` は
  `get` のみ)。`.to_str(` の後は `fmt` 引数名、`fmt = "` の後は形式名が
  候補に出て、メソッド名・`fmt`・形式値には hover と signature help が付く
  (実装は `comfyc-lsp` の `features`、言語仕様は
  [`01-language.md`](01-language.md) §5.10)。
- lowering は形式を使用箇所（`InputValue::Param.format`）とパラメータ宣言
  （`Param.format`）に記録する。同一パラメータを異なる形式で使う場合は
  CCP0317（曖昧な宣言を許さない）。
- generate の色ピッカーは正規化済み hex を編集するだけであり、変換は
  emit（既定値 compile と値つき compile の両方）が descriptor の
  `format` に従って行う（宣言由来の決定的変換）。
- workflow.json の `widgets_values` にはフロントエンドの COLOR widget が
  期待する正規化済み hex を出す（`.to_str` の形式は prompt 専用）。

## 7. 実装箇所

| クレート / ファイル | 内容 |
|---|---|
| `comfyc-graph` | 色のパース/整形、明示 widget 型の lowering（`.get()` / `.to_str()`） |
| `comfyc-typeck` | `Ty::Widget` / `Ty::Color`、CCP0317 検証、`.to_str()` の型検査 |
| `comfyc-emit` | descriptor の `widget` / `on` / `off` / `media` / `element_widget` / `format`、schema 付き prompt emit |
| `comfyc-client` | HTTP/WS クライアントのみ (issue #40 で JSON patch を撤去) |
| `comfyc-graph` | values のパース・検証 (`parse_param_values`)、既定値置換 (`lower_file_with_values`) |
| `comfyc-web` (`generate.html`) | descriptor 通りの表示、color chart スウォッチ、list bool checkbox、bool ラベル、色ピッカー |
| `comfyc-cli` / `comfyc-web` (`main.rs`) | schema 付き prompt emit の利用 |

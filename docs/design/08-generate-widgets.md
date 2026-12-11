# 08. generate 用 input widget 設計

> ステータス: 実装済み（bundle descriptor への `widget` 明示化 + generate の
> checkbox / list / image / color / color chart 対応）。
> 前提資料: [`03-json-format.md`](03-json-format.md) §4 (bundle)、
> [`02-architecture.md`](02-architecture.md) §7.2 (param が UI 生成の唯一の情報源)。

---

## 1. 背景と課題

`/generate` ページは bundle の `params` からフォームを自動生成する。従来は
`type.kind`（str / int / enum / …）から JS がウィジェットを推定し、色・画像に
ついては**パラメータ名・既定値・使用先入力名の heuristic**（色は名前や既定値の
パース、画像は拡張子・クラス名・入力名）に頼っていた。問題点:

1. **推定が名前依存** — `bg: str = "#000000"`（使用先は COLOR widget）のような
   本来色であるはずの欄が、名前が `color` を含まないと色 UI にならない。
2. **checkbox / list の prompt 形状が壊れる** — bundle の `graph` 既定値は
   正しくても、`apply_params` が素の値を patch すると:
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

## 2. 方針: descriptor に `widget` を明示する

推定は情報を持つ側（コンパイラ）で行い、JS は表示だけをする。bundle param の
`type` 記述子に additive なフィールドを追加する（旧 bundle・旧 JS とも互換）:

| フィールド | 意味 |
|---|---|
| `widget` | `"checkbox"` / `"color"` / `"file"` / `"select"` / `"slider"` / `"number"` / `"text"` / `"seed"` |
| `on` / `off` | bool-enum の on/off 文字列（全使用箇所で同一のときだけ） |
| `format` | color の値形式 (`"hex"` / `"rgb_str"` / `"rgb_float"` / `"rgb_int255"`) |
| `media` | file の種別 (`"image"` / `"audio"` / `"video"` / `"file"`) |
| `element_widget` | list 要素の widget (`"color"` / `"file"`)。要素種別は既存の `element_kind` |

判定は**使用先 widget の仕様**から行う（`comfyc-schema` の正規化結果）。
ただし言語側で `widget.*` 型を明示した場合はそちらが最優先される
（§6。推定は明示の無いパラメータだけのフォールバック）:

- **checkbox**: param が `bool`（宣言型 bool、または bool-enum 吸収済み
  widget への接続）。`bool_map` が全使用箇所で同一なら `on`/`off` を載せる。
- **color**: 使用先のいずれかが COLOR widget（`socketless` の `"COLOR"` 型。
  既定値 `#rrggbb` の hex 文字列）。schema が `WidgetSpec.color` として保持する。
- **file / media**: 使用先が upload widget、メディア系クラス
  （`LoadImage` / `LoadAudio` / `LoadVideo` 等）・入力名、または COMBO 選択肢が
  全てメディア拡張子、のいずれか。判定は JS の従来 heuristic を Rust 側へ移した
  もの（クラス名・入力名・拡張子）。
- **list / color chart**: `list<T>` は既存の list 編集器。要素の
  `element_widget` として、要素が全て色文字列（hex / `rgb()` / CSS 名）なら
  `"color"`（色見本＝color chart: 要素ごとにスウォッチ入力）、ファイル名なら
  `"file"`。要素が bool なら要素ごとに checkbox を出す。
- **select / slider / number / text**: enum / 範囲付き数値 / 数値 / 文字列の
  既存 UI への明示名付け（振る舞いは従来通り）。

JS は `widget` / `media` / `element_widget` があればそれを最優先し、無ければ
従来 heuristic にフォールバックする（過去の bundle ライブラリ互換）。

## 3. ウィジェット対応表

| language param 型 | descriptor `kind` | `widget` | generate のコントロール | prompt.json の値 | workflow.json の `widgets_values` |
|---|---|---|---|---|---|
| `bool` → BOOLEAN widget | `bool` | `checkbox` | checkbox | `true` / `false` | `true` / `false` |
| `bool` → bool-enum widget | `bool` | `checkbox` + `on`/`off` | checkbox（ラベルに on/off 語） | `"enable"` 等の文字列 | 同じ文字列 |
| `str` → COLOR widget | `str` | `color` | テキスト + ネイティブ色 + HSV | `"#rrggbb"` | `"#rrggbb"` |
| `str` → multiline STRING | `str` + `multiline` | `text` | textarea | 文字列 | 文字列 |
| `DynamicEnum` → COMBO | `enum` | `select`（メディアなら `file`） | プルダウン / ファイル選択+upload+プレビュー | 選択文字列 | 選択文字列 |
| `int` / `float`（範囲あり） | `int` / `float` | `slider` | slider + 数値欄 | 数値 | 数値 |
| `int` / `float` / `seed` | `int` / `float` / `seed` | `number` / `seed` | 数値欄（+ 🎲 / randomize） | 数値 | 数値（+ `"randomize"` は control_after_generate 時） |
| `list<T>` → list widget | `list` | `list` | 要素ごとの編集器 | `{"__value__": [...]}` | 素の配列 `[...]` |
| `list<str>`（色要素） | `list` + `element_widget:"color"` | `list` | color chart（スウォッチ列） | `{"__value__": ["#…", …]}` | 素の配列 |
| `list<bool>` | `list` + `element_kind:"bool"` | `list` | 要素ごとの checkbox | `{"__value__": [true, …]}` | 素の配列 |
| `list<str>`（ファイル要素） | `list` + `element_widget:"file"` | `list` | 要素ごとのファイル選択/upload/プレビュー | `{"__value__": ["a.png", …]}` | 素の配列 |

prompt への変換責任:

- **コンパイル時** (`comfyc-emit`): schema を持つ emit 経路
  （`to_prompt_json_with_schema` / bundle 生成）が、使用先 widget の
  `bool_map` を見て param 既定値を on/off 文字列へ変換する。list は従来通り
  `__value__` で包む。
- **generate 実行時** (`comfyc-client::apply_params`): descriptor の
  `on`/`off` があれば bool 値を文字列へ変換し、`kind:"list"` の配列値は
  `{"__value__": [...]}` で包む（既に包まれていれば二重に包まない）。
  これにより旧 bundle（ライブラリ保存済み）でも list / checkbox が正しくなる。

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

## 5. 互換性

- descriptor の新規フィールドは additive。旧 bundle は heuristic フォールバック、
  新 bundle は旧 JS でも `kind` から従来表示になる。
- `apply_params` の変換（on/off・`__value__`）は descriptor の新旧どちらでも
  効くよう、`kind:"list"` と `on`/`off` の有無で判定する。
- 同一 param が BOOLEAN widget と bool-enum widget の両方に使われる場合、
  prompt 上の値形式が両立しない（bool か文字列か）。その場合は `on`/`off` を
  載せず bool のままにする（曖昧な変換をしない）。workflow 側は使用箇所ごとに
  変換されるためそちらは正しい。

## 6. 明示 widget 型（決定的指定）

推定は名前・既定値・使用先に依存するため、同じ宣言でも表示が変わりうる。
そこで言語側に明示 widget 型を用意し、**宣言がコントロールをそのまま決める**
形を正規の経路とする（推定はプレーンな型のパラメータに対する互換フォールバック）:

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
  `text` / `list`。
- widget 型の値は内側の型としてそのまま使え（透過ラッパー）、使用箇所で
  明示したい場合は `.get()` で取り出せる。どちらも同じ値であり、`.get()` は
  恒等（引数不可）。
- 検証（CCP0317）: 種別と内側の型の組み合わせ（例 `widget.checkbox<str>`）、
  `slider`/`number`/`list` の型引数省略、既定値が種別に合わない場合
  （色でない文字列、拡張子の不一致など）をコンパイル時に弾く。
- descriptor では `param.widget`（種別名）として記録され、emit は推定より
  優先して `widget` / `media` / `element_widget` / `format` を決める。
  明示が無いパラメータについては §2 の推定がそのまま使われる（旧 bundle も
  従来 heuristic で表示できる）。
- 残る推定: `widget.list<T>` の要素がファイルかどうかは使用先の仕様から
  決まる（要素側にも `widget.file` のような複合指定は無い）。ここは宣言の
  範囲外として明記する。

## 7. 実装箇所

| クレート / ファイル | 内容 |
|---|---|
| `comfyc-schema` | `WidgetSpec.color`（COLOR widget の保持） |
| `comfyc-emit` | descriptor の `widget` / `on` / `off` / `media` / `element_widget`、schema 付き prompt emit |
| `comfyc-client` | `apply_params` の on/off 変換と `__value__` ラップ |
| `comfyc-web` (`generate.html`) | descriptor 優先の判定、color chart スウォッチ、list bool checkbox、bool ラベル |
| `comfyc-cli` / `comfyc-web` (`main.rs`) | schema 付き prompt emit の利用 |

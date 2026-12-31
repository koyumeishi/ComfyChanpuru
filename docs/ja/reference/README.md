# ComfyChanpuru 言語仕様 (v2.0)

> 本書群は **規範 (normative)** である。`docs/ja/agent/design/` は設計の経緯を残す資料であり、
> 本書と矛盾する場合は本書が優先する。
>
> - [grammar.md](grammar.md) — 字句規則と文法 (EBNF)、優先順位、文の終端規則
> - [language.md](language.md) — 型・意味論・スコープ・呼び出し規則・属性・パラメータ
> - [tutorial.md](../human/tutorial.md) — 入門チュートリアル

## 1. 位置づけ

ComfyChanpuru は、ComfyUI のノードグラフ (型付きデータフロー DAG) を
テキストで構築するための **ステージング言語 (staged language)** である。

- プログラムは「グラフを構築する純粋なビルダー」であり、コンパイル時に評価される。
- 画像生成時に実行されるのは言語コードではなく、生成された JSON グラフである。
- `if` / `for` / 変数束縛 / 文字列補間 / `fn` はすべてコンパイル時に解決される。
- 実行時に変化させたい値は、`graph` の **パラメータ** として宣言し、グラフに差し込む。

評価順はデータフロー依存で決まる (トポロジカル整列)。書いた順序は_id の決定_にのみ影響する。

## 2. 設計原則

1. **文法は一本であり、仕様は実装の再構成ではなく先行する。** 受理される構文は
   [grammar.md](grammar.md) の EBNF が定める。例外・旧名・互換綴りは持たない。
2. **型とプレゼンテーションは分離する。** UI コントロール種別は型ではない。
   パラメータの型は値の意味だけを担い、表示種別は `@ui(...)` ヒントで上書きできる。
3. **名前の規則は名前クラスごとに正規化表で定める** ([language.md](language.md) §2)。
   暗黙の大文字化はソケット型名の正規化に限る。
4. **位置引数は組込み関数だけに許す。** ノード呼び出し・ユーザー関数・メソッドは
   すべて名前付き引数である (誤接続防止)。[language.md](language.md) §6。
5. **診断は仕様の一部である。** 診断コードは [language.md](language.md) §9 の表が正であり、
   発行されないコードをカタログに残さない。

## 3. v2.0 の破壊的変更 (v1 からの差分)

後方互換は持たない。v1 からの主な変更:

| 項目 | v1 | v2.0 |
|---|---|---|
| 文の終端 | `;` は任意 (無視される) | `;` 必須 (`let` 文・式文・`use`)。末尾式と `for`/`if` 文は `;` を取らない (grammar §5) |
| 属性 | `@attr(args)` と `#[attr]` の二形式 | `@attr(args)` の一形式 (grammar §3) |
| 真理値リテラル | `true`/`True` 等の四形式 | `true` / `false` のみ |
| `widget.*` 型 | `widget.checkbox<bool>` 等の型コンストラクタ + `.get()` | **廃止**。型は素の型、`@ui(kind)` ヒントに分離、`.get()` なし (language §7) |
| 色型 | `widget.color` の内側にしか書けない | プリミティブ型 `color` (language §3) |
| 論理型の別名 | `Raw[T]` (旧名) と `Unchecked[T]` | `Unchecked[T]` のみ |
| `DynamicEnum` | `DynamicEnum<str>` 等の型引数付き綴りを受理 (無視) | 裸の `DynamicEnum` のみ |
| 型名 | ドット区切り (`widget.checkbox`) を受理 | 単一識別子のみ |
| 絞り込み型 | `int<1..=100>` 等 (上限の意味も v2 で変更) | **廃止** (issue #60)。範囲は graph パラメータの `@ui(range = ...)` で宣言する (language §3.3) |
| 未知の型コンストラクタ | 無言で `Unknown` 型になる | CCP0318 で診断する |
| 裸のノード呼び出し | `KSampler(...)` を受理 | `alias.KSampler(...)` の修飾を必須とする |

## 4. 処理系の構成

複数ファイルのプロジェクトは `comfyc-project` が依存モジュール
（`use` のユーザー パス）を読み込んで合成してから型検査へ渡す（language §11）。

```
ソース (*.chanpuru)
  │ 字句解析 (lexer)
  ▼
lossless CST (rowan) ── 字句・構文診断 (CCP01xx)
  │ AST 低下
  ▼
型検査 + 定数評価 (comfyc-typeck) ── 型・名前・グラフ診断 (CCP02xx〜CCP06xx)
  │ グラフ低下 (インライン展開・CSE・剪定)
  ▼
Graph IR ──► prompt.json / workflow.json / descriptor (comfyc-emit)
```

用語:

| 用語 | 意味 |
|---|---|
| 定数 (const) | コンパイル時に値が確定する式の値 |
| 実行時値 (runtime) | グラフパラメータへの参照、またはノード出力へのリンク |
| パラメータ (param) | `graph` 宣言の引数。recipe の穴になる |
| ノード呼び出し | スキーマ上のクラス (`object_info`) への呼び出し |
| 出力ノード | スキーマで `output_node` のノード。呼び出しがグラフの根になる |

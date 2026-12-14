# 10. ユーザー定義ウィジェット (custom widget) 設計

> ステータス: 基盤を実装済み (branch `feat/custom-widgets`)。
> `@ui(custom, plugin = "...", ...)` + generate の JS plugin registry + sidecar 配信。
> あわせて宣言的な新コントロール `@ui(textarea)` / `@ui(radio)` / `@ui(tags)` を追加した。
> 前提資料: [`08-generate-widgets.md`](08-generate-widgets.md) (descriptor 仕様・
> workflow 互換性)、[`03-json-format.md`](03-json-format.md) §4 (recipe)、
> 規範: [`../spec/language.md`](../spec/language.md) §7.4。

---

## 1. 背景と課題

ComfyUI のカスタムノードには、標準 widget では表現できない UI が多い
(カーブエディタ、グラデーション編集、マスク/バウンディングボックス描画、
2D パッド、タグ入力、セグメント化した選択肢など)。これらはノードの
フロントエンド JS (LiteGraph の widget / DOM widget) が担い、値の実体は
`widgets_values` / prompt の入力値である。

本プロジェクトで同等機能を扱うには、次の3つの置き場所がある:

1. **言語側** — `@ui(...)` ヒント (既存。種別は固定の一覧)
2. **recipe descriptor** — コンパイラが決定的に導く `type.widget` 等
   (08 §2。推定は撤去済み)
3. **generate ページ** — descriptor を見て描く JS

「ユーザー定義ウィジェット」とは、この3層のどこにも固定の種別として
存在しないコントロールを、利用者 (または LLM) が JS で書いて
差し込めるようにすることである。

## 2. 選択肢の検討

### 2.1 ComfyUI カスタムノードの JS をそのまま持ってくる — 不採用 (当面)

ComfyUI のカスタム UI は、`/extensions/<node pack>/` 配下の JS が
フロントエンド起動時に読み込まれ、`app.registerExtension()` で
ノードの生成・設定・シリアライズにフックする形で実装されている
(`onNodeCreated` / `configure` / DOM widget の `serialize` など)。

そのまま流用できない理由:

- **実行基盤の依存**: ComfyUI フロントエンド (LiteGraph canvas・
  ノードオブジェクトのライフサイクル・`api` モジュール) が前提であり、
  本プロジェクトの generate ページは「recipe の param 一覧を描くフォーム」
  であってグラフキャンバスを持たない。流用するにはフロントエンド全体を
  埋め込むか、同等の互換層を自作する必要があり、ComfyUI のバージョン
  追随コストも発生する。
- **値の受け渡し形の相違**: カスタム widget の値には、ノード固有の
  オブジェクト (例: CURVE の点列オブジェクト) がそのまま
  `widgets_values` に入るものがある。prompt 側の入力値として安全に
  差し替えられる形に落とす変換はノード毎に異なるため、共通基盤にはならない。
- **信頼範囲の相違**: カスタムノード JS は「サーバにインストールした
  パッケージ」のコードであり、ComfyUI 自身がそれを信頼して実行する。
  一方 recipe は配布・共有される成果物であり、埋め込まれた JS を
  無条件で generate ページのオリジンで実行すると、共有された recipe を
  開いただけでサーバ API (`/api/run` 等) を叩かれる経路ができる (§5)。

ただし「互換層を薄く定義し直す」方向は有効である。本設計の plugin API は、
ComfyUI の DOM widget の契約 (`element` に描き、値変更を通知し、
外部からの値設定に応答する) を、LiteGraph 非依存に切り出したものである。

### 2.2 宣言的コントロールだけを増やす — 一部採用

`@ui(textarea)` / `@ui(radio)` / `@ui(tags)` のような固定種別は安全で
検証可能であり、よく使う形を先に埋める価値がある。ただし描画系
(カーブ・マスク・2D パッド) は種別の数だけビルトインを増やすことになり、
結局カスタムノード毎の UI を本プロジェクト側に移植し続けることになる。
固定種別は「基盤の上に実装した最初のプラグイン群」という位置づけに留める。

### 2.3 JS plugin registry + sidecar 配信 — 採用

既存の3層をそのまま基盤として使い、未知の種別を
**generate ページ上のレジストリに登録された JS** で描く。

- 言語は `@ui(custom, plugin = "<id>", <option> = <定数>, ...)` と書くだけで、
  宣言型・既定値は従来通り (08 §2 の写像はそのまま)。
- コンパイラは descriptor に `widget: "custom"`、`plugin: "<id>"`、
  `options: {...}` を載せる (`kind` / 範囲 / `on`・`off` / `format` 等は不変)。
- plugin の実体は JS ファイル1枚 (`<id>.js`) で、配布場所は
  recipe の探索ルート直下または Recipe 置き場直下の `widgets/` (§4)。
- plugin API は「値を編集する関数の集合」だけであり、
  ネットワーク・グラフ・prompt の知識を持たない (§3)。
  LLM に API 契約とテンプレートを渡せば、Rust の変更なしに
  同等機能の UI を生成できる。これが「ある程度基盤を整えれば
  LLM に丸投げできる」という狙いに対応する。

## 3. plugin API (v1)

plugin は classic script として読み込まれ、読み込み時に登録だけを行う
(描画は param 毎に行われる)。ComfyUI 拡張と同じ「先に登録、後で使われる」
形だが、登録先は `app.registerExtension` ではなく本ページのレジストリである。

```js
// widgets/xy-curve.js
ComfycWidgets.register("xy-curve", function mount(el, ctx) {
  // el: plugin 専用のコンテナ要素 (param カード内に作られる)
  // ctx.value: 現在の値 (下記「値のドメイン」参照。読み取り専用として扱う)
  // ctx.options: @ui(custom, ...) の追加引数から合成された JSON オブジェクト
  // ctx.descriptor: recipe の型記述子 (kind / min / max / options 等。読み取り専用)
  // ctx.name: パラメータ名
  // ctx.onChange(v): 値が変わったときに呼ぶ。ホストが検証して取り込む (§3.2)
  // 戻り値: { setValue(v), destroy() } (任意だが setValue を推奨)
  //   setValue(v): プリセット適用・履歴の再利用などでホストが値を差し替えたときに呼ばれる
  //   destroy(): フォーム再構築時に呼ばれる (イベント解除など)
});
```

登録は id の検証 (下記 §6 の形式) と関数の存在だけを見て、
違反時は警告を出して無視する。同一 id の再登録は後勝ち
(開発中の差し替えを容易にするため。スクリプトはページ読み込み単位でキャッシュされる)。

### 3.1 値のドメイン = 宣言型の値

plugin が扱う値は、**宣言した型の recipe レベルの値そのもの**であり、
prompt/workflow レベルの符号化はホストと `apply_params` が従来通り行う:

| 宣言型 | plugin が受け渡す値 | ホスト側の符号化 (従来通り) |
|---|---|---|
| `bool` | `true` / `false` | bool-enum 使用先では `on`/`off` 文字列へ |
| `int` / `float` / `seed` | 数値 | そのまま |
| `str` / `DynamicEnum` / 列挙 | 文字列 | そのまま |
| `color` | 色文字列 (正規化 hex 推奨) | `.to_str` / `.to_int` の形式へ |
| `list<T>` | 配列 (要素は T の値) | `{"__value__": [...]}` で包む |

つまり plugin は「既定値の編集形式を変える」存在であり、
新しい値の型・新しい prompt フィールドは生まない。
これが workflow / prompt 互換性の根拠である (§7)。

### 3.2 ホスト側の検証

`ctx.onChange(v)` で渡された値は、取り込む前に descriptor の `kind` で
検証される (不正な形は破棄され、前の値を保持する):

- `bool` は真理値のみ、`int` / `seed` は整数、`float` は有限数
  (descriptor の `min` / `max` があれば範囲内であること)
- `str` / `enum` は文字列
- `color` は色としてパース可能な文字列
- `list` は配列で、要素種別 (`element_kind`) に従って各要素を検証する

検証は「plugin のバグや悪意から prompt 形状を守る」ためのものであり、
plugin 側の UI としての妥当性までを保証するものではない
(例: 曲線の点数が最低いくつ必要かは plugin の領分)。

### 3.3 フォールバック

plugin が読み込めない (ファイルが無い・スクリプトエラー・登録が無い)
場合は、param の値を直接編集できる素の入力欄
(bool は checkbox、list は JSON テキスト等) が残る。
「plugin が無くても recipe は開けて、既定値がそのまま使える」ことが
互換性の最低条件であり、将来 plugin だけを失った recipe の劣化形になる。

## 4. plugin の配布と探索

v1 の配布単位は **sidecar JS ファイル**である:

```text
<recipe-dir 探索ルート>/
  widgets/
    xy-curve.js          # id = "xy-curve"
  image-basic/           # Recipe 置き場
    txt2img.chanpuru     # @ui(custom, plugin = "xy-curve") を宣言
    widgets/
      xy-curve.js        # 置き場直下の widgets/ も探索される
```

- 探索順: 各 recipe-dir ルートについて、ルート直下の `widgets/`、次に
  ルート配下の Recipe 置き場 (走査順) の `widgets/`。最初に見つかった物が使われる。
- 配信は `GET /api/generate/widgets/<id>.js`、
  一覧は `GET /api/generate/widgets` (`{"widgets": ["<id>", ...]}`)。
- plugin id はファイル名と一致しなければならない
  (`[a-z0-9][a-z0-9_-]{0,63}`。言語側 `CCP0317` とサーバ側の両方で検証)。

将来の拡張候補 (v1 では実装しない):

- **recipe への埋め込み**: plugin ソースを recipe.json に同梱して
  単体配布する。共有された JS の実行問題 (§5) があるため、
  sandbox iframe + 明示オプトインが前提になる。descriptor 側の拡張は
  `type.plugin` の横にソース参照を足す形で後付けできる見込み。
- **ComfyUI 側カスタムノード JS の取り込み**: §2.1 の互換層を
  plugin API の上に実装する形 (値変換アダプタを plugin 側に持つ)。
  object_info の socketless widget (CURVE 等) への対応と一緒に検討する。

## 5. 信頼とセキュリティ

v1 の plugin は **generate ページのオリジンで、そのまま実行される**
(`<script src>` で読み込む)。これは ComfyUI フロントエンドが
カスタムノード JS を扱う方式と同等だが、信頼境界が異なる:

- sidecar ファイルは **operator が自分のディスクに置いた** ローカルファイル
  (recipe-dir は `--recipe-dir` / `$COMFYC_RECIPE_DIR` で明示された範囲) である。
  `.chanpuru` 群と同じく「置いた人のコード」という前提。
- 一方、**recipe.json に埋め込まれた JS は信頼できない入力**として扱う。
  そのため v1 では埋め込み配信を実装しない (§4)。
  埋め込みを入れる場合は、sandbox 属性 (`allow-scripts` のみ、
  `allow-same-origin` なし) の iframe 内で plugin API の
  postMessage 版を動かし、ホスト側の値検証 (§3.2) と同じ境界を二重化する必要がある。

ホスト側の防御 (v1 で実装):

- plugin id の形式検証 (言語側・サーバ側・JS 側の三重。パス要素は受け付けない)
- 配信ファイルのサイズ上限 (1 MiB) と `X-Content-Type-Options: nosniff`
- `onChange` 値の kind 検証 (§3.2)。plugin がホストの入力要素へ
  直接書き込む経路は持たない

plugin からホスト API (サーバプロキシ、画像取得、アップロード等) を呼ぶ
橋渡しは v1 では **提供しない**。値の編集だけでは足りない widget
(例: 画像上に描くマスクエディタ) は、まず `ctx` への読み取り専用
プロパティ追加で段階的に広げる想定であり、汎用 `fetch` の露出は避ける。

## 6. 言語側の仕様

`@ui(custom, plugin = "<id>", <option> = <定数>, ...)`:

- `plugin` は必須で、文字列定数かつ §4 の id 形式でなければならない。
- 残りの引数は plugin への `options` として JSON 化される。
  書ける形は定数リテラル (文字列・整数・浮動小数・真理値・リスト・
  レコード・負数) のみで、変数参照や式は `CCP0317`。
  重複した名前も `CCP0317`。
- `media` という名前も通常の option として扱われる
  (file 系の特別扱いは `custom` では無効)。plugin 側が解釈する。
- 宣言型への制限は無い (graph パラメータに宣言できる型なら何でもよい)。
  ただし `@ui` 自体は従来通り graph パラメータ専用。
- 既定値の検証は通常通り (例: `color` の既定値が色であること)。

```chanpuru
pub graph g(
    // [x1, y1, x2, y2, ...] の平たい点列をカーブエディタで編集する
    @ui(custom, plugin = "xy-curve", width = 220, height = 80)
    curve: list<float> = [0.0, 0.0, 0.5, 1.0, 1.0, 0.0],
) -> Image { ... }
```

あわせて追加する宣言的コントロール (ビルトイン。plugin を介さない):

| 種別 | 要る宣言型 | generate の表示 |
|---|---|---|
| `@ui(textarea)` | `str` | 複数行テキスト (widget の `multiline` と同じ扱い) |
| `@ui(radio)` | `DynamicEnum` | セグメント化されたラジオボタン群 |
| `@ui(tags)` | `list<str>` / `list<DynamicEnum>` | チップ入力 (追加・削除) |

## 7. 互換性 (不変条件)

custom widget を導入しても次は変わらない:

1. **prompt.json**: param は既定値で埋められ、実行時の差し替えは
   既存の `json_paths` パッチ (`apply_params`) だけである。
   plugin の値は宣言型の値として入り、符号化変換は従来通り (§3.1)。
2. **workflow.json**: `widgets_values` の要素数・順序は schema の
   `input_order` 由来であり、generate 専用の表示形式はエントリを
   増減させない (08 §4)。custom も「1 param = 1 widget 入力」の表示形式に過ぎない。
3. **recipe.json**: 追加されるのは descriptor の
   `widget: "custom"` / `plugin` / `options` の3フィールドと
   新種別 (`textarea` / `radio` / `tags`) の `widget` 値だけである。
   `kind`・既定値・`json_paths` は従来通り。
4. **plugin が無い環境**: フォールバック入力 (§3.3) で
   既定値のまま生成できる。recipe を配布する側は、
   plugin を同梱できない事情がある場合でも互換性を失わない。

## 8. 実装箇所

| クレート / ファイル | 内容 |
|---|---|
| `comfyc-graph` (`Param.custom_widget`, `valid_widget_plugin_id`) | plugin id の形式検証の単一の源泉。lowering が `@ui(custom)` を `CustomWidget { plugin, options }` へ変換 |
| `comfyc-typeck` | `@ui` の新種別・`custom` の引数検証 (CCP0317) |
| `comfyc-emit` (`recipe.rs`) | descriptor への `plugin` / `options` と新種別の反映 |
| `comfyc-web` (`recipes.rs`, `main.rs`) | `GET /api/generate/widgets` 一覧と `<id>.js` 配信 |
| `comfyc-web` (`generate.js`) | `ComfycWidgets` レジストリ、script 読み込み、値検証、新コントロール (textarea / radio / tags / custom) の描画 |
| `recipes/widgets/xy-curve.js`, `examples/custom_widget.chanpuru` | plugin の実例 (canvas カーブエディタ) と宣言例。既定の recipe-dir (`./recipes`) からそのまま配信される |

## 9. 今後の拡張候補

- plugin へのホスト API 橋渡し (画像プレビュー URL、入力ファイル一覧など。
  値を編集するのに必要な読み取り操作から順に、postMessage 経由の許可制で)
- recipe 埋め込み plugin (sandbox iframe 前提。§4/§5)
- 既存ビルトインコントロール (色ピッカー等) の plugin への段階移行
  (ホストと plugin の境界を API として固定するため)
- SOCKETLESS widget (CURVE 等 object 値) の言語表現と plugin の組み合わせ
  (値は宣言型のまま、という §7 の不変条件を保てる範囲で)
- Editor での plugin 定義の補完・hover (現状は generate 画面のみが描画する)

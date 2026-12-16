# COMFY_DYNAMICCOMBO_V3 対応方法の調査・検討

> 調査日: 2026-12-12。サブエージェント3件（リポジトリ内調査 / ComfyUI本体側調査 / 設計比較）の
> 報告と、`C:\ComfyUI_portable\ComfyUI`（ComfyUI 0.47.0）のサーバ実コード照合に基づく。
> 本書は調査・検討メモであり、実装はまだ行わない。
>
> **更新 (同日後刻)**: 推奨方針 (Phase 1 + Phase 2) を実装した。ドット付き kwarg 名
> (`size_mode.width`)、サブ入力仕様の再帰保持、既定値補完、`@allow(CCPxxxx)` 抑制を
> 追加。Phase 3 (専用型・新言語表現) は未実施。詳細は §5 の Phase 1/2 参照。
>
> **Phase 3 更新**: 現状方式のまま試した結果、レコードリテラル新設は不要と判断し、
> 残件を最小形で解消した: (1) MATCHTYPE 出力の型追随 (output_matchtypes 連携)、
> (2) DYNAMICGROUP を `<group>.<index>.<field>` のドット名で表現 (CCP0511)、
> (3) bundle サブ入力 param への `variant` 条件＋生成フォームの表示切替。
> 実サーバでの実行検証は未実施。
> あわせて `COMFY_MATCHTYPE_V3` の最小対応 (入力は許容型リストのソケット、出力は `*`)
> を入れ、公式 blueprint (GLSLShader / ResizeImageMaskNode) から workflow を
> 生成する検証テスト (`crates/comfyc-cli/tests/templates.rs`) を追加した。
> 関連: `docs/ja/agent/progress.md` の「次の作業順序」1番（DYNAMICCOMBO のサブ入力表現を言語に取り込むか判断する）、
> `docs/ja/agent/research/object-info-schema.md`、`docs/ja/human/faq.md` の動的入力節。

---

## 1. 結論要旨

1. **現行は「選択肢キーの Enum」まで実装済み**。`crates/comfyc-schema/src/lib.rs:416-451` が
   `options[].key` を抽出して Enum 化する。ただしサブ入力は **名前だけ** を
   `DynamicComboChoice.sub_input_names` に保持し、typeck / lowering / emit / LSP / Web の
   どこからも消費されていない（死んだデータ）。
2. **実態は小さくない**。実スキーマ（`docs/fixtures/object_info.json`、1114クラス）で
   トップレベルの DYNAMICCOMBO 入力は **258件 / 239クラス（22%）**、選択肢 1012件、
   サブ入力 2830件。内訳はウィジェットのみのサブ入力を持つもの 149件、ソケット混在 69件、
   AUTOGROW 混在 56件、入れ子DYNAMICCOMBO を含むもの 5件（入れ子箇所は10）。
   必須サブ入力は 2663件（うち既定値あり 1994件、なし 669件）、任意サブ入力は 167件。
3. **現行のままでは「選ぶだけ」でも壊れるケースがある**。ComfyUI サーバは v3ノードで
   選択キーを読み、その選択肢の必須サブ入力がプロンプトに無いと
   `required_input_missing` で弾く（既定値での自動補完は検証段階には無い。
   `execution.py:1025-1037`）。
   例えば `size_mode = "custom"` だけを書いても width/height が欠けてサーバ検証で失敗する。
   また partner API ノード群（`comfy_api_nodes` 由来が 227/258 件）は `model` 選択肢の中に
   `prompt` 等の必須サブ入力を持つため、現状ではキーしか書けず実質使用できない。
4. **bool吸収の誤爆が実在する**。キーが `on/off`、`false/true`、`enable/disable` 等の
   2値ペアである DYNAMICCOMBO がフィクスチャ中に **34件** あり、現行の
   `enum_or_bool_widget` 経由で `bool` 型に潰れている（例:
   `TextGenerate.sampling_mode`、`Bria*Node.moderation`）。サブ入力を持つものも含む。
5. **ワイヤ形式は確定した**（サーバ実コード＋本体テスト＋ブループリント実例で裏付け済み）。
   - APIプロンプトJSON: フラットなドットキー。`{"size_mode": "custom", "size_mode.width": 512}`。
     ソケット子は通常のリンク `[id, slot]`、入れ子はドット連鎖（`format.codec.encoding.crf`）。
   - UIワークフローJSON: `inputs[]` に選択中オプションの子だけがドット名で並び、
     `widgets_values` は親キー文字列の直後に子のウィジェット値が続く位置依存配列。
   - `execute()` 引数: ネスト辞書に再構成されるのはサーバ側（`build_nested_inputs`）。
     生成側がネスト形を作る必要はない。
6. **推奨は段階導入**。Phase 1 で現行(b)の穴を埋め（bool吸収除外、サブ入力仕様の完全保持、
   既定値あり必須サブ入力の emit 補完、診断の明示化）、Phase 2 で言語表面を決めて
   サブ入力を書けるようにし（ドット付き kwarg を推奨候補とする）、Phase 3 の
   専用型＋新言語表現は必要性が実証された場合のみ。

## 2. COMFY_DYNAMICCOMBO_V3 とは何か（本体側の事実）

- 定義は ComfyUI v3ノードAPI（`comfy_api.latest`）の
  `io.DynamicCombo`（`comfy_api/latest/_io.py:1237-1288`、`io_type="COMFY_DYNAMICCOMBO_V3"`）。
  Python型は `dict[str, Any]`。
- V1 / V2 は存在しない。`_V3` は「第3世代」ではなく v3 API 専用の動的入力型群
  （`COMFY_AUTOGROW_V3`、`COMFY_DYNAMICSLOT_V3`、`COMFY_DYNAMICGROUP_V3`、
  `COMFY_MATCHTYPE_V3`、`COMFY_MULTITYPED_V3` 等と並ぶ）の世代標識と解釈される。
- object_info では `["COMFY_DYNAMICCOMBO_V3", {"options": [{"key": ..., "inputs": {"required": {...}, "optional": {...}}}, ...]}]`
  と表される。選択肢の `inputs` は通常の入力定義そのもので、ウィジェットにもソケットにも、
  入れ子の DynamicCombo / Autogrow にもなり得る。
- **動的なのは選択肢一覧ではなく「現れるサブ入力の集合」**。選択肢キーはスキーマ構築時に
  静的に決まる（remote COMBO とは別物）。選択キーが変わると、フロントエンドは子の
  ウィジェット／ソケットを付け替える（子の名前は `${親名}.${子名}`）。
- DynamicCombo 本体には `default` / `control_after_generate` パラメータが無い。
  フロントエンドの初期選択は先頭のキー（バンドル観測）。子の INT 等には個別に付き得る。
- サーバ検証上の注意: この版の `execution.py` では、選択キー自体が options に無い場合の
  明示チェック（`value_not_in_list`）は DynamicCombo には掛からない
  （`_expand_schema_for_dynamic` が何も追加しないため親が有効集合から落ちる）。
  キーの妥当性は言語側（CCP0306）で担保する価値がある、という含意。
- `execute()` に渡る辞書には判別キーが同名で内包される癖がある:
  `size_mode["size_mode"] == "custom"`（`nodes_glsl.py:776`）、
  `format["codec"]["encoding"]` 型の3段ネスト（`nodes_video.py` の SaveVideo）。

代表例: `GLSLShader.size_mode`（`comfy_extras/nodes_glsl.py:712-735`、
`from_input` / `custom`+`width`/`height`）、`ResizeImageMaskNode.resize_type`
（9選択肢、ソケット子 `match: IMAGE,MASK` を含む）、`SaveVideo.format → codec → encoding`
（3階層ネスト、末端 `crf`）、`comfy_api_nodes` 配下の partner API ノード群
（`model` 選択肢の中に prompt / resolution / AUTOGROW 等を持つ）。

カスタムノードでは KJNodes が使用する
（`LTXVAddGuideMulti`、"requires ComfyUI 0.8.1 and frontend 1.33.4 or later" と明記）。
rgthree-comfy / VideoHelperSuite / ComfyUI-Manager では検索範囲で見つからなかった。

## 3. 現行コードの対応状況（リポジトリ内の事実）

| 層 | 現行の扱い | 根拠 |
|---|---|---|
| schema | `options[].key` を Enum 化。サブ入力は名前のみ保持（required/optional の区別・型・既定値・範囲・forceInput・入れ子は破棄）。`dynamic_choices` の消費側はゼロ件 | `crates/comfyc-schema/src/lib.rs:83-86,109,416-451` |
| typeck | 通常の Enum 検証のみ（候補外定数 → CCP0306、素の `str` → CCP0302）。サブ入力の存在・型・必須の検査なし。未知の引数名は CCP0304 | `crates/comfyc-typeck/src/check.rs:2626,2974-3019` |
| 言語表面 | サブ入力を書く手段が無い。引数名は単一識別子のみ（ドット付き引数名なし）、レコードリテラルも無い | `crates/comfyc-syntax/src/parser.rs:203-218`、`docs/ja/reference/grammar.md:75,118`、`docs/ja/reference/language.md:57-58` |
| lowering | autogrow のみ `images.image0` 形式へ展開。dynamiccombo の展開コードなし | `crates/comfyc-graph/src/lower.rs:1571-1608` |
| emit (prompt) | graph 入力を素通し。欠落入力の既定値補完なし（`{"size_mode":"custom"}` のみ出力される） | `crates/comfyc-emit/src/lib.rs:233-271` |
| emit (workflow) | 1入力1スロットで `widgets_values` を積む。サブ値の挿入なし | `crates/comfyc-emit/src/lib.rs:457-484` |
| LSP | キーの補完は Enum 経由で動作。hover は汎用 `"enum"` 表示のみ。サブ入力の補完・hover なし | `crates/comfyc-lsp/src/features.rs:1197-1207,1309-1325` |
| Web | 正規化を経由しない生JSONパーサが2重にあり、`{key, inputs}` オブジェクト配列を拾えない（空／`[object Object]` 化）。`combo_options_from_object_info` はオブジェクト配列をそのまま返す不一致もある | `crates/comfyc-web/src/main.rs:983-1009,2345-2369` |

テストの到達点: schema の `normalizes_autogrow_dynamiccombo_and_socketless`
（Enum化と `dynamic_choices.is_some()` のみ）と CLI compile の
`size_mode = "from_input"` ケースのみ。`custom` 選択肢、サブ入力の型検査、
必須サブ入力の欠落、入れ子、bool吸収ケースはいずれも未カバー。

隣接する未処理型: `COMFY_MATCHTYPE_V3`（8件）と `COMFY_DYNAMICGROUP_V3`（2件）は
コード内に参照が無く、未知型フォールバック（`Socket{生の型名}`）に落ちている。
特に MATCHTYPE は型不一致で接続が弾かれる可能性があり、実証が必要。

## 4. 選択肢の比較

前提: (b) は既に実装済み。「新規対応するか」ではなく「(b) をどこまで正式化し、
サブ入力まで踏み込むか」が問いである。

| 観点 | (a) 未知型として素通し | (b) キーを Enum 扱い【現行】 | (c) 選択肢を解決してサブ入力まで検証・展開 | (d) 専用ハンドラ＋新言語表現まで貫通 |
|---|---|---|---|---|
| 内容 | Socket フォールバック | キー検証のみ | キー定数時に選択肢を確定し、サブ入力を保持・条件付き検証し、ドット展開キーで lowering | `TypeRef`/`Ty` 新バリアント＋レコードリテラル等の新構文、bundle/Webフォームまで |
| 工数 | 実質ゼロ（現行からの後退） | 実装済み。残りは穴埋め | 中。schema保持拡張＋typeck条件付き検査＋lower/emit展開名対応 | 大。syntax/AST/CST/fmt/typeck/graph/emit/LSP/Web/仕様書を横断 |
| リスク | 高。値が消え補完も死ぬ。現行ソースが壊れる | 中。必須サブ入力欠落はサーバで弾かれる（§1-3） | 中〜高。非定数キーでは検証不能、同名異型・衝突、再帰対応が必要 | 高だが言語として閉じる。文字列 shorthand を残さないと破壊的変更 |
| 後方互換 | × | ○ 現行ソースそのまま | ○ キー文字列の書き方を維持すれば可 | レコード必須化は×。shorthand併用が必須 |
| V4耐性 | 低（無言でSocket格下げ） | 低〜中（型名完全一致のみ） | 中（prefixマッチ＋shape駆動に寄せられる） | 高 |
| 表現できる範囲 | ほぼ無し | サブ入力なし選択肢のみ実用可 | キー定数で固定できるケースの大半（widget/socket/autogrow/入れ子を含む） | 非定数キー＋条件付きサブ入力まで |

既存の `TypeRef::Enum` のまま `WidgetSpec` に保持する形は、AUTOGROW の
`spec.autogrow` 前例と同じで serde 互換の観点でも正しい（`lib.rs:106-109`）。
`TypeRef` への新バリアント追加は旧シリアライズ済み SchemaSet の読込リスクがある
（ただし永続化は fingerprint 文字列のみで影響は限定的）。

## 5. 推奨: 段階導入

理由: (b) の「キーの早期検出」という便益は既にあり、残りの便益（サブ入力を書く）は
言語表面の設計が未決のため一括実装の前提が揃っていない。AUTOGROW の
「保持 → 検証 → 展開」という成功パターンがあるため同じ形で踏襲できる。

### Phase 1 — 現行 (b) の正式化・穴埋め（小規模、バグ修正を含む）

1. **bool吸収を dynamiccombo から除外**する。34件の実害があるため予防策ではなく修正。
   最低限「いずれかの選択肢にサブ入力がある場合は吸収しない」。
2. **サブ入力仕様を完全保持**する: `sub_input_names: Vec<String>` →
   子ごとの仕様（型・required/optional・既定値・範囲・tooltip 等）を
   `normalize_spec` を再帰利用して保持する。これにより fingerprint の盲点
   （型・既定値の変化を検出できない）も解消する。
3. **既定値あり必須サブ入力の emit 補完**: サーバは必須サブ入力の欠落を弾くため、
   選択中の選択肢について、既定値を持つ必須サブ入力はドットキーで既定値を補完して出す。
   これだけでウィジェットのみの選択肢（GLSLShader `custom` 等）の大半が動作する。
   既定値の無い必須サブ入力（主にソケット子、669件中のかなりの部分）は
   「書けない」ことを診断で明示する（警告かエラーかは要判断、§6）。
4. Web の combo-options で `{key}` からキー文字列を抽出するよう修正する
   （生JSON二重パーサの drift 解消）。
5. LSP hover に dynamiccombo であることとサブ入力名を表示する。
6. 型名マッチを `COMFY_DYNAMICCOMBO_` prefix に一般化する（V4保険）。
   未知の `COMFY_*` 型の共通ポリシー（警告付き Any 等）は MATCHTYPE の実証後に判断する。

### Phase 2 — サブ入力を書けるようにする (c)

言語表面の候補:

- **(i) フラット kwarg**（`width = 512`）: 既存構文のまま書けるが、サブ入力名の
  トップレベル衝突が実在する（`SaveVideo.format` の子 `codec` vs トップレベル
  `codec` 入力、7件）。選択肢非依存で曖昧になるため非推奨。
- **(ii) ドット付き kwarg**（`size_mode.width = 512`）: 引数名にドット連鎖を許す
  小さな文法拡張。ワイヤ形式（`size_mode.width`）と同型で衝突が無く、
  autogrow 展開名（`images.image0`）の一貫性も保てる。LSP 補完も「親名.」で自然。
  **推奨候補**。
- **(iii) レコード／判別ユニオンリテラル**: 言語として最も閉じるが、
  レコードリテラルの新設（現行仕様は「注釈専用」）を伴う。Phase 3 へ。

(c) の変更点: schema の再帰保持（上記 Phase 1-2 を土台に）、typeck で
「キーが定数のときだけ」選択サブ入力の必須・型・範囲を条件付き検査
（非定数キーは検証スキップ＋警告）、lowering で autogrow 前例のドット展開を
再帰化（AUTOGROW 子・ソケット子・入れ子 dynamiccombo を含む）、
emit で展開名を許容し workflow の `widgets_values` に
「親キー → 子のウィジェット値」順で挿入する（順序は §1-5 で確定済み）、
LSP で `親名.` の後のサブ入力を補完する。

### Phase 3 — 必要なら (d)

非定数キー＋条件付きサブ入力（bundle/generate フォームでの編集を含む）が
実ワークフローで要求されると実証された場合のみ。新言語表現の新設と
`COMFY_DYNAMICGROUP_V3`（list\<record\> 相当）の同時解決もこの段階で判断する。

## 6. 未解決・要判断事項

1. **言語表面**: Phase 2 を (ii) ドット付き kwarg でよいか。
2. **診断の強度**: 必須サブ入力を書けない／欠落している場合の現行(b)期間中の扱い
   （警告で続行し既定値補完に頼るか、エラーで止めるか）。
3. **非定数キー**: `DynamicEnum` 引数や `for` 展開でキーが動的に決まる場合、
   サブ入力検証のスキップ＋警告でよいか、型として禁止するか。
4. **bundle/generate**: dynamiccombo のサブ入力を生成フォームで編集可能にすべきか。
   するなら条件付き表示（フォームは現状 param の静的記述子のみ）が必要。
5. **既定値補完の是非**: Phase 1-3 の emit 補完は、フロントエンドが常に全ウィジェット値を
   送る挙動に合わせるものであるが、サブ入力を明示しない場合の黙示既定値を
   どこまで許容するか。
6. **隣接型の扱い**: `COMFY_MATCHTYPE_V3` / `COMFY_DYNAMICGROUP_V3` を
   同フェーズに入れるか。MATCHTYPE は現行で接続が弾かれる可能性があり実証が先決。
7. **同名異型**: 同一サブ入力名で選択肢間型不一致は1件のみ
   （`TopazVideoEnhanceV2.upscaler_model.creativity` FLOAT/COMBO）。
   (c) の条件付き検査では選択肢確定後に解決できるため実害は小さい。
8. **V4 の形**: `options[].key/inputs` 形状がそのまま維持される保証は無い。
   prefix マッチ＋shape 駆動に寄せつつ、形状違いの落とし先
   （現行 Socket フォールバックか警告付き Any か）を決める必要がある。

## 付記: 証拠の所在

- 本体サーバ: `comfy_api/latest/_io.py:1237-1288,2029-2096,2102-2147`、
  `execution.py:165-171,296-298,960-1204`、
  `tests-unit/execution_test/dynamic_inputs_test.py:31,159-217`、
  `comfy_extras/nodes_glsl.py:66-69,712-779`、
  `comfy_extras/nodes_post_processing.py:455-522`、
  `comfy_extras/nodes_video.py:76-204`、`comfy_extras/nodes_replacements.py:44-56`
- フロントエンド: ComfyUI Frontend `src/core/graph/widgets/dynamicWidgets.ts`
  （`dynamicComboWidget`）、同梱バンドル JS（minified 観測）
- リポジトリ内: `crates/comfyc-schema/src/lib.rs:79-110,383-451,570-612`、
  `crates/comfyc-typeck/src/check.rs:2620-2652,2769-3022`、
  `crates/comfyc-graph/src/lower.rs:1571-1608`、
  `crates/comfyc-emit/src/lib.rs:233-271,354-484,1120-1138`、
  `crates/comfyc-lsp/src/features.rs:1197-1207,1266-1325`、
  `crates/comfyc-web/src/main.rs:983-1009,2308-2427`
- フィクスチャ統計は `docs/fixtures/object_info.json`（1114クラス）への
  走査による。トップレベル258件は required/optional の直下のみを数えたもので、
  入れ子10件・price_badge 参照を含めた生出現数はサブエージェント間で数え方が異なる
  （278〜400件）点に注意。

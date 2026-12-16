# 調査メモ: ComfyScript (先行事例) の詳細

> 出典: github.com/Chaoses-Ib/ComfyScript `main` の
> `docs/Runtime.md`, `docs/Transpiler.md`, `docs/Nodes/Compatibility.md`,
> `runtime/factory.py`, `runtime/nodes.py`, `runtime/real/{__init__,nodes}.py`,
> `transpile/__init__.py`, `transpile/passes/__init__.py`。
> 取得: 2026-11-20。

---

## 1. 引数の扱い

- `*args` は **存在しない**。ノードクラスごとに 1 つの fully-named シグネチャ:
  ```python
  class KSampler:
      def __new__(cls, model, seed, steps, cfg, sampler_name, scheduler,
                  positive, negative, latent_image, denoise=1.0) -> tuple[...]: ...
  ```
- 順序は `/object_info` の `required` → `optional` → `hidden` の順をそのまま。
- 呼び出し時は `Node.__call__(*args, **kwds)` が
  `inputs = _positional_args_to_keyword(self.info, args) | kwds` してから
  `defaults` をマージ、`None` を捨てる。
  → **JSON は常に named**。位置引数は糖衣。
- real mode では `args_to_kwds=True` を強制。
  理由: "position from INPUT_TYPES may differ from what the position FUNCTION actually has"
  → スキーマ順が正で、Python 実装の引数順は信用しない。
- COMBO は他と区別されない (同じ固定順に並ぶ)。型だけが enum になる。
- transpiler の `ArgsFormat` は `Pos` / `Pos2OrKwd`(既定) / `Kwd` の 3 種。
  これは整形の都合で、意味論ではない。

## 2. `.pyi` 生成

- `RuntimeFactory.type_stubs()` → `runtime/nodes.pyi`。`__new__` のシグネチャのみ。
- combo は **Literal ではなく enum**:
  `class Sampler(StrEnum): euler = 'euler'` を生成し、
  引数型は **`Sampler | str`** に緩める (素の文字列も通す)。
- 数値リストは `IntEnum` / `FloatEnum`。
- `get_global_enum` が既知名 (`Checkpoints`, `Loras`, `Samplers`, `Schedulers`…) を再利用。
  無ければ **値集合が一致する既存 enum を流用**、それも無ければ per-node enum。
- bool-enum は `bool` に潰す: `[False, True]` または
  `{enable/disable, on/off, true/false, yes/no}` を `is_bool_enum` で判定し、
  `_map_input` で `True`→`'enable'` に書き戻す。
- `@overload` / `TypedDict` / `Protocol` / ジェネリクスは **無し**。
- 複数出力は `-> tuple[A, B]`、単一は `-> A`、0 出力は注釈なし。
- 既定値より前に非既定パラメータが来る問題は、
  **後処理で `X | None` に広げる** ことで回避 (docstring で説明)。
- `max_enum_values=2000` を超える combo は **切り捨て + print**。
- ノードクラス名と出力型名が **同一名前空間** を共有。衝突は `_` 付与。

## 3. 実行モード

docs にあるのは 3 つ ("wildcard" や "optimized/static" という名前は存在しない)。

| モード | 挙動 | JSON 出力 |
|---|---|---|
| **Virtual** (既定) | 呼ぶと `node_prompt` を記録し `NodeOutput` ハンドルを返す。何も実行しない。 | **する** (`wf.api_format_json()`) |
| **Real** | 実際の `NODE_CLASS_MAPPINGS` を呼ぶ。tensor が返る。standalone 専用。 | shadow graph (`track_workflow`) 経由のみ |
| **Naked** | `load(naked=True)`。素の ComfyUI クラス。互換モード。 | しない |

## 4. 実行順と重複排除

- **id は呼び出し順**: `assign_id` が `f'{type}.{type_id}'` を per-class カウンタで生成。
  → JSON の id は「そのクラスのノードを何個先に作ったか」に依存。
- **重複排除は Python の object identity**: `_objid_id_map[builtins.id(obj)]`。
  同じ `NodeOutput` を 2 回使えば 1 ノード。
  **テキスト上同一の呼び出しを 2 回書くと 2 ノード**。
  ソースに `TODO: Hash inputs recursively to utilize cache better?` と自認あり。
- 出力は出力ノードから post-order DFS (memoize)。子が先 = トポロジカル。
- 複数出力は fake ノード `{'class_type': 'ComfyScript'}` で束ねて後で `del`。
- 内容アドレスな再利用は real mode の `Workflow(cache={})` のみ。
  `virtual_outputs[0].api_format_json()` (= 祖先部分グラフ全体のシリアライズ) をキーにする。
  オプトインで、"Workflow cache requires `track_workflow`" の警告付き。

## 5. 未対応・カスタムノード

- 公式の主張は「組み込み全部 + ほぼ全部のカスタム (UI-only JS ノードを除く)」。
- ただし:
  - **UI-only JS ノード**は API ベースのクライアント全てから見えない。
    特別扱いは `Reroute`, `Reroute (rgthree)`, `PrimitiveNode`, `Note` のみ (`JS_NODES`)。
  - **動的 `INPUT_TYPES`** は「スナップショットされる」だけで、
    呼び出しごと/セッションごとに変わるものは表現不能。
  - **`IS_CHANGED` / `VALIDATE_INPUTS` / lazy (`LazyCell`)** は
    コードベースに存在しない (`# TODO: LazyCell` コメントのみ)。
  - **`INPUT_TYPES` と `FUNCTION` の不一致** が実際の故障源。
    real mode は `_get_valid_kwds` で `FUNCTION` のシグネチャを調べ、
    `ComfyScript: {name}: Invalid kwds: {...}` を出す (PR #85, FooocusLoader)。
  - `MULTIPLEXER_NODES` / `SWITCH_NODES` のような **ハードコード表が腐る**
    (ある `blend_mode` 入力は「削除された」とコメントあり)。

## 6. 既知の制限・seed・`Workflow()`

- **`Workflow()` は再入不可**: `__enter__` がグローバル output hook を差し込み、
  二重で `RuntimeError('Output hook already set')`。`_instance` に "TODO: Thread-safe"。
- 出力ノードはそのグローバル hook で捕捉 (`info['output_node']`)。
  → **宣言的ではなく暗黙**。
- real mode は ComfyUI のキャッシュを使えない (自前で避ける責任)。
- GUI 専用概念 (seed の randomize、mute、bypass、group) は API 形式に存在しない。
  → 変数 / `if` / コメントでエミュレートせよ、と docs が言う。
  node mode は `0 Always / 1 On Event / 2 Never / 3 On Trigger / 4 Bypass` だが
  `TODO: 1~3` で bypass のみ実装。
- **seed**: ただの `INT`。**`control_after_generate` は一切モデル化されていない**。
  `_get_widget_value_names` で「`seed` / `noise_seed` という INT の直後に
  `control_after_generate` を名前として足す」インデックス合わせのハックがあるだけ。
  → 生成スクリプトの seed は固定リテラルで、ランダム化の意味論は無い。
- 数値のレンジ/精度は **一切検査しない**。 docs はこれを「機能」と説明するが、
  型付き DSL には危険。

---

## 7. 我々の設計への教訓

### 真似する

1. **引数順は 1 箇所で確定させ、JSON は named-only にする。**
   ComfyScript の位置引数は `_positional_args_to_keyword(info, args) | kwds` の
   糖衣に過ぎず、real mode はスキーマ順≠実装順のために `args_to_kwds=True` を強制している。
   → 我々は最初からキーワード引数のみ。順序規則は 1 箇所 (`comfyc-schema`) に閉じ込める。
2. **bool-enum は `bool` + 明示的な逆写像で受ける。**
   `[False, True]` と `{enable/disable, on/off, true/false, yes/no}` を `is_bool_enum` で
   検出して `bool` に型付けし、`_map_input` で `'enable'` に書き戻す。
   エコシステムに遍在する最も価値あるスキーマの歪みで、
   素朴な `Literal['enable','disable']` では表現できない。

### 避ける

3. **「たまたま公称」な型を作らない。**
   `get_global_enum` は **値集合が一致する任意の既存 enum を流用**し、
   さらに全 StrEnum 引数を `Enum | str` に緩める。
   → ノード A の sampler と B の sampler が「値リストが一致したから」同じ型になり、
   `| str` が唯一の検査を消す。
   我々は **正準語彙レジストリ** + 入力ごとの別名 にし、
   `str` の逃げ道は `Raw[T]` という別型で明示させる。
4. **object identity によるノード重複排除をしない。**
   `_objid_id_map[builtins.id(obj)]` なので、同一呼び出し 2 回で 2 ノード。
   内容アドレスは real mode のオプトイン cache だけ。
   → 我々は `(class_type, resolved_inputs)` のハッシュを **既定** にして CSE を効かせる。
   (ただし §5.7 のパス id と両立させる必要がある → 「id はパス、CSE は別レイヤ」で分離)
5. **optionality と多重度をシグネチャの後処理で表現しない。**
   「既定値より前の非既定パラメータを `X | None` に広げる」後処理、
   複数出力の `@overload` 欠如、`tuple[...]` か裸かの揺れは、
   すべて「Python クラスの `__new__` を標的にした」ことの帰結。
   → **IR (input に default/optional/lazy/IS_CHANGED フラグ、出力スロット) を真実の源**にし、
   バインディングは出力として生成する。そうしないと `IS_CHANGED` / lazy /
   スロット別出力型が永久に表現不能になる (実際そうなっている)。

---

## 8. 設計への具体的反映

| 項目 | 反映先 |
|---|---|
| キーワード引数のみ / 順序は schema 層に一元化 | 01 §5.1 |
| bool-enum → `bool` + 逆写像 | 01 §3.1, 06 §2 |
| 語彙レジストリ (canonical vocab) + `Raw[T]` | 01 §3.2 に追記 |
| id はパス / CSE は別レイヤ | 01 §5.7, 02 §5.3 |
| IR を真実の源に (スキーマ → バインディング生成) | 02 §4 |
| `control_after_generate` は manifest 側 | 01 §5.4, 03 §4 |
| `IS_CHANGED` / lazy は明示的に「静的検査の範囲外」と宣言 | 04 CCP0605 |

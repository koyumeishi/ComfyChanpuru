# 04. 診断カタログ

> **規範は [`reference/language.md`](../../reference/language.md) §9 の表である。本書は経緯資料であり、
> 未発行のコード (CCP0105 等) や旧定義 (CCP0317 の widget 型) を含む。**
>
> ステータス: ドラフト。LSP の diagnostics / code action と 1:1 対応させる。

---

## 1. 方針

- コードは `CF` + 4 桁 (`CCP0101`)。
- 100 番台: 構文 / 200 番台: 名前解決 / 300 番台: 型 / 400 番台: グラフ / 500 番台: スキーマ / 600 番台: 警告。
- 各診断は「なぜダメか」+「どう直すか」を必ず含む。修正候補があるものは `Fix` を付ける。
- エラーメッセージは **英語で書き、日本語訳を併記** する (UI 言語切替のため)。

---

## 2. 構文 (1xx)

| code | 意味 | 修正候補 |
|---|---|---|
| CCP0101 | 予期しないトークン | 最寄りの類似トークンを提示 |
| CCP0102 | 閉じ括弧がない | 対応する開き位置をラベル表示 |
| CCP0103 | 文字列リテラルが閉じていない | — |
| CCP0104 | 数値リテラルの書式が不正 | — |
| CCP0105 | インデント不整合 (案 B の場合) | 直前ブロックに合わせる |
| CCP0106 | 位置引数 (名前付き引数のみ許可。ただし math ライブラリ関数と組み込み `fixed`/`increment` は位置引数可) | `name = value` 形式に直す |
| CCP0107 | `let` 無しの変数束縛 | `let` を挿入 (整形器でも補える) |

## 3. 名前解決 (2xx)

| code | 意味 | 修正候補 |
|---|---|---|
| CCP0201 | 未定義の変数 | スコープ内の近い名前を提示 |
| CCP0202 | 未定義のノードクラス | `/object_info` から fuzzy 候補 3 件 |
| CCP0203 | 未定義の名前空間 (`use` 無し) | `use pack.xxx as xxx` を挿入 |
| CCP0204 | モジュールが見つからない / 単一ファイルモードでモジュールを読めない (規範: spec §11。旧案の「未使用変数」とは別) | `--lib-path` / 配置を確認 |
| CCP0205 | `pub` でない宣言への他モジュールからのアクセス (規範: spec §11) | 宣言に `pub` を付ける |
| CCP0206 | 名前の重複定義 | リネーム |
| CCP0207 | 到達不能なコード | 削除 |
| CCP0208 | グラフ内で再帰呼び出し | インライン化を促す |

## 4. 型 (3xx)

| code | 意味 | 修正候補 |
|---|---|---|
| CCP0301 | 型不一致 (期待 / 実際を表示) | 型変換ノードの挿入提案 |
| CCP0302 | 引数の型が合わない | 同上 |
| CCP0303 | 必須引数の欠落 | 引数を挿入 (デフォルトがあれば補完) |
| CCP0304 | 未知の引数名 | did-you-mean + 削除 |
| CCP0305 | 引数の重複指定 | 後者を削除 |
| CCP0306 | 列挙値が候補に無い | 近い候補 3 件 |
| CCP0307 | 数値がレンジ外 | 境界値にクランプ |
| CCP0308 | `int` を `float` に要求された (逆) | 明示変換 |
| CCP0309 | `any` (`*`) 型への代入 | 抑制コメントを提案 |
| CCP0310 | 戻り値の型が宣言と違う | — |
| CCP0311 | 出力を持たないノードの戻り値を使用 | — |
| CCP0312 | 複数出力ノードでフィールド未指定 | 出力名の一覧を提示 |
| CCP0313 | 存在しないフィールド (出力名) | 近い出力名を提示 |
| CCP0314 | `const` が必要な箇所に `handle` を渡した | コンパイル時評価を要求 |
| CCP0315 | `param` にソケット型を指定 | primitive 型のみ可 |
| CCP0316 | 定数評価の失敗 (0 除算・整数オーバーフロー・非有限な浮動小数結果、指数表記を含む非有限リテラル) | 演算式を直す |
| CCP0317 | 明示 widget 型 (`widget.*`) の組み合わせ・既定値の不正 (種別と内側の型の不一致、必須の型引数なし、色でない既定値、拡張子の不一致、`get()` への引数) | 種別に合う型・値に直す |

## 5. グラフ (4xx)

| code | 意味 |
|---|---|
| CCP0401 | 出力ノードが 1 つも無い (空のグラフ。戻り値が IMAGE/AUDIO なら自動シンクされるため対象外) |
| CCP0402 | 到達不能ノード (どの出力からも辿れない) |
| CCP0403 | サイクル検出 (通常は型検査で防がれる) |
| CCP0404 | 展開上限超過 (`#limit(unroll)`) |
| CCP0405 | 同一ノードの意図しない重複 (同一引数で複数回呼んだ) |

## 6. スキーマ (5xx)

| code | 意味 |
|---|---|
| CCP0501 | スキーマ DB が見つからない (`comfyc nodes sync` を促す) |
| CCP0502 | スキーマとサーバの fingerprint 不一致 |
| CCP0503 | 使用中のノードがサーバに存在しない (カスタムノード削除) |
| CCP0504 | ノードが deprecated |
| CCP0505 | 動的 combo のため値検査をスキップ |
| CCP0506 | サーバのバージョンが古い (必要な機能が無い) |

## 7. 警告 (6xx)

| code | 意味 |
|---|---|
| CCP0601 | `*` (any) 型への接続 — 実行時エラーの可能性 |
| CCP0602 | `OUTPUT_IS_LIST` ノードの出力を単一値として使用 |
| CCP0603 | `INPUT_IS_LIST` ノードに単一値を接続 (自動でラップされる) |
| CCP0604 | lazy 入力を持つノード — 未評価になる可能性 |
| CCP0605 | `VALIDATE_INPUTS` を持つノード — 静的検査では不十分 |
| CCP0606 | 純粋ソケット入力に定数を渡した (API 形式では表現不可) |
| CCP0607 | seed が固定 — 再現性のため明示を推奨 |
| CCP0608 | 大きな画像サイズ / 高 step (実行時間の警告) |
| CCP0609 | 未使用の出力 (PreviewImage などが無い) |

---

## 8. 代表的な診断の文面

### CCP0301 型不一致

```
error[CCP0301]: type mismatch: expected `LATENT`, found `IMAGE`
  --> src/hires.chanpuru:14:24
   |
14 |     up = n.LatentUpscaleBy(samples = image, ...)
   |                                      ^^^^^ `image` is `IMAGE`
   |
   = help: `LATENT` is expected by `LatentUpscaleBy.samples`
   = help: insert `n.VAEEncode(pixels = image, vae = vae)` to convert IMAGE -> LATENT
```

### CCP0306 列挙値

```
error[CCP0306]: `sampler_name` has no variant `eular`
  --> src/txt2img.chanpuru:12:20
   |
12 |         sampler_name = "eular",
   |                        ^^^^^^^ not a valid sampler
   |
   = help: did you mean `"euler"`?
   = note: valid values: euler, euler_ancestral, heun, dpm_2, dpm_2_ancestral, ...
```

### CCP0303 必須引数の欠落

```
error[CCP0303]: missing required argument `latent_image`
  --> src/txt2img.chanpuru:10:5
   |
10 |     latent = n.KSampler(
   |     ^^^^^^^^^^^^^^^^^^^^ `KSampler` requires `latent_image`
   |
   = help: add `latent_image = <LATENT>`
```

### CCP0402 到達不能ノード

```
warning[CCP0402]: node is not reachable from any output node
  --> src/txt2img.chanpuru:18:5
   |
18 |     n.CLIPTextEncode(text = "unused", clip = ckpt.clip)
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ this node will not be executed
   |
   = help: connect it to an output node, or remove it
```

### CCP0606 ソケット入力への定数

```
warning[CCP0606]: cannot pass a literal to the socket-only input `samples`
  --> src/x.chanpuru:9:18
   |
 9 |     n.SomeNode(samples = 512)
   |                 ^^^^^^^^^^^^ API format cannot express a literal on a pure socket input
   |
   = help: link a node that produces `LATENT` instead
```

---

## 9. 抑制 (allow)

```rust
#[allow(any)]                 // CCP0601 を抑制
#[allow(unused)]              // CCP0204
#[allow(graph(unreachable))]  // CCP0402
```

- スコープは「次の 1 文」または「ブロック全体」。
- 抑制した診断は `comfyc check --show-suppressed` で確認できる (隠れエラー防止)。
- **CCP0301 (型不一致) は抑制不可**。実行時に確実に失敗するため。

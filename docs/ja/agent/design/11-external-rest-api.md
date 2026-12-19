# 11. 外部ソフト向け REST API (recipe 生成 POST → 結果 buffer)

> ステータス: **Phase 1 実装済み** (2026-12-15、`crates/comfyc-web/src/ext_api.rs`)。
> 本書の決定は §2 に集約する。実装フェーズは §14。
> 実装済み範囲: health / recipes / descriptor / temp upload / 非同期生成 (+`?wait=` 同期) /
> 出力バイナリ / Problem Details / 厳格検証 / Bearer 認証 / 固定サーバ+allowlist /
> 同時実行制御 (Phase 1 分) / 通常 Image widget の temp 既定化+永続化オプション。
> Phase 2 残り: multipart ワンショット、同梱カスタムノードによるゼロファイル・バッファ、
> ZIP 出力、キャンセル、ロングポーリングの完全形。
>
> 前提資料: [`03-json-format.md`](03-json-format.md) §4 (recipe 形式)、
> [`08-generate-widgets.md`](08-generate-widgets.md) (param descriptor)、
> [`02-architecture.md`](02-architecture.md) (生成アプリの責務)。
>
> 設計過程: API設計 / セキュリティ / 外部ソフトUX / 運用・実装 の4観点で
> subagent から独立意見を収集し、矛盾する推奨は §2 で裁定した (§15 に裁定ログ)。
> 入力の一時性 (ephemeral) については設計レビュー指摘を受けて改訂済み (§6.1、§15)。

---

## 1. 目的と前提

### 1.1 ユースケース

外部ソフト (画像編集ソフトのプラグイン、バッチ処理、デスクトップアプリ等) から
ComfyChanpuru の recipe 生成モードを REST で呼び、**画像 buffer を投げて
フィルタ処理後の buffer を受け取る**。典型フロー:

1. 編集ソフトが選択範囲 / レイヤーを PNG バイト列化する
2. recipe (例: 明るさ・コントラスト調整、img2img) とパラメータを POST する
3. 完了後、結果画像バイト列を取得しレイヤーとして貼り戻す

生成そのもの (txt2img 等、入力画像なし) も同 API で扱う。

### 1.2 現行資産 (再検証済み)

新 API は水から作るものではない。既存 `comfyc-web` (tiny_http, 既定
`127.0.0.1:8765`、`crates/comfyc-web/src/main.rs:69-73`) には以下が既にある:

| 部品 | 現行 | 根拠 |
|---|---|---|
| 非同期実行 | `POST /api/submit` → `202 {jobId}`、別スレッド実行、進捗は WS 優先 + history ポーリング (250ms) フォールバック | `jobs.rs:141-179`, `jobs.rs:87-128`, `comfyc-client/src/lib.rs:201-252` |
| recipe → prompt | `apply_params` が `json_path(s)` へパッチ (bool-enum on/off、color format、list `__value__` ラップを含む) | `comfyc-client/src/lib.rs:440-527` |
| 入力 upload 中継 | 生バイト本文 → ComfyUI `/upload/image` (multipart 手組み) | `generate_api.rs:438-481`, `comfyc-client/src/lib.rs:295-352` |
| 結果取得 | `/api/view?job=` プロキシ、出力収集は `images/gifs/audio/files/text/videos` 横断 + `kind` 付与 | `jobs.rs:321-416`, `jobs.rs:436-495` |
| recipe 発見 | ツリー (`GET /api/generate/recipes[/<id>]`) とライブラリ (`/api/generate/library`) の二系統 | `recipes.rs:24-87`, `generate_api.rs:92-162` |
| 上限の前例 | upload 32MiB (`MAX_UPLOAD_BYTES`)、recipe 2MB、history 200件、timeout 既定600s・clamp `1..=3600` | `http.rs:19`, `store.rs:14-20`, `jobs.rs:44-48` |

逆に、外部向けに不足しているもの: 認証 (全 `/api/*` 無認証・`main.rs:561-667`)、
multipart 受信パーサ (workspace に依存なし)、上限付き JSON 読み取り
(`read_json` は無制限、`http.rs:4-16`)、出力ダウンロードの上限
(`download_view` は無制限読み、`comfyc-client/src/lib.rs:264-287`)、
ジョブの上限・TTL・同時実行制御 (`jobs.rs:113-117` は insert のみ)、
機械可読エラー (全面 `{"error":"..."}` 文字列)、キャンセル手段。

### 1.3 非ゴール (v1 ではやらない)

- ComfyUI への直接 POST を外部ソフトにさせること (本 API がプロキシする)
- 入力画像の ComfyUI input ディレクトリへの**永続配置** (既定は temp の ephemeral、§6.1)
- 出力シンクの書き換え (Save→Preview の自動変換)。出力の永続性は recipe 作者の責任 (§9.3)
- 出力のトランスコード (形式変換)。出力形式は recipe のグラフが決める (§9.4)
- 画像編集ソフト側の貼り戻し位置 (bbox) の受け渡し (プラグイン自身が持つ)
- ストリーミング / chunked 応答 / keep-alive (現行基盤は `Connection: close`
  固定 + Content-Length 固定、`http.rs:48-61`。将来課題として §16)
- ウイルススキャン内蔵、TLS 終端内蔵 (§12.5)

---

## 2. 決定事項サマリ (裁定)

| # | 決定 | 理由 (要点) |
|---|---|---|
| D1 | 名前空間は **`/api/ext/v1/`** とし、既存 `/api/*` (ブラウザ UI 用) は無改修で共存。`POST /generate` は採らない | `GET /generate` は HTML ページ占有済み (`main.rs:572-574`)。`/v1/*` 単独より既存 `/api` 名前空間に寄せる方が将来の配信・プロキシ接頭辞と衝突しにくい |
| D2 | 実行は **非同期 `202` + ポーリングを正規形**。同期ショートカット `POST ...?wait=<秒>` (上限付き) を併設し、超過時は 202 にフォールバック | 生成既定 600s・最大 3600s (`jobs.rs:44-48`) と同期 HTTP は両立しにくい。ただし短時間レシピ + 編集ソフトの UX のため同期形も要る。`?wait=true` (無上限ブール) は採らない |
| D3 | 入力は **ephemeral (一時) を既定**とする。ファイル入力 (LoadImage 系) の recipe には ComfyUI の **temp ディレクトリ**へ upload し、注釈付きファイル名 `<subfolder>/<name>[temp]` で LoadImage に読ませる (カスタムノード不要、§6.1)。**base64 バッファ入力** (STRING から直接 IMAGE を作る同梱カスタムノード経由、ゼロファイル) は Phase 2 の opt-in。クライアント転送は 2段階 upload / JSON+base64 / multipart (Phase 2) のいずれでもよく、サーバ側で temp 配置・バッファ束縛に正規化する | 永続な input への upload はストレージ・セキュリティ上の負債。temp は ComfyUI 起動時に全消去されるスクラッチ領域で、LoadImage は `[temp]` 注釈を `VALIDATE_INPUTS` で受理する (ComfyUI ソースで検証、§6.1)。一方、標準 ComfyUI と手元の object_info フィクスチャには汎用 base64→IMAGE ノードが無いため、ゼロファイル化には同梱ノードのインストールが要り第1フェーズの正規形にできない |
| D4 | 出力は **JSON マニフェスト (`outputs[]`) + 出力ごとの URL** を既定。バイナリ直返しは「同期モードで完了し、出力が単一ファイルのとき」のみ。ZIP は明示要求時のみ。base64 埋め込みと multipart/mixed 応答は既定にしない | 1リクエストで複数出力・非画像混在を扱える唯一の形。編集ソフトが最も喜ぶ単一画像ケースは同期バイナリで満たす |
| D5 | エラーは新名前空間では **RFC 9457 Problem Details** (`application/problem+json`)。拡張で `code` / `retryable` / `errors`(param別) を持つ。既存 `/api/*` の `{"error":...}` は変えない | 機械可読コード + 人間向け文面 + param 別詳細を同時に返せる。C# の `ProblemDetails` への写像も容易 |
| D6 | ComfyUI サーバは **サーバ側設定に固定** (`--comfy-server`)。リクエストの `server` は任意指定とし、固定値または `--allow-server` 完全一致 allowlist に含まれる場合のみ受理 | リクエスト任意 server は SSRF の足場 (現行 `valid_server_url` は scheme prefix のみ、`http.rs:36-46`)。外部ソフトに2つの URL を書かせる UX も悪い |
| D7 | 認証は **Bearer トークン** (`Authorization: Bearer`)。loopback bind 時はトークン任意 (Host 検証 + Origin 検証を常時適用)。**非 loopback bind でトークン未設定なら起動失敗** (fail-closed) | 現行は無認証。遠隔公開時に無認証のままであることを許さない。詳細 §12 |
| D8 | recipe は **登録済み id (`tree:` / `library:` 名前空間付き ref) を正規形**。インライン recipe JSON と `.chanpuru` ソース指定は `--allow-inline-recipe` 明示フラグ時のみ。prompt 直指定は v1 に入れない | インライン recipe = 任意ノード実行 = ComfyUI プロセスでのコード実行権 (`validate_recipe` は graph 非空しか見ない、`store.rs:307-333`)。既定で渡さない |
| D9 | params は **宣言型の JSON 値をそのまま渡す** 契約。変換 (on/off、color format、`__value__` ラップ) はサーバの `apply_params` の責任のまま。**未知 param 名・型不一致・範囲外は 422 で拒否** (現行の「無視」挙動とは意図的に変える) | 08 §3 の責務分担を API 契約にする。綴りミスが「既定値で静かに実行」になる事故を防ぐ |
| D10 | 入力は **temp 領域 (`comfyc-ext/<要求UUID>/` サブフォルダ) + サーバ生成名** (`comfyc-api-<128bit乱数>.<ext>`)、`overwrite=false` で配置し、prompt には `<subfolder>/<name>[temp]` 注釈形で渡す。元ファイル名は保存しない。出力シンクは recipe 側の宣言に従う (Preview 系 = temp の ephemeral、Save 系 = 永続で recipe 作者の責任、§9.3) | 現行の元名 + `overwrite=true` + input 直置き (`generate_api.rs:473`) は上書き・推測・恒常残留を許す。要求単位のサブフォルダにより、同一FS運用時の後片付けも単位化できる |
| D11 | 同時実行は **セマフォ + 有界キュー** (既定: 同時2・キュー8、超過は 429 + `Retry-After`)。1リクエスト = 1入力 (ファイル param ごとに1つ) / 複数出力可。バッチ生成の増幅は契約で排除 | 現行は無制限 spawn (`jobs.rs:118`)。GPU 1枚ではキューイングが実態に合う |
| D12 | 外部 API の生成は **UI 履歴へ既定で記録しない** (`--record-history` で opt-in)。job id は推測不能な乱数形とし、参照には同一トークンを要する | 履歴の `values` にはプロンプト本文が入る (`jobs.rs:292-293`)。画像バイト列を保存しない現行方針 (`store.rs:9-11`) は維持 |
| D13 | 実装は **同一バイナリに新モジュール `ext_api.rs` を追加**。別プロセス化はしない | schema / store / jobs の二重持ちを避ける。§14 |

---

## 3. アーキテクチャと処理フロー

```
外部ソフト                         comfyc-web (本API)                 ComfyUI
    |                                    |                                |
    |-- GET /api/ext/v1/health --------->|                                |
    |-- GET /api/ext/v1/recipes -------->|                                |
    |-- GET .../recipes/tree/<id>/descriptor (params/outputs 予告)       |
    |                                    |                                |
    |-- POST /api/ext/v1/uploads ------->|  magic bytes/寸法検証          |
    |    (生バイト, Content-Type)        |-- POST /upload/image type=temp >| (temp/comfyc-ext/<uuid>/)
    |<-- {uploadId} ---------------------|                                |
    |                                    |                                |
    |-- POST /api/ext/v1/generations --->|  recipe解決→strict検証         |
    |    {recipeRef, values, inputs,     |  apply_params → prompt         |
    |     Idempotency-Key}               |  (ファイルparamは [temp] 注釈形) |
    |                                    |-- POST /prompt --------------->|
    |<-- 202 + Location + Retry-After ---|                                |
    |                                    |   (WS進捗 or history polling)  |
    |-- GET /api/ext/v1/generations/<id> |<-------------------------------|
    |<-- {status, progress, outputs[]} --|                                |
    |-- GET .../outputs/<index> ------->|  -- GET /view ---------------->|
    |<-- バイナリ (ETag, no-store) -------|                                |
```

同期ショートカット (`?wait=`) では `202` の代わりに待機し、完了すれば結果を直接
(単一出力ならバイナリ、複数ならマニフェスト JSON) 返し、未完なら 202 を返す (§8)。

サーバ内部の責務分担は現行のまま: 本 API は「解決・検証・マッピング」だけを行い、
実行は既存 `spawn_run_job` (`jobs.rs:87-128`)、変換は `apply_params`、
upload/download は `comfyc-client` を再利用する (§14)。

---

## 4. エンドポイント一覧

| # | メソッド & パス | 用途 | フェーズ |
|---|---|---|---|
| 1 | `GET /api/ext/v1/health` | 死活 + バージョン + ComfyUI 接続可否 (URL は晒さない) | 1 |
| 2 | `GET /api/ext/v1/recipes` | recipe 一覧 (ツリー + ライブラリ統合、ref 付き) | 1 |
| 3 | `GET /api/ext/v1/recipes/tree/<id>/descriptor` | パラメータ定義・出力予告 (シンク種別含む)・自動生成 JSON Schema | 1 |
| 4 | `GET /api/ext/v1/recipes/library/<id>/descriptor` | 同上 (ライブラリ recipe) | 1 |
| 5 | `POST /api/ext/v1/uploads` | 入力ファイルの ephemeral upload (生バイト、temp 配置) → `uploadId` | 1 |
| 6 | `POST /api/ext/v1/generations` | 生成ジョブ作成 (非同期既定、`?wait=` 同期、`Idempotency-Key`、multipart は Phase 2) | 1 (multipart は 2) |
| 7 | `GET /api/ext/v1/generations/<jobId>` | 状態・進捗・マニフェスト取得 (ポーリング)。`?wait=<秒>` でロングポーリング可 | 1 (ロングポーリングは 2) |
| 8 | `GET /api/ext/v1/generations/<jobId>/outputs/<index>` | 単一出力のバイナリ取得 (ETag / 304) | 1 |
| 9 | `GET /api/ext/v1/generations/<jobId>/outputs?format=zip` | 全出力 ZIP (明示要求時のみ) | 2 |
| 10 | `DELETE /api/ext/v1/generations/<jobId>` | キャンセル要求 (ComfyUI `/interrupt`。全体停止である制約を文書化、§8.3) | 2 |
| 11 | `DELETE /api/ext/v1/uploads/<uploadId>` | upload の忘却要求 (同一FS時は実ファイルも削除、遠隔時はレジストリ除去のみ、§6.4) | 2 |

既存 `/api/*` (UI 用) は当面そのまま存続させる。移行は将来 (§14.4)。

---

## 5. 発見可能性 (discovery)

外部ソフトが最初に触るのは次の3つで足りる設計にする。

### 5.1 `GET /api/ext/v1/health`

```json
{ "status": "ok", "version": "0.1.0-beta.2", "apiVersion": "v1",
  "comfyui": { "connected": true } }
```

既存 `GET /healthz` は `"ok"` テキストのみで HTTP からはバージョンも接続状態も
取れない (`main.rs:575-577`, `main.rs:62-66`)。プラグインの「接続テスト」ボタンは
これ1本で足りる。ComfyUI の URL は返さない (内部情報)。接続判定は既存
`GET /api/backend` の `/system_stats` 3秒プローブ (`editor_api.rs:37-65`) を流用する。

### 5.2 `GET /api/ext/v1/recipes`

ツリー (`recipes.rs:24-34`) とライブラリ (`generate_api.rs:92-104`) の統合ビュー。
各要素は `{ref, name, description, paramCount, kind}` を持ち、`ref` がそのまま
生成リクエストの `recipeRef` になる:

- ツリー: `tree:image/sdxl/txt2img` (id は相対パス + stem、`03-json-format.md:281`、
  正本は `.chanpuru` で都度コンパイル `recipes.rs:54-87`)
- ライブラリ: `library:recipe-<seq>-<nanos>` (`generate_api.rs:137`)

名前空間を付ける理由は、スラッシュを含むツリー id とライブラリ id の衝突回避。

### 5.3 descriptor (`GET .../recipes/<ns>/<id>/descriptor`)

ツリー id は `/` を含むため URL エンコードして1セグメントで受ける
(既存 `handle_recipe_subpath` が全体をデコードして結合する方式、`recipes.rs:39-52` と同じ扱い)。

recipe 全文 (graph + `.chanpuru` ソース全文) ではなく、**外部クライアントに必要な
射影だけ**を返す。射影は descriptor から機械的に作れる
(`docs/ja/agent/design/08-generate-widgets.md:46-53` の表どおり `type` に既にある)。

```json
{
  "ref": "tree:image/sdxl/img2img",
  "name": "img2img",
  "description": "入力画像を再描画する img2img グラフ …",
  "params": [
    { "name": "prompt", "kind": "str", "widget": "text", "required": true },
    { "name": "image", "kind": "enum", "widget": "file", "media": "image", "required": true },
    { "name": "denoise", "kind": "float", "widget": "slider",
      "default": 0.6, "min": 0.0, "max": 1.0 },
    { "name": "seed", "kind": "seed", "default": null }
  ],
  "outputs": [ { "kind": "image", "node": "img2img/PreviewImage#0", "sink": "preview", "persistent": false } ],
  "variants": [ { "when": { "use_hrfix": true }, "outputs": [ … ] } ],
  "inputSchema": { "$schema": "…", "type": "object", "properties": { … } },
  "meta": { "source_sha256": "…", "schema_fingerprint": "sha256:…" }
}
```

- `min` / `max` / `max_exclusive` / `step` は emit 済み descriptor の `type` に
  既に存在する (`crates/comfyc-emit/src/recipe.rs:383-432`) ので、そのまま射影する
  (検証にも使う、§7.3)。08 のフィールド表に無いだけで実装はある。
- `outputs` はバリアントごとに変わりうる (`03-json-format.md:244-252`) ため、
  トグル値ごとの出力予告を含める。各出力にはシンク種別 (`sink`: `preview` / `save` / その他) と
  `persistent` (Save 系 = true、Preview 系 = false) を付け、実行結果が temp に一時的に
  置かれるか output へ永続化されるかをクライアントが実行前に知れるようにする (§9.3)。
  プラグインは「透過画像が返るか」も実行前に知れる。
- `inputSchema` は descriptor から自動生成する JSON Schema (enum→`enum`、
  int→`integer` + min/max、file→参照オブジェクト形)。手書き OpenAPI は
  recipe ごとに陳腐化するため採らない。固定エンドポイント部分の OpenAPI は
  実装時に別途用意してよいが、本書の表 (§4/§10) が正である。
- キャッシュ: `ETag` は `source_sha256` + `schema_fingerprint` の合成。
  `If-None-Match` 一致時は 304。
- 既知の不足: 動的選択肢 (モデル一覧など) の更新元 `comboSource {class, input}` は
  descriptor に無い (現行 `combo-options` は class/input 指定が必須、
  `generate_api.rs:592-621`)。Phase 2 で param への付加を検討する (§16)。

---

## 6. 入力 upload (`POST /api/ext/v1/uploads`)

### 6.1 配置先: 永続 input ではなく temp (ephemeral) とする理由

ComfyUI の `LoadImage` は input ディレクトリのファイルを名前で読むのが基本形だが、
ファイル名に `[temp]` / `[output]` / `[input]` の注釈サフィックスを付けると
その領域から読める (`folder_paths.annotated_filepath`)。検証は
`LoadImage.VALIDATE_INPUTS` が注釈付きパスの存在を確認する形であり、
この入力は汎用の combo 候補チェックの対象外になるため、`[temp]` 付きの値は
通る。また `/upload/image` は `type=temp` を受け、temp ディレクトリへ書く
(いずれも ComfyUI master の `nodes.py` / `folder_paths.py` / `server.py` /
`execution.py` で確認済み、2026-12-15 時点)。
temp ディレクトリは ComfyUI 起動時に全消去される (`main.py` の
`cleanup_temp_filesystem()`) スクラッチ領域である。

したがって外部 API の upload は **input へは一切書かず**、要求単位の
サブフォルダ `comfyc-ext/<要求UUID>/` にサーバ生成名で置き、prompt の
param 値には `<subfolder>/<name>[temp]` を束縛する。これにより:

- 入力ファイルが ComfyUI 環境に恒常残留しない (次回起動で消える。同一FS運用時は
  ジョブ完了後に即削除も可能、§6.4)
- 既存の LoadImage 系 recipe を無変更で使える (カスタムノード不要)
- 要求ごとのサブフォルダで、他クライアントのファイルを参照・上書きできない

完全にゼロファイル化 (base64 文字列をそのプロンプトでのみ有効なバッファとして
直接 IMAGE にする) には、STRING 入力からデコードするノードが要るが、
標準 ComfyUI にも手元の object_info フィクスチャにもそのような汎用ノードは
存在しない。そのため同梱カスタムノードによるバッファ転送は Phase 2 の
opt-in とし、第1フェーズの正規形は上記 temp 配置とする (§7.4)。

### 6.2 形式

リクエストは**生バイト列そのもの** (既存 `/api/generate/upload-image` と同型、
`generate_api.rs:438-439`)。クエリの `filename=` / `server=` は廃止し、ヘッダに寄せる:

| ヘッダ | 必須 | 意味 |
|---|---|---|
| `Content-Type` | ○ | メディア型 (`image/png` 等)。マジックバイト検証と一致しなければ 415 |
| `Authorization: Bearer …` | 条件付き (§12) | |
| `X-Filename` | △ | 拡張子のヒントのみ。**保存名には使わない** (§6.3)。無ければ `Content-Type` から決める |

201 応答:

```json
{ "uploadId": "comfyc-api-9f2c…(128bit hex).png", "mediaType": "image/png",
  "bytes": 123456, "width": 2048, "height": 1536 }
```

`uploadId` は temp 配置先への抽象参照であり、生成リクエストの `inputs` から
参照する (§7.1)。サーバは uploadId から配置先を解決し、prompt への束縛時に
`<subfolder>/<name>[temp]` 注釈形へ変換する (注釈形をクライアントに露出しない)。
サーバ側レジストリに uploadId → {配置先, 作成時刻, トークン識別子} を保持し、
参照時に同一トークンであることを確認する (他人の uploadId を別クライアントが
流用できない)。

### 6.3 検証と命名 (Must)

- **マジックバイト**と `Content-Type` / 拡張子の一致 (PNG/JPEG/WebP/GIF/BMP/AVIF、
  音声は WAV/MP3/FLAC/OGG、動画は MP4/WebM/MOV 等)。拡張子だけの現行検証
  (`generate_api.rs:451-459`) では polyglot がそのまま入るため強化する。
  許可集合は既存 `media_kind_of_filename` (`generate_api.rs:302-311`) を正とし、
  text 系 (txt/md/json/csv、`jobs.rs:329` の出力側分類と揃える) を追加する
  (現行の image/audio/video 限定では text param 用ファイルが運べない)。
- **寸法・画素数の事前検査**: ヘッダのみ解析 (PNG IHDR、JPEG SOF、WebP、GIF、BMP)。
  上限は総画素 64MP、一辺 16384px、アニメーションは frame 数上限あり (定数)。
  32MiB の圧縮データでもピクセル爆弾で数 GB に展開しうるため、完全デコード前に弾く。
- **配置は temp + サーバ生成名** (`comfyc-ext/<要求UUID>/comfyc-api-<128bit乱数>.<正規化ext>`、
  `type=temp`、`overwrite=false`) (D10)。現行クライアントの `upload_image` は
  `type=input` 固定 (`comfyc-client/src/lib.rs:325`) のため、type 引数化が要る
  (overwrite 引数は対応済み、`comfyc-client/src/lib.rs:330`)。
- prompt への束縛値は `<subfolder>/<name>[temp]` とする。LoadImage 系は
  `VALIDATE_INPUTS` 経由でこの注釈形を受理するが、検証対象はノードごとに異なる
  ため、束縛前に descriptor の使用先クラスが注釈形を許容するかを確認し、
  許容できないクラス (汎用 COMBO 検証が効くノード) には束縛せず 409
  `ephemeral_not_supported` を返す (§16 参照)。
- サイズ上限はデコード前バイト数で **32MiB** (既存 `MAX_UPLOAD_BYTES` 踏襲、
  `http.rs:19`)。超過は 413。空 body は 400。

### 6.4 後片付け (cleanup)

| 対象 | 既定の扱い |
|---|---|
| temp 配置の入力ファイル | ComfyUI 起動時に全消去 (temp の仕様)。**任意**: comfyc-web と ComfyUI が同一FSにある運用では、ジョブ終端後 (猶予付き) に要求サブフォルダごと削除する (`--comfy-temp-dir` 設定時)。遠隔 ComfyUI では削除手段が無いため「次回起動まで temp に残る」ことを契約に明記する |
| Preview 系の出力ファイル | 同じく temp。クライアント取得後に同一FSなら削除可能 (任意)。遠隔時は次回起動まで残る |
| Save 系の出力ファイル | output へ永続化される。**recipe 作者の責任** (§9.3)。外部 API は書き換えない |
| 既存ファイル参照 (`inputs` の `filename`) | 対象はクライアントが元からサーバ上に置いたファイルであり、本 API は消さない・消せないことを明記する |

`DELETE /uploads/<id>` (Phase 2) は uploadId レジストリからの除去要求であり、
同一FS運用時は実ファイルも削除する。遠隔時は「消去保証なし」と明記する。

---

## 7. 生成リクエスト (`POST /api/ext/v1/generations`)

### 7.1 JSON マニフェスト (正規形)

```json
{
  "recipeRef": "tree:image/sdxl/img2img",
  "values": { "prompt": "watercolor", "denoise": 0.6, "seed": 42 },
  "inputs": {
    "image": { "uploadId": "comfyc-api-9f2c….png" },
    "mask_image": { "filename": "already-on-server.png" },
    "style_images": [ { "uploadId": "…" }, { "$base64": "…", "mediaType": "image/png" } ]
  },
  "server": "http://127.0.0.1:8188",
  "timeoutSecs": 600
}
```

- **`values` と `inputs` を分ける。** `values` は宣言型リテラル (§7.3)、
  `inputs` はファイル/バッファ参照専用 (`uploadId` / サーバ上の既存ファイル名 /
  `$base64`)。転送方式 (temp 配置 / バッファ束縛) は recipe 側の param の
  使用先ノードで決まり、クライアントが選ぶものではない (§7.3、§7.4)。
  互換のため file param へ `values` にファイル名文字列を直接入れる現行 UI 形
  (`08-generate-widgets.md:83`) も受け、ただし同一 param が `inputs` にもある場合は 422。
- **`server` は任意** (D6)。省略時は設定の `--comfy-server`。固定値とも allowlist とも
  一致しない値は **403 `server_not_allowed`**。URL 正規化 (userinfo / query /
  fragment 禁止、path は `/` のみ) を固定値・allowlist の両方に適用する
  (現行 `valid_server_url` の prefix 検査だけでは
  `http://127.0.0.1@evil/` 等が通る、`http.rs:36-46`)。
- `timeoutSecs` は既定 600、`1..=3600` に clamp (既存慣行 `jobs.rs:44-48` を継承)。

### 7.2 recipe の指定方法 (相互排他)

`recipeRef` / `recipe` / `source` のうち**1つだけ**。複数指定は 422
`ambiguous_recipe` («どちらが効いたか» の曖昧さを残さない)。

| フィールド | 意味 | 既定 |
|---|---|---|
| `recipeRef` | `tree:<id>` / `library:<id>` (§5.2) | **正規形**。解決とコンパイルはサーバ (`recipes.rs:54-87`) |
| `recipe` | インライン recipe JSON (`03-json-format.md:193-259` 形) | `--allow-inline-recipe` 時のみ (D8)。`validate_recipe` (`store.rs:307-333`) + 全 `class_type` がスキーマ存在を検証 |
| `source` | `.chanpuru` ソース文字列 | `--allow-inline-recipe` 時のみ。サーバが現行スキーマでコンパイル (既存 `/api/run` 経路、`jobs.rs:13-82`)。スキーマ未ロードは 409 `schema_not_loaded` |

prompt JSON 直指定は v1 に**入れない** (既存 `/api/submit` は UI 専用として残す。
ただし §12.4 の警告を参照)。

### 7.3 param 値の契約と検証 (fail-closed)

**原則: クライアントは宣言型の JSON 値を渡す。prompt 形式への変換はサーバの責任**
(`08-generate-widgets.md:91-100`、`apply_params` `lib.rs:459-511`)。

| 宣言型 `kind` | 渡す JSON 値 | サーバ側変換 / 検証 |
|---|---|---|
| `bool` | `true` / `false` | bool-enum 使用先では on/off 文字列へ変換 (`lib.rs:460-472`) |
| `color` | `"#rrggbb"` 正規化 hex | descriptor `format` へ変換、不正値は 422 (`lib.rs:473-503`) |
| `str` | 文字列 (長さ上限あり、§11) | そのまま |
| `int` / `float` / `seed` | 数値。文字列数値 `"20"` は 422 (暗黙変換しない) | `type.min/max/max_exclusive` 範囲検証 (§5.3) |
| `enum` | 選択肢文字列 | descriptor `options` 非属は 422 |
| `list` | 素の配列 (ラップしない) | `{"__value__": [...]}` へラップ (`lib.rs:504-509`)。長さ・要素型を検証 |
| file (`widget:"file"`, `media`) | `inputs` の参照、または互換として `values` のファイル名文字列 | 使用先ノードで転送方式が決まる: LoadImage 系なら temp 配置した注釈形 `<subfolder>/<name>[temp]` へ束縛し、enum 候補チェックは適用しない (§6.1)。`list<file>` は参照の配列 (`08-generate-widgets.md:89`)。"server 上の任意ファイル名" 参照は (§12) allowlist 的に扱う |

検証ルール (Must、D9):

- **未知 param 名は 422** (現行 `apply_params` は黙って無視する `lib.rs:450-452`。
  厳密化は意図的変更として §14 で `ext_api` 側に検証を先行させる)。
- 型不一致は 422。特に**非 list 型への配列値は必ず拒否**する (配列はリンク
  `[id, slot]` と解釈されるため、`03-json-format.md:63-65`。リンク注入対策)。
- 未指定 param は従来どおり graph 既定値のまま (`lib.rs:450-452` の `continue`)。
  ただし descriptor 上 `required` (既定値なし宣言) の未指定は 422。
- `seed` は u64 範囲。未指定なら graph 既定 / null のまま (サーバは乱数を補わない。
  生成 UI のランダム化はクライアントの仕事。Phase 2 で opt-in 補充を検討、§16)。

検証責任の線引き: recipe 形状・param 型/範囲・ファイル参照存在・サイズ上限は
サーバが検証する。ノード整合など prompt 意味論は ComfyUI に委譲し、拒否されたら
`prompt_rejected` として 502 に写像する (§10)。

### 7.4 クライアント転送の集約と base64 バッファ (Phase 2 の同梱ノード)

クライアントから見た転送は §6 の 2段階 upload のほかに次を受け付ける。
サーバはどちらの形でも §6.1 の temp 配置 (Phase 1) へ正規化する。

- **JSON+base64 ワンショット**: `{"$base64": "…", "mediaType": "image/png"}` を
  `inputs` で受け、サーバがデコード→検証→temp 配置して当該プロンプトへ束縛する。
  クライアントは upload エンドポイントを意識しなくて済む。
  デコード後合計の上限は生バイトと同値 **32MiB** とし (超過は 413)、
  エンコード長で先に弾く (メモリ見積もり §14.2)。JSON マニフェスト全体の
  上限は base64 なしで 1MiB、ありで 48MiB とする。
- **multipart ワンショット (Phase 2)**: `POST /generations` に
  `multipart/form-data` で JSON パート (`manifest`) + ファイルパート
  (パート名 = param 名、list は同名繰り返し) を同梱する形。
  画像編集ソフトの「キャンバスをそのまま投げる」1往復 UX 向け。
  サーバ側に multipart パーサが無いため Phase 2 とし、実装する場合は
  「全文バッファ化してから解決」することでパート順序依存を排除する。

**完全ゼロファイルのバッファ転送 (Phase 2、opt-in)**: STRING (base64) 入力から
IMAGE/MASK テンソルを直接生成する同梱カスタムノード
(例 `LoadImageFromBase64`) を ComfyUI の `custom_nodes` へ導入し、recipe 作者が
ファイル param の代わりにバッファ param (`str` 型 + そのノード) で宣言する。
この形の param には image をファイルとして一切置かず、base64 リテラルを
そのまま prompt の widget 値として束縛する。判断条件は descriptor の使用先
クラスであり、`object_info` に当該クラスが無い環境では 409
`buffer_node_missing` を返して導入を促す。既存 LoadImage recipe は
自動的にはこの経路にならない (バリアントは bool トグル専用のため)。
注意: base64 リテラルは prompt JSON / ComfyUI の history に残るため、
§12 の通り履歴記録は既定 OFF を維持し、promptId 経由の履歴照会でも
本文を外部へ返さない。

---

## 8. 実行モデル

### 8.1 非同期 (正規形) と `?wait=` 同期ショートカット

- `POST /generations` (既定) → **202** + `Location: /api/ext/v1/generations/<jobId>`
  + `Retry-After: 2`。body は `{id, status, recipeRef, createdAt}`。
  既存 `job_to_json` (`jobs.rs:377-416`) の形を土台に、`images` を `outputs` へ
  改名したマニフェスト (§9.1) を返す専用シリアライザを使う。
- `POST /generations?wait=<秒>` → 最大 `<秒>` 秒まで同期的に待ち、完了すれば
  最終表現を直接返す。未完なら **202 を返す** (エラーにしない)。
  上限は **600 秒** (クライアント指定は clamp し、`Preference-Applied` で通知)。
  同期保持中は tiny_http スレッドを占有する (`main.rs:264-267`) ため上限を低く抑える。
- `Prefer: respond-async` (RFC 7240) も受け付け、`Prefer` をクエリより優先する。
  応答に `Preference-Applied: respond-async` を返す。
- ポーリング `GET /generations/<id>` は実行中・成功・失敗いずれも **200 + JSON**
  (成否は body の `status` で表す)。Phase 2 で `?wait=<秒>` ロングポーリング
  (上限 30 秒) を足す。
- 進捗 `progress {value, max, node}` はノード内部の進捗でありグラフ全体の % ではない
  (`comfyc-client/src/lib.rs:569-576`)。編集ソフト側は「ノード実行中 12/20」の
  ラベル + 不定バーが正確な表現。

### 8.2 冪等性と同時実行

- **`Idempotency-Key` ヘッダ対応。** キーと本文ハッシュの組で既存ジョブを返し
  (in-flight なら 202 + `Idempotent-Replayed: true`、完了後は 200 で同一マニフェスト)、
  同一キー・異なる本文は 422 `idempotency_conflict`。保持はメモリ内 TTL 1時間
  (ジョブ自体がメモリのみのため。ジョブの寿命はサーバ生存期間と文書化する)。
  キーを付けない POST は毎回新規実行 (ダブルクリック対策として付与を推奨と明記)。
- **同時実行制御**: セマフォ既定 2 + 有界キュー 8。キュー待ち状態 `queued` を
  マニフェストに含める。超過は **429 + `Retry-After`**。内部 UI ジョブは
  当面カウント対象外 (Phase 3 で共通ゲート化、§14)。queue なし直行とはしない:
  現行は無制限 spawn (`jobs.rs:118`) + ジョブ毎 WS + 250ms ポーリングで、
  GPU 直列の実態に対して無駄が大きい。

### 8.3 キャンセルとタイムアウト (Phase 2 の注意)

- `DELETE /generations/<id>` は ComfyUI `/interrupt` を呼ぶ。**ただし `/interrupt` は
  キュー全体を止める** (ジョブ単位のキャンセル API は ComfyUI 側に無い) ため、
  「他クライアントの生成も止まる」ことを契約に明記し、成功応答は 202
  (即時停止の保証はしない)。
- `timeoutSecs` 超過時も ComfyUI 上の prompt は走り続ける (現行
  `wait_for_completion` は Err を返すだけで interrupt しない、
  `comfyc-client/src/lib.rs:134-138`)。そのためタイムアウトエラーには `promptId` を
  同梱し「まだ実行中かもしれない」ことを明示する。二重実行は冪等キーが防ぐ。

---

## 9. 結果の表現

### 9.1 マニフェスト (既定)

```json
{
  "id": "gen-…", "status": "succeeded", "message": "done",
  "promptId": "…", "progress": null, "error": null,
  "outputs": [
    { "index": 0, "kind": "image", "filename": "x.png", "subfolder": "",
      "type": "output", "node": "9", "mediaType": "image/png",
      "url": "/api/ext/v1/generations/gen-…/outputs/0" }
  ]
}
```

- `kind` は既存分類 (image/video/audio/text/file、`jobs.rs:321-332`) を正とする。
- v1 では `outputs` に統一し、既存 `images` 名は残さない (既存 `/api/jobs` は無改修)。
- `width` / `height` は Phase 2 でヘッダ解析により付加する (upload 時と同じ解析器)。
  リサイズ含む recipe では出力実寸が入力と異なるため、編集ソフトの貼り戻し判断に要る。
- `entry` (ComfyUI history 全文) は含めない。外部クライアントは `outputs` だけで完結する。

### 9.2 バイナリ取得

`GET /generations/<id>/outputs/<index>` → バイト列そのもの。ヘッダ契約:

- `Content-Type`: 拡張子から。現行推定表は png/jpg/webp/gif/mp4 のみ (`http.rs:68-83`)
  のため、avif/bmp/audio/text へ拡張する (返さないとクライアントの種別判別が壊れる)。
- `ETag: "<sha256-hex>"` (強 ETag。出力は不変) + `If-None-Match` → 304。
- `Content-Disposition: attachment; filename*=UTF-8''…` (RFC 5987)。
- `Cache-Control: no-store`、`X-Content-Type-Options: nosniff` (§12)。
- 同期モード (`?wait=`) で完了し単一出力成果物がある場合は、このバイナリを
  POST 応答として直接返す (`Accept: image/*` 等の内容交渉に基づく)。
  複数出力時はバイナリ直返しをせずマニフェストを返す。
- ZIP (`?format=zip` 明示時のみ): 合計上限 256MiB。既定の `Accept: */*` では返さない。

### 9.3 出力シンクと永続性 (recipe 作者の責任)

出力の置き場所は recipe のシンクノードが決める。本 API はそれを書き換えない。

- **Preview 系** (`PreviewImage` / `PreviewAudio` 等): ComfyUI の temp ディレクトリへ
  書く (`output_node` だが output には保存されない)。次回起動で消えるため
  ephemeral であり、外部 API 向け recipe の推奨シンクである。
  chanpuru では、出力ノードを明示せず `IMAGE` / `AUDIO` 値を返すと
  Preview 系が自動シンクとして合成される (`docs/ja/agent/design/01-language.md:124-127,524-527`)。
- **Save 系** (`SaveImage` / `SaveVideo` / `SaveText` 等): output へ永続化される。
  残すか残さないかは recipe を用意する側の責任とし、本 API は descriptor の
  `outputs[].sink` とマニフェストの `persistent` フラグでそれを予告・明示するだけにする。
  プロンプト書き換え (Save→Preview) の自動変換は既定では行わない
  (版数・命名規則 (`filename_prefix` の連番) への副作用を避けるため)。
- 現行の同梱 recipe 例 (`recipes/image-basic/*.chanpuru`) は明示 `SaveImage` を
  使うため永続化する。外部 API から ephemeral 実行を期待する recipe は、
  シンクを明示せず値を返す形で書くこと。

### 9.4 フォーマットとメタデータ (制限として明記)

- 出力形式は recipe のグラフ (SaveImage 等) が決める。`outputs[].format` を
  descriptor に宣言させる将来拡張はあるが、**サーバ側トランスコードは v1 で行わない**。
  クライアント指定が宣言と違う場合は黙って変換せず 422 とする (§16)。
- 入力 PNG をそのまま ComfyUI 入力へ渡すためファイルとしては ICC/EXIF が残るが、
  ComfyUI 内のデコード→再エンコード往復で出力側の ICC/EXIF は通常失われる。
  これは v1 の既知制限として文書化する。Phase 3 で opt-in の ICC チャンク引き継ぎ
  (`icc: "input" | "strip"`、デコード不要のチャンクコピー) を検討する (§16)。
- 透過保持は recipe 構成次第であり API は保証しない。descriptor の file param に
  `alpha` 予告を足す案は §16。

---

## 10. エラー設計

新名前空間では **RFC 9457 Problem Details** を正規形とする
(`Content-Type: application/problem+json`)。

```json
{ "type": "https://comfychanpuru.example/problems/validation",
  "title": "Validation failed", "status": 422,
  "detail": "values.steps must be an integer",
  "code": "validation_failed", "retryable": false,
  "errors": { "steps": "expected int, got string" } }
```

原則: 機械可読 `code` + 人間向け `detail` + 構造化 `errors` の3点セット。
**`detail` は汎用文に留め、内部 URL・パス・例外全文は返さない** (サーバログ側にだけ出す)。
現行は URL エコーや例外全文返却が横行する (`generate_api.rs:51-53`, `jobs.rs:315`) が、
新 API では切り替える。

| 状況 | HTTP | `code` | retryable | 備考 |
|---|---|---|---|---|
| JSON 構文エラー、必須フィールド欠落 | 400 | `bad_request` | ✗ | |
| server が固定/allowlist 外 | 403 | `server_not_allowed` | ✗ | D6 |
| recipeRef / jobId / uploadId / 出力 index 不存在 | 404 | `not_found` | ✗ | 他クライアントの id も 404 で統一 (§12) |
| `Content-Type` 不一致 (multipart 期待箇所への JSON 等) | 415 | `unsupported_media_type` | ✗ | |
| 宣言型不一致・未知 param・enum 非属・範囲外・不正 color・参照不存在・複数 recipe 指定 | 422 | `validation_failed` / `ambiguous_recipe` | ✗ | `errors` に param 別詳細 |
| スキーマ未ロードで `source` compile 不可 | 409 | `schema_not_loaded` | ✗ | 既存は 400 (`jobs.rs:50-60`)。v1 では前提競合として 409 |
| バッファ転送なのに同梱ノードが ComfyUI に無い | 409 | `buffer_node_missing` | ✗ | §7.4。導入手順を `detail` に示す |
| temp 注釈形を許容しないノードへの束縛 | 409 | `ephemeral_not_supported` | ✗ | §6.3 |
| recipe コンパイル失敗 (`source` 時) | 422 | `compile_failed` | ✗ | `diagnostics` 拡張フィールド付き |
| 本文/画像/出力が上限超過 | 413 | `payload_too_large` | ✗ | 既存前例 `generate_api.rs:463` |
| ComfyUI 接続不可 | 502 | `comfyui_unreachable` | ✓ | |
| ComfyUI が prompt を拒否 | 502 | `prompt_rejected` | ✗ | ノード別エラー要約を `errors` に |
| 履歴上で実行失敗 | 502 (同期時) / 200+failed (非同期時) | `execution_failed` | △ | モデル未ロード等はここに入る |
| ジョブ自体の timeout | 504 (同期時) / 200+failed (非同期時) | `generation_timeout` | △ (promptId 同梱) | §8.3 |
| キュー満杯 | 429 + `Retry-After` | `too_many_requests` | ✓ | §8.2 |
| 同一 Idempotency-Key で異なる本文 | 422 | `idempotency_conflict` | ✗ | |
| 未対応の `Accept` 要求 | 406 | `not_acceptable` | ✗ | |
| トークン無効/欠落 (要る場合) | 401 | `unauthorized` | ✗ | |
| 予期しない内部エラー | 500 | `internal` | △ | |

同期モードでジョブが `failed` になった場合は 502 (`execution_failed`、
`jobId` 拡張フィールド付き) を返し、同期クライアントがジョブ JSON を
解釈せずに済むようにする。非同期では同じ事実を 200 + `status:"failed"` で表す。

現行 `ClientError` の種別 (`comfyc-client/src/lib.rs:17-30`: Http / WebSocket /
PromptRejected / ExecutionFailed / Timeout / Json) が文字列化で潰れる現状
(`jobs.rs:315`) を、新 API では上表へ写像する。

---

## 11. 機能制限一覧 (v1 契約)

| 項目 | 制限 (既定) | 根拠・備考 |
|---|---|---|
| upload 本文 | 32MiB / ファイル | `MAX_UPLOAD_BYTES` 踏襲 (`http.rs:19`) |
| JSON マニフェスト | 1MiB (base64 併用時 48MiB) | `read_json` 無制限への対策として上限付き読みを新設 (§14) |
| base64 インライン / バッファ | デコード後合計 32MiB | §7.4。超過はエンコード長で事前判定 |
| 画像寸法 | 一辺 ≤16384px、総画素 ≤64MP、frame 数上限 (定数) | ピクセル爆弾対策 (§6.3) |
| 出力 1ファイル | 64MiB | `download_view` への上限版追加が前提 (§14)。examples 配信の 64MiB 前例 (`recipes.rs:120`) と同水準 |
| 出力 ZIP 合計 | 256MiB | Phase 2 |
| param 文字列 | ≤10000 文字 (コード内定数) | フラグ化しない |
| param list | ≤100 要素、要素型検証あり | 同上 |
| recipe | 登録済み id のみ既定。インラインは 2MB 上限 (`MAX_RECIPE_BYTES`、`store.rs:18`) + ノード数 ≤500 (定数) | D8 |
| 同時実行 | 同時 2、キュー 8、超過 429 | D11。`--max-concurrent` / `--max-queue` で変更可 |
| 実行 timeout | 既定 600s、clamp `1..=3600` | `jobs.rs:44-48` 継承 |
| 同期保持 (`?wait=`) | 上限 600s | §8.1 |
| 1リクエスト | 入力は param ごとに1ファイル、出力は recipe 定義のまま複数可 | バッチ増幅の排除 (D11)。複数枚処理はクライアントが複数 POST する |
| job 保持 | メモリ内のみ、終了済み 200件 / 1時間で掃除 | 現行は無制限 insert (`jobs.rs:113-117`)。掃除は遅延実行で入れる (§14)。再起動で jobId は失効 (履歴解決はしないのが既定、§13 の opt-in 記録時を除く) |
| 入力/Preview出力の残留 | temp 配置のため次回 ComfyUI 起動で消去。同一FS時はジョブ終端後に削除可能 (任意、§6.4)。遠隔時は次回起動まで temp に残る | input への永続配置はしない (D3/D10) |
| Save 系の出力 | output へ永続化 | recipe 作者の責任 (§9.3) |
| 出力形式 | recipe が決定。サーバ側トランスコードなし | §9.4 |
| メタデータ | 出力の ICC/EXIF は原則失われる | §9.4 |
| 接続 | keep-alive 不可 (`Connection: close`)、chunked リクエスト不可 (Content-Length 必須) | `http.rs:48-61` の現行制約を契約として明記 |
| キャンセル | `/interrupt` はキュー全体を止める | §8.3 |
| 認証スコープ | トークン1本 (生成専用 vs インライン許可の分離は将来) | §12 |

---

## 12. セキュリティ設計

> 重要な非対称性: **既存 `/api/submit` (任意 prompt 実行可、`jobs.rs:141-179`)、
> `/api/view?server=` (任意 server + 任意ファイル取得可、`jobs.rs:436-495`)、
> `/api/run` が無認証のままでは、新 API だけ堅くしても迂回可能である。**
> 境界は「到達可能な一番弱い面」で決まる。§12.4 の追随を必須とする。

### 12.1 認証と bind 規則 (Must)

- Bearer トークン (`Authorization: Bearer <256bit ランダム>`)、比較は定数時間。
  トークンは query に埋め込まない (ログ漏洩)。供給は環境変数
  `COMFYC_API_TOKEN` を優先し、`--api-token` は次点 (CLI 引数は履歴に残るため注意喚起)。
  自動生成・ファイル保存は v1 で行わない (生成手順を文書に書く)。
- **非 loopback bind (`--host 0.0.0.0` 等) でトークン未設定なら起動失敗**。
  例外は明示フラグ `--allow-unauthenticated-remote` + 警告ログのみ。
- loopback bind 時はトークン任意。ただし次を常時適用する。

### 12.2 ブラウザ共存 (Must)

- **Host 許可検証**: bind 先の loopback 名/IP + ポート以外を 403 (DNS rebinding 対策。
  現行は Host 無検証)。
- **Origin / Sec-Fetch-Site 検証**: Origin あり + 変更系メソッドなら同オリジンのみ許可。
  Origin なし (非ブラウザ = 外部ソフト) は通す。CSRF (simple request での跨ぎ POST) 対策。
- トークンなし時の peer が loopback であることの確認 (Should。tiny_http から
  peer アドレスが取れるか実装時に確認、§16)。

### 12.3 上流 (ComfyUI) の扱い (Must)

- 固定 `--comfy-server` + `--allow-server` 完全一致 allowlist (D6)。
  URL 正規化で userinfo/query/fragment を拒否し、path は `/` のみ許可。
- ブラックリストのみで任意 server を許可する運用は採らない
  (DNS 名・16進 IP・IPv6 埋込等で回避可能。`--allow-any-server` のような
  危険フラグは設けず、使うなら設定側で明示する)。
- DNS 解決後の private IP チェック (TOCTOU) は v1 で行わない (ureq が再解決するため
  塞ぎきれない。allowlist で代替する旨を明記)。
- temp 配置の隔離: 配置先は要求単位サブフォルダ (`comfyc-ext/<要求UUID>/`) に限る。
  注釈形の束縛値 (`<subfolder>/<name>[temp]`) はサーバが生成し、クライアントが
  任意の temp パスを指定できない。ComfyUI 側の `is_within_directory` ガードと
  二重の防御になる。同一FS削除は `--comfy-temp-dir` 設定時に限る (遠隔FSへの
  削除リクエストは行わない)。

### 12.4 既存エンドポイントへの追随 (Must)

- 非 loopback bind 時は、既存 `/api/*` にも同一トークンを要求する
  (または起動失敗にする)。これ無しに本 API を遠隔公開しない旨を文書化する。
- あわせて既存の穴を Phase 3 で直す: `read_json` への全体上限、jobs の
  上限 + TTL、`new_id` の乱数化 (現行は seq + nanos で推測可能、
  `main.rs:530-537`)、handoff TTL、`/api/view` の filename 検証。

### 12.5 ログ・応答ヘッダ・TLS

- **監査ログ** (stderr、1リクエスト1行): 時刻、リクエスト id、トークン識別子
  (指紋 = sha256 先頭8桁。下記)、recipe ref、入力 bytes / mediaType / 寸法、
  param 名一覧、結果、所要時間、promptId、出力 bytes、エラーコード。
  **画像バイト列・base64・プロンプト本文・Authorization ヘッダは絶対に記録しない。**
  バッファ転送時は base64 本文に加え、そのハッシュも含めない (長さのみ)。
- 応答ヘッダ: `X-Content-Type-Options: nosniff`、`Cache-Control: no-store`。
- TLS は内蔵しない (tiny_http は平文)。遠隔 bind 時はリバースプロキシでの
  TLS 終端 / VPN / SSH トンネルを必須と文書化し、起動時に警告する。
- トークンローテーションは 2本併用 (`COMFYC_API_TOKEN_PREVIOUS`、Should)。

---

## 13. 設定一覧

| 設定 | 環境変数 | 既定 | 備考 |
|---|---|---|---|
| `--comfy-server` | `COMFYUI_INTERNAL_URL` (レガシー: `COMFYC_COMFY_SERVER`) | `http://127.0.0.1:8188` | バックエンド専用の ComfyUI 上流 (API 呼び出し先)。新 API の固定上流 (リクエスト側 server は allowlist 内のみ) |
| `--comfy-public-url` | `COMFYUI_PUBLIC_URL` | `http://localhost:8188` | ブラウザに露出するアドレス (Settings 入力欄 / "Open ComfyUI")。上流 API 呼び出しには使わない |
| `--allow-server` (反復可) | `COMFYC_ALLOW_SERVER` (PATH 区切り) | 空 | 完全一致 allowlist |
| `--comfy-temp-dir` | `COMFYC_COMFY_TEMP_DIR` | 未設定 (削除なし、起動時消去のみ) | 同一FS運用時の後片付け用 (§6.4) |
| `--api-token` | `COMFYC_API_TOKEN` | 未設定 (loopback のみ可、§12.1) | env 優先 |
| `--previous-api-token` | `COMFYC_API_TOKEN_PREVIOUS` | — | ローテーション grace (Should) |
| `--allow-unauthenticated-remote` | — | 無効 | 危険フラグ |
| `--allowed-host` (反復可) | `COMFYC_ALLOWED_HOST` | bind から自動導出 | Host 検証 |
| `--allow-inline-recipe` | — | 無効 | 危険フラグ (D8) |
| `--max-concurrent` / `--max-queue` | `COMFYC_EXT_MAX_CONCURRENT` 等 | `2` / `8` | §8.2 |
| `--max-input-bytes` | `COMFYC_MAX_INPUT_BYTES` | 33554432 | §11 |
| `--max-output-bytes` | — | 67108864 | §11 |
| `--max-image-pixels` / `--max-image-dimension` | — | 67108864 / 16384 | §6.3 |
| `--max-timeout-secs` | `COMFYC_API_TIMEOUT_SECS` | 600 | クライアント指定の clamp 上限 |
| `--record-history` | — | 無効 | 外部生成を UI 履歴に入れる opt-in (D12) |
| `--audit-log <path>` | `COMFYC_AUDIT_LOG` | stderr | §12.5 (Should) |

パラメータ検証の細部 (文字列長・list 長等の定数) はフラグ化せずコード内定数とし、
フラグは運用限界値に絞る (設定面の肥大化抑制)。

---

## 14. 実装計画

### 14.1 Phase 1 (最小、新規クレートなしで実現可能)

既存部品の組合せのみ: temp 配置の生バイト upload (2段階) + 非同期生成 + ポーリング +
単一出力バイナリ + descriptor/health + 厳格検証 + 固定 server + セマフォ。

| ファイル | 変更 | 規模感 |
|---|---|---|
| `crates/comfyc-web/src/ext_api.rs` (新規) | upload (type=temp) / generations 作成・取得 / outputs 配信 / recipes descriptor / health | 約450行 |
| `crates/comfyc-web/src/http.rs` | `read_json_limited` (take(limit+1) 版)、ヘッダ取得ヘルパ、Content-Type 推定表の拡張 | 約60行 |
| `crates/comfyc-web/src/main.rs` | `mod ext_api`、ルーティング4 arm、`State` への `ExtConfig` / inflight、引数群 (§13) | 約60行 |
| `crates/comfyc-web/src/jobs.rs` | `Job` への `created_at` / `finished_at` 追加、`prune_jobs` (200件/1時間)、キュー状態 | 約60行 |
| `crates/comfyc-web/src/generate_api.rs` | upload 処理を共通内部関数へ切り出し (既存ハンドラと共用) | 約20行差し替え |
| `crates/comfyc-client/src/lib.rs` | `upload_image` の type 引数化 (現行 input 固定)、`download_view_limited` 追加 | 約35行 |
| `crates/comfyc-web/tests/app.rs` | モック ComfyUI を使ったラウンドトリップ + 上限検証テスト追加 | 約150行 |

注釈形束縛の注意: モック ComfyUI は検証を行わないため、テストでは
「upload が type=temp で送られ、prompt の param 値が `[temp]` 注釈形である」ことを
モック側で記録して確認する。実 ComfyUI での受理は検証済み (§6.1) だが、
使用先クラスごとの許容確認 (§6.3 の `ephemeral_not_supported`) は
schema の `VALIDATE_INPUTS` 有無で判定する。

メモリ見積もり (全面 Vec 方式の現行前提): upload 1件でピーク約64MiB
(本文 Vec + multipart 組立 Vec)、base64 経路 (§7.4) で約107MiB。
同時 2 なら約214MiB が上限の目安となり、§11 の上限値の根拠とする。

テスト方針: 既存モック (`tests/app.rs:554-640` の `POST /prompt` /
`upload/image` / `history` / `view` 応答) がほぼそのまま再利用できる。
モックに失敗モード (prompt 400・遅延) を持たせる小改修と、413 / 429 /
未知 param 422 のケースを追加する。純粋関数 (validation、prune、token 検証、
recipe 解決) はユニットテストで担保する。

### 14.2 Phase 2 (利便形とゼロファイル・バッファ)

- **同梱カスタムノード** (`LoadImageFromBase64` 相当の Python ノードパックを
  リポジトリに置き、`custom_nodes` への配置手順を文書化する):
  `object_info` での存在検出、バッファ param の束縛、`buffer_node_missing` 409。
  これにより「base64 でそのプロンプトでのみ有効な画像バッファ」転送が可能になる。
- multipart ワンショット受信 (§7.4)。軽量パーサの依存追加を検討する
  (自前パーサは boundary 混入・引用符 filename・part 毎上限の処理が重い)。
- base64 インラインの temp 正規化 (§7.4。`base64` クレートは ureq 経由で
  transitive にロック済みのため昇格のみで足りる想定)。
- `?wait=` 同期バイナリ直返し (§9.2)、ロングポーリング、ZIP 出力。
- キャンセル `DELETE` (§8.3 の制約付き)、`comboSource` の descriptor 付加、
  出力 `width`/`height` 付加、seed 未指定時の opt-in ランダム補充。
- 同一FS運用 (`--comfy-temp-dir`) でのジョブ終端後削除。

### 14.3 Phase 3 (堅牢化)

- 既存 `/api/*` への追随 (§12.4): 非 loopback 時のトークン要求、`read_json`
  全呼出の上限付き化、job id の乱数化、全ジョブ共通ゲート。
- `download_view_limited` を既存 `handle_view` にも適用。
- ICC チャンク引き継ぎ (opt-in、§9.4)、`-virus-scan-cmd` フック (Could)。
- TLS 終端付きリバースプロキシ推奨構成の同梱ドキュメント。

### 14.4 バージョニング

workspace の版数は `0.1.0-beta.2`（ベータで、互換性保証はまだ無い。`CHANGELOG.md` 参照）のため、
内部 `/api/*` の破壊変更は許容できる。一方 `/api/ext/v1` は**公開した瞬間から
契約**として扱う: v1 内では additive のみ (フィールド追加可、削除・改名・型変更は
v2 を新設)、エラー形とステータス意味論を凍結する。

---

## 15. 裁定ログ (4観点の意見の採用・不採用)

| 主題 | 意見の相違 | 裁定 |
|---|---|---|
| 実行モデル | UX・一部は同期ワンショット推し、API設計は非同期正規、`?wait=` 併設。運用は非同期のみ Phase 1 | **非同期正規 + `?wait=<秒>` 上限付き同期** (D2)。無上限の `?wait=true` は不採用 |
| 入力形式 | multipart 推し (UX) / 2段階推し (API設計・運用) / base64 小物限定 (API設計) | **temp 配置の 2段階を正規形、multipart とゼロファイル・バッファは Phase 2** (D3, §7.4)。base64 はサーバ側で temp へ正規化するワンショット転送として受理 |
| 入力の残留 | 当初案は「input への永続配置を文書化」。レビューで ephemeral 化を指摘 | **temp 配置を既定とし永続配置を廃止** (§6.1)。完全ゼロファイル (同梱ノード) は Phase 2 opt-in |
| 出力シンク | 当初案は出力形式のみ言及。レビューで Preview 一時出力を提案 | **シンクは recipe 作者の責任とし、Preview=ephemeral / Save=persistent を descriptor で予告** (§9.3)。自動書き換えはしない |
| パス | `/v1/generations` (API設計) / `/api/ext/v1/…` (運用) / `/api/generate/run` (UX) | **`/api/ext/v1/`** (D1)。`/generate` はページと衝突し `run` は動詞のため不採用 |
| エラー形式 | Problem Details (API設計) / `{error:{code,retryable,params}}` (UX) | **Problem Details + `code`/`retryable`/`errors` 拡張** (D5) の融合形 |
| 出力 | JSON マニフェスト既定 + 単一バイナリ (API設計) / JSON のみで十分 (UX寄り) | API設計案を採用 (D4) |
| server 指定 | 固定 + allowlist (セキュリティ・運用・UX一致) | **固定 + allowlist** (D6) |
| 認証 | loopback は任意 + Host/Origin 検証 (セキュリティ・UX) / 未設定なら無効化 (運用 Phase 1 案) | **loopback 任意・遠隔必須 (fail-closed)** (D7)。運用案の「未設定なら 503」は遠隔時のみ起動失敗として吸収 |
| recipe 指定 | id のみ (セキュリティ) / 3形式併記 (API設計) / id + upload 束縛 (UX) | **id を正規形、インラインとソースは危険フラグ越し** (D8) |
| 履歴記録 | 常時 meta 付きで記録 (運用) / 既定 OFF (セキュリティ) | **既定 OFF、opt-in** (D12)。再起動耐性よりプライバシーを優先 |
| 同時実行 | 無制限でよい (API設計 Phase 1) / 429 (運用) / セマフォ + 有界キュー (セキュリティ) | **セマフォ 2 + キュー 8、超過 429** (D11) |
| min/max の descriptor 有無 | 「無いので追加すべき」(UX) | **実は emit 済み** (`crates/comfyc-emit/src/recipe.rs:383-432`)。射影と検証に使う (§5.3) |

---

## 16. 未解決・将来課題

- **temp 注釈形の許容可否**: `VALIDATE_INPUTS` を持たないノードの COMBO 入力では
  `[temp]` 付き値が候補チェックで落ちる可能性がある (§6.3)。schema からの
  判定方法 (クラス属性の有無) と実機確認が要る。
- **同梱カスタムノードの維持**: バッファノードは ComfyUI 側 Python コードであり、
  ComfyUI 本体の API 変更への追随が継続タスクになる。配置・更新手順の文書化が要る。
- **descriptor の `comboSource`**: 動的選択肢の更新元 (class/input) が descriptor に
  無い。emit への additive 追加を Phase 2 で検討する。
- **出力 `width` / `height`**: 収集時に持っていない。ヘッダ解析器 (upload 検証と共用)
  で付加可能 (Phase 2)。
- **ICC 引き継ぎ / フォーマット交渉**: `icc: "input"|"strip"` opt-in と
  `outputs[].format` 宣言を Phase 3 検討 (§9.4)。
- **alpha 予告**: recipe が透過を捨てる構成かは API からは分からない。
  descriptor への `alpha` 付加は将来案。
- **ComfyUI `/interrupt` の全体停止性**: ジョブ単位キャンセルができない上流制約。
  ComfyUI 側に個別キャンセルが来るまでは契約上の注意書きで扱う。
- **tiny_http の peer アドレス取得可否**、**Request ヘッダへのアクセス手段**:
  実装時に確認 (§12.2 の Should 判定に影響)。
- **ストリーミング / keep-alive / chunked**: 現行基盤の全面 Vec + `Connection: close`
  (`http.rs:48-61`) を捨てる改造になるため、別フェーズ課題とする。
- **トークンスコープ分割** (生成専用 vs インライン許可): 将来案。

---

## 17. クライアント例

前提: `comfyc-web` が `http://127.0.0.1:8765`、ComfyUI が
`http://127.0.0.1:8188` で起動中。トークン運用時は各リクエストに
`Authorization: Bearer …` を付ける (loopback 既定では不要)。

### 17.1 curl (2段階 → 非同期 → 結果取得)

```bash
# 1) 入力画像をアップロード (生バイト。サーバ側で temp へ ephemeral 配置される)
curl -s -X POST http://127.0.0.1:8765/api/ext/v1/uploads \
  -H "Content-Type: image/png" --data-binary @selection.png
# -> {"uploadId":"comfyc-api-….png", …}

# 2) 生成を開始 (冪等キー付き)
curl -si -X POST http://127.0.0.1:8765/api/ext/v1/generations \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: photoshop-2026-001" \
  -d '{"recipeRef":"tree:image/sdxl/img2img",
       "values":{"prompt":"watercolor","denoise":0.6},
       "inputs":{"image":{"uploadId":"comfyc-api-….png"}}}'
# -> 202, Location: /api/ext/v1/generations/gen-…, Retry-After: 2

# 3) ポーリングして完了したら出力バイト列を取得
curl -s http://127.0.0.1:8765/api/ext/v1/generations/gen-…
curl -s -o result.png http://127.0.0.1:8765/api/ext/v1/generations/gen-…/outputs/0
```

同期で1枚だけ欲しい場合 (短時間レシピ向け):

```bash
curl -s -X POST "http://127.0.0.1:8765/api/ext/v1/generations?wait=90" \
  -H "Content-Type: application/json" -H "Accept: image/png" \
  -d '{"recipeRef":"tree:image/sdxl/img2img","values":{"prompt":"a cat"}}' \
  -o result.png   # 90秒以内に完了すれば画像バイト列、超過すれば 202 JSON が返る
```

### 17.2 Python (stdlib のみ)

```python
import json, time, urllib.request, uuid

BASE = "http://127.0.0.1:8765"

def run_recipe(png: bytes, values: dict) -> bytes:
    # 1) 生バイト upload (サーバ側で temp 配置され、永続化されない)
    req = urllib.request.Request(
        BASE + "/api/ext/v1/uploads", data=png, method="POST",
        headers={"Content-Type": "image/png"})
    with urllib.request.urlopen(req, timeout=120) as r:
        upload_id = json.load(r)["uploadId"]

    # 2) 非同期生成 (冪等キー付き)
    body = json.dumps({
        "recipeRef": "tree:image/sdxl/img2img",
        "values": values,
        "inputs": {"image": {"uploadId": upload_id}},
    }).encode()
    req = urllib.request.Request(
        BASE + "/api/ext/v1/generations", data=body, method="POST",
        headers={"Content-Type": "application/json",
                 "Idempotency-Key": str(uuid.uuid4())})
    with urllib.request.urlopen(req, timeout=30) as r:
        job_url = r.headers["Location"]

    # 3) ポーリング (Retry-After を尊重)
    while True:
        with urllib.request.urlopen(BASE + job_url, timeout=30) as r:
            s = json.load(r)
        if s["status"] == "succeeded":
            break
        if s["status"] == "failed":
            raise RuntimeError(s["error"])  # Problem Details の code で出し分ける
        p = s.get("progress") or {}
        print(f"実行中 node={p.get('node')} {p.get('value')}/{p.get('max')}")
        time.sleep(2)

    # 4) 結果バイト列
    with urllib.request.urlopen(BASE + s["outputs"][0]["url"], timeout=120) as r:
        return r.read()
```

### 17.3 C# (画像編集ソフトのプラグイン想定、要旨)

```csharp
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;

var http = new HttpClient { BaseAddress = new Uri("http://127.0.0.1:8765") };

// 1) upload: 生バイト (ByteArrayContent, Content-Type = image/png)
using var up = new HttpRequestMessage(HttpMethod.Post, "/api/ext/v1/uploads");
up.Content = new ByteArrayContent(File.ReadAllBytes("selection.png"));
up.Content.Headers.ContentType = new MediaTypeHeaderValue("image/png");
var upResp = await http.SendAsync(up); upResp.EnsureSuccessStatusCode();
var uploadId = JsonDocument.Parse(await upResp.Content.ReadAsStringAsync())
    .RootElement.GetProperty("uploadId").GetString();

// 2) 生成 → ポーリング → バイト列取得 (§17.2 と同形)
//    エラー時は application/problem+json を独自 DTO (Code/Retryable/Errors 付き) へ写像する。
```

Phase 2 の multipart ワンショットでは、`MultipartFormDataContent` に
JSON パート + `ByteArrayContent(png, "image/png")` のファイルパートを載せる形になる。

---

## 18. 関連ドキュメント

- [`03-json-format.md`](03-json-format.md) §4 — recipe 形式 (`graph` / `params` /
  `variants` / `outputs`)。本 API の `values` / descriptor 射影の正本
- [`08-generate-widgets.md`](08-generate-widgets.md) — param 型と prompt 変換の責務分担
- [`02-architecture.md`](02-architecture.md) §7.2 — param が UI 生成の唯一の情報源
  (本 API の discovery も同じ情報源から作る)
- [`00-overview.md`](00-overview.md) — ロードマップ (M5) と成果物一覧

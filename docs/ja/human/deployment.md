# デプロイ: 固定ディレクトリ・コンテナ・アクセス制限

ComfyChanpuru がプロジェクト・ライブラリ・レシピ・入力アセット・出力を
どこに置くか、Docker での実行方法、そして「設定した場所以外には触れない」
制限についてまとめる。英語版は
[deployment.md](../../en/human/deployment.md)。

## 1. 固定ディレクトリ (OS 標準の場所)

ツールチェーン自身のファイルはすべて1つの **ユーザー directory** 配下に
置かれ、既定は OS 標準の per-user 領域になる:

| OS | 既定のユーザー directory |
|---|---|
| Windows | `%APPDATA%\ComfyChanpuru` |
| macOS | `~/Library/Application Support/ComfyChanpuru` |
| Linux | `$XDG_CONFIG_HOME/ComfyChanpuru`、無ければ `~/.config/ComfyChanpuru` |

**Linux では** XDG Base Directory Specification に従い、この directory に
置くのは設定だけとし、それ以外は XDG data home
(`$XDG_DATA_HOME/ComfyChanpuru`、無ければ `~/.local/share/ComfyChanpuru`) を
既定にする。つまり `.config` には `config.json` と
`object_info.json` だけが残る。`--user-dir` / `$COMFYC_USER_DIR` を明示した
場合は従来どおりその配下が既定となり、旧レイアウトの
`<userDir>/data/generate-store.json` が残っていれば既定の data directory
として優先される (移行時に履歴を失わないため)。

設定 directory の中身:

```text
config.json        設定 (ディレクトリの上書き先もここ)
object_info.json   Sync nodes / upload で取り込んだノードスキーマ
```

データ類の directory (ユーザー directory 配下。Linux の既定では XDG data home 配下):

```text
data/              生成ストア (recipe ライブラリ + 履歴)
projects/          既定プロジェクト directory (.chanpuru ソース)
lib/               ユーザー library モジュール (.chanpuru) — 既定で探索される
recipes/           ユーザーの recipe ツリー (widget plugin 含む)
inputs/            入力アセット: よく使う画像・音声・動画の置き場
outputs/           Editor / Generate から保存した run 結果
```

これらのディレクトリは起動時に自動作成される。`comfyc-web` がディスクへ
書くのはこの範囲だけで、upload は ComfyUI へ中継され、生成結果は
「出力先へ保存」するまで ComfyUI サーバ側に残る。

### 場所の変更

すべてのディレクトリを変更できる。優先順位 (高い順):

1. **CLI フラグ** — `--user-dir`、`--data-dir`、`--project-dir`、
   `--lib-dir`、`--inputs-dir`、`--outputs-dir` (`comfyc-web`)。
   追加探索パスとして `--lib-path` も従来どおり使える。
2. **環境変数** — `COMFYC_USER_DIR`、`COMFYC_WEB_DATA_DIR`、
   `COMFYC_PROJECT_DIR`、`COMFYC_LIB_DIR`、`COMFYC_RECIPES_DIR`、
   `COMFYC_INPUTS_DIR`、`COMFYC_OUTPUTS_DIR`。編集可能な config
   ファイルが無いコンテナではこちらが推奨。
3. **ユーザー directory の `config.json`** — キーは `projectDir`、
   `dataDir`、`libDir`、`recipesDir`、`inputsDir`、`outputsDir`。
4. **既定** — 上記のとおり `<userDir>/<name>` (Linux で
   `userDir` 自体が OS 既定の場合はデータ類が XDG data home 配下)。

補足:

- Editor / Generate の Settings には解決済みパスと解決元が表示され、
  ライブラリ / レシピ / 入力アセット / 出力を変更して config.json へ
  保存できる (`GET`/`POST /api/dirs`)。生成ストアを開き直す必要がある
  `dataDir` だけは実行時変更不可で、起動時に指定する。
- CLI では `comfyc dirs` が解決結果を表示し、
  `comfyc dirs --open <種別>` でファイルマネージャを開く。
- Recipe の *探索ルート* (`--recipe-dir` / `$COMFYC_RECIPE_DIR`) は
  固定 `recipes/` ディレクトリとは別概念で、どちらも未指定時は
  固定 `recipes/` と同梱の `./recipes` の両方を見る。

### 入力アセットと出力

- よく使う画像・音声・動画は `inputs/` に置く。Generate ページの
  ファイル系パラメータにはこのディレクトリ由来のアセット選択肢が
  付き (`GET /api/generate/input-assets`)、選ぶと ComfyUI へ
  アップロードされる (`POST /api/generate/upload-asset`、通常の
  temp/永続配置の規則に従う)。`inputs/` 外のファイルは配信されない。
- run 結果は ComfyUI サーバ側に残る。**出力先へ保存**
  (Editor の結果表示・Generate の履歴カード) で `comfyc-web` ホストの
  `outputs/` へコピーされる (`POST /api/outputs/save`)。
- CLI の `comfyc run` はダウンロードした出力を既定で固定 `outputs/`
  へ保存する (`--out-dir` で上書き可)。

### Open directory ボタン

Settings の各行には **Open** ボタンがある
(`GET /api/open-directory?kind=…`)。受け付けるのは固定種別のみ
(`user`、`data`、`projects`、`lib`、`recipes`、`inputs`、`outputs`、
`project`) で、ブラウザから任意パスを開かせることはできない。
コンテナ内には GUI が無いため、その場合はパスを応答するだけになる。

## 2. 設定した場所以外へのアクセス制限

設計方針として、アプリは事前に設定したファイルとアドレス以外に
触れないことにする。強制レイヤーは2つあり、単独でも併用でもよい。

### レイヤー1 — アプリ内アクセスポリシー (`--restrict-fs`)

`comfyc-web --restrict-fs` (または `COMFYC_RESTRICT_FS=1`) で
アプリ内 allowlist を強制する:

- **読み取り**は、上記固定ディレクトリ群 + 設定済みプロジェクト
  directory + `--lib-path` + recipe 探索ルート +
  `$COMFYC_LIB_PATH` のみに制限される。範囲外を指すリクエストは
  拒否 (403) されるか、設定済み値へ戻される。
- **書き込み**は固定ディレクトリ群のみ。
- **ネットワーク**: ComfyUI サーバは loopback か、明示設定したもの
  (`--comfy-server`、`--allow-server`、`COMFYC_ALLOW_SERVER`、
  外部 API の固定サーバ) のみ許可される。run/submit/view/upload/sync
  で他のアドレスへは 403 になる。

これは協調的な防御であり、ローカルツールとしては適切な境界だが、
OS サンドボックスではない。

### レイヤー2 — Windows の MXC (実験的・任意)

[Microsoft Execution Containers (MXC)](https://github.com/microsoft/mxc)
はポリシー駆動の OS サンドボックスで、ワークロードはポリシーが
許可したディレクトリとネットワークアドレスしか触れず、それ以外は
OS が拒否する。ComfyChanpuru は自身を MXC 内で再起動できる:

```powershell
cargo build --release -p comfyc-web --features mxc
.\target\release\comfyc-web.exe --mxc            # MXC 不可なら起動しない (fail-closed)
.\target\release\comfyc-web.exe --mxc --mxc-fallback   # 警告して制限なしで続行 (非推奨)
```

- `mxc` feature (`mxc-sdk` crate) でビルドしたバイナリと、MXC 対応
  ホスト (特定の Windows 11 ビルド。詳細は
  <https://github.com/microsoft/mxc>) が必要。一部のホストでは
  管理者権限での一度きりのホスト準備 (`wxc-host-prep.exe`) が要るが、
  アプリが自動実行することはない。
- 生成されるポリシーは、固定ディレクトリ・プロジェクト/lib/recipe
  ルート・実行ファイルへの読み取り、ユーザー/data/inputs/outputs
  (と一時ディレクトリ) への書き込み、loopback と設定済み ComfyUI
  サーバ (IP リテラル指定時) への egress、loopback からの ingress
  (ブラウザ用) を許可する。MXC の規則は CIDR ベースのためホスト名は
  プロキシ構成が必要 (MXC のドキュメントを参照)。
- **fail-closed**: ポリシーを強制できないホストでは黙って制限なしで
  起動せず、起動を中止する。制限なしで続行したければ
  `--mxc-fallback` を明示する。
- 注意: 対応ビルドでは、同意設定にかかわらず少数の必須診断イベントが
  Microsoft へ送られる (MXC の telemetry ドキュメント参照)。
  プライバシー重視の用途では留意のこと。
- SDK なしで監査や外部実行子 (`wxc-exec`) に使うため、同じポリシーを
  JSON (スキーマ `1.0.0`) として書き出せる:
  `comfyc-dirs` クレートの `AccessPolicy::to_mxc_policy_json()`。

CLI も同じフラグを受ける (グローバル `--mxc` / `--mxc-fallback`、
または `COMFYC_MXC=1`): `comfyc --mxc compile …`、
`comfyc --mxc run …` など。非 Windows ビルドでは `--mxc` は使えない。

## 3. Docker

イメージは2系統ある:

| Dockerfile | 中身 | 用途 |
|---|---|---|
| `Dockerfile` | ソースからのマルチステージビルド (`rust` → curl 付き slim ランタイム) | ローカル開発 / チェックアウトからのビルド |
| `Dockerfile.distroless` | 事前ビルドした静的 musl バイナリを `gcr.io/distroless/static-debian12:nonroot` に載せる | GHCR 配布 (GitHub Actions がビルド) |

どちらも `comfyc-web --host 0.0.0.0 --port 8765` を非 root で実行し、
`COMFYC_USER_DIR=/data/comfyc` を使う。コンテナ内 bind は非 loopback の
ため、起動には `COMFYC_API_TOKEN` が必須 (fail-closed)。

> **トークンの適用範囲 (重要):** `COMFYC_API_TOKEN` が認証するのは外部
> REST API (`/api/ext/v1/*`) のみ。エディタ/generate API (`/api/*`) には
> トークン認証が無く、loopback bind とブラウザ経由攻撃に対する
> Host/Origin チェックに頼る。公開ポートは loopback のみに保つか (compose
> の既定)、ネットワークへ露出する場合は認証付きリバースプロキシを前段に
> 置くこと。`--restrict-fs` はファイルと ComfyUI サーバの対象を絞るもので
> 認証の代替にはならない。recipe の widget プラグインは同一オリジン JS
> として実行されるため、信頼できない recipe パックはコードとして扱うこと。

### クイックスタート (compose)

```sh
export COMFYC_API_TOKEN=$(openssl rand -hex 16)   # または .env に書く
docker compose up -d
```

`compose.yaml` は beta の正確なタグ (`0.1.0-beta.2`。`v0.1.0-beta.2` タグの
push 時に公開される。`latest` は最新の安定リリースを
追う浮動タグであり beta には付かない) を使い、
`/data/comfyc` に名前付きボリュームをマウントし、ポートを
`127.0.0.1:8765` (ホスト側 loopback) へ公開する。ComfyUI 自体は
GPU とモデルが必要なためここではコンテナ化しないため、アドレスを2つ設定する:
`COMFYUI_INTERNAL_URL` はコンテナから ComfyUI API を叩く先
(`host.docker.internal:8188`、`extra_hosts` 経由) で、
`COMFYUI_PUBLIC_URL` はブラウザに見せるアドレス
(`localhost:8188`。Settings の入力欄と "Open ComfyUI" リンクに使う)。
ブラウザからは `host.docker.internal` に到達できないため、両者を分けることで
どちらも動作する。レガシーの `COMFYC_COMFY_SERVER` も internal URL の別名として
受け付ける。各ディレクトリは `COMFYC_*_DIR` 環境変数で上書きできる。recipe はイメージ
同梱のものをそのまま使う。自分のツリーを使う場合は `/app/recipes` に
読み取り専用で重ねる (`compose.yaml` のコメント行参照。`docker compose up`
前にパスが存在する必要がある)。

全インターフェースへ公開する場合はポートマッピングを `"8765:8765"`
にする。上記のトークン適用範囲の警告に注意: 認証の無いエディタ API を
ネットワークに露出させることになるため、認証付きリバースプロキシを使うこと。
loopback 以外のホスト名で UI にアクセスする場合は
`--allowed-host <ホスト名>` を渡すこと (Host チェック対策)。

### ソースからビルド

```sh
docker build -f Dockerfile -t comfy-chanpuru-web:dev .
docker run --rm -p 127.0.0.1:8765:8765 \
  -e COMFYC_API_TOKEN=change-me \
  -e COMFYUI_INTERNAL_URL=http://host.docker.internal:8188 \
  -e COMFYUI_PUBLIC_URL=http://localhost:8188 \
  --add-host host.docker.internal:host-gateway \
  -v comfy-data:/data/comfyc comfy-chanpuru-web:dev
```

### GHCR 配布イメージ

`.github/workflows/release.yml` がタグ/バージョン検証と全テストの合格を
待ってから `.github/workflows/container.yml` を呼ぶため、イメージはリリース
時 (および明示的な手動実行時) にのみビルドされ、main への push や PR ごとには
ビルドされない。container.yml は静的 musl バイナリをビルドして
`dist/docker/` に揃え、`Dockerfile.distroless` でイメージ化し、ロードした
イメージをスモークテスト (healthz + ページ取得) してから
`ghcr.io/koyumeishi/comfy-chanpuru-web` へ semver タグと
ビルドプロビナンス attestation 付きでプッシュする (`latest` は最新の安定
リリースを追い、beta には正確な semver タグのみ)。`container.yml` を手動実行
(`workflow_dispatch`) して `tag` を空にすると、選択したブランチ/コミットを
ビルドして `pre` タグで GHCR へプッシュする (`push=false` でローカル
ビルドとスモークテストのみ)。ソース版
`Dockerfile` も container.yml の実行ごとにビルドとスモークテストを行う。
Distroless イメージには `comfyc`、`comfyc-lsp`、recipe ツリー、
ライセンス全文集/SBOM、フィクスチャスキーマが同梱される。

## 4. GitHub Pages: ブラウザ完結のエディタ (WASM)

インストールなしで言語を試せるよう、`webapp/` に単一ファイルの
簡易エディタを置いた。`.chanpuru` → `workflow.json` の変換だけを
WebAssembly (`crates/comfyc-wasm`、wasm-bindgen を使わない
`extern "C"` ABI) でブラウザ内で行う。
`.github/workflows/pages.yml` がビルドして GitHub Pages へデプロイする。
ページ内で `object_info.json` スキーマの読み込みが必要
(ComfyUI v0.47.0 の組み込みノード定義を同梱したサンプルスキーマがある。
第三者カスタムノードは含まない)。ComfyUI サーバへの実行は
範囲外で、そちらはデスクトップ版 `comfyc-web` / CLI が担う。

# 12. 固定ディレクトリ・アクセスポリシー・MXC・コンテナ・WASM エディタ

ユーザー向けのまとめは `docs/ja/human/deployment.md`。本書は実装判断の記録。

## 1. 単一の解決器 (`comfyc-dirs`)

固定ディレクトリは全て `comfyc-dirs` クレートが解決し、CLI /
`comfyc-web` / `comfyc-lsp` で共有する:

- ユーザー directory の既定は OS 標準の per-user 領域
  (Windows `%APPDATA%\ComfyChanpuru`、macOS
  `~/Library/Application Support/ComfyChanpuru`、Linux
  `$XDG_CONFIG_HOME` / `~/.config`)。
- 配下: `data`、`projects`、`lib`、`recipes`、`inputs`、`outputs` と
  ルートの `config.json` / `object_info.json`。
- ディレクトリごとの優先順位: CLI フラグ > 環境変数 > `config.json`
  キー > 既定。環境変数は `COMFYC_USER_DIR`、`COMFYC_WEB_DATA_DIR`、
  `COMFYC_PROJECT_DIR`、`COMFYC_LIB_DIR`、`COMFYC_RECIPES_DIR`、
  `COMFYC_INPUTS_DIR`、`COMFYC_OUTPUTS_DIR` で、編集可能な config
  ファイルが無い Docker 向けの指定手段。各解決には解決元
  (`arg`/`env`/`config`/`default`/`legacy`) が付き、`/api/dirs` と
  `comfyc dirs` で確認できる。
- 後方互換: 旧レイアウト `./.comfyc-web/generate-store.json` は既定
  data directory より優先される。`config.json:projectDir` の
  「存在するディレクトリのみ」規則は `comfyc-web` に残し、
  `POST /api/project`、`--lib-path`、`--recipe-dir`、
  `$COMFYC_LIB_PATH` の意味は変えない。固定 `lib/` はモジュール
  探索パスへ末尾追加される (明示指定が優先)。

実行時変更は `POST /api/dirs` 経由 (config.json へ永続化し即時適用。
ストア再オープンを要する `dataDir` を除く)。
`GET /api/open-directory?kind=…` は固定種別のみ受け付け、
ブラウザから任意パスを開かせることはできない。

入力アセット: `inputs/` はよく使うメディアのローカル置き場。
`GET /api/generate/input-assets` が配下のメディアを一覧し
(包含チェック付き。symlink で外へ出るものは除外)、
`POST /api/generate/upload-asset` が通常の temp/永続配置規則で
ComfyUI へ中継する。出力: `POST /api/outputs/save` が run 結果を
ComfyUI から取得しサニタイズしたベース名で `outputs/` へ保存する。
`comfyc run` のダウンロード先も同じ場所が既定になった。

## 2. アクセスポリシー (レイヤー1)

`AccessPolicy` (`comfyc-dirs`) が単一の allowlist モデル:
読み取りルート・書き込みルート・許可する ComfyUI サーバ origin
(loopback は常時許可)。パスは比較前に正規化する (絶対化、
`.`/`..` 解消、存在する接頭辞の canonicalize により symlink や
Windows の大文字小文字差で領域外へ出られない)。
`comfyc-web --restrict-fs` はこれを出入口で強制する:
プロジェクト/lib 設定、コンパイル時のプロジェクト文脈
(ポリシー外のリクエスト指定は設定済み値へ戻す)、
run/submit/view、upload/use-as-input、入力ファイル一覧、
コンボ選択肢、nodes sync。外部 REST API には従来の allowlist が
あり、ポリシーにはその設定済みサーバを含める。

このレイヤーで監査由来の修正も行った: ext API の一時クリーンアップは
`remove_dir_all` 前に正規化パスが `<comfyTemp>/comfyc-ext/` 配下である
ことを確認する (サーバ応答由来の subfolder に `..` が混ざってもよい
ように)。コンパイル指紋の走査は訪問済みディレクトリを覚え、
symlink 循環で止まらなくなる。

## 3. MXC (レイヤー2、Windows、実験的)

MXC = Microsoft Execution Containers (`mxc-sdk` 1.2)。組み込みは
任意の `mxc` feature (Windows ターゲット依存、既定無効) で、
`mxc::wrap_self_with_mxc(policy, argv)` を公開する:

- スーパーバイザ方式: プロセス自身を MXC 配下で stdio 継承して
  再起動し、子の終了コードで終了する。`COMFYC_MXC_ACTIVE=1`
  マーカーで再入を防ぐ。
- ポリシー写像: 書き込みルート + temp を readwrite、読み取りルート +
  実行ファイルとそのディレクトリを readonly、egress は既定 deny +
  loopback と設定済みサーバの IP リテラル、ingress は host loopback
  のみ許可 (ローカルブラウザ用)。ホスト名のサーバは MXC の CIDR
  モデルでは表せないため載せず、プロキシ経路は MXC 自身の設定に委ねる。
- spawn 前に `platform_support()` + `probe()` を行い、失敗は
  エラー (fail-closed)。`--mxc-fallback` が明示的な逃げ道。
  両バイナリでヘルパーを共有し、CLI は argv から
  `--server`/`--schema`/`--lib-path`/`--out*` を拾ってポリシーを広げる。
- `AccessPolicy::to_mxc_policy_json()` は同じポリシーを
  スキーマ 1.0.0 の JSON として書き出し、SDK なしで `wxc-exec` や
  監査に使える。
- 対応ビルドで必須となる MXC の telemetry についてはデプロイガイドに明記。

## 4. コンテナ

- `Dockerfile`: マルチステージのソースビルド →
  `debian:bookworm-slim` ランタイム (curl によるヘルスチェック、
  非 root の `appuser`、`/data/comfyc` ボリューム)。
- `Dockerfile.distroless`: CI の事前ビルド musl バイナリ
  (`dist/docker/`) を `gcr.io/distroless/static-debian12:nonroot` に載せる。
  `/data/comfyc` は uid 65534 所有で事前作成され、名前付きボリュームが
  書き込み権限を引き継げる。
- `compose.yaml`: GHCR イメージ、loopback 公開ポート、環境変数による
  トークン、`host.docker.internal` 経由のホスト側 ComfyUI、データ
  ボリューム、読み取り専用の `./recipes` オーバーレイ。ComfyUI 自体は
  GPU/モデルがホスト側に残るため意図的にコンテナ化しない。
- `.github/workflows/container.yml`: リリース時に呼ばれる再利用可能ワークフロー
  (`release.yml` がテストゲート通过后に呼び出す)。musl ビルド →
  Distroless イメージを attestation 付きで GHCR へプッシュ。`latest` は
  安定リリースのみを追う。手動実行 (`workflow_dispatch`) で `tag` を空に
  すると、選択したブランチ/コミットをビルドして `pre` としてプッシュする
  (手動実行では push がデフォルト true)。ソース版 Dockerfile はこの
  ワークフローの実行ごとにビルドとスモークテスト (healthz + ページ取得) を
  行う。main への push や PR ではイメージをビルドしない。
- 両イメージとも `0.0.0.0` bind のため、既存の非 loopback トークン必須
  (fail-closed) がそのまま適用される。ディレクトリ場所は
  `COMFYC_*_DIR` 環境変数で決める (§1)。

## 5. WASM エディタ (`comfyc-wasm` + `webapp/`)

純粋なコンパイラ基盤クレート (syntax/schema/typeck/graph/emit) は
I/O を持たないため、ブラウザ版は素直に作れる。`comfyc-wasm` は
wasm-bindgen を使わない依存ゼロの `extern "C"` モジュール
(alloc/free/compile のバイト列 ABI) で、CI は
`cargo build --target wasm32-unknown-unknown` だけで完結する。
変換パイプラインは `comfyc-web` の単一ファイル経路と同じ
(パース → 型検査 → lowering → workflow+prompt の emit、ソース同梱) で、
診断は構造化して返す。`webapp/` は静的ページ (ソースエディタ・
スキーマ読み込み・ダウンロード可能な出力) で、
`.github/workflows/pages.yml` が GitHub Pages へデプロイする。
複数ファイルプロジェクトと実行は意図的に範囲外。

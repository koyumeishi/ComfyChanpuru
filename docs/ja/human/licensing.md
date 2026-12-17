# ライセンスと配布 (Licensing & Distribution)

このドキュメントは「ComfyChanpuru をバイナリとして配布するために、ライセンス上何が必要か」、
および「自動で依存ライセンスを集めて配布物に同梱し、GitHub Actions でビルドしたことを証明する」
仕組みをまとめたものです。

> **免責**: 本書は法的な助言ではありません。配布前に最終確認したい場合は専門家にご相談ください。

## 1. 本プロジェクトのライセンス: MIT

- リポジトリ直下の [LICENSE](../../../LICENSE) が規範です（MIT License, Copyright (c) 2026 koyumeishi）。
- 全ワークスペースクレートは `[workspace.package] license = "MIT"` を継承しています
  （各 `Cargo.toml` の `license.workspace = true`）。
- `examples/` ・ `recipes/` ・ `comfyc-web` に埋め込まれる HTML/CSS/JS はいずれも本プロジェクトの
  自作コードであり、同じく MIT です。

### MIT にできるか (依存関係の検証結果)

`cargo metadata` の解決グラフから、実際にバイナリへリンクされる依存だけを
ターゲットプラットフォーム別に抽出し、ライセンス式を分類した結果です
（`comfyc-licenses` の出力より。Windows 向け 143 コンポーネントの内訳）。

| ライセンス式 | 件数 | 扱い |
|---|---:|---|
| `MIT OR Apache-2.0` / `Apache-2.0 OR MIT` | 90 | MIT 側で利用。両方の全文を同梱する |
| `MIT` | 20 | 全文を同梱する |
| `Unicode-3.0` | 18 | 全文を同梱する（帰属表示の条件を満たす） |
| `Unlicense OR MIT` | 3 | MIT 側で利用。両方の全文を同梱する |
| `Apache-2.0 OR ISC OR MIT` / `ISC` | 4 | 全文を同梱する |
| `Apache-2.0 AND ISC`（ring） | 1 | 複数ファイル同梱（LICENSE / LICENSE-BoringSSL / LICENSE-other-bits） |
| `Apache-2.0` のみ（codespan-reporting, sync_wrapper） | 2 | Apache-2.0 全文を同梱する（NOTICE があればそれも） |
| `(MIT OR Apache-2.0) AND Unicode-3.0`（unicode-ident） | 1 | 3 全文（MIT / Apache-2.0 / Unicode-3.0）を同梱する |
| `BSD-2-Clause OR Apache-2.0 OR MIT`（zerocopy） | 1 | 全文を同梱する |
| `Zlib`（foldhash） | 1 | 全文を同梱する |
| `MIT-0`（borrow-or-share） | 1 | 全文を同梱する |
| `Apache-2.0/MIT`（version_check） | 1 | crates.io の旧表記（OR の意味）。両全文を同梱し、SBOM では `MIT OR Apache-2.0` に正規化する |

結論:

- **コピーレフト（GPL / LGPL / MPL 等）の依存は配布対象に含まれません。**
  `r-efi` は `MIT OR Apache-2.0 OR LGPL-2.1-or-later` という OR 式持ちですが、
  配布ターゲット（Windows / Linux / macOS）では到達せず、そもそも MIT 側の選択が可能です。
- したがって **自作コードを MIT にすることは問題なく、バイナリ配布も可能です**。
  ただし配布されるバイナリは「MIT の自作コード + 上記サードパーティ部品」の複合体であり、
  配布物にはサードパーティのライセンス全文の同梱が義務付けられます（次節）。
  「バイナリ全体が MIT」という表現は正確ではありません。

### リポジトリ内のデータファイルについて

- `docs/fixtures/`（ComfyUI の `object_info.json` と公式 blueprint の workflow JSON）は
  調査・テスト用の参照データであり、**リリースアーカイブには含めません**。
  （コンテナイメージは例外で、両 Dockerfile とも `docs/fixtures/object_info.json` を
  同梱し、Web UI がそのまま動くようにしています。）
  利用者は自分の ComfyUI サーバから `nodes sync` でスキーマを取得するのが前提です。
- `webapp/sample-schema.json` は ComfyUI v0.47.0（コミット
  `cd68b4ffd666a7da1c5ac98db6a4ec173ff473a7`、第三者カスタムノードなし）の
  `/object_info` 出力で、ComfyUI のノードメタデータを含むため、本プロジェクトの
  MIT ではなく ComfyUI の GPL-3.0 条件で配布されます
  （`webapp/LICENSE-ComfyUI.txt`、詳細は `webapp/THIRD_PARTY_NOTICES.md`）。
  GitHub Pages の静的エディタに同梱され、CLI/LSP のリリースアーカイブには含めません。
- `examples/*.prompt.json` 等の生成物も自作コードの出力であり、配布物の `examples/` に含める
  `.chanpuru` ソースと同格です。

## 2. 依存ライセンスの自動収集 (`crates/comfyc-licenses`)

手作業で版数・ライセンスを追いかけるのではなく、ビルドのたびに自動生成します。

```powershell
# 既定: このバイナリがビルドされたホスト向けに dist/licenses/ へ出力
cargo run -p comfyc-licenses

# ターゲットを明示 (GitHub Actions ではこちらを使う)
cargo run -p comfyc-licenses -- --target x86_64-unknown-linux-gnu --out-dir dist/licenses --strict
```

動作:

1. `cargo metadata --format-version 1 --locked` を実行し、解決グラフを取得する
   （`--metadata <file>` で保存済み JSON を読むことも可能）。
2. ワークスペースのバイナリクレートから到達可能な外部パッケージを、
   対象トリプルの `cfg(...)` 述語で判定しながら辿る。
   `dev` 依存は常に除外（バイナリに含まれない）、`build` 依存は既定で除外
   （`--include-build-deps` で含めることも可能）。
   未知の `cfg` キーは「含める」側に倒し、通知漏れを防ぐ。
3. 各パッケージの公開アーカイブ内の `LICENSE*` / `COPYING*` / `NOTICE*` ファイル
   （および `license_file` 指定ファイル）から全文を読み取る。

出力ファイル（`--out-dir` 以下）:

| ファイル | 内容 |
|---|---|
| `THIRD_PARTY_LICENSES.txt` | 人間可読の通知集。全コンポーネントのライセンス全文を同梱 |
| `licenses.json` | 機械可読マニフェスト（名前・版・ライセンス式・リポジトリ・purl・全文の有無） |
| `sbom.cyclonedx.json` | CycloneDX 1.5 SBOM（`pkg:cargo/...` purl 付き） |

`--strict` を付けると、ライセンス式または全文が欠けるコンポーネントが1つでもあれば
終了コード `2` で失敗します。CI のライセンスジョブとリリースワークフローでは常に有効です。

## 3. 配布物 (Release Bundle) の構成

GitHub Actions のリリースワークフロー (`.github/workflows/release.yml`) が、
タグ `v*`（例: `v0.1.0`）を契機に3プラットフォーム分をビルドし、以下を1つの
アーカイブにまとめます。

```
comfy-chanpuru-<tag>-<target>/
├── comfyc[.exe]              # CLI
├── comfyc-lsp[.exe]          # LSP サーバ
├── comfyc-web[.exe]          # Web UI (examples 等を埋め込み済み)
├── LICENSE                   # 本プロジェクトの MIT ライセンス
├── THIRD_PARTY_LICENSES.txt  # 依存ライセンス全文集
├── licenses.json             # 機械可読マニフェスト
├── sbom.cyclonedx.json       # SBOM
├── README.md                 # アーカイブ専用の初回起動ガイド (packaging/README-bundle.md)
├── examples/*.chanpuru       # まず試せるサンプル (トップレベル)
├── examples/multi_file/      # 複数ファイルプロジェクトのサンプル
├── examples/shared_lib/      # 共有ライブラリのサンプル
└── recipes/                  # 同梱 recipe ツリー (Web UI の既定の探索ルート ./recipes)
```

形式: Windows は `.zip`、Linux / macOS は `.tar.gz`。
チェックサムは Release アセットの `SHA256SUMS.txt` にまとめます。

## 4. 「GitHub Actions でビルドしたこと」の証明

各アーカイブについて、GitHub の **Artifact Attestations**（build provenance）で
「このファイルはこのリポジトリのこのコミットから GitHub Actions が生成した」という
証明を発行します。署名鍵の管理は不要で、証明は GitHub 上に保存されます。

利用者が検証するには（[GitHub CLI](https://cli.github.com) が必要）:

```powershell
# チェックサムで完全性を確認
Get-FileHash .\comfy-chanpuru-v0.1.0-x86_64-pc-windows-msvc.zip -Algorithm SHA256
# SHA256SUMS.txt の該当行と一致すること

# provenance (出所証明) を検証
gh attestation verify .\comfy-chanpuru-v0.1.0-x86_64-pc-windows-msvc.zip --repo koyumeishi/ComfyChanpuru
```

`--repo` を省略した場合は `./<file>` の現在のリポジトリで検証します。

## 5. リリース手順

1. `Cargo.toml` の `[workspace.package] version` をタグ（`v` 無し）と合わせて上げ
   （例: タグ `v0.1.0-beta.1` なら `0.1.0-beta.1`。バイナリの `--version` 表示は
   クレート版数から来るため）、`Cargo.lock` を再生成して（`--locked` 無しで
   `cargo check --workspace` 等）両ファイルを一緒にコミットする。
   全ビルドが `--locked` を使うため、`Cargo.toml` だけの bump では即座に失敗する。
   リリースワークフローもタグ == ワークスペース版数を冒頭で検証して即座に失敗させる。
   （recipe/workflow 生成物の `comfyc_version` は `comfyc-emit` の独立した
   生成物フォーマット版であり、リリース版数には追随しない。）
2. `vX.Y.Z` タグを打って push する（または Actions の `Release` を手動実行しタグ名を入力）。
   `-` を含むタグ（例: `v0.1.0-beta.1`）は GitHub の prerelease として公開される。
   リリースワークフローはビルド前に全テスト（リリースゲート）を実行し、
   コンテナワークフローは Distroless イメージを push 前にスモークテストする。
3. ワークフローが 3 プラットフォームをビルド → ライセンス収集（厳格モード）→
   パッケージング → チェックサム → provenance 発行 → GitHub Release 作成までを実行。

ローカルでパッケージングだけ模擬する場合:

```powershell
cargo build --release -p comfyc-cli -p comfyc-lsp -p comfyc-web
cargo run -p comfyc-licenses -- --strict --out-dir dist/licenses
# scripts/package-bundle.sh (Git Bash 等) でステージングとアーカイブ化
```

日常の CI (`.github/workflows/ci.yml`) では `cargo test --workspace` に加え、
全クレートへのライセンス設定と3ターゲット分の依存ライセンス収集（厳格モード）を検証します。

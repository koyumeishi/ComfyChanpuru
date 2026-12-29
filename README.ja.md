# ComfyChanpuru

> [English](README.md) | 日本語

> **⚠️ 準備中 — 一般利用不可**
> このリポジトリは、リリース準備中の CI / GitHub Actions を確認するために一時的に public にしています。
> まだ調整中のため、**一般利用には対応していません。**
> 言語仕様・API・ファイル形式・挙動は予告なく変更されることがあり、サポートもありません。
> ベータリリースの案内があるまで利用を控えてください。

ComfyChanpuru は、ComfyUI のノードグラフ（workflow）を**型付きプログラミング言語 `.chanpuru`** で記述し、
実行可能な JSON へコンパイルするツールチェーンです。ComfyUI のスキーマに対して入力名・型・数値範囲・
列挙候補・接続を編集中に型検査できるため、workflow を手作業の JSON ではなくテキストとして管理できます。

```chanpuru
use comfy.nodes as n;

// 古典的画像処理だけのグラフ (モデル不要・CPU 実行用)。
pub graph classical_upscale() -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");
    up
}
```

出典は [examples/classical_upscale.chanpuru](examples/classical_upscale.chanpuru) です。

## ユースケース

- **workflow をコードとして管理** — `.chanpuru` のテキストで管理して差分を小さくし、実行前に配線ミスや型エラーを検出できます。
- **コピペを再利用ロジックで削減** — `fn` ヘルパ、コンパイル時 `for` / `if`、複数ファイルの共有ライブラリが使えます。
- **ブラウザで編集して実行** — `comfyc-web` エディタでリアルタイム診断・補完・コンパイルから ComfyUI 実行まで行えます。`/generate` では `.chanpuru` の descriptor からパラメータフォームを生成します (実行ごとに再 compile)。
- **再利用できるフォームから生成** — `pub graph` の引数を公開すると、スライダー、画像アップロード、preset、batch / sweep、履歴ギャラリーが使えます。
- **自動化・エディタ連携** — `comfyc` CLI で check / compile / run / fmt をスクリプトや CI から実行でき、`comfyc-lsp` でエディタ連携できます。

## ローカルで試す

```powershell
cargo build --workspace
cargo run -p comfyc-web -- --schema docs/fixtures/object_info.json
# -> open http://127.0.0.1:8765/
```

ツールバーの **Samples** からサンプルを読み込み、**▶ Run** を押します。
ComfyUI サーバは型検査・コンパイルのみなら不要で、実行時に必要です。

## ドキュメント

| 資料 | 内容 |
|---|---|
| [ユーザーガイド](docs/ja/human/user-guide.md) | セットアップから最初の生成、CLI / Web エディタ / Generate の使い方（スクリーンショット付き） |
| [チュートリアル](docs/ja/human/tutorial.md) | 動く例を読みながら `.chanpuru` の基本を学ぶ |
| [言語仕様](docs/ja/reference/README.md) | 規範となる文法（EBNF）と意味論 |
| [全機能リファレンス](docs/ja/README.full.md) | CLI・Web UI・recipe・Generate の詳細（以前の README） |
| [FAQ](docs/ja/human/faq.md) | 文字列・複数出力・ファイル読み込み・デバッグなどのよくある疑問 |
| [デプロイ](docs/ja/human/deployment.md) | ユーザーディレクトリ、アクセス制限、Docker、GitHub Pages WASM エディタ |
| [進捗と制限](docs/ja/agent/progress.md) | 現在の到達点と残作業 |
| [ドキュメント一覧](docs/README.ja.md) | 全ドキュメント（英語 / 日本語） |
| [CHANGELOG.md](CHANGELOG.md) | リリース履歴とベータ版の互換性方針 |

## ライセンス

MIT License（[LICENSE](LICENSE) 参照）。

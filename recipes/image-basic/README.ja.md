# image-basic（基本の画像生成 recipe）

> [English](README.md) | 日本語

ComfyUI 標準ノードだけを使う基本の画像生成カテゴリです。txt2img と img2img の2つの recipe を同梱します。

## 前提

- ComfyUI サーバ (CheckpointLoaderSimple が読めるモデル。既定は `v1-5-pruned-emaonly.safetensors`)
- ノードスキーマは起動時の `--schema` / Sync nodes で取得します

## Recipes

- `txt2img` — テキストから画像を生成します (`txt2img.chanpuru`)
- `img2img` — 入力画像を再描画します (`img2img.chanpuru`)

## プリセット

`presets/` の `<recipe名>-<label>.values.json` は同梱プリセットの入力値です (Generate のプリセットピッカーから選べます)。
画像つきの生成例を同梱する場合は、同じベース名の画像ファイル (例: `txt2img-portrait.png`) を並べます。

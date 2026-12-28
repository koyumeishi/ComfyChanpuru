# image-basic (basic image generation recipes)

> English | [日本語](README.ja.md)

The basic image generation category, using only standard ComfyUI nodes. It bundles two recipes: txt2img and img2img.

## Prerequisites

- A ComfyUI server (with a model that `CheckpointLoaderSimple` can load; the default is `v1-5-pruned-emaonly.safetensors`)
- The node schema is fetched at startup with `--schema` / Sync nodes

## Recipes

- `txt2img` — Generates an image from text (`txt2img.chanpuru`)
- `img2img` — Redraws an input image (`img2img.chanpuru`)

## Presets

The `<recipe-name>-<label>.values.json` files in `presets/` are bundled preset values (selected from the preset picker in Generate).
When bundling an example output with an image, place an image file with the same base name alongside it (e.g. `txt2img-portrait.png`).

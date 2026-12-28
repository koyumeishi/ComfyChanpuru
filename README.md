# ComfyChanpuru

> English | [日本語](README.ja.md)

> **⚠️ Pre-release / under preparation — not ready for general use**
> This repository is currently public only to verify CI and GitHub Actions during
> release preparation. It is still being adjusted and **is not ready for general use**.
> Language syntax, APIs, file formats, and behavior may change without notice, and
> no support is provided. Please wait for the beta release announcement before using it.

ComfyChanpuru is a toolchain that describes ComfyUI node graphs (workflows) in the
**typed programming language `.chanpuru`** and compiles them into executable JSON.
It type-checks node inputs, value ranges, enum candidates, and connections against the
ComfyUI schema while you edit, so workflows can be managed as text instead of hand-edited JSON.

```chanpuru
use comfy.nodes as n;

// A graph with only classic image processing (no model needed, CPU execution).
pub graph classical_upscale() -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");
    up
}
```

The source is [examples/classical_upscale.chanpuru](examples/classical_upscale.chanpuru).

## Use cases

- **Manage workflows as code** — keep workflows in reviewable `.chanpuru` text, get small diffs, and catch wiring/type mistakes before running.
- **Remove copy-paste with reusable logic** — `fn` helpers, compile-time `for` / `if`, and multi-file shared libraries.
- **Edit and run in the browser** — the `comfyc-web` editor offers live diagnostics, completion, compile, and execution on ComfyUI; `/generate` turns `.chanpuru` recipes into parameter forms (descriptor-based, recompiled per run).
- **Generate from a reusable form** — expose `pub graph` parameters to get sliders, image upload, presets, batch/sweep runs, and a history gallery.
- **Automate and integrate** — the `comfyc` CLI covers check / compile / run / fmt for scripts and CI, and `comfyc-lsp` provides editor integration.

## Try it locally

```powershell
cargo build --workspace
cargo run -p comfyc-web -- --schema docs/fixtures/object_info.json
# -> open http://127.0.0.1:8765/
```

Load a sample from **Samples** in the toolbar and press **▶ Run**. A ComfyUI server
is optional for type-checking and compilation, and required for execution.

## Documentation

| Document | Contents |
|---|---|
| [User guide](docs/en/human/user-guide.md) | Setup, first generation, CLI / Web editor / Generate, with screenshots |
| [Tutorial](docs/en/human/tutorial.md) | Learn `.chanpuru` by reading working examples |
| [Language specification](docs/en/reference/README.md) | Normative grammar (EBNF) and semantics |
| [Full feature reference](docs/en/README.full.md) | Detailed CLI, Web UI, recipe, and Generate documentation (former README) |
| [FAQ](docs/en/human/faq.md) | Common questions on strings, outputs, file loading, debugging |
| [Deployment](docs/en/human/deployment.md) | User directories, access restrictions, Docker, GitHub Pages WASM editor |
| [Progress and limitations](docs/en/agent/progress.md) | Current status and remaining work |
| [Documentation index](docs/README.md) | All documents (English / Japanese) |
| [CHANGELOG.md](CHANGELOG.md) | Release history and beta compatibility policy |

## License

MIT License (see [LICENSE](LICENSE)).

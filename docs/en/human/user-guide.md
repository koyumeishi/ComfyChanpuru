# ComfyChanpuru User Guide

> A user guide to the toolchain that writes ComfyUI node graphs in the typed language `.chanpuru` and compiles them, while type-checking, to JSON that ComfyUI can execute.
> For the full language specification, see the [language specification](../reference/README.md); for detailed procedures, see the
> [tutorial](tutorial.md) and [FAQ](faq.md).
> This guide walks you through "from installation to your first generation," with screenshots of the real UI.

![Editing classical_upscale in the ComfyChanpuru Web editor](../../assets/user-guide/web-editor.png)

*Figure 1: The sample `classical_upscale` open in the Web editor (`comfyc-web`).
On the left is the node reference, at upper right is the source, and the status bar at the bottom shows "LSP Ready / ComfyUI Connected /
schema: 1114 classes / no diagnostics" (capture environment in Section 9).*

## 0. Overview

ComfyChanpuru offers three ways to use it.

| Method | What it does | Best for |
|---|---|---|
| CLI (`comfyc`) | Command line to check, compile, and run `.chanpuru` | Scripting, CI, batch-processing existing files |
| Web editor (`comfyc-web` at `/`) | Edit in the browser and check type-checking and compile results on the spot | Learning and prototyping while seeing errors as you write |
| Generate (`comfyc-web` at `/generate`) | Generates images with a form auto-built from a `.chanpuru` descriptor | Repeated generation while varying the prompt and seed |

The processing flow is consistently this single pipeline.

```text
.chanpuru source
  └─ check (type-checking, diagnostics) → compile ─┬─ *.prompt.json   (ComfyUI API format. Can be POSTed to /prompt as-is)
                                       ├─ *.workflow.json (ComfyUI GUI format that can be opened in the GUI)
                                       └─ descriptor     (Generate page form definition, compiled per run)
  └─ run (compile, execute on the ComfyUI server, download the output)
```

Compilation is **one-way** (`.chanpuru` → JSON). There is no conversion back from an existing workflow.json to `.chanpuru` (decompile). Migrating an existing workflow means rewriting it in `.chanpuru`.

## 1. Requirements

- **Rust** (`cargo`) … required to build the main components (CLI / LSP / Web)
- **ComfyUI server** (optional) … required for `nodes sync` (fetching node information) and `run` (execution).
  Type-checking and compilation alone work without a server (Section 2.2)
- **Model files** (optional) … required at runtime for graphs that generate images.
  Graphs that only process images (Section 3) need no model and run on CPU alone

The screenshots and run results in this guide were actually captured on a CPU-only ComfyUI
(portable build, started with `--cpu`). Environment details are summarized in Section 9.

## 2. Setup

### 2.1 Build

```powershell
cargo build --workspace
# Built binaries: comfyc (CLI) / comfyc-lsp / comfyc-web
```

Below, commands are written as `cargo run -p comfyc-cli -- ...`, but a built binary works identically when run directly as
`comfyc ...` (version `comfyc 0.1.0-beta.2`).

### 2.2 Fetch the node schema

Type-checking is performed against "the list of nodes that ComfyUI provides and their input/output definitions" (`/object_info`).
Fetch it from your ComfyUI server on first use.

```powershell
# Start ComfyUI first (e.g. http://127.0.0.1:8188)
cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188
# -> Saved to ./comfyui.object_info.json (1114 classes, with a sha256 fingerprint)
```

The schema is searched for in the following order.

1. The `--schema <path>` option
2. The `$COMFYC_OBJECT_INFO` environment variable
3. `./comfyui.object_info.json`

In an environment without a server, you can use the fixture bundled with the repository as-is.

```powershell
--schema docs/fixtures/object_info.json
```

The fixture was captured from a real ComfyUI at the time of recording and can be used for type-checking and compiling all samples. However, if your ComfyUI and node configuration differ, type-checking results may diverge from the fixture. When running in your own environment, fetching the real server's schema with `nodes sync` is the reliable approach.

## 3. Your first graph (no model required, runs on CPU)

The sample [examples/classical_upscale.chanpuru](../../../examples/classical_upscale.chanpuru)
is a graph that simply loads an image, scales it up by a factor of 2, and saves it. Since it uses no model,
it runs unchanged on a CPU-only ComfyUI.

```chanpuru
use comfy.nodes as n;

// A graph using only classical image processing (no model required, runs on CPU).
pub graph classical_upscale() -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");
    up
}
```

The key points for reading it (see the [tutorial Section 1](tutorial.md) for details).

- `use comfy.nodes as n;` binds the standard-node namespace to `n` (`;` required)
- `pub graph` is the entry point, `let` is a binding, and all arguments to `n.LoadImage(...)` are named
- `img.image` accesses an output field of `LoadImage` (the image side of its two outputs)
- An output node such as `n.SaveImage(...)` becomes the root of the graph, and the expression at the end of the block is the return value

> **Preparation:** The `image = "cfl_test.png"` argument of `LoadImage` is a filename in ComfyUI's `input/` folder.
> To use your own image, copy it into ComfyUI's `input/` folder
> and rewrite this name to the actual filename (ComfyUI's bundled `example.png` works too).

### 3.1 Type-check

```powershell
cargo run -p comfyc-cli -- check examples\classical_upscale.chanpuru --schema docs\research\fixtures\object_info.json
# -> examples\classical_upscale.chanpuru: ok   (exit code 0)
```

Exit codes are `0` (success) / `1` (type or syntax error) / `2` (input/output or schema-loading failure).
On error, a diagnostic code (CCP0xxx) and a line/column position are shown (Section 7).

### 3.2 Compile

```powershell
cargo run -p comfyc-cli -- compile examples\classical_upscale.chanpuru `
  --schema docs\research\fixtures\object_info.json --workflow
```

Output is created in the same directory as the source (changeable with `--out-dir`).

| File | Contents |
|---|---|
| `*.prompt.json` | ComfyUI API format. Can be sent to `POST /prompt` as-is |
| `*.workflow.json` | UI format that can be opened in the ComfyUI GUI (with `--workflow`) |
| (descriptor) | For the Generate page: returned by `GET /api/generate/recipes/<id>` from a defaults compile; no file is written (issue #40) |

The contents of `prompt.json` are just chains of nodes. Node ids are
generated deterministically in the form `<graph name>/<Class>#<number>`, and links become
two-element arrays `[<id>, <output slot number>]`.

```json
{
  "classical_upscale/LoadImage#0": {
    "class_type": "LoadImage",
    "inputs": { "image": "cfl_test.png" },
    "_meta": { "title": "LoadImage" }
  },
  "classical_upscale/ImageScaleBy#0": {
    "class_type": "ImageScaleBy",
    "inputs": {
      "image": ["classical_upscale/LoadImage#0", 0],
      "scale_by": 2.0,
      "upscale_method": "nearest-exact"
    },
    "_meta": { "title": "ImageScaleBy" }
  },
  "classical_upscale/SaveImage#0": { "...": "..." }
}
```

With `--workflow`, the `.chanpuru` source compiled from is
bundled into the workflow artifact by default (next section). Use `--no-embed-source` to omit it.

### 3.3 Run in ComfyUI

```powershell
cargo run -p comfyc-cli -- run examples\classical_upscale.chanpuru `
  --server http://127.0.0.1:8188 `
  --schema docs\research\fixtures\object_info.json
```

Compile → send → show progress → download the output image, all in one step.
Progress is received over WebSocket, falling back to history polling if the connection fails.
The completion-wait timeout defaults to 600 seconds and can be changed with `--timeout`.

```text
executing node classical_upscale/LoadImage#0
executing node classical_upscale/ImageScaleBy#0
executing node classical_upscale/SaveImage#0
(output) comfyc_upscaled_00004_.png   <- The number increments on each run
```

![A run result remaining in ComfyUI's job queue](../../assets/user-guide/comfyui-queue.png)

*Figure 2: A run submitted from ComfyChanpuru, remaining in ComfyUI's job queue ("Today").
At top is `txt2img_00003_.png` generated in Section 5 (106.81s), and below is this section's `comfyc_upscaled_00004_.png` (0.07s).
It also remains in ComfyUI's own UI as ordinary history.*

![Input and output of classical_upscale](../../assets/user-guide/classical-upscale-before-after.png)

*Figure 3: Input `cfl_test.png` (left, 16×16) and output (right, 32×32).
Upscaled with nearest-neighbor for display.*

The generated `workflow.json` can also be dragged and dropped onto the ComfyUI screen to load and open it as a graph.

### 3.4 Extract the source from the bundled artifact

`--workflow` artifacts bundle the full `.chanpuru` text and
metadata (filename, graph name, schema fingerprint, sha256 of the full text)
(not included in `prompt.json`). You can restore the source from a distributed workflow.

```powershell
cargo run -p comfyc-cli -- extract examples\classical_upscale.workflow.json
```

The output destination is `--out`, or the filename from the bundled metadata if omitted. Existing files are not overwritten without
`--force`. In a multi-file project, dependent modules are also written back in their original relative layout.

### 3.5 Formatting and the debug map

```powershell
cargo run -p comfyc-cli -- fmt examples\classical_upscale.chanpuru
cargo run -p comfyc-cli -- fmt --check examples\classical_upscale.chanpuru  # Detect differences only (exit code 1 if any)

cargo run -p comfyc-cli -- compile examples\classical_upscale.chanpuru `
  --schema docs\research\fixtures\object_info.json --debug-map
```

`--debug-map` writes the mapping table to `<stem>.debug-map.json` and also prints the step list to standard output.

```text
debug-map: graph classical_upscale (3 steps)
#0 img = LoadImage [classical_upscale/LoadImage#0]  image="cfl_test.png"
#1 up = ImageScaleBy [classical_upscale/ImageScaleBy#0]  image<-#0.0, scale_by=2.0, upscale_method="nearest-exact"
#2 - = SaveImage [classical_upscale/SaveImage#0] (output)  filename_prefix="comfyc_upscaled", images<-#1.0
```

Use this when you want to trace, step by step, which node receives what and in which order.

## 4. Writing in the Web editor

Start the server and open it in a browser (the binary serves a single page; no build step needed).

```powershell
cargo run -p comfyc-web -- --schema docs\research\fixtures\object_info.json
# -> Open http://127.0.0.1:8765/
```

![The Web editor's Artifacts panel](../../assets/user-guide/web-editor-build.png)

*Figure 4: The editor after Build. The Artifacts panel at lower left lists `prompt.json` /
`workflow.json`, and the selected artifact is previewed (Copy / Download available).
(The recipe JSON tab was removed in issue #40; Generate builds its form from the descriptor.)*

The main elements of the screen are as follows (corresponding to Figures 1 and 4).

- **Source editor** … with syntax highlighting (toggle with Highlight at upper right).
  Every edit is type-checked on the server, and diagnostics are shown at the bottom with code and line/column.
  Diagnostic ranges get wavy underlines, and error/warning markers appear in the line-number gutter
- **API REFERENCE (left pane)** … the Node Library for searching and hierarchically displaying node classes in the schema
  (Category / Provider / Flat). Selecting one shows its input/output details,
  and "Insert call" inserts `n.<Class>(` at the cursor position
- **Top buttons** … Format (formatting), Check (type-checking), Run (compile and execute in ComfyUI),
  Build (generate prompt/workflow and preview them in Artifacts),
  Build & Open in Generate (hand off the source and open the Generate page),
  ComfyUI (open the ComfyUI server in a separate tab)
- **Status bar** … LSP state, ComfyUI connection state, number of schema classes, number of diagnostics

Completion, hover, and jump-to-definition also work in the editor. While typing, candidates pop up;
hovering over a word shows its type and definition information, and Ctrl+click (or F12) jumps to the
definition. For example, typing `ckpt.` offers `model` / `clip` / `vae`, and
typing `tint.` offers `to_str`.
The bundled samples ([examples/](../../../examples/)) can be loaded from the editor.

For a multi-file project, specifying the project directory on the server in the header's **Project** input lets you load dependent modules and check them
(can also be specified at startup with `--project-dir` / `$COMFYC_PROJECT_DIR`. Section 8).

## 5. Generating on the Generate page

The `pub graph` declaration parameters are exposed through the descriptor's `params`, and
the Generate page (`/generate`) auto-generates a form from them. Every run substitutes the
form values into the param table and recompiles the `.chanpuru` before submitting to ComfyUI.
In the txt2img sample, `prompt` / `negative_prompt` / `steps` / `cfg` / `seed` become the form.

![Result of running txt2img on the Generate page](../../assets/user-guide/web-generate-result.png)

*Figure 5: The Generate page. `image-basic/txt2img` was selected from Recipes in the left sidebar,
a prompt was entered, and Generate was run. In the center is the parameter form,
and on the right is Last output. Generation conditions at capture time are in Section 9.
(Descriptor-based forms no longer show per-param usage badges.)*

![The image actually generated](../../assets/user-guide/example-txt2img-output.png)

*Figure 6: The actual output of Figure 5 (ComfyUI's `output/txt2img_00003_.png`).*

The form details are as follows.

- **Numeric parameters** … become a slider + numeric input from the intersection of the widget range and the `@ui(range = ...)` declaration (issue #60)
- **seed** … the widget switches between **Random each run**, **Fixed**, and **Increment each run**.
  Its initial mode follows `random`, `fixed(...)`, or `increment(...)` in the source. Random writes the
  used seed back after Run; Increment advances the displayed value after a successful run. The 🎲 button
  rolls a value and switches the widget to Fixed
- **Enum (COMBO) parameters** … a pull-down populated from the descriptor's compile-time options (the value is revalidated against the schema when the run recompiles)
- **Image file parameters** … thumbnail display and Upload (file picker / drag & drop /
  paste), uploaded directly into ComfyUI's input folder

Also supported: saving and switching presets, the history gallery
(zoom, Inputs inspection, Reuse inputs to regenerate), and batch generation such as repeating the same input or
sweeping numeric and enum values.
You can open a `.chanpuru` file or paste/edit source directly in the Generate sidebar, then load it to build the form.
For the full feature list and "the conditions for becoming a form," see the Web UI section of the [full feature reference](../README.full.md).

> **Note on model names:** The txt2img sample assumes `v1-5-pruned-emaonly.safetensors`.
> Rewrite it to the name of a checkpoint present in your own ComfyUI.
> If the name does not match, type-checking reports CCP0306 (see an example in Section 7).

## 6. Language basics (minimal)

```chanpuru
use comfy.nodes as n;

pub graph txt2img(
    prompt: str,
    negative_prompt: str = "blurry, low quality",
    steps: int = 20,
    cfg: float = 7.0,
    seed: seed = random,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = negative_prompt, clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = n.KSampler(
        model = ckpt.model, positive = pos, negative = neg, latent_image = latent,
        seed = seed, steps = steps, cfg = cfg,
        sampler_name = "euler", scheduler = "normal", denoise = 1.0,
    );
    let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "txt2img");
    image
}
```

- The arguments of `pub graph` are "holes that can be swapped in later." Arguments with default values
  become descriptor parameters and Generate-page form fields
- Only primitives, `seed`, `color`, `DynamicEnum`, `list<T>`, user-declared enum types, and the like can be declared.
  Socket types (an image itself, such as `IMAGE`) cannot be declared (CCP0315).
  To take an image as input, accept a filename and read it with `LoadImage`
- `fn` helpers are inlined at compile time. Compile-time `for` / `if` are also
  expanded, so only the post-expansion nodes appear in the graph
- Numeric operations between runtime values (parameters and node outputs) can also be written, and are
  automatically lowered to nodes such as `ComfyMathExpression`

For the normative type system, grammar, and semantics, see the [language specification](../reference/README.md); to proceed by reading examples,
the [tutorial](tutorial.md) is recommended. Connecting to enum inputs
(`DynamicEnum`), image lists, `@ui(...)` hints and colors, and handling multiple files are covered
in the tutorial and in specification Sections 7 and 11.

## 7. Common errors

The list of diagnostic codes is in [language specification Section 9](../reference/language.md).
Only the ones users commonly encounter are introduced here.

| Code | Meaning | Remedy |
|---|---|---|
| CCP0306 | Enum value not among the candidates | Match the model name / filename to one present in your own ComfyUI (real example below) |
| CCP0108 | Missing `;` at the end of a statement | Add `;` at the end of `let` statements and expression statements (sometimes completed by `comfyc fmt`) |
| CCP0106 | Positional argument (other than built-in functions) | Make all arguments named (in the form `image = ...`) |
| CCP0302 | Type mismatch | Check the destination type and the value's type. Declare parameters passed to enum widgets with the `DynamicEnum` type |
| CCP0307 | Number out of range | Keep it within the widget's `min`/`max` range |
| CCP0204 | Module not found | Check the file placement of `use`, and `--lib-path` / `$COMFYC_LIB_PATH` (Section 8) |
| CCP0205 | Access to a non-`pub` declaration | Add `pub` to the declaration on the library side |
| CCP0314 | Runtime value where a compile-time constant is required | Parameters cannot be used for a `for` iteration target, a condition, or f-string interpolation |

Real example of CCP0306 (type-checking the sample's model name unchanged, in an environment with only one checkpoint):

```text
error[CCP0306]: `CheckpointLoaderSimple.ckpt_name` has no variant `v1-5-pruned-emaonly.safetensors` (available: DreamShaper8_LCM.safetensors)
   ┌─ examples\txt2img.chanpuru:13:53
13 │     let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
```

The `available:` list in parentheses is the candidates selectable in that ComfyUI. Pick the filename you want to use from it and rewrite.
If the schema itself cannot be read, the exit code is 2
(check the `--schema` path and whether `nodes sync` was run).

Questions about string notation (raw strings, f-strings, concatenation), debugging, and similar topics are collected in the [FAQ](faq.md).

## 8. Multiple files, shared libraries, and where settings live

Declarations can be split across files for reuse. Only declarations marked `pub` can be
called from other files as a module.

```chanpuru
// image_ops.chanpuru (library)
use comfy.nodes as n;
pub fn scale_by(img: Image, factor: float) -> Image {
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = factor)
}
```

```chanpuru
// app.chanpuru (entry point)
use comfy.nodes as n;
use image_ops as ops;

pub graph app(factor: float = 2.0) -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = ops.scale_by(img = img.image, factor = factor);
    n.SaveImage(images = up, filename_prefix = "scaled");
    up
}
```

Modules are searched in the order "the importing file's directory → the entry point's directory →
`--lib-path` / `$COMFYC_LIB_PATH`."
For examples, see [examples/multi_file/](../../../examples/multi_file/) and
[examples/shared_lib/](../../../examples/shared_lib/).

Where settings and state live, and a summary of environment variables.

| Target | Default location | How to specify explicitly |
|---|---|---|
| Node schema | `./comfyui.object_info.json` | `--schema` / `$COMFYC_OBJECT_INFO` |
| Library search path | `lib/` under the user directory | `--lib-path` (repeatable) / `$COMFYC_LIB_PATH`, `--lib-dir` / `$COMFYC_LIB_DIR` |
| Web settings and projects | Under the user directory (Windows: `%APPDATA%\ComfyChanpuru`) | `--user-dir` / `$COMFYC_USER_DIR`, `--project-dir` / `$COMFYC_PROJECT_DIR` |
| Generate save destination | `data/` under the user directory | `--data-dir` / `$COMFYC_WEB_DATA_DIR` |
| Recipe search root | `recipes/` under the user directory (+ bundled `./recipes`) | `--recipe-dir` (repeatable) / `$COMFYC_RECIPE_DIR` for search roots; `$COMFYC_RECIPES_DIR` / config `recipesDir` for the fixed directory |
| Input assets | `inputs/` under the user directory | `--inputs-dir` / `$COMFYC_INPUTS_DIR` |
| Run outputs saved locally | `outputs/` under the user directory | `--outputs-dir` / `$COMFYC_OUTPUTS_DIR` |

The user directory contains `config.json` / `object_info.json` / `data/` /
`projects/` / `lib/` / `recipes/` / `inputs/` / `outputs/`. Every directory
can be overridden by flag > `COMFYC_*_DIR` env var > `config.json` key >
default, and changed from the Settings dialogs (with Open buttons).
See [deployment.md](deployment.md) for details, including Docker and the
`--restrict-fs` / MXC restriction layers. For how to manage recipes as a directory tree
(grouping a `.chanpuru`, description, and example output per folder), see
the corresponding section of the [full feature reference](../README.full.md).

## 9. Screenshot and verification environment

All figures in this guide were captured in a real environment. The conditions for reproducing them are stated explicitly.

- Capture date: 2026-12-15
- ComfyUI: portable build 0.47.0 (frontend 1.61.13), bundled Python 3.12.4 / PyTorch 2.15.0+cpu,
  started with `--cpu --listen 127.0.0.1 --port 8188` (`http://127.0.0.1:8188`)
- The only prepared checkpoint is `DreamShaper8_LCM.safetensors`.
  The schema was fetched with `nodes sync` (1114 classes, sha256:e6774aa4…8358e1).
  Therefore, the txt2img in Figures 5 and 6 was generated with the model name rewritten to the above and, for CPU capture,
  the default `steps` lowered from 20 to 8 (cfg 7.0, 512×512, seed randomize).
  The prompt was `a cute cat sitting on a windowsill, looking outside, soft light, digital illustration`,
  and generation took about 107 seconds
- The Web screens were captured by launching `comfyc-web` (a v0.0.1-series build) with the above schema and
  the above txt2img recipe (Figures 1, 4, and 5).
  Note: the captures predate the English-default UI (EN/JA selector); labels in the
  screenshots may be in Japanese while the current UI defaults to English.
  Layout and behavior are otherwise unchanged; re-capturing is a future task.
- Figure 2 is an enlarged crop of ComfyUI's job queue (the run-results panel).
  Figure 3 shows the input and output PNGs enlarged with nearest-neighbor for display and placed side by side; the original sizes are 16×16 → 32×32

### Limitations

- Compilation is one-way only (there is no reverse conversion from workflow.json to `.chanpuru`)
- Object defaults for `socketless` widgets (such as CURVE) are omitted, and
  the server-side defaults are used
- The language has no file loading. File loading is performed on the ComfyUI node side
- For current status and known limitations in detail, see [PROGRESS.md](../agent/progress.md)

## 10. What to read next

| Document | Contents |
|---|---|
| [Full feature reference](../README.full.md) | Index of all features (every CLI command, Web UI details, recipe condition tables) |
| [Tutorial](tutorial.md) | An introduction that builds the language basics while reading examples |
| [Language specification](../reference/README.md) | The normative grammar (EBNF) and semantics |
| [FAQ](faq.md) | Common questions on strings, multiple outputs, debugging, and more |
| [examples/](../../../examples/) | A collection of working samples (all of them checkable / compilable ones) |

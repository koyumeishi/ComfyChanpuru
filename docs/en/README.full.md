# ComfyChanpuru

> [Concise README](../../README.md) | English | [日本語](../ja/README.full.md)

> **Full feature reference.** This is the detailed former root README, kept for reference.
> See the [concise README](../../README.md) for the project overview and the current pre-release notice.

A toolchain for describing ComfyUI node graphs (workflows) in the **typed programming language `.chanpuru`** and compiling them to executable JSON while type-checking with the LSP.

A ComfyUI workflow is essentially "a graph connecting typed node inputs and outputs," serialized to JSON and sent to the API. ComfyChanpuru lets you write that graph as text and detect type errors and wiring mistakes immediately while editing.
If you are new here, start with the [Quick start](#quick-start-web-ui-editor-comfyc-web) below and the [User guide](human/user-guide.md), which walks you from installation to your first generation with screenshots of the real UI.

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

> The above is the contents of [examples/classical_upscale.chanpuru](../../examples/classical_upscale.chanpuru).
> Calls to output nodes such as `n.SaveImage` become the roots of the graph,
> and the trailing expression of the block becomes the return value.

## Quick start: Web UI editor (`comfyc-web`)

The recommended way to use ComfyChanpuru is the Web UI editor: edit `.chanpuru` in the
browser with live type-checking, compile, and run on ComfyUI, and generate from a
parameter form at `/generate`. The command line is for advanced users (automation,
editor integration, ...) and is covered after the Web UI section, under
[Advanced: command line](#advanced-command-line-comfyc-and-lsp).

```powershell
# Build
cargo build --workspace

# (Optional) fetch the node schema from ComfyUI beforehand;
# you can also use "Sync nodes" in the editor instead
cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188

# Launch the Web UI editor (with the bundled fixture schema as-is)
cargo run -p comfyc-web -- --schema docs/fixtures/object_info.json
# -> Open http://127.0.0.1:8765/
```

Open http://127.0.0.1:8765/ in your browser, load a bundled sample from the toolbar's
**Samples** (or paste the [example above](../../examples/classical_upscale.chanpuru)), and
press **▶ Run**. For the full editor / `/generate` tour, see the
[Web UI editor](#web-ui-editor-comfyc-web) section below and the
[User guide](human/user-guide.md).

## Features

- **Web UI editor (`comfyc-web`)** — edit `.chanpuru` in the browser with live diagnostics,
  syntax highlighting, hover / go-to-definition, and a node library; compile and run on
  ComfyUI from the editor, and generate from an auto-built parameter form at `/generate`
  (see [Web UI editor](#web-ui-editor-comfyc-web) below)
- **Static type checking** — with a schema generated from `/object_info`, input names, types, numeric ranges, and
  COMBO candidates are checked before compilation (diagnostic codes CCP0xxx, displayed via `codespan-reporting`)
- **Text diffs** — manage workflows in `.chanpuru` source rather than JSON
- **Functions and loops** — `fn` helpers and compile-time `for` / `if` expansion
  eliminate copy-paste duplication
- **Multiple files and shared libraries** — `pub fn` / `pub graph` can be reused from other files
  as modules (`use image_ops as ops; ops.scale_by(...)`).
  Shared libraries are distributed as a set of `.chanpuru` files; consumers add them to the search path with
  `--lib-path` / `$COMFYC_LIB_PATH`
  ([examples/multi_file/](../../examples/multi_file/),
  [examples/shared_lib/](../../examples/shared_lib/))
- **Parameter exposure** — declaring graph arguments as `param` records them in the recipe,
  letting the generation app auto-generate a form
- **One-way compilation** — specialized for one-way compilation, `.chanpuru` -> `prompt.json`.
  Migrating an existing workflow assumes an LLM or similar writes the `.chanpuru`; there is no reverse conversion
- **LSP** — diagnostics, completion (including members such as `.to_str(fmt = ...)`),
  hover, signature help, go to definition, and formatting
- **Language specification** — the formal grammar (EBNF) and semantics are normative in [docs/en/reference/](reference/README.md).
  For an introduction, see the [Tutorial](human/tutorial.md)
- **Verified on a real server** — execution of a classic processing graph on a real ComfyUI (CPU), matching the
  workflow.json shape, and WebSocket progress display have all been confirmed

## Requirements

- Rust (Cargo workspace; dependencies are pinned to specific versions)
- A ComfyUI server (optional; required for `nodes sync` and `run`)
- Model files (optional; required when running image generation and similar)

## Setup

```powershell
# Build
cargo build --workspace

# Fetch the node schema from ComfyUI (first time only)
cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188
```

The schema (`object_info` JSON) is searched for in the following order:

1. The `--schema <path>` option
2. The `$COMFYC_OBJECT_INFO` environment variable
3. `./comfyui.object_info.json`

To use the fixture in this repository as-is, for example specify
`--schema docs/fixtures/object_info.json`.

## Web UI editor (comfyc-web)

A small editor that lets you edit `.chanpuru` in the browser and check, compile, and submit to ComfyUI
(a single HTML file with no build step is embedded in the binary and served).

```powershell
cargo run -p comfyc-web -- --schema docs/fixtures/object_info.json
# -> Open http://127.0.0.1:8765/
```

- Edit in the left pane (open/save `.chanpuru` with Ctrl+S; edits are auto-saved to localStorage)
- **Multi-file projects** — specify a project directory on the server in the header's **Project** input, and the edit buffer acts as the entry point to load
  dependent modules (`use` user paths) and check, compile, and run. Diagnostics in dependent files are shown in the diagnostics list with their file names
  (also selectable at startup via `--project-dir` / `$COMFYC_PROJECT_DIR`; specification §11)
- Type-checks on the server with every edit, showing diagnostics with code, row, and column
  (clicking jumps to the line; errors and warnings also appear in the line-number gutter)
- **Syntax highlighting** — an overlay on top of a transparent textarea color-codes
  keywords, types, node classes, argument names, strings, numbers, comments, and more,
  and shows wavy underlines for diagnostic ranges (toggle stored with the **Highlight** checkbox at the top right).
  All occurrences of the word at the cursor position are also highlighted
- **Hover for type and definition info** — hovering over a word shows its type and definition
  (node classes, argument names, parameters, `let` variables (with inferred type),
  field output types such as `ckpt.model`, `fn` signatures, and `use` aliases).
  **Ctrl+click** (or F12) jumps to the definition
- **Compile** to preview prompt.json / workflow.json
  (copyable and downloadable; when copied, the button shows "Copied ✓")
- **Open ComfyUI ↗** (at the right end of the tab row) opens the ComfyUI server (the URL in the header)
  in another tab. To load a compiled workflow, download workflow.json from Output and drag & drop it onto ComfyUI
- **Sync nodes** fetches `/object_info` from the ComfyUI server to update the schema.
  Alternatively, you can load an object_info JSON file directly
- **▶ Run** (Ctrl+Enter) compiles and submits to ComfyUI via the server,
  showing a progress bar and the result images (WebSocket preferred, history polling as a fallback).
  Pressing Run (or Ctrl+Enter) again while a run is in progress enqueues another run;
  queued runs start in FIFO order after the current one finishes, using the source captured when enqueued.
  Waiting runs are listed in the Results panel; each row has a Cancel button so any single
  waiting run can be removed without affecting the one currently executing.
  The processing time of each run is shown in the status and Console log

The page that generates from a parameter form built from a `.chanpuru` descriptor is at
`/generate`. Every run substitutes the entered values into the param table and recompiles
the `.chanpuru` before submitting (issue #40: recipe.json retired).

Features of `/generate`:

- **Presets** — save named values sets for a recipe (user presets in the store v2) and switch between them with a selector (save, update, delete); bundled presets from `presets/*.values.json` appear in the same picker. The previously opened recipe, input values, and local seed-mode choices are restored on the next startup
- **Recipe tree (directory management)** — `.chanpuru` files, descriptions, and bundled presets placed in hierarchical folders by model and purpose can be switched in the `/generate` tree view
  (see "Manage recipes in a directory tree" below for details)
- **Direct source input** — open a `.chanpuru` file or paste/edit source in the Generate sidebar, optionally selecting a graph and project directory, then compile it into a form
- **Loading a recipe** — select a leaf from the recipe tree, a saved preset, or a handoff from the Editor. Recipe JSON file/paste loading was removed with issue #40 (the `.chanpuru` is the canonical source)
- **Redirect from the Editor** — **Build & Open in Generate** (the Editor's primary button) always hands off the latest `.chanpuru` source to the server (one-shot) and opens the `Generate` page in another tab. Handoff carries `{source, graph, server, projectDir}` (no recipe JSON)
- **Parameter sliders and ranges** — numeric parameters get a slider plus numeric input with `min`/`max`/`step`
  (recorded in the descriptor's `type`) intersecting the range of the destination widget and the declared `@ui(range = ...)` (such as `@ui(slider, range = 64..=2048)`),
  and out-of-range input is validated before sending. Seed modes include Random each run, Fixed, and Increment each run; the 🎲 button rolls a value and switches to Fixed. Numeric parameters show a tooltip.
  Color-typed parameters get a color picker + HSV sliders.
- **Seed modes** — seed inputs can switch between Random each run, Fixed, and Increment each run. The initial selection follows the source's `random`, `fixed(...)`, or `increment(...)`; the actual numeric seed remains the value saved in history and presets.
  The picker surface can be switched between two types, an Oklch plane and an annulus + triangle (HSV), and the choice is remembered
- **Around image input/output** — image file parameters have a thumbnail and
  **Upload** (file selection / drag & drop / clipboard paste =
  screenshot), and can be uploaded directly to the ComfyUI input folder.
  **Use latest output** on an image parameter can loop the previous generated
  image back as its input (repeated img2img). History no longer has a separate
  Use-as-input action — the destination parameter was hard to predict.
  When there are multiple image parameters, a dialog to choose the destination appears.
- **Batch / sweep / auto-generation** — repetition with the same input (with the seed changeable each time),
  sweeps over numeric parameters and enum, string, and file values (changing one item at a time for continuous generation),
  and a capped auto-generation mode (with interval and stop-on-error) are supported. Every run recompiles with the current values, so a bool used in `if` also re-shapes the graph. Each run remains in the history, tagged as a batch, one entry at a time. Saving and applying presets, Copy/Paste of values as JSON, generation with `Ctrl+Enter`, and writing a random seed back into the
  input (for reproducibility) also exist. From a history card you can also copy values and download outputs. Resubmitting the exact saved prompt (Re-run) was removed because the seed does not change — use **Reuse inputs** and Generate instead.
  Pressing ▶ Generate (or Ctrl+Enter) while a generation is in progress enqueues another run (FIFO), snapshotting the form values and recipe at that moment; waiting runs are listed with a per-row Cancel button
- **History gallery** — each successful generation leaves its input values, the submitted prompt, the destination server, the processing time, and
  references to the image files in the history, reviewable as a thumbnail list. The actual image files are not saved; at display time they are fetched by proxy from the ComfyUI server's `/view`
  (this still works from the history after comfyc-web is restarted).
  Click a thumbnail to open the enlarged view (previous/next navigation, click for original-size zoom, download).
  **Details** shows every input value with a per-input copy button and the submitted prompt JSON;
  **Reuse inputs** pours those values back into the recipe to regenerate (recompiled with the values).
  **Compact** hides the recipe name, parameters, and actions so only outputs are shown. In compact mode the
  representative output is the graph's return-value sink (`PreviewImage` / `PreviewAudio`) when present;
  the remaining outputs are one click away in **Details**.
  History can be filtered by recipe name, input values, and file name.
  History is displayed as a temporary overlay over **Last output** (on the right side) and can be closed. The latest generation result is also
  shown in Last output with the representative output enlarged (up to the pane width / 70vh) and the other outputs as smaller thumbnails below; clicking an output opens the enlarged view with previous/next navigation.
  Recipe selection, saving, and loading are compacted into a single row at the top of the screen.
  Image-list-type parameters (multiple input images) have per-element file selection,
  upload, and thumbnails
- The storage location is `--data-dir` (environment variable `$COMFYC_WEB_DATA_DIR`; the default is `data/generate-store.json`
  under the user directory. If the old layout `./.comfyc-web/generate-store.json` still exists, that takes priority).
  Limits are 100 recipes and 200 history entries; when exceeded, the oldest entries are thinned out

### User directory

`comfyc-web` settings and state are consolidated under the OS-standard user directory
(explicitly selectable with `--user-dir` / `$COMFYC_USER_DIR`; the defaults are Windows
`%APPDATA%\ComfyChanpuru`, macOS `~/Library/Application Support/ComfyChanpuru`,
and Linux `$XDG_CONFIG_HOME/ComfyChanpuru`):

```text
ComfyChanpuru/
  config.json       Settings file (projectDir, inputsDir, outputsDir, …; directory overrides live here)
  object_info.json  Schema imported via Sync nodes / upload
  data/             generate store (generate-store.json)
  projects/         Default project directory (default --project-dir)
  lib/              User library modules (.chanpuru), searched by default
  recipes/          Storage for user recipes / widget plugins
  inputs/           Input assets (frequently used images/audio/video)
  outputs/          Run results saved from the Editor / Generate ("Save to outputs")
```

Every directory can be moved with `--*-dir` flags, `COMFYC_*_DIR`
environment variables (the recommended way in Docker), or `config.json`
keys (priority: flag > env > config > default), and changed from the
Settings dialogs. See [docs/en/human/deployment.md](human/deployment.md)
for the full layout, Docker images, and the `--restrict-fs` access-restriction
layer (the MXC layer 2 is experimental and Windows-only).

### Manage recipes in a directory tree

Recipes for generation can be managed in a directory tree as well as in the server-side store.
Cut hierarchical folders by purpose and model lineage — "for video," "for that model," "for i2i" — and
git-manage and distribute `.chanpuru` files (the canonical source), descriptions, and generation examples together in each place.
On `/generate` they are shown as a hierarchical tree in the left sidebar (collapsible),
and clicking a leaf switches to it. User presets are also referenced from the same sidebar.

```text
recipes/
  image/
    basic/                     # Category hierarchy (any depth)
      README.md                # Description of this location (the first paragraph becomes the tree summary)
      txt2img.chanpuru         # Canonical recipe source (each *.chanpuru directly below is one recipe)
      img2img.chanpuru
      presets/
        txt2img-portrait.png   # Optional preview image
        txt2img-portrait.values.json  # Bundled preset values
  video/
    ltx-i2v.chanpuru           # The root itself can also be a location
```

- Search roots are `--recipe-dir` (repeatable) / `$COMFYC_RECIPE_DIR`; the default is `./recipes` in the current directory. Bundled samples are in [recipes/image-basic/](../../recipes/image-basic/)
- Consecutive comment lines immediately before a `pub graph` become the recipe's `meta.description`
  and are shown as its description on the generate page (doc comments with `///` are recommended,
  following Rust convention; `//` is also picked up for compatibility)
- Bundled presets are represented by the pair `presets/<recipe name>-<label>.<image extension>` and a `<recipe name>-<label>.values.json` with the same base name. Values alone, with no image, are also shown and clicking applies the input values. Issue #40 renamed `examples/` to `presets/`; committed `*.recipe.json` artifacts were removed
- Recipes are discovered and compiled from the directory each time, so edits to `.chanpuru` are reflected without a restart. To keep the current inputs as a user preset, press **Save preset**

The editor's left sidebar has a **Node Library** where you can search node classes in the schema;
selecting one shows its input/output details, and "Insert call" inserts `n.<Class>(` at the cursor position.
Display can be switched between three modes — **Category** (slash hierarchy of categories) / **Provider**
(hierarchy of the origin module `python_module`) / **Flat** — the tree can be opened and closed, and counts are shown.
While typing, the same completion logic as the LSP (the `features` module of `comfyc-lsp`) is called via
`/api/completion`, extending the popup beyond class names, argument names, enum values, and variable names to
**members** (fields / methods after a `.`)
(after `n.`, after a `.` following a variable or call, after `(`, and with Ctrl+Space).
For `ckpt.` the outputs `model` / `clip` / `vae` appear, and for `tint.` `to_str` appears;
choosing a method continues with `(`.
After `.to_str(fmt = "` format-name candidates also appear.
Samples bundled in [examples/](../../examples/) can also be loaded from the toolbar's **Samples**.

### Conditions for becoming an input form on the generate page

The `params` field of the descriptor (generated from a defaults compile of the `.chanpuru`) becomes a form.
At run time the server substitutes the entered values into the param table and recompiles the source.
The conditions are as follows (language specification: [docs/en/reference/language.md](reference/language.md) §7).

1. **It is a declaration parameter of a `pub graph`**. Arguments of an `fn` helper are
   inline-expanded, so they do not become a form.
2. **The type is primitive / combo / named enum / list only**. Socket-type parameters (`IMAGE` / `MODEL`, etc.) and
   record or tuple type parameters are a CCP0315 error.
   The mapping for each declared type is as follows (socket values such as images cannot be taken directly as arguments; images are passed as a `str`-family parameter holding a file name and read with `LoadImage`, etc.):

   | Declared type (`pub graph` argument) | Recipe kind | `/generate` form |
   |---|---|---|
   | `str` | `str` | Text input (multiline when the destination widget is multiline). To get file selection + upload + preview, add `@ui(file, media = "image")` |
   | `DynamicEnum` (when passed to a COMBO widget) | `enum` | Dropdown populated from the descriptor's compile-time options (image file names are passed this way; concrete example: [examples/img2img.chanpuru](../../examples/img2img.chanpuru)) |
   | `int` / `float` | `int` / `float` | Numeric input. When a range (the intersection of the widget's `min`/`max`/`step` and the declared `@ui(range = ...)`) is in the recipe, a slider is attached |
   | `bool` | `bool` | Checkbox. When passed to a bool-enum widget such as enable/disable, it gets on/off labels, and at generation time is converted to a string such as `"enable"` |
   | `seed` | `seed` | Numeric input + a mode selector (`random` / `fixed` / `increment`); initial mode follows the source declaration |
   | Enum type (named enum: `enum Style { Pop, Anime }`) | `enum` | Dropdown with the declared variants as options (`Style.Pop` etc. as values) |
   | `list<T>` | `list` | Per-element input fields (with add/remove). `list<bool>` gives per-element checkboxes, and `list<color>` gives color swatches (declare an image list explicitly with `@ui(file_list, media = "image")`) |
   | `color` | `color` (`format` derives from `.to_str(fmt = ...)`) | Color picker (bundled plugin `color-picker`; a hex text input when no plugin directory is present). Conversion to a string is decided per use site with `.to_str(fmt = "hex" / "0x" / "rgb" / "hsv", etc.)` (no implicit conversion) |
   | Parameter with an `@ui(...)` hint | Declared type (kind is the descriptor's `widget`) | Control of the kind declared by the hint (no inference). The value is used as the declared type (concrete example: [examples/recipe_widgets.chanpuru](../../examples/recipe_widgets.chanpuru); specification: [docs/en/reference/language.md](reference/language.md) §7.4) |
   | `@ui(textarea)` / `@ui(radio)` / `@ui(tags)` | `str` / `DynamicEnum` / `list<str, etc.>` | Multiline text / segmented radio-button group / chip input |
   | `@ui(custom, plugin = "<id>", ...)` | Declared type (arbitrary) | User-defined widget. The implementation is a sidecar plugin at `widgets/<id>.js` in the recipe dir, the value remains the declared type (the prompt / workflow shape is unchanged), and when the plugin is missing it falls back to a directly editable input field (design: [docs/en/agent/design/10-custom-widgets.md](agent/design/10-custom-widgets.md); examples: [examples/custom_widget.chanpuru](../../examples/custom_widget.chanpuru) and [recipes/widgets/xy-curve.js](../../recipes/widgets/xy-curve.js)) |
   | Socket types such as `IMAGE` / `MODEL`, records, tuples | — | Cannot be declared (CCP0315) |
3. **It is passed to a node's widget input**. All declared parameters are included in the descriptor as
   `params`. An unused parameter merely shows a form field; changing its value does not affect the graph.
   (The descriptor no longer carries graph usage sites, so there is no `unused` badge.)
4. **Control kind**:
   - If the widget at the first use site is a COMBO enum type, it is a **dropdown (enum)**.
     The choices come from that widget's definition. Passing a normal `str` typed parameter
     to an enum widget is CCP0302, so a parameter passed to an enum must be
     **declared with the `DynamicEnum` type** (candidates are resolved at runtime and become an enum in the recipe).
   - Otherwise the declared type decides: `str` -> text, `int` / `float` -> numeric input,
     `bool` -> checkbox, `seed` -> numeric input.
     The seed widget can switch between **Random each run**, **Fixed**, and
     **Increment each run**. Its initial mode follows `random`, `fixed(...)`, or
     `increment(...)` in the source; Random rerolls on each Run and Increment advances
     the displayed seed after a successful run.
5. **Default value**: the `= value` in the parameter declaration becomes the form's initial value.
   A parameter with no default in its declaration has the input itself omitted from prompt.json
   (the ComfyUI server-side default is used).
6. Parameters with a declared default can be used in compile-time const contexts (`if` conditions, `for` iterators/ranges,
   constant arithmetic, f-strings, `.len`). Check/editor compile deterministically on the declared defaults, and each run
   substitutes the input values and recompiles, so structural changes are possible. A parameter without a default used in a
   const context is CCP0314.

See the concrete example in [examples/txt2img.chanpuru](../../examples/txt2img.chanpuru) (prompt / steps / cfg / seed become a form).

## Language overview

- There are two kinds of declarations: `pub graph` (entry points) and `fn` (helpers, inline-expanded at compile time).
  `pub` also means a public declaration reusable from other files (modules) (§11)
- Calls are node classes reached through the `n` namespace (`use comfy.nodes as n;`),
  and all arguments are keyword arguments (positional arguments exist only for built-in functions, to detect miswiring early)
- Statements end with `;` (`let` statements, expression statements, `use`). Only the trailing expression takes no `;`
- Types are socket nominal types (`IMAGE`, `MODEL`, ...), primitives
  (`int` / `float` / `str` / `bool` / `seed` / `color`), `DynamicEnum`,
  user-declared enum types, `list<T>`, and record types (annotation only).
  Numeric ranges for parameters are declared with `@ui(range = ...)` (issue #60)
- `for` / `if` are all expanded at compile time (up to 256 entries; range expressions such as `0..3` can also be used)
- Arithmetic between compile-time constants is folded (`512 * 2`, etc.).
  Input-dependent computation uses the basic math library (`use math`
  `math.add(width, 768)`, etc.; in reality a `ComfyMathExpression` node)
- Output representation combines an implicit root (collecting output-node calls) with a trailing-expression return

See the language specification [docs/en/reference/](reference/README.md) (grammar, types, and semantics) and the
[Tutorial](human/tutorial.md) for details. `docs/en/agent/design/` holds design-history documents.

## Advanced: command line (`comfyc`) and LSP

> The Web UI editor above is the recommended way to use ComfyChanpuru. This section is
> for advanced users — automation, scripting, and editor integration — and is not needed
> for normal use.

### Type-check only

```powershell
cargo run -p comfyc-cli -- check examples/classical_upscale.chanpuru --schema docs/fixtures/object_info.json
```

The exit code is `0` (success) / `1` (type or syntax error) / `2` (input/output or schema loading failure).

### Compile

```powershell
cargo run -p comfyc-cli -- compile examples/classical_upscale.chanpuru `
  --schema docs/fixtures/object_info.json `
  --workflow
```

Output:

| File | Contents |
|---|---|
| `*.prompt.json` | ComfyUI API format (the body sent to `POST /prompt`) |
| `*.workflow.json` | UI format that opens in the GUI (with `--workflow`) |
| (descriptor) | For the generation app: served by `GET /api/generate/recipes/<id>` (no file is written; issue #40) |

Example compile output ([examples/classical_upscale.prompt.json](../../examples/classical_upscale.prompt.json)):

```json
{
  "classical_upscale/LoadImage#0": {
    "class_type": "LoadImage",
    "inputs": {
      "image": "cfl_test.png"
    },
    "_meta": {
      "title": "LoadImage"
    }
  },
  "classical_upscale/ImageScaleBy#0": {
    "class_type": "ImageScaleBy",
    "inputs": {
      "image": [
        "classical_upscale/LoadImage#0",
        0
      ],
      "scale_by": 2.0,
      "upscale_method": "nearest-exact"
    },
    "_meta": {
      "title": "ImageScaleBy"
    }
  },
  "classical_upscale/SaveImage#0": {
    "class_type": "SaveImage",
    "inputs": {
      "filename_prefix": "comfyc_upscaled",
      "images": [
        "classical_upscale/ImageScaleBy#0",
        0
      ]
    },
    "_meta": {
      "title": "SaveImage"
    }
  }
}
```

Node ids are generated deterministically from a path-based scheme, `<graph name>/<Class>#<number>`.
Links are two-element arrays, `[<id>, <output slot number>]`.

Adding `--workflow` to the same compile also outputs
[examples/classical_upscale.workflow.json](../../examples/classical_upscale.workflow.json)
in UI format that opens in the GUI (a complete file including nodes, links, and `widgets_values`).

### Embed / extract the pre-compilation source

With `--workflow`, by default the full `.chanpuru` source being compiled and
metadata (file name, graph name, schema fingerprint, sha256 of the full text) are embedded
in a place that does not affect execution (they are not put into `prompt.json`).
In workflow output these are the frontend-only `Note` node (visible in the GUI) and
`extra.comfyc.source`.
Embedding comments in JSON cannot be used because ComfyUI loads JSON with a plain `JSON.parse`
([03-json-format.md §3.2/§3.3](agent/design/03-json-format.md)).
To omit the embedding, use `--no-embed-source`.

```powershell
# Restore .chanpuru from workflow.json (issue #40 removed recipe.json)
cargo run -p comfyc-cli -- extract examples/classical_upscale.workflow.json
```

The output destination is `--out`, or if that is absent, the file name from the embedded metadata (existing files are not overwritten without `--force`).
In a multi-file project, dependent modules are also written back in their original relative layout.

### Multiple files and shared libraries

Declarations can be split across files for reuse. Only declarations marked `pub` can be
called from other files and are imported as modules
(language specification [docs/en/reference/language.md](reference/language.md) §11).

```chanpuru
// examples/multi_file/image_ops.chanpuru (library)
use comfy.nodes as n;

pub fn scale_by(img: Image, factor: float) -> Image {
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = factor)
}
```

```chanpuru
// examples/multi_file/app.chanpuru (entry point)
use comfy.nodes as n;
use image_ops as ops;

pub graph app(factor: float = 2.0) -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = ops.scale_by(img = img.image, factor = factor);
    n.SaveImage(images = up, filename_prefix = "scaled");
    up
}
```

```powershell
cargo run -p comfyc-cli -- compile examples/multi_file/app.chanpuru `
  --schema docs/fixtures/object_info.json --workflow
```

- Module search order: the directory of the importing file -> the directory of the entry file ->
  `--lib-path` / `$COMFYC_LIB_PATH`. A missing module is CCP0204, and
  access to a declaration that is not `pub` is CCP0205
- To use a shared library in a different directory, add `--lib-path`
  (for example, [examples/multi_file/libpath_app.chanpuru](../../examples/multi_file/libpath_app.chanpuru)
  x [examples/shared_lib/](../../examples/shared_lib/))
- Transitive loading between libraries, and direct compilation of a `pub graph` inside a
  library (`--graph <name>`), are also supported
- The Web editor can read modules once a project directory is determined
  (the Editor's **Project** input, `--project-dir` / `$COMFYC_PROJECT_DIR` at startup,
  `config.json` in the user directory, or `POST /api/project`).
  When none of these is given, `projects/` under the user directory is used as the default project. The LSP auto-resolves from the location of the opened file.
  If a module is not found, CCP0204 guides you
  (`comfyc fmt` works per file)

### Run on a server

```powershell
cargo run -p comfyc-cli -- run examples/classical_upscale.chanpuru `
  --server http://127.0.0.1:8188 `
  --schema docs/fixtures/object_info.json
```

This performs compile -> send -> WebSocket progress display (falling back to
history polling when a connection cannot be made) -> downloading the output images, all in one go.
The completion-wait timeout defaults to 600 seconds and can be changed with `--timeout`.

### Format

```powershell
cargo run -p comfyc-cli -- fmt examples/classical_upscale.chanpuru
cargo run -p comfyc-cli -- fmt --check examples/classical_upscale.chanpuru  # Report differences only
```

### Emit a mapping table for pseudo-step execution

```powershell
cargo run -p comfyc-cli -- compile examples/classical_upscale.chanpuru `
  --schema docs/fixtures/object_info.json `
  --debug-map
```

`<stem>.debug-map.json` is generated, and at the same time the step list is displayed on standard output.
This mapping table lists, for each step in topological order (an approximation of execution order), the node id, class, source variable name
(binding), input origin (compile-time constant / linked step / param), and whether it is an output node. It can be used for debugging (pseudo-step execution) to trace
"which node receives what, in which order," step by step. Link inputs are displayed in the form `<entry><-#<source step>.<slot>`
(for example, `image<-#0.0` is output slot 0 of step 0).

```text
debug-map: graph classical_upscale (3 steps)
#0 img = LoadImage [classical_upscale/LoadImage#0]  image="cfl_test.png"
#1 up = ImageScaleBy [classical_upscale/ImageScaleBy#0]  image<-#0.0, scale_by=2.0, upscale_method="nearest-exact"
#2 - = SaveImage [classical_upscale/SaveImage#0] (output)  filename_prefix="comfyc_upscaled", images<-#1.0
```

A real example of the generated JSON is
[examples/classical_upscale.debug-map.json](../../examples/classical_upscale.debug-map.json)
(see the debug section of the [FAQ](human/faq.md)).

### LSP

The `comfyc-lsp` binary provides LSP over stdio.

```powershell
cargo run -p comfyc-lsp
```

Supported features: diagnostics publication (150ms debounce), completion (node names, argument names, enum values, variable names,
and members), hover, signature help, go to definition, document symbols, and formatting.
Member completion proposes candidates from the receiver's type and works in chains. For example,
typing `tint.` yields `to_str`,
and typing `ckpt.` (the result of CheckpointLoaderSimple) yields `model` / `clip` / `vae`;
after `to_str(fmt = "` you can choose a format name (`hex` / `0x` / `rgb` ...)
(see [docs/en/reference/language.md](reference/language.md) §6.3 for details).

## Repository structure

| Crate | Role |
|---|---|
| `comfyc-schema` | `/object_info` normalization (type model, fingerprint, bool-enum absorption, AUTOGROW/DYNAMICCOMBO) |
| `comfyc-syntax` | lexer / lossless CST (rowan) / AST lowering |
| `comfyc-typeck` | Type checking + constant evaluation (diagnostic codes CCP0xxx) |
| `comfyc-graph` | AST -> GraphIR lowering (CSE, unreachable pruning, autogrow expansion) |
| `comfyc-emit` | prompt.json / workflow.json / descriptor output |
| `comfyc-fmt` | Formatting with an AST printer |
| `comfyc-cli` | The `comfyc` binary |
| `comfyc-lsp` | LSP server |
| `comfyc-client` | ComfyUI API client (submit / history / WS progress) |
| `comfyc-web` | Web UI (ComfyChanpuru editor + execution `/`, recipe generation form `/generate`) |
| `comfyc-project` | Loading and composing multi-file projects (module resolution, `pub` visibility, shared libraries) |
| `comfyc-dirs` | Fixed user directories + access policy (`--restrict-fs`, experimental MXC layer) |
| `comfyc-wasm` | Compiler as a WebAssembly module for the GitHub Pages editor (`webapp/`) |
| `comfyc-licenses` | Third-party license collection for binary distribution (notices + SBOM) |
| `recipes/` | Recipe samples for generate (a directory tree bundling recipe groups by model and purpose, with descriptions and generation examples) |

## Development

```powershell
# All tests
cargo test --workspace
```

- Build output goes to Cargo's standard `target/` directory (nothing is pinned in `.cargo/config.toml`).
- Changes are committed in small units (schema / type checking / tests / documentation, etc.).

## Documentation

| File | Contents |
|---|---|
| [docs/en/human/user-guide.md](human/user-guide.md) | User guide (from setup through CLI / Web editor / Generate usage; with verification screenshots on a real ComfyUI) |
| [docs/en/human/tutorial.md](human/tutorial.md) | Tutorial (first `.chanpuru` graph, compile, run) |
| [docs/en/human/deployment.md](human/deployment.md) | Deployment: fixed directories, `--restrict-fs` / MXC access restriction, Docker/GHCR images, GitHub Pages WASM editor |
| [docs/en/agent/progress.md](agent/progress.md) | Current status, known limitations, and next steps in order |
| [docs/en/human/faq.md](human/faq.md) | Frequently asked questions (strings, multiple outputs, file loading, debug, etc.) |
| [docs/en/agent/design/00-overview.md](agent/design/00-overview.md) | Overview and roadmap summary |
| [docs/en/reference/](reference/README.md) | Language specification v2.0 (EBNF grammar, semantics; normative) |
| [docs/en/agent/design/01-language.md](agent/design/01-language.md) | Language design history (v1; the current specification is [docs/en/reference/](reference/README.md)) |
| [docs/en/agent/design/02-architecture.md](agent/design/02-architecture.md) | Architecture and crate structure |
| [docs/en/agent/design/03-json-format.md](agent/design/03-json-format.md) | JSON output specification |
| [docs/en/agent/design/04-diagnostics.md](agent/design/04-diagnostics.md) | Diagnostic code list |
| [docs/en/agent/design/07-roadmap.md](agent/design/07-roadmap.md) | Milestones |
| [docs/en/agent/research/](agent/research/) | Research notes on prior art and the actual APIs |
| [docs/en/human/licensing.md](human/licensing.md) | License organization, automatic dependency-license collection, and the release mechanism (distribution with provenance) |
| [CHANGELOG.md](../../CHANGELOG.md) | Release history and known limitations per version |
| [SECURITY.md](../../SECURITY.md) | Vulnerability reporting and deployment security guidance |

## Current status and limitations

The M0-M5 foundations are implemented, and execution verification on a real ComfyUI has also been performed.
Meanwhile, there are the following limitations (see [docs/en/agent/progress.md](agent/progress.md) for details).

- The object defaults of `socketless` widgets (CURVE, etc.) are omitted, and the server default is used; representing such values in the language itself is not supported yet
- The language has no file reading (read file). Reading is done on the ComfyUI node side (see the FAQ)
- The M2 completion condition (porting 20 executable workflows and execution equivalence) has not yet been met
- AUTOGROW/DYNAMICCOMBO handling is validated mainly against the GLSLShader template; runtime verification of DYNAMICCOMBO/DYNAMICGROUP examples on a real server is still outstanding
- LSP remaining work: salsa-based incremental parsing, code actions, and confirmation in a real editor; seed control (`control_after_generate`) support is incomplete
- The editor/generate API has no token authentication (the token protects only the external REST API `/api/ext/v1/*`). The web UI binds loopback by default and ships Host/Origin checks against browser-based attacks, but do not expose it to untrusted networks — put a trusted authenticated reverse proxy in front for any non-loopback deployment. Treat recipe widget plugins as code: they run as same-origin JavaScript

## License

MIT License (see [LICENSE](../../LICENSE)).

For the mechanism that automatically generates the full license texts of dependency crates bundled in binary distributions and an SBOM, and releases via GitHub Actions (with checksums + provenance),
see [docs/en/human/licensing.md](human/licensing.md).

# ComfyChanpuru Tutorial

ComfyChanpuru is a typed language for writing ComfyUI node graphs as text.
A program is a "graph builder" that is evaluated at compile time into
`prompt.json` (ComfyUI API format). What runs at image generation time is the generated
graph, not the language code itself.

For the full specification, see [Grammar](../reference/grammar.md) and [Language Specification](../reference/language.md).
This tutorial covers the basics by reading examples that actually run.

## 0. Preparation

```powershell
cargo build --workspace

# Fetch node schemas from the ComfyUI server (first time only)
cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188
```

If you have no server, you can use the fixtures bundled in the repository as-is
(`--schema docs/fixtures/object_info.json`).
Type checking is performed against the schema. Node names, input names, types, numeric ranges, and
enum candidates all come from the schema.

## 1. Your first graph

```chanpuru
use comfy.nodes as n;

// A graph using only classical image processing (no model needed, CPU execution).
pub graph classical_upscale() -> Image {
    let img = n.LoadImage(image = "cfl_test.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");
    up
}
```

Reading points:

- `use comfy.nodes as n;` binds the standard node namespace as `n` (the trailing `;` is required).
- `pub graph name(...) -> Image { ... }` is the entry point.
- `let img = ...;` is a binding. Statements end with `;`.
- All arguments to `n.LoadImage(...)` are named (`image = ...`). Positional arguments are prohibited except for builtin functions.
- `img.image` is record field access. `LoadImage` returns two outputs, `IMAGE` and `MASK`,
  and the field names are the output names lowercased.
- A call to an **output node** such as `n.SaveImage(...)` becomes the root of the graph.
- The trailing expression of the block (`up`, with no `;`) is the return value and is type-checked against `-> Image`.

Type-check only:

```powershell
cargo run -p comfyc-cli -- check examples/classical_upscale.chanpuru --schema docs/fixtures/object_info.json
```

Compile and make it runnable:

```powershell
cargo run -p comfyc-cli -- compile examples/classical_upscale.chanpuru `
  --schema docs/fixtures/object_info.json --workflow
cargo run -p comfyc-cli -- run examples/classical_upscale.chanpuru --server http://127.0.0.1:8188
```

## 2. Making parameters holes

Arguments to `graph` are "holes that can be replaced later". Arguments with default values
are exposed as `params` in the descriptor, and generation apps auto-generate forms from them
(each run substitutes the values and recompiles the `.chanpuru`).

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
    // ...
    let latent = n.KSampler(
        model = ckpt.model,
        positive = pos,
        negative = neg,
        latent_image = latent,
        seed = seed,
        steps = steps,
        cfg = cfg,
        sampler_name = "euler",
        scheduler = "normal",
        denoise = 1.0,
    );
    // ...
}
```

- The types that can be declared are primitives, `seed`, `color`, `DynamicEnum`, `list<T>`, and user-declared enum types.
  Socket types (`IMAGE`, etc.) cannot be declared (CCP0315). To start from an image, take a
  filename and load it with `LoadImage` (§8).
- Values of `seed` type are `random` / `fixed(42)` / `increment(0)`.
- Parameter references are runtime values, not constants. They therefore cannot be used as the iteration target of a
  `for` or as the condition of an `if` (§5).

The complete example is [examples/txt2img.chanpuru](../../../examples/txt2img.chanpuru).

## 3. Bindings and rebinding

Variables are bound with `let`. Blocks are lexical scopes; an inner `let` temporarily
shadows an outer name of the same name without updating the outer binding or leaking outside of it.
The right-hand side is evaluated before the new binding takes effect, so the
old value of the same name can be referenced.

```chanpuru
let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
// Rebinding in the same block (the standard pattern of passing the old latent to the KSampler input)
let latent = n.KSampler(model = ckpt.model, latent_image = latent, seed = seed, steps = 20, cfg = 8.0, sampler_name = "euler", scheduler = "normal", denoise = 1.0);
```

- Type annotations are optional: `let steps: int = 20;`. When an annotation is present, assignability is checked.
- An assignment statement `name = expr;` can only be written for bindings declared with `let mut`
  (`last = ...;` after `let mut last = img.image;`). Assigning to a normal `let` or
  to a parameter is CCP0107. Accumulation across iterations is written with this assignment (§5).
- A missing trailing `;` is CCP0108. `comfyc fmt` can format by filling in a missing `let` and `;`.
- Immutable values shared across multiple declarations in a file are declared with `const` (there are no mutable
  global variables): `const CKPT = "v1-5-pruned-emaonly.safetensors";`.
  The initializer expression must be a compile-time constant only. A local `let` or parameter with the same
  name takes precedence (specification §4).

## 4. Helper functions `fn`

```chanpuru
pub fn scale_by(img: Image, factor: float) -> Image {
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = factor)
}
```

`fn` is a reusable helper that is inlined at compile time.
The trailing expression becomes the return value. Recursive calls (direct or mutual) are CCP0208.

Arguments are passed by name: `scale_by(img = last, factor = factor)`.
Positional arguments in user function calls are also CCP0106.

## 5. Compile-time `for` / `if`

`for` and `if` are expanded at compile time. Only the expanded nodes appear in the graph.

```chanpuru
for factor in [1.5, 2.0] {
    let scaled = scale_by(img = img.image, factor = factor);
    n.SaveImage(images = scaled, filename_prefix = f"scaled_{factor}");
}
```
(In the example above each iteration is independent. To carry the previous iteration's result forward, use `let mut` below.)

- The iteration target must be a list determined at compile time (`0..3` and `0..=2` range expressions can also be used).
- The default expansion limit is 256 (`@limit(unroll = 128)` on a `for` statement lowers it.
  The limit is rounded to 256 max).
- The body of `for` is a per-iteration scope. Names bound in the body are visible neither in the next iteration nor
  after the loop. Accumulation that folds in the previous result is written by assigning to a `let mut` variable:

  ```chanpuru
  let mut last = img.image;
  for factor in [1.5, 2.0] {
      last = scale_by(img = last, factor = factor);
      n.SaveImage(images = last, filename_prefix = f"scaled_{factor}");
  }
  ```
- The condition of `if` must also be a compile-time constant only. Branches are also lexical scopes, and
  names bound in a branch are not visible outside the branch. To bring a value out depending on the condition,
  use an `if` expression (`else` is required; the trailing expression becomes the value):

  ```chanpuru
  let latent = if hires {
      n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 1.5)
  } else {
      latent
  };
  ```

- Exceptionally, the condition of a `bool` parameter with a default value (`if flag`, and compound expressions such as
  `if a && !b`) is permitted as a recipe toggle, generating a variant in which the graph itself switches ON/OFF
  ([Language Specification §5.2](../reference/language.md)).

## 6. Constant expressions and runtime computation

Arithmetic among compile-time constants can be written as-is and is folded.

```chanpuru
let base = 256;
let latent = n.EmptyLatentImage(
    width = base * 2 + 512 / 2,
    height = (512 + 256) * 2 - 512,
    batch_size = 1,
);
```

Numeric operations involving runtime values (parameters or node outputs) can also be written. In that case,
they are lowered to a `ComfyMathExpression` node.

```chanpuru
use math;

let wide = width * 2 + 768;          // also with operators
let wide2 = math.mul(width, 2);      // also as a library function (positional arguments allowed)
let wf = width.to_float();           // conversion method (int->float)
let iw = wf.to_int();                // float->int (trunc toward 0)
let text = prompt + ", detailed";    // runtime string concatenation (StringConcatenate)
let n = [256, 512, 1024].len;       // length of a constant list (3)
let seed_hex = 0x1F;                 // hex literals can also be written
```

Comparison, logic, and string concatenation are constants-only. Placing a runtime value in a constant context is CCP0314.

## 7. Strings

```chanpuru
let a = "line1\nline2";                       // normal string (escapes allowed, literal newlines not allowed)
let b = r#"contains "quotes" and \n literally"#;  // raw string (multi-line allowed)
let c = f"scaled_{factor}";                   // f-string (interpolation is constants only)
let d = "a cat" + ", sitting";                // concatenation of constants
```

The language has no file loading (nothing like include_str). Embed text as a literal or
pass it via a `str` parameter. Loading images and similar is done with nodes such as `LoadImage`.

## 8. Types and how to receive inputs

Example of `img2img`, which takes an image filename as a parameter:

```chanpuru
pub graph img2img(
    prompt: str,
    image: DynamicEnum = "example.png",
    denoise: float = 0.6,
    seed: seed = random,
) -> Image {
    let img = n.LoadImage(image = image);
    // ...
}
```

`LoadImage.image` is an enum (combo) input. Passing a normal `str` parameter is CCP0302.
Use the `DynamicEnum` type for enum connections whose candidates are determined at runtime.

Basic type rules:

- Socket types (`IMAGE`, `MODEL`, `CLIP` ...) are nominal types with no implicit conversion.
  Connections with mismatched types are detected at save time as CCP0302.
- A numeric parameter's accepted range is declared on its `@ui` hint: `@ui(slider, range = 64..=2048)`. (The old refined type spelling `int<64..=2048>` was abolished.)
- `Unchecked<T>` is an explicit escape hatch that discards value checks (range, enum).

## 9. UI hints and color

The control kind is determined solely by the declared type (there is no inference).
Only exceptions are overridden with `@ui(...)` hints. A hint is presentation information, not a type, and
the value is used with its declared type (there is no wrapper such as `.get()`).

```chanpuru
pub graph g(
    tint: color = "#ffffff",                              // color picker
    @ui(checkbox) add_noise: bool = true,                 // checkbox (explicit)
    @ui(slider, range = 0.0..=1.0) level: float = 0.5,     // slider (range required)
    @ui(file, media = "image") src: DynamicEnum = "photo.png",
    pal: list<color> = ["#ff0000", "#00ff00"],            // color swatches
) -> Image {
    let overlay = n.TextOverlay(
        color = tint.to_str(fmt = "0x"),
        outline = add_noise,
        // ... other inputs
    );
    // ...
}
```

- `color` is a primitive type. The value is written as a color string literal, and conversion to a string is
  only via `.to_str(fmt = ...)` (no implicit conversion). `fmt` is chosen per use site from `hex` / `0x` / `rgb` /
  `hsv`, etc.
- To output as an integer, use `.to_int(fmt = "rgb24" | "rgba32" | "argb32")`
  (the return value is `int`; it converts to 24-bit `0xRRGGBB` or 32-bit `0xRRGGBBAA`).
- The color field on the generation page is a picker with an Oklch plane + hue bar and gradient sliders for RGB / HSL / Oklch / CMYK
  plus numeric input, Alpha, and hex input.
  Values are held in hex, and conversion to the output format is performed exactly as specified on the graph side.
  Also, `bool` parameters can be shown as a switch with `@ui(toggle)`.
- Combinations of `@ui` with a mismatched type, a non-color default, or a media/extension mismatch are CCP0317.
- Multi-line text can be declared with `@ui(textarea)`, arranging choices as buttons with
  `@ui(radio)` (segmented display), and string collections with `@ui(tags)` (chip input).
- When rendering not among the fixed kinds is needed, a user-defined widget can be specified with `@ui(custom, plugin = "<id>", ...)`.
  The implementation is a JS plugin (`widgets/<id>.js`) loaded on the generate page, and the value remains in its declared type, so the prompt shape does not change.
  Only plugins that the user has placed in the plugin directory are executed; they are not embedded in the recipe.
  In an environment without the plugin, an input field in which the value can be edited directly remains.
  Design and API are in [10-custom-widgets.md](../agent/design/10-custom-widgets.md), and concrete examples are
  [examples/custom_widget.chanpuru](../../../examples/custom_widget.chanpuru) and
  [recipes/widgets/xy-curve.js](../../../recipes/widgets/xy-curve.js).

The complete example is [examples/recipe_widgets.chanpuru](../../../examples/recipe_widgets.chanpuru).

## 10. Formatting, LSP, and debugging

```powershell
cargo run -p comfyc-cli -- fmt examples/txt2img.chanpuru
cargo run -p comfyc-cli -- compile examples/txt2img.chanpuru --schema docs/fixtures/object_info.json --debug-map
```

- `comfyc fmt` formats deterministically (trailing `;`, argument wrapping, comment preservation).
- LSP (`comfyc-lsp`) provides diagnostics, completion, hover, signature help, and go-to-definition.
  After a `.`, candidates come from the receiver's type (`ckpt.` -> `model` / `clip` / `vae`,
  `tint.` -> `to_str`).
- `--debug-map` outputs the correspondence table between compiled nodes and source.

If an error occurs, check the code. The list is in
[Language Specification §9](../reference/language.md). Common ones:

| Code | Meaning |
|---|---|
| CCP0108 | Missing trailing `;` |
| CCP0107 | Binding without `let` |
| CCP0106 | Positional argument (except builtin functions) |
| CCP0302 | Type mismatch |
| CCP0306 | Enum value not among the candidates |
| CCP0307 | Numeric value out of range |
| CCP0314 | Runtime value placed in an expression that must be a constant |
| CCP0317 | `@ui` hint inconsistent with type or default |
| CCP0401 | `graph` with no output node |

## 11. Multiple files and shared libraries

Declarations can be split across files for reuse. Only declarations marked `pub` can be
called from other files (specification §11).

```chanpuru
// image_ops.chanpuru (library)
use comfy.nodes as n;

fn scale_nearest(img: Image, factor: float) -> Image {   // private (this file only)
    n.ImageScaleBy(image = img, upscale_method = "nearest-exact", scale_by = factor)
}

pub fn scale_by(img: Image, factor: float) -> Image {     // public API
    scale_nearest(img = img, factor = factor)
}
```

```chanpuru
// app.chanpuru (entry point)
use comfy.nodes as n;
use image_ops as ops;        // import the sibling file image_ops.chanpuru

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

- Calls are only in qualified form (`ops.scale_by(...)`, arguments named).
  Calling a non-`pub` declaration from another file is CCP0205; a missing module is CCP0204.
- Dependencies between libraries (transitive dependencies) can also be written with the same `use`.
  [examples/multi_file/](../../../examples/multi_file/)'s
  `app` -> `pipeline` -> `image_ops` is an example of that.
- A shared library placed in another directory is added to the search path with `--lib-path <dir>` (or the environment variable
  `$COMFYC_LIB_PATH`): see
  [examples/multi_file/libpath_app.chanpuru](../../../examples/multi_file/libpath_app.chanpuru) and
  [examples/shared_lib/](../../../examples/shared_lib/).
- A `pub graph` in a library can be called as a helper from the entry point, or
  that file can be compiled directly with `--graph <name>`.
- `--workflow` also bundles dependency modules, and
  `comfyc extract` can restore the whole file tree.
- Even in the Web editor, modules can be read once the project directory is decided
  (write the server-side directory path in the Editor's **Project** input, or pass
  `--project-dir <dir>` at startup). LSP resolves automatically from the location of the opened file.
  If neither is specified, CCP0204 guides you.

Next, reading the other examples in [examples/](../../../examples/) (`recipe_params`, `recipe_images`) will show you
how exposed parameters and image lists are handled. For the details of the language,
[Grammar](../reference/grammar.md) and [Language Specification](../reference/language.md) are normative.

# ComfyChanpuru FAQ — Expected Questions and Answers

> For the language specification, see [`reference/language.md`](../reference/language.md) (grammar: [`reference/grammar.md`](../reference/grammar.md));
> for current progress, see [`agent/progress.md`](../agent/progress.md).

## About strings (presumably the most-used type)

### Q. How do I write string literals?

Plain strings. Escapes are as follows:

```chanpuru
"a cat"                    // ordinary string
"line1\nline2"             // \n for a newline (actual line breaks cannot be put inside a string)
"a \"quoted\" word"        // escape double quotes
"C:\\path\\file.png"        // backslash is \\
"smiling \u{1F600}"        // Unicode characters use \u{...}
```

**Actual line breaks cannot be put inside** ordinary strings (CCP0103: unterminated string literal).
Write a newline as `\n`, or use a raw string.

### Q. Is there a raw string that can span multiple lines?

Yes. Rust-style raw strings.

```chanpuru
r"plain \n literal"          // no escapes (\n stays two characters)
r#"contains "quotes" here"#  // put # around it to include quotes
r##"also "# inside"##        // increase the count to include "#
```

- Actual line breaks can be included (ideal for embedding prompts or shader code)
- Backslashes are not escaped either. The string is taken verbatim
- The terminator is `"` followed by as many `#` as the opener.
  Increase the number of `#` as needed so that sequence does not appear in the body

```chanpuru
let text = r#"first line
second line with "quotes""#;
```

### Q. Is there string interpolation (f-string)?

There is an `f"..."` form.

```chanpuru
for scale in [1.5, 2.0] {
    n.SaveImage(images = image, filename_prefix = f"x{scale}");
}
```

However, only **compile-time constants** (literals, `for` variables, etc.) can be interpolated.
A `param` (a value replaced later by a recipe) cannot be embedded (CCP0314).
For a string you want to parameterize, do not build it with an f-string; make the argument itself
a `param` (e.g., `text = prompt`).

f-strings also cannot contain actual line breaks, like ordinary strings
(they cause CCP0103). If you need multiple lines plus interpolation, join constant strings with
`+` (e.g., `f"a{x}" + "\n" + "b"`).
Raw strings have no interpolation.

### Q. I want to concatenate strings

`+` between constants works.

```chanpuru
"a cat" + ", sitting"
```

Constants are folded at compile time. Runtime concatenation involving `param`s can also be written;
it lowers to a `StringConcatenate` node in that case
(CCP0503 if it is not in the schema).

```chanpuru
let text = prompt + " quality";   // runtime concatenation (StringConcatenate)
```

f-string interpolation remains constants-only (writing a `param` in an interpolation causes CCP0314).
Use `+` concatenation to build runtime strings.

### Q. Can I do arithmetic?

Between compile-time constants, `+` `-` `*` `/` `%` and unary `-` work as-is
(constants are folded during type checking, and widget range checks apply to the folded values).

```chanpuru
let base = 256;
let latent = n.EmptyLatentImage(
    width = base * 2 + 512 / 2,              // 768
    height = (512 + 256) * 2 - 512,          // 1024
    batch_size = 1,
);
let steps = 10 * 2;                           // 20
```

- `/` between `int`s is truncating division toward zero (`7 / 2 == 3`, `-7 / 2 == -3`),
  and `%` is a remainder with the sign of the divisor (`-7 % 2 == 1`, as in Python).
  If either side is `float`, the result is `float`.
- Operands may be literals, constants bound with `let`, `for` variables,
  default-value expressions, and return values of `fn`s called with constant arguments.
  Range endpoints may also be constant expressions; `0..2 * 2` is read as `0..(2 * 2)`
  (`..` binds more weakly than binary operators).
- Floating-point literals may use exponent notation (`1e-3`, `1.5e2`).
- Division by zero, overflow, and non-finite floating-point operations cause CCP0316.

**Runtime values** such as graph arguments (`param`s) and node outputs can also be operands
of numeric arithmetic. Operations involving runtime operands are automatically
lowered to a `ComfyMathExpression` node (`int`-to-`int` results can be connected directly to a widget as `int`s).

```chanpuru
let wide = width * 2 + 768;
```

However, runtime operations cannot be used where a compile-time constant is required (CCP0314):
`for` iteration counts (range endpoints), `if` conditions, f-string interpolation, and so on.
Comparisons, logical operations, and string concatenation also remain constants-only.

### Q. I want to switch a feature ON/OFF with a bool (make an `if` branch a generate toggle)

When a `bool` param with a default is written in an `if` condition, that param becomes a recipe toggle
that "switches the graph". Compilation deterministically produces one graph, for the declared default;
the other branch's graph is also bundled into the recipe as a variant. In the generated app it appears as a toggle switch,
and ON/OFF switches the graph itself rather than replacing a value (no recompilation needed).

```chanpuru
pub graph g(hires: bool = true) -> Image {
    let latent = n.EmptyLatentImage(width = 512, height = 512, batch_size = 1);
    let latent = if hires {
        n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 1.5)
    } else {
        latent
    };
    // ...
}
```

- A writable condition is only a param, combinations of `!` and `&&` / `||` / `==` / `!=`, and
  a `let` alias of the param itself (binding compound expressions and function calls are not allowed).
- Writing a bool param without a default in a condition causes CCP0314 (give it a default).
- At most 4 toggles (because all combinations are bundled into the recipe).
- Branches are lexically scoped: variables created in a branch do not leak outside the branch,
  and they do not update outer bindings. To bring out a condition-dependent value, write an `if` expression as above
  (`else` is required, and the branch's trailing expression becomes the value).

See [`reference/language.md`](../reference/language.md) §5.2 and
[`agent/design/03-json-format.md`](../agent/design/03-json-format.md) §4 for details.

For explicit arithmetic, the basic math library
(`use math;`) provides `add` / `sub` / `mul` / `div` / `mod`
(arguments `a` and `b`; as binary operations they can also be written with positional arguments) and unary `neg`,
`abs`, `min` / `max`, `clamp`, `sqrt`, `floor` / `ceil` / `round`, `pow`,
trigonometric and logarithm functions, and int-only `gcd` / `lcm` (constants-only).
Calls with only constant operands are folded.
For runtime string operations, `use string;` provides `trim` / `replace` / `contains` /
`format` / `join`, etc. (see the specification §5.3 for details).

```chanpuru
use comfy.nodes as n;
use math;

pub graph g(width: int = 512) -> Image {
    let wide = math.mul(width, 2);
    let latent = n.EmptyLatentImage(width = wide, height = 512, batch_size = 1);
    // ...
}
```

You can also write the raw
`n.ComfyMathExpression(expression = "a * 2", values = [width])` directly (going through the library is currently recommended).
The `int` result of `div` is truncating division, and `%` is a remainder with the sign of the divisor,
and their meanings agree between constant folding and the runtime node.
For the rationale on the math library's ComfyUI dependency, see
[`agent/design/06-stdlib.md`](../agent/design/06-stdlib.md) §6.

### Q. Can I load files? (something like read file / include_str)

There is no built-in file loading in the language.
`.chanpuru` semantics are closed at compile time and have no filesystem side effects
(for reproducibility and sandboxing).

Instead, loading is done on the ComfyUI node side.

| What you want to load | Node to use |
|---|---|
| Image | `LoadImage` (specify by name a file in ComfyUI's `input` folder) |
| Mask | `LoadImageMask` |
| Audio | `LoadAudio` |
| Video | `LoadVideo` |
| latent | `LoadLatent` |

There is no core node dedicated to loading text files.
Pass text such as prompts in one of these ways:

1. Embed it in the `.chanpuru` as a literal / raw string
   (if generated by an LLM or a script, embedding the file contents as-is is the practical solution.
   There is currently no dedicated CLI helper for embedding)
2. Declare it as a `str` graph argument (param) and pass it via the generated app / recipe

## How do I express nodes with multiple outputs?

### Q. How do I bind multiple outputs?

A node with **one** output can be bound directly to a variable.

```chanpuru
let up = n.ImageScaleBy(image = img.image, ...);   // receives IMAGE directly
```

A node with **multiple** outputs returns a record.
Get each output by field access. Field names are
the schema's `output_name`, lowercased.

```chanpuru
let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
// CheckpointLoaderSimple outputs: MODEL, CLIP, VAE -> fields are model / clip / vae
let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
let image = n.VAEDecode(samples = latent, vae = ckpt.vae);
```

`LoadImage` (outputs IMAGE, MASK) works the same: `img.image` / `img.mask`.

Points:

- **There is no destructuring.**
  Syntax such as `let (model, clip, vae) = ckpt` is not allowed.
  Refer to each needed field as `ckpt.model`, etc., as required.
  The node itself is generated only once (field references become links to the same node).
- **Index access is only for constant positions in a list / tuple.** `widths[1]` and
  a tuple's `t[0]` can be written with a compile-time constant index (indexing with a runtime value
  causes CCP0314). For record outputs use field names
  (`ckpt.model`) rather than `ckpt[0]`, but positional access `ckpt.0` can also be used
  as an alias for fields in declaration order.
- Field names are normally the schema's `output_name`, lowercased, but
  references are case-insensitive (`ckpt.Model` also resolves).
- A node with **0** outputs (`SaveImage`, etc.) has no value (Unit).
  Do not bind it to a variable; call it as an expression statement.

```chanpuru
n.SaveImage(images = image, filename_prefix = "out");
```

### Q. Does argument order matter?

Argument order is meaningless. Node calls and user functions are all written with keyword arguments
(positional arguments are prohibited and cause CCP0106, to prevent misconnections.
Built-in functions only may use positional arguments: math library functions
(`math.add(width, 768)`, etc.) and built-in `fixed(42)` / `increment(0)`).

```chanpuru
// both mean the same
n.KSampler(model = m, seed = 42, steps = 20);
n.KSampler(seed = 42, model = m, steps = 20);
```

### Q. I don't know what can be written after `.`. Does completion give hints?

Yes. In the Web editor / LSP, typing `.` after a variable or call (or
Ctrl+Space) offers members appropriate to the receiver's type as candidates.
Selecting a method continues with `(`.

- `ckpt.` (result of `CheckpointLoaderSimple`) -> `model` / `clip` / `vae`
  (output fields; the same after a node call, `n.CheckpointLoaderSimple(...).`)
- `tint.` (`color` type parameter) -> `to_str` / `to_int`
- A record-type parameter / `fn` return value -> its field names

After `.to_str(`, the argument name `fmt` is offered; after `.to_str(fmt = "`, format names
(`hex` / `hex_alpha` / `0x` / `0x_alpha` / `rgb` / `rgba` / `hsv` / `hsva`) are
offered. After `.to_int(`, integer formats (`rgb24` / `rgba32` / `argb32`) are offered.
Hovering over `.to_str` / `.to_int` / `fmt` / format values also shows explanations, and
in the LSP, signature help is displayed after `(` (see the specification,
[`reference/language.md`](../reference/language.md) §6.3).

Note that values of single-output nodes (socket values themselves, such as `IMAGE`) and primitives such as `int`
have no members, so no candidates are offered, and writing one causes CCP0313.

## About graph / fn / outputs

### Q. What is the difference between `graph` and `fn`?

- A `pub graph` is an entry point. It can declare graph arguments (params), and
  calls to output nodes become the roots of the graph.
- An `fn` is a reusable helper, inlined at compile time.
  It does not appear in the graph. Its trailing expression is the return value.

### Q. How do the trailing expression (return) and output nodes relate?

```chanpuru
pub graph classical_upscale() -> Image {
    let up = n.ImageScaleBy(...);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");  // <- root of the graph
    up                                                           // <- return value (when a declared type is present)
}
```

- Calls to output nodes (`SaveImage`, etc., those marked `output_node` in the schema)
  automatically become roots of the graph.
- The expression at the end of a block is the return value. If the declaration has a return type such as `-> Image`,
  it is type-checked (CCP0310).
- **A `graph` with no output node at all is a compile error (CCP0401).**
  A trailing expression alone is not enough. This corresponds to ComfyUI also
  rejecting "a prompt with no outputs".

### Q. What can be declared as an argument (param)?

A `graph` argument is a "hole" that the app side can replace.

```chanpuru
pub graph txt2img(
    prompt: str,
    negative: str = "",
    @ui(slider, range = 64..=2048) width: int = 512,
    seed: seed = random,
) -> Image { ... }
```

- Primitives, enumerations, the `seed` type, etc. can be declared.
  Socket types, records, and tuples cannot be declared (CCP0315).
  To bring a socket value such as an image in at the entry point,
  make it an `fn` argument or load it with a node such as `LoadImage`.
- Arguments with defaults are exposed as params in the descriptor, and
  the generated app auto-generates a form. Each run substitutes the values and recompiles
  the `.chanpuru` (issue #40; recipe.json was retired).
- For the `seed` type you can specify `random` / `fixed(42)` / `increment(0)`.
  A `random` seed is left unset in `prompt.json` at compile time; Generate mode and
  Editor Run fill in a concrete value immediately before execution. To fix the value
  (so every run is reproducible), declare `fixed(42)` or pass a literal `42` to the
  node; in Generate mode you can also uncheck **randomize** and type a number.
- For a list of declarable types and their `/generate` form support, see the table in README,
  "Conditions for becoming an input form on the generate page".

### Q. Can I receive an image as a graph argument?

An argument cannot stay `IMAGE`-typed (CCP0315). Instead, receive the file name as a
string and read it with `LoadImage`. Because `LoadImage.image` is a COMBO type,
passing an ordinary `str` argument causes CCP0302. **Declare it as `DynamicEnum`**
([examples/img2img.chanpuru)](../../../examples/img2img.chanpuru) is a concrete example):

```chanpuru
pub graph img2img(image: DynamicEnum = "example.png", ...) -> Image {
    let img = n.LoadImage(image = image);
    ...
}
```

In a recipe it becomes an enum parameter, selectable from a dropdown in `/generate`.
Choices are re-fetched from the ComfyUI server's input folder when displayed, so
images added to the server after compilation can also be selected. To type a file path directly in a text field,
use a form where a widget passes a `str` argument to a STRING-typed node.

### Q. Can I split declarations across files and reuse them? (shared libraries)

Yes. `pub fn` / `pub graph` are public declarations reusable from other files
(specification §11; see [examples/multi_file/](../../../examples/multi_file/) for a concrete example).

```chanpuru
// image_ops.chanpuru
pub fn scale_by(img: Image, factor: float) -> Image { ... }

// app.chanpuru
use image_ops as ops;
let up = ops.scale_by(img = img, factor = 2.0);
```

- Imports are written with `use` paths. Sibling files are found by default;
  shared libraries in other directories are added to the search path with `--lib-path <dir>`
  (or `$COMFYC_LIB_PATH`)
  ([examples/shared_lib/](../../../examples/shared_lib/) is an example of a distributable library).
- A declaration without `pub` can only be called from its own file (CCP0205).
  If a module is not found, it is CCP0204.
- In the Web editor, files can be read once a project directory is set (the Editor's
  **Project** input, `--project-dir` / `$COMFYC_PROJECT_DIR` at startup, or
  `POST /api/project`). The LSP resolves from the opened file's real path.
  If neither is specified, CCP0204 guides you. The CLI's
  `comfyc check|compile|run --lib-path ...` still works as before.
  `comfyc fmt` is per-file.

### Q. How do I distribute a library?

Hand over the `.chanpuru` files as-is and have the user specify `--lib-path`, or
copy them into the project and import them as relative modules
(there is no build artifact). If there are dependency libraries, they are loaded transitively, so
distribute the dependencies together with it (or have them added to the search path).
There is no syntax for re-exporting another library's `pub fn` as your own public API;
write a wrapper `pub fn` ([examples/multi_file/pipeline.chanpuru](../../../examples/multi_file/pipeline.chanpuru)).

## Dynamic inputs (AUTOGROW / DYNAMICCOMBO / socketless)

### Q. How do I write `images` / `floats` for `GLSLShader`?

These are dynamic inputs of `COMFY_AUTOGROW_V3` type; in the language, write them as `list<element type>`.

```chanpuru
let image = n.GLSLShader(
    fragment_shader = r#"..."#,
    size_mode = "from_input",
    images = [img.image],
    floats = [strength],
);
```

Lowering converts them to expanded names such as `images.image0`, `floats.u_float0`.
An autogrow with `min` 0 (`floats`, etc.) can be omitted.

### Q. Can I write width/height for `size_mode = "custom"`?

Yes. Write them with dotted argument names (the output keys sent to the server use the same dotted names).

```chanpuru
let out = n.GLSLShader(
    size_mode = "custom",
    size_mode.width = 640,
    size_mode.height = 480,
    images = [img.image],
);
```

A sub-input with a default may be omitted; it is filled in with its default at emit time.
If a required sub-input without a default (a socket, etc.) is missing, it causes CCP0508, but
to intentionally compile with it missing, put `@allow(CCP0508)` above the statement
(you take responsibility for the possibility that the server may reject it).

### Q. How do I write row lists such as `loras` in `LoadLoraModel`?

`COMFY_DYNAMICGROUP_V3` inputs can be written with row-indexed dotted names
(the server-side key format is the same).

```chanpuru
let m = n.LoadLoraModel(
    model = ckpt.model,
    loras.0.lora_name = "style.safetensors",
    loras.0.strength = 0.8,
    loras.1.lora_name = "detail.safetensors",
);
```

A field with a default, such as `strength`, can be omitted and is filled in at emit time.
If a required field without a default is missing, or the row count is out of range, it causes CCP0511.

### Q. What about object inputs such as the curve of `CurveEditor`?

`socketless` widgets (CURVE / COLOR, etc.) are inputs dedicated to the JS editor,
and the language has no object literals.
Defaults that cannot be expressed are omitted, and the server-side default is used.
Ones expressible as strings, such as `ColorToRGBInt.color`, can be written normally
(`color = "#45edf5"`).
Putting a curve editor itself in a generate form is possible with a user-defined widget that edits
values of the declared type (e.g., a flat point list of `list<float>`)
(next item). However, that does not make it possible to express
object values of `socketless` inputs themselves in the language.

### Q. Can I make an input field in a generate form a custom UI?

Attaching `@ui(custom, plugin = "<id>", ...)` to a parameter delegates editing of that value
to a JS plugin (`ComfycWidgets.register(id, mount)`).
The plugin lives at `widgets/<id>.js` under comfyc-web's recipe-dir
(directly under the root or directly under the Recipe location), and values keep their declared type, so
the shapes of prompt.json / workflow.json do not change. If no plugin is found,
it falls back to an input field where the value can be edited directly.
Plugins execute only what the user intentionally installed into the plugin directory;
they are never embedded in a recipe artifact (so opening a shared recipe cannot execute JS).
The color picker is also a bundled plugin.
There are also built-in new kinds `@ui(textarea)` / `@ui(radio)` / `@ui(tags)`.
For the design and plugin API, see [10-custom-widgets.md](../agent/design/10-custom-widgets.md);
for real examples, see [examples/custom_widget.chanpuru](../../../examples/custom_widget.chanpuru) and
[recipes/widgets/xy-curve.js](../../../recipes/widgets/xy-curve.js).

## About debugging

### Q. I want to trace post-compilation nodes in step order

`compile --debug-map` outputs a correspondence table.

```powershell
cargo run -p comfyc-cli -- compile my.chanpuru --schema docs/fixtures/object_info.json --debug-map
```

Each step in `<stem>.debug-map.json` lists the execution order (topological order),
node id, class, source variable name (binding), the provenance of each input
(constant / source step of the link / param), and whether it is an output node.
Following `from_step` back from an output node's step lets you trace it as pseudo step-by-step execution.
The same correspondence table is also shown as text on standard output (see README for an example).

The JSON shape is as follows (`format` is `"comfyc-debug-map/1"`).

| Top level | Contents |
|---|---|
| `graph` / `schema_fingerprint` | graph name / fingerprint of the schema used |
| `outputs` | List of output node ids |
| `steps[].step` / `id` / `class` | Step number (0-based sequence) / node id / class name |
| `steps[].binding` | Source variable name (`null` for expression statements) |
| `steps[].output_node` | Whether it is an output node |
| `steps[].inputs.<name>` | Provenance of each input. Has a `kind` from the table below |

| `inputs.<name>.kind` | Meaning |
|---|---|
| `const` | Constant (`value`; long strings and long lists are shown truncated) |
| `link` | Link to another step (`from` / `from_step` / `slot`) |
| `param` | Graph argument (`index` / `name` / `default`) |
| `defaulted` | Input omitted and left to the server-side default |

Real example: [examples/classical_upscale.debug-map.json](../../../examples/classical_upscale.debug-map.json)

Note: binding correspondence is best-effort, based on class appearance order.
Nodes merged by CSE are attributed to the representative node.

### Q. Is there decompilation (reverse conversion)?

No. It is specialized for one direction (`.chanpuru` -> JSON).
To turn an existing workflow into `.chanpuru`, the intended route is to write the `.chanpuru` with an LLM or similar,
based on the JSON and schema.
The correspondence table from `--debug-map` serves as an alternative.

## About schemas and the environment

### Q. `CCP0306: has no variant` appears for a model name

This happens when the model file was not on the server when the schema was fetched
(candidate list empty, or the file is not included).
Put the file in the server's models folder and run `comfyc nodes sync` again, or
specify an existing file name. If the candidate list itself is empty,
validation is skipped as a dynamic candidate.

### Q. Where is the schema read from?

In this order:

1. `--schema <path>`
2. Environment variable `$COMFYC_OBJECT_INFO`
3. `./comfyui.object_info.json`

### Q. Can I use custom node classes?

Yes. Any class appearing in `/object_info` can be used the same way as `n.<ClassName>(...)`
(the namespace is the `n` from `use comfy.nodes as n;`).

### Q. What are the exit codes and main diagnostic codes?

Exit codes: `0` success / `1` syntax or type error / `2` I/O or schema failure.

| Code | Meaning |
|---|---|
| CCP0103 | Unterminated string literal (use a raw string if it contains a newline) |
| CCP0106 | Positional argument (except for built-in functions) |
| CCP0107 | Variable binding without `let` |
| CCP0108 | Missing `;` at end of statement |
| CCP0202 | Undefined node class |
| CCP0203 | Undefined namespace / unknown built-in `comfy.*` namespace |
| CCP0209 | Unknown attribute |
| CCP0302 | Type mismatch (incompatible socket types, etc.) |
| CCP0303 | Required input missing |
| CCP0304 | Nonexistent input name |
| CCP0306 | Value not among the enumeration candidates |
| CCP0307 | Numeric value out of range |
| CCP0314 | Expression must be a compile-time constant (f-string interpolation, operators, etc.) |
| CCP0315 | A socket type, etc. was specified for a graph argument |
| CCP0316 | Constant operation failed (division by zero, integer overflow, non-finite floating point) |
| CCP0317 | Mismatch between `@ui` hint and type/default, conflicting color formats |
| CCP0318 | Unknown type constructor |
| CCP0401 | Graph with no output node (or no graph declaration) |
| CCP0403 | Unused binding (warning; names starting with `_` are suppressed) |

Diagnostics may include "did you mean" candidates for typos in names, classes, input names, and enum values
(e.g., ``undefined node class `LoadImages`; did you mean `LoadImage`?``).
For enum values (CCP0306), a list is also shown when there are few candidates.

To read them mechanically from CI or an agent, use `comfyc check --format json`.
Diagnostics are written to standard output as JSON (a list of `file` / `code` / `severity` / `message` /
`span` plus totals for `errors` / `warnings`)
(I/O errors remain text on stderr as before, and exit codes are unchanged).

## Other

### Q. Can I write comments?

`//` line comments can be used.

```chanpuru
// this is a comment
let img = n.LoadImage(image = "cfl_test.png");  // end-of-line comments also work
```

Comments are preserved by `comfyc fmt` (and the Web editor's Format).
Standalone-line comments remain before the next statement; end-of-line comments remain at the end of the line.

### Q. Is `let` required for variable bindings? Can I add type annotations?

Yes, `let` is required. All bindings are written as `let x = ...`
(rebinding is also written with `let`. A bare `x = ...` causes CCP0107, but
`comfyc fmt` can insert `let` when formatting). Rebinding the same name replaces the existing binding.

Type annotations can also be written in the `let` form (e.g., `let steps: int = 20;`). With an annotation, assignability to the right-hand side
is checked (CCP0301), and the binding's type is the annotation's type. Without an annotation it is
inferred from the right-hand side. `graph` / `fn` parameters always write a type; the return type (`-> T`) is optional.

### Q. Can I reassign to the same variable name?

Yes. Rebinding is also written with `let` (e.g., `let latent = n.KSampler(..., latent_image = latent, ...);`
references the old `latent` on the right-hand side before replacing it).
A bare `latent = ...` causes CCP0107.

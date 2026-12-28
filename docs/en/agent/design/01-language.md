# 01. Language design (ComfyChanpuru)

> **The normative specification for v2.0 and later is [`reference/README.md`](../../reference/README.md). This document is v1 design rationale/history material and
> differs from the current specification in the following respects: statement termination (`;` now required), abolition of the `widget.*` types
> (migration to `@ui(...)` hints + the primitive `color` type), unification of attribute forms, truth-value literals,
> the `Raw[T]` alias, the spelling `DynamicEnum<...>`, the meaning of the exclusive upper bound of refined types,
> and assignment from flat values to refined types. In case of conflict, `docs/en/reference/` takes precedence.**
>
> Status: draft (syntax, names, and major styles decided — 2026-12-09 user decision, §6)
> Premise: a typed, statically verifiable language that outputs ComfyUI API-format prompt JSON.

---

## 0. Positioning

A ComfyUI node graph is essentially a **typed dataflow DAG**.
The language is therefore designed as a "dataflow program".

| Concept | ComfyUI (GUI) | This language |
|---|---|---|
| Node | Box on the canvas | Function call |
| Socket | Port | Typed value |
| Link | Connect by dragging | Variable binding (let) |
| Widget | Input field | Literal / constant |
| Subgraph | (experimental on the GUI side) | Inline expansion of function calls |
| Group / organization | Group | Module / function |
| Bypass / Mute | Right-click | Compile-time decorator |
| Output node | Output node | Collect output-node calls as roots |

**The most important design decision: the language is staged, and a program is a "pure builder that constructs a graph".**
What runs at runtime (= generation time) is not language code, but the generated JSON graph.
Therefore:

- `if` / `for` / variables / string interpolation / functions are **all evaluated at compile time**.
- Values you want to change at runtime are declared as **`param` (a typed hole)** and plugged into the graph.
- This preserves the property that "types are completely known statically" (which pairs well with the LSP).

This is the decisive difference from ComfyScript (a Python runtime library).
ComfyScript executes dynamic Python, so it cannot do type checking. This language
separates "graph construction" from "graph execution", giving the construction side a complete static type system.

---

## 1. Goals / Non-goals

### Goals (v0)

1. Compile `.chanpuru` text → ComfyUI API-format prompt JSON.
2. Detect type errors, argument errors, enum-value errors, and numeric range violations **on save (LSP)**.
3. (Abolished) Reverse translation of `workflow.json` → `.chanpuru` was initially included as a goal,
   but was removed by the decision to specialize in one-way compilation. Migration assumes an LLM or similar writes `.chanpuru`.
4. Embeddable in a generation app: the compile artifacts are a "graph" + a "typed parameter schema".
5. Output node ids are **deterministic** (same source → same JSON). This preserves the cache reuse rate.

### Non-goals (v0)

- All of Python's features (classes, exceptions, I/O). Not needed for graph construction.
- Runtime loops / recursion. The graph is a DAG, so recursion is statically forbidden.
- Full reproduction of custom nodes' `VALIDATE_INPUTS` (Python predicates). → Limit to a warning.
- Full reproduction of the GUI (node positions, colors, personal settings).

---

## 2. Execution model (staging)

```
Source (.chanpuru)
   │  parse
   ▼
AST ──(build-time eval)──► Graph IR (node sequence + edges + parameter holes)
   │                                  │
   │                                  ├─► prompt.json        (API / for execution)
   │                                  ├─► workflow.json      (UI format / for visual inspection)
   │                                  └─► descriptor         (for apps: params + outputs + meta, no graph)
   ▼
Type checking (static) — simultaneously with eval, or on HIR before eval
```

- Evaluation order is automatically determined by **dataflow dependencies** (topological sort). It does not depend on the written order.
- There are only two kinds of values:
  - **Constant (Const)**: a value determined at compile time (int / float / str / bool / tuple / record / list).
  - **Handle**: points to a node output. Its type is the socket type.
- The same constant passed to a widget input becomes an **inline value**, and passed to a socket input
  becomes a link by **automatically inserting a PrimitiveNode** (same behavior as the GUI).
- A node output is generated only once (shared via a let binding = fan-out).

---

## 3. Type system

### 3.1 Kinds of types

| Kind | Example | Origin |
|---|---|---|
| Socket type | `MODEL` `CLIP` `VAE` `CONDITIONING` `LATENT` `IMAGE` `MASK` … | `output` / input types of `/object_info` |
| Primitive | `int` `float` `str` `bool` | Widget inputs |
| Enum type (combo) | `"euler" \| "dpmpp_2m" \| …` | Choices in `[[...]]` format |
| Refined type | `int<1..=10000>` `float<0.0..=100.0>` `str<len>=1>` | `min` / `max` / `step` |
| Tuple | `(MODEL, CLIP, VAE)` | Multi-output nodes |
| Record | `{model: MODEL, clip: CLIP, vae: VAE}` | Named multiple outputs (`output_name`) |
| List | `list<IMAGE>` | `output_is_list` / `INPUT_IS_LIST` |
| Wildcard | `any` | `"*"` type |

Enum types are **automatically generated as named types** (e.g. `SamplerName`, `Scheduler`, `CkptName`).
This makes completion and typo correction (did-you-mean) work. This is the biggest advantage over the GUI.

Note (implementation): a node's multiple outputs always come back as a **record**
(the fields are `output_name` lowercased. There is no destructuring assignment or subscript `[0]`).
A tuple type only arises when explicitly given in a type annotation; a node call never returns a tuple.
See §5.8 for the string literal specification.

#### Container types in detail

- **`list<T>`**:
  - Created with a literal `[a, b]`. A list of constants only becomes a compile-time constant and
    can be used for iteration such as `for x in [1.5, 2.0] { ... }`.
  - A list containing node handles can be passed to AUTOGROW inputs (variable-length inputs) and
    used as a graph return value (`list<Image>`, etc.).
  - Element access is by constant index `xs[1]` (out of range is an error).
    An index determined at runtime cannot be used (because of compile-time expansion).
  - A `list<T>` parameter of a `pub graph` becomes a list input in Generate mode
    (an input field per element). The element type can also be a color, as in `list<color>`.
  - **When the return value is `list<Image>` / `list<Audio>`, a `PreviewImage` / `PreviewAudio` is automatically
    synthesized per element as a sink, and the result is treated as the output of multiple images**
    (no explicit output-node call is needed).
    `list<Video>` / `list<Text>` and the like are not auto-sinked, and still need explicit sinks
    such as `SaveVideo` / `SaveText` as before (CCP0401).
  - Nested-list (`list<list<Image>>`) return values are not eligible for auto-sinking.
  - Note that a single `IMAGE` value itself is a batch (tensor) in ComfyUI, and
    batch-size-many images can be contained in one output. `list<Image>` explicitly denotes
    "output per element"; if an element is a batch, the file count is
    element count × batch size. Conversion between list and batch is done by nodes:
    list → batch by passing a list literal to `BatchImagesNode`'s autogrow input and folding it
    (the old `ImageBatch` is deprecated), and batch → list by calling `ImageFromBatch`
    once per index (e.g. `examples/batch_list.chanpuru`).
- **Tuple `(A, B)`**: only arises when explicitly given in a type annotation. A node call
  never returns a tuple; multiple outputs are received as a record. A tuple literal `(a, b)` as a value
  can also be written, with positional access `.0` / `.1` (Rust-style) and
  subscript access `pair[0]`. When the return value is a tuple, it is also auto-sinked per element
  (treated the same as `list`).
- **Record**: the return value of multi-output nodes (e.g. `ckpt.model` / `ckpt.clip` /
  `ckpt.vae`; field names are `output_name` lowercased, case-insensitive).
  A record literal `{model: ..., clip: ...}` can also be written and used as an `fn` return value.
  There is no subscript access. When a `pub graph` return value is a record, `IMAGE` /
  `AUDIO` fields are auto-sinked per field, and fields of types that are not sinked
  (e.g. `LATENT`) do not appear in the output (internal wiring only).

### 3.2 Assignability (subtyping) policy

- Socket types are **nominal**. `IMAGE` and `MASK` are distinct. No implicit conversion.
  - Loose connections the GUI allows (e.g. `IMAGE`→`MASK`) require an **explicit conversion node**.
    Provide a helper such as `n.ImageToMask(image)` in the standard library.
- `any` (`*`) is assignable in both directions, but **emits a warning** (suppress with `#allow(any)`).
- Constant promotion: an `int` literal can be passed to a `float` input (same as Python). The reverse is not allowed.
- An enum type is a set of literal strings. Enum → `str` is allowed, `str` → enum is not (runtime validation is required).
- Range types are judged by inclusion: `int<1..=100>` is assignable to `int<1..=10000>`.
  **Constants are judged by the value itself**, and an out-of-range value is a compile error.

### 3.2.1 Canonical vocabulary registry

ComfyScript "reuses any enum whose value set matches", and further
loosens every combo argument to `Enum | str`. With that,
"node A's sampler and node B's sampler happen to be the same, so they are the same type", and
`| str` erases the only check (→ `docs/en/agent/research/priorart-comfyscript.md` §7).

This language explicitly holds a **canonical vocabulary registry**:

```rust
// Vocabulary = name + value set. Schema combos are "bundled" here
vocab SamplerName  { euler, euler_ancestral, heun, dpm_2, ... }
vocab SchedulerName { normal, karras, exponential, sgm_uniform, ... }
vocab CkptName      { ... }   // dynamic (file list) — @dynamic
```

- At schema sync time, combo inputs whose value set matches a known vocabulary are automatically bundled.
- A combo that does not match is generated per-input as an **anonymous enum type**
  (`enum#KSampler.sampler_name` for `KSampler.sampler_name`).
- **No implicit loosening such as `| str`.** Use the `DynamicEnum` type for graph arguments connecting to
  enum widgets, and explicitly use `Unchecked[T]` for a generic value-check bypass:
  ```rust
  pub graph g(image: DynamicEnum = "photo.png", sampler: DynamicEnum = "euler") -> Image { ... }
  let steps: Unchecked<int> = 0   // intentionally pass a numeric value outside the schema range
  ```
  This does not suppress CCP0306 and the like; it makes the value a **different type** so that
  "the check was abandoned / candidates are resolved at runtime" remains in the code.
  The old name `Raw[T]` is also accepted as an alias for the time being.

### 3.2.2 Absorbing bool-enum

Combos such as `[False, True]` and `{enable/disable, on/off, true/false, yes/no}` are
ubiquitous. Making these `Literal` would be inconvenient, so
at schema normalization time, **collapse them to `bool` while keeping the reverse mapping**:

```
Widget { ty: bool, bool_map: Some(BoolMap { on: "enable", off: "disable" }) }
```

- In source code, write `True` / `False`.
- On emit, convert to `"enable"` via `bool_map`.
- (Reverse conversion was abolished, so there is no decompile-side handling.)

### 3.3 Type inference

- All bindings are written in the form `let x = e` (rebinding is also written with `let`).
  A bare `x = e` is error CCP0107. Rebinding the same name replaces the existing binding.
- The type annotation of a `let` is optional. It is inferred from the right-hand side. With an annotation, assignability is checked, and
  the binding's type becomes the annotation's type.
- Generics are not introduced in v0 (nodes have concrete types only). Helper functions
  are fine with monomorphization. Something like `fn first<T>(xs: list<T>) -> T` is for the future.

---

## 4. Syntax (candidates and the adoption decision)

Comparing three proposals, **Proposal A (Rust-style + keyword arguments) is formally adopted**
(2026-12-09 decision — §6). Proposal B is passed over because of the complexity of indent parsing, and Proposal C because of
reduced readability for many-input nodes. Proposal C's pipeline can be reconsidered later as sugar.

### Proposal A: Rust-style + keyword arguments (adopted)

While using Rust's type annotations, blocks, and `fn`, only the keyword arguments essential to describing a graph
are made Python-style `name=value`.

```rust
use comfy.nodes as n

/// 2-pass txt2img
pub graph txt2img(
    prompt: str,
    negative: str = "",
    width: int<64..=2048> = 512,
    height: int<64..=2048> = 512,
    seed: seed = random,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors")

    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip)
    let neg = n.CLIPTextEncode(text = negative, clip = ckpt.clip)

    let latent = n.EmptyLatentImage(width = width, height = height, batch_size = 1)
    let latent = n.KSampler(
        model = ckpt.model, positive = pos, negative = neg, latent_image = latent,
        seed = seed, steps = 20, cfg = 8.0,
        sampler_name = "euler", scheduler = "normal", denoise = 1.0,
    )

    // hires fix
    let up = n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 2.0)
    let up = n.KSampler(model = ckpt.model, positive = pos, negative = neg, latent_image = up,
                    seed = seed, steps = 12, cfg = 8.0,
                    sampler_name = "dpmpp_2m", scheduler = "karras", denoise = 0.55)

    let image = n.VAEDecode(samples = up, vae = ckpt.vae)
    n.SaveImage(images = image, filename_prefix = "hires")
    image
}
```

- The trailing expression is the return value.
- `ckpt.clip` is record field access (the output name of a multi-output node).
- `n.SaveImage` is an output node. Merely calling it makes it a root of the graph.

### Proposal B: Python-style (indentation) — passed over

```python
from comfy.nodes import *

graph txt2img(prompt: str, negative: str = "", width: int = 512, seed: seed = random) -> Image:
    ckpt = CheckpointLoaderSimple(ckpt_name="v1-5-pruned-emaonly.safetensors")
    pos = CLIPTextEncode(text=prompt, clip=ckpt.clip)
    neg = CLIPTextEncode(text=negative, clip=ckpt.clip)
    latent = EmptyLatentImage(width=width, height=height, batch_size=1)
    latent = KSampler(model=ckpt.model, positive=pos, negative=neg, latent_image=latent,
                      seed=seed, steps=20, cfg=8.0,
                      sampler_name="euler", scheduler="normal", denoise=1.0)
    image = VAEDecode(samples=latent, vae=ckpt.vae)
    SaveImage(images=image, filename_prefix="txt2img")
    return image
```

### Proposal C: Combined pipeline notation (`|>`) — passed over (future sugar candidate)

```rust
pub graph hires(prompt: str, seed: seed = random) -> Image =
    n.CheckpointLoaderSimple(ckpt_name = "...")
        |> (ckpt => n.CLIPTextEncode(text = prompt, clip = ckpt.clip))
        // …
```

A pipeline is clean for linear transformations, but for a node such as KSampler with four inputs
readability drops. It can be added later as **sugar for Proposal A**, so it is passed over in v0.

---

## 5. Semantics in detail

### 5.1 Node calls

Resolution procedure for `n.KSampler(...)`:

1. Look up the class name `KSampler` in the schema DB (`/object_info`). Error if not found.
2. Match arguments by input name. An unknown input name → error (with did-you-mean).
3. `required` and unspecified with no default → error. `optional` may be omitted.
4. Check the value's type against the input type (for constants, also the value range and enum values).
5. Argument order has no meaning (all keyword arguments). Positional arguments are forbidden (to prevent misconnection).
   - Exception: sugar taking only one dominant input is under consideration for the future.

### 5.2 Constant vs. link decision

```
when the input is a widget input (primitive / combo)
  ├─ value is Const → inline the value in JSON
  └─ value is Handle → link [node_id, slot]
when the input is a socket input
  ├─ value is Handle → link
  └─ value is Const → insert a PrimitiveNode and link (warning: error if the type does not match)
```

### 5.3 Control syntax (all at compile time)

```rust
// Expanded statically (3 nodes appear in the graph)
for scale in [1.5, 2.0] {
    let up = n.LatentUpscaleBy(samples = latent, scale_by = scale)
    n.SaveImage(images = n.VAEDecode(samples = up, vae = ckpt.vae),
                filename_prefix = f"x{scale}")
}

// Conditions are also compile-time constants only. Values depending on the condition are passed with an `if` expression
// (branches are lexical scopes, and a `let` inside a branch does not update the outside. The current specification is spec §4 and §5.2)
let image = if color_grade {
    n.ColorCorrect(image = image, saturation = 1.1, ...)
} else {
    image
};
```

- The iteration target of `for` must be a **collection determined at compile time**.
  You cannot loop over a `param` (in that case, the app queues it multiple times).
- Integer ranges `0..3` / `0..=2` can also be used as iteration targets. These are not sugar, but
  are type-checked and lowered as constant expressions of `list<int>` (up to 256 items).
  They are distinct from the refined type `int<64..=2048>` (notation on the type-annotation side).
- An unbounded loop is an error when it exceeds the expansion limit (`#limit(unroll=256)`) (runaway prevention).

### 5.4 param / seed

- `param` is a hole in the graph. Its type may only be primitive / combo / list. **Socket types are not allowed**.
- `seed` is a dedicated type. `random` / `fixed(n)` / `increment(from)` can be specified, and
  they are recorded in the manifest as the equivalent of the app-side `control_after_generate`
  (not sent in JSON — because this is a frontend-only feature).
- There are **widget types** (`widget.*`) that explicitly declare the kind of generate control
  (see [`08-generate-widgets.md`](08-generate-widgets.md) §6 for details):
  `widget.checkbox<bool>` / `widget.color` / `widget.color_chart` /
  `widget.image` / `widget.audio` / `widget.video` / `widget.file` /
  `widget.select` / `widget.slider<float>` / `widget.number<int>` /
  `widget.text` / `widget.list<T>` / `widget.image_list`, etc.
  As values they can be used as the inner type itself, and can also be retrieved with `.get()`
  (both are the same value). A combination whose kind does not match the inner type or default value is CCP0317.
- Color values (`widget.color`) have no implicit conversion to a string. The output format is
  decided at each use site with `.to_str(fmt = "hex" | "0x" | "rgb" | "hsv" | ...)`.

### 5.5 Expressing Bypass / Mute

```rust
@bypass(if = use_hires)   // Resolved at compile time. When bypassing, passes through an input of the same type
@mute(if = false)         // When muted, the node is deleted entirely
```

GUI bypass is the implicit behavior of "passing an input whose type matches through to the output", so
the language can **explicitly type-check** it (a clear advantage over the GUI).

### 5.6 Modules and namespaces

- `use comfy.nodes as n` → standard nodes.
- A custom node is namespaced by its distributor (python_module / category):
  `use pack.impact as impact` → `impact.FaceDetailer(...)`.
- Name collisions are resolved this way. An alias is required.

### 5.7 Node-id determinism and CSE

API JSON ids are strings. **Generate them deterministically from the path in the source**:

```
<graph name>/<lexical path of the call>#<expansion index>
Example: txt2img/KSampler#1, txt2img/for[2]/LatentUpscaleBy#0
```

- Same source → same id (reproducibility, cache efficiency).
- Editing an unrelated place does not change other ids (a path, not a hash).
- On an id collision, append a suffix.

**CSE (common subexpression elimination) is done at a layer separate from ids.**
ComfyScript deduplicates by object identity, so "writing the same call twice gives 2 nodes"
(→ `docs/en/agent/research/priorart-comfyscript.md` §7). In this language:

```
Assign path ids (source identity)
  ↓
Merge nodes whose (class_type, resolved_inputs) hashes match into one
  ↓
Representative id = the id of the path that appeared first. Record the others as aliases (shown on hover)
```

- **CSE is enabled by default**. It can be disabled individually with `#[no_cse]` (rare cases where duplication is intentional).
- Even after CSE, keep `origin: Span` for every alias, so that LSP hover can show
  "this node is shared from 3 places".
- Merging is by **exact match including constants**. A node containing a `param` is not merged
  (because it can become a different value at runtime).

### 5.8 String literals

The most frequently used type is `str` (a primitive; it enters a `STRING` input as a constant), and
its format is aligned with Rust style. See [`human/faq.md`](../../human/faq.md) for a detailed Q&A.

- Ordinary string `"..."`: escapes allowed (`\n` `\"` `\\` `\u{...}`, etc.).
  **An actual newline cannot be included** (CCP0103). Write a newline with `\n`.
- Raw string `r"..."` / `r#"..."#` / `r##"..."##`:
  the string verbatim, with no escapes. **Actual newlines (multiple lines) can be included**,
  so it is used for embedding long text such as prompts or shaders. The terminator is `"` plus the same number of `#` as the opener.
  To include a quote character, insert `#`. There is no interpolation in a raw string.
- f-string `f"..."`: only compile-time constants can be interpolated
  (`for` variables or literals). A `param` cannot be embedded (CCP0314).
  An actual newline is also not allowed. Same as an ordinary string.
- Concatenation `+`: only between compile-time constants (CCP0314). There are no runtime string operations.

File loading (read file / something `include_str`-like) is **not** built into the language.
`.chanpuru` semantics are complete at compile time and have no side effects. File loading is
done on the ComfyUI node side (`LoadImage`, etc.), and text is passed by literal embedding or
by a `str`-typed `param` (see the FAQ).

### 5.9 Numeric arithmetic (compile-time constants)

`+` `-` `*` `/` `%` and unary `-`, comparisons (`==` `!=` `<` `<=` `>` `>=`), and
logical operators (`&&` `||` `!`) can be written as-is between **compile-time constants**,
and are folded to constants at compile time (the `str + str` concatenation in §5.8 is in the same framework).

- Operands may be literals, constants bound by `let`, `for` variables,
  declaration default expressions, and return values of an `fn` called with constant arguments.
  Example: `width = 256 * 2 + 512 / 2`, and calling `fn doubled(x: int) -> int { x * 2 }` as
  `doubled(x = 512)` folds it to `1024`
  (because parameter operations in an `fn` body are judged at inline-expansion time,
  calling it with a runtime argument becomes CCP0314 at the call site).
- Type rules: `int op int` is `int` (`/` is division truncating toward 0,
  `%` is a remainder matching the divisor's sign — the same as Python's `%`).
  If either side is `float`, it is promoted to `float`.
  Floating-point literals may also use exponential notation (`1.5e-3`, `1e3`).
- Widget range and enum-value checks are performed on the folded value
  (`steps = 10000 * 2` becomes CCP0307).
- Each side of a range expression may also be a constant expression. `..` binds more weakly than binary operators
  (`0..2 * 2` is `0..(2 * 2)`, `0..n + 1` is `0..(n + 1)`).
- **Runtime values** (graph arguments or node outputs) may also be operands of numeric arithmetic
  (`+` `-` `*` `/` `%` and unary `-`). An operation including a runtime operand
  is lowered to a `ComfyMathExpression` node (the same path as the math library functions):

```chanpuru
use comfy.nodes as n

let wide = width * 2 + 768
let latent = n.EmptyLatentImage(width = wide, height = 512, batch_size = 1)
```

  However, runtime arithmetic cannot be used in contexts requiring a compile-time constant (CCP0314):
  `for` iteration targets, the sides of a range expression, `if` conditions, f-string interpolation, and the like.
  Comparisons (`<`, etc.), logical operators (`&&` `||` `!`), and string concatenation (`str + str`) also
  remain constant-only (runtime values are CCP0314).
  Meanwhile, the basic math library (`math`) can also be used explicitly:

  The provided functions are `add` / `sub` / `mul` / `div` / `mod` (arguments `a` and `b`) and
  unary `neg` (argument `a`). Because they are binary operations, they can also be written with positional arguments
  (`math.mul(width, 2)`; mixing with keyword arguments is allowed). Operands must be numeric primitive types
  (`seed` type is not allowed). The return type is `int` if both operands are `int`-family,
  and `float` if either side is `float`-family (`div`'s `int` result is truncating division).
  A call with only constant operands is folded and creates no node, and a call containing a runtime value
  is lowered to a `ComfyMathExpression` node (CCP0503 if that node is absent from the schema). A raw
  `n.ComfyMathExpression(...)` call is also possible as before (an escape hatch). For the dependency rationale,
  see [`06-stdlib.md`](06-stdlib.md) §6.
- Division or remainder by 0, integer overflow, and floating-point operations that become
  non-finite (inf / NaN) are reported as CCP0316 (constant-evaluation failure).

### 5.10 Member access and methods

The names that can be written after `.` are determined by the receiver's type. The editor (LSP / Web),
the moment `.` is typed, proposes candidates from the inferred receiver type, and hover and signature help are also provided for
method names, `fmt` arguments, and format values
(even in a chain such as `tint.get().to_str(fmt = "0x")`, each stage's type is tracked).

| Receiver | What can be written after `.` |
|---|---|
| Return value of a multi-output node (record) | Fields (`output_name` lowercased). E.g. `ckpt.model` / `ckpt.clip` / `ckpt.vae` |
| Value of record type (parameter, `let` annotation, `fn` return value) | Field names. E.g. `pt.x` |
| Value of a `widget.*` type | `.get()` only. An identity method that returns the inner type as-is (§5.4) |
| Value of `widget.color` / a color value (`color` type) | `.to_str(fmt = ...)`. For `widget.color`, `.get()` is also allowed, and can be chained as `tint.get().to_str(...)` |

- The only argument of `.to_str()` is `fmt`, and its value is a constant string
  (`hex` / `hex_alpha` / `0x` / `0x_alpha` / `rgb` / `rgba` / `hsv` / `hsva`;
  unspecified means `hex`). For how the format is decided, see [`08-generate-widgets.md`](08-generate-widgets.md) §6.
- Field references are case-insensitive (`ckpt.Clip` also resolves).
- Single-output node values, primitive types, and the like have no members, and
  a field access becomes CCP0313.

---

## 6. Decisions (2026-12-09 user decision)

1. **Syntax: Proposal A (Rust-style + keyword arguments)** is adopted. Proposals B / C are passed over (§4).
2. **Language name and extension: initially finalized as ComfyFlow / `.cfl`** (Comfy Flow Language),
   with the CLI name `cfl`. **Renamed to ComfyChanpuru on 2026-12-10**:
   language name **ComfyChanpuru** / extension **`.chanpuru`** / CLI `comfyc`
   (the LSP is `comfyc-lsp`, the Web app is `comfyc-web`, diagnostic codes are `CCP0xxx`,
   and the environment variable is `$COMFYC_OBJECT_INFO`. The old `$CFL_OBJECT_INFO` is also accepted for migration).
   The reason for choosing the `.chanpuru` extension is how few collisions there are: the old `.cfl` is already in use
   as an IMVU product file (FileInfo.com), and `.ccp`, considered as an abbreviation of `comfyc`, was also
   in use for three purposes: CopperCube / RIB iTWO / CodeCharge Studio.
   `.chanpuru` had no known use on either FileInfo.com or File.org,
   and was not registered in the local registry either. Short candidates (`.cmfy` / `.cpuru`) are also unregistered, but
   a longer extension that is the proper noun itself has a lower future collision probability and higher identifiability.
3. **Place two kinds, `graph` and `fn`.** `pub graph` is the entry point
   (it can declare params and becomes the root of the graph), and `fn` is a reusable helper
   (inlined at compile time).
4. **Output expressions: combine an implicit root with trailing-expression return.** Calls to output nodes
   (`SaveImage`, etc.) automatically become roots of the graph, and the trailing expression of a block becomes
   the return value of the `graph` / `fn`. If a `pub graph` has no output-node calls at all
   and its return value is `IMAGE` / `AUDIO`, the corresponding `PreviewImage` /
   `PreviewAudio` is automatically synthesized as a sink (`SaveImage` need not be called explicitly).
   For other types, an explicit sink is still required as before (CCP0401).

### Remaining undecided items

5. In-editor preview: how to visualize the graph (Mermaid / a custom canvas).
   Decide when considering M5 (the generation app).

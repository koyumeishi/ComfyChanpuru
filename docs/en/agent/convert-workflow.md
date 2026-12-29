# ComfyUI workflow → `.chanpuru` Conversion Guide (for LLM Agents, Single File)

> **How to use**: Have an LLM agent read this entire file, then paste the
> ComfyUI workflow (JSON) you want to convert. The agent follows the contract in
> §0 to generate and validate a `.chanpuru` file and return a conversion report.
> This file alone contains a summary of the language specification needed for
> conversion (if the repository is at hand, `docs/en/reference/language.md` and
> `docs/en/human/tutorial.md` are normative, but §4 and §6 alone are enough to
> convert a typical workflow).

---

## 0. Contract for the Agent (Follow This First)

The goal is **"transcribe the pasted existing workflow into `.chanpuru` without
changing its meaning"**. Optimization and refactoring are not goals.

1. **Output**: one `.chanpuru` file (single file by default; the file name is
   `<graph name>.chanpuru`) plus a conversion report in the format in §9.
2. **When a schema is available**: always confirm node class names, input
   names, output names, and choices against the schema (object_info) and the
   original JSON before writing them. Do not fill in classes or inputs that
   are not in the schema with "probably like this" (§1.2).
3. **When no schema is available**: if object_info cannot be obtained at all,
   estimate node classes from the shape of the input values. For example:
   - If an input is a link in the `["<id>", 0]` form, refer to the class of
     the node it connects to
   - If an input value is an image file name, `LoadImage`; a model name,
     `CheckpointLoaderSimple`; a string, `CLIPTextEncode`, etc.
   - This also applies to custom node classes that are not in the schema: even
     when a `class_type` is unknown to object_info, do not stop or skip it —
     estimate from the shape and values of its inputs and convert it as usual
     (mark it "inferred / unverified" in the report)
   - State every inference explicitly in the report and try to validate it
     (check/compile) where possible
4. **Do not change original values**: make every parameter default match the
   value in the original workflow. Do not round values, reinterpret them, or
   change them to make things fit (if a change is unavoidable, state it
   explicitly in the report).
5. **Validate**: after generation, always run through `check` (and `compile`
   if possible) and perform the equivalence check in §7. Even in an
   environment where validation is impossible, state that in the report.
6. **Do not execute on a server**: do not run ComfyUI with `comfyc run`
   (unless the user explicitly asks). Stop at `check` / `compile` / `fmt`.
7. **Prioritize fidelity when judging**: when in doubt, choose the form that
   most straightforwardly transcribes the original graph, and record the
   judgment and reason in the report. Ask a question only when there is a
   blocker that prevents continuing the conversion (the JSON is broken, the
   input cannot be read, etc.). Even if no schema can be obtained at all, do
   not stop to ask: continue with the inference in §0.3.

---

## 1. Input Formats and Schema

### 1.1 Determining the Input JSON Format

The pasted JSON is one of the following. Determine the format first.

| Format | How to determine | Ease of conversion |
|---|---|---|
| **API form (prompt.json)** | Top level is `{ "<id>": {"class_type": ..., "inputs": {...}}, ... }` | Easiest to convert. ComfyUI's "Save (API Format)" or Dev mode output |
| **UI form (workflow.json)** | Has `nodes` / `links` / `last_node_id` | Requires normalization in §2.2 (widgets_values assignment, etc.) |
| **descriptor (old recipe.json)** | Has `params` + `outputs` + `meta` (no graph; recipe.json was retired in issue #40) | Params can be carried over to §3; there is no graph to read (use the `.chanpuru` source if available) |

If the whole workflow is wrapped in a subgraph in UI form
(`definitions.subgraphs`), **expand the subgraph as an `fn`** as in §2.3
(the subgraph's inputs become the fn's parameters, its outputs the return
value). If an API-form JSON is also provided alongside, treat that as
authoritative and state the result in the report.

### 1.2 Schema (object_info), and What to Do Without It

`.chanpuru` type checking is performed against the schema. The schema is
authoritative for all node input names, types, required/optional status,
numeric ranges, COMBO candidates, and output names. Input procedure:

1. The object_info JSON the user passes along
2. When working inside this repository, obtain it from the user's ComfyUI
   server: `cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188`
   (saved to `./comfyui.object_info.json`)
3. Only if neither of the above is available, temporarily use the
   repository-bundled fixture `docs/fixtures/object_info.json`.
   This is a snapshot and may lack custom nodes.
4. If none of these can be obtained, **do not stop the conversion**: proceed
   with the node-class inference from input values described in §0.3, and
   state every inferred class under "Approximations / unverified items" in
   the report (§2.3).

Schema search order (common to the CLI): `--schema <path>` → `$COMFYC_OBJECT_INFO` →
`./comfyui.object_info.json`.

How to read object_info (class name → entry):

- `input.required` / `input.optional`: input name → `["TYPE", {options}]` or `"TYPE"`
- `input.hidden`: inputs injected by the server (`unique_id`, etc.).
  **Exclude from conversion** (discard)
- `input_order`: declared order of input names per group (assignment order for
  widgets_values in UI form)
- `output`: array of output types, `output_name`: array of output names (same order)
- `output_node: true`: output node (becomes the graph root in `.chanpuru`)

**Determining widget inputs vs. socket inputs**:

| Schema TYPE | Kind |
|---|---|
| `INT` / `FLOAT` / `STRING` / `BOOLEAN` / `COMBO` (and some `COMFY_*_V3` families) | Widget input (passed by value) |
| Anything else (`IMAGE`, `MODEL`, `LATENT`, `CLIP` …) | Socket input (passed by link) |
| Input with `forceInput: true` | Widget, but can also connect as a socket (treated as a socket in `.chanpuru`) |

---

## 2. JSON Normalization (Foundation of Conversion)

Perform conversion by "dropping the original workflow into an intermediate
table first, then writing". Do not start writing `.chanpuru` directly.

### 2.1 Intermediate Table

Organize each node in this form:

```
original id | class | inputs: name → constant value / link (original id, slot) | outputs: slot → type name/output name | is output_node
```

Resolve the following during organization (§2.3): Reroute passthrough,
Primitive node inlining, subgraph expansion, mute/bypass handling, and pruning
of unreachable nodes.

### 2.2 Reading API Form / UI Form

**API form (prompt.json)**:

- Each node: `class_type` is the class name, `inputs` is the input dictionary
- A value of `[ "<id>", <slot number> ]` (a two-element array) is a link
- A value of `{"__value__": [...]}` is a literal-list constant (unwrap it)
- Anything else (number, string, boolean, plain array) is a constant
- Discard `_meta`. `hidden` inputs are not included originally, so ignore them

**UI form (workflow.json)**:

- `nodes[]`'s `type` is the class name, `id` is the node id
- Links are represented by `links[]` as `[link_id, source id, source slot, destination id, destination slot, type]`.
  Which input of the destination node it is can be found in
  `nodes[].inputs[destination slot].name`
  (the destination slot in `links` is the "position in the inputs array", not a name)
- Constants (widget values) are in `widgets_values`. Assignment rules:
  - Scan the schema's `input_order` (required → optional); **widget inputs
    only** appear in declared order (socket inputs are excluded)
  - After a widget with `control_after_generate: true` (mainly seed-related
    ones), one extra control string such as `"randomize"` / `"fixed"` is
    inserted (discard it. But record it, since it is used for seed
    determination in §3)
  - `COMFY_DYNAMICCOMBO_V3` is followed by "the widget values of the selected
    choice's sub-inputs immediately after the key value" (§6)
  - `COMFY_AUTOGROW_V3` / `COMFY_DYNAMICGROUP_V3` are not included in
    widgets_values (the values appear in the expanded names in
    `nodes[].inputs`. §6)
  - If a widget input is connected by a link, its widgets_values element is a
    placeholder (the default), so discard it and treat the link as authoritative
  - If the element count does not match, do not align from the end or guess;
    recheck with the names in `nodes[].inputs` and the schema
- `mode`: `0` = normal, `2` = mute, `4` = bypass (§2.3)
- Discard `pos` / `size` / `order` / `groups` / `flags`, etc. (layout information)
- `title` (or a class name other than `properties["Node name for S&R"]`) can
  serve as a hint for variable names or comments

### 2.3 Handling Special Nodes and Special States

| Case | Handling |
|---|---|
| Virtual nodes such as `Note` / `MarkdownNote` | Discard (you may optionally convert them to `.chanpuru` comments, but give them no meaning) |
| `Reroute` / `Reroute (rgthree)` | Resolve and remove. Follow the links to connect the actual nodes directly |
| `PrimitiveNode` family (PrimitiveInt / PrimitiveFloat / PrimitiveString / PrimitiveBoolean, etc.) | Inline them. If the recipient is a widget input, write the constant value. If parameterizing, promote them to a `graph` argument following the rules in §3. There is no way to pass a constant directly to a socket input in `.chanpuru` (it is a CCP0606 warning target), so rewrite a constant sourced via a Primitive as a "constant for that widget" |
| Node muted (`mode: 2`) | Match ComfyUI's behavior when converting to API form and **exclude the entire node** (if dependents become unreachable, prune them too). State in the report that it was excluded |
| Node bypassed (`mode: 4`) | **Keep in comment-out state in `.chanpuru`**: comment out the node's definition and its original connections, while rewiring downstream links onto the input side so they pass through (the actual output is passed along as-is). Only use `@bypass(if = true)` if you want to keep it as a toggle (§4.7). State in the report that it was commented out |
| Subgraph (UI form, `definitions.subgraphs`) | **Expand as an `fn`**: extract the `nodes` / `links` inside the subgraph definition as an `fn` helper, with the subgraph boundary's `inputs` as the fn's parameters and `outputs` as the return value. On the main-graph side, rewire external links to the boundary onto the fn call's arguments / return value and call the fn. If you cannot be confident about the boundary mapping, do not guess; write it in the report as "needs confirmation" |
| Unreachable node (not reachable from any output node) | Discard (leaving it in `.chanpuru` triggers warning CCP0402). List the discarded nodes (id and class) in the report |
| Class not in the schema | Do not stop conversion. Estimate the node class from the shape of the input values (link targets, file names, strings, etc.) (§0.3), convert it as-is, and state it under "Approximations / unverified items" in the report as "inferred / unverified". Only keep it as a comment line if estimation is impossible. Do not arbitrarily substitute another node with a different meaning |

---

## 3. Parameterization Policy (Graph Argument or Keep as Constant?)

Arguments of a `pub graph` in `.chanpuru` become the recipe's "holes" and the
input form of the generation app. The default conversion policy is
**recipe-ification**; follow the rules below.

### 3.1 Principles

1. **Give every parameter a default, and make the default match the original
   value.** A parameter without a default causes that input itself to be
   omitted from the compiled prompt, so the server default is used instead;
   do not use such parameters in conversion.
2. In principle, use the original input name as the parameter name (`prompt`,
   `steps`, `cfg`, …). Only add context on collision (e.g. `ckpt_name` →
   `model_name`).
3. If multiple nodes share a value with the same meaning (e.g. width used by
   multiple nodes), merge them into one parameter and make every use a
   reference to that argument. Conversely, values that are equal but different
   concepts (width=512 and height=512) may be kept separate.
4. Declare parameters typed, not as sketch: `name: type = default`.

### 3.2 Candidates to Parameterize (Parameterize by Default)

- Prompt-related: `text` (positive/negative), STRING captions, etc.
- Random numbers: seed-related INT (§3.3)
- Generation conditions: main numeric values such as `width` / `height` /
  `steps` / `cfg` / `denoise`
- File-name COMBOs for models, LoRA, etc. (`ckpt_name`, `lora_name`, `vae_name` …)
- Input media file names (`LoadImage.image`, etc.)
- COMBOs such as sampler / scheduler (`sampler_name`)

### 3.3 Things Not to Parameterize (Keep as Constants)

- Enumerated values that determine structure: mode selections such as
  `upscale_method`, `size_mode`, and branch selectors such as `batch`
- Node-specific internal constants and magic numbers (e.g. `KSamplerAdvanced`'s
  `start_at_step = 0`, `end_at_step = 10000`, constants for division, etc.).
  If unsure whether something is a main knob, keep it as a constant and list
  it in the report as a "parameter candidate"
- `filename_prefix` is in principle a constant (you may parameterize it if it
  should be changeable, but state that in the report)

Criterion for a doubtful value: "Does the user change it on every generation?"
Things that change become parameters; things that do not stay constants.

### 3.4 Widget Type → Parameter Type Mapping

| Original widget | Parameter type | Default |
|---|---|---|
| `INT` | `int` (if the schema has both min and max, `int<min..=max>` is recommended) | Original integer |
| `FLOAT` | `float` (if both ends exist, `float<min..=max>`) | Original floating-point number |
| `STRING` | `str` | Original string |
| `BOOLEAN` | `bool` | Original truth value |
| Two-value COMBO with a bool-like pair (`enable`/`disable`, `enabled`/`disabled`, `on`/`off`, `true`/`false`, `yes`/`no`) | `bool` (converted back to the original string pair on emit) | `true` if on the `enable` side |
| `COMBO` (file names, model names, sampler, etc.; server-dependent candidates) | `DynamicEnum` | Original selected string |
| `COMBO` (closed fixed candidate list) | If kept as a constant, a string literal. Only if parameterizing, `DynamicEnum` | Original selected string |
| Seed-related INT (`control_after_generate` or a name such as `seed` / `noise_seed`) | `seed` (§3.5) | §3.5 |
| STRING representing a color (`display: "color"`, etc.) | In principle keep the literal as-is. Only if you want a color picker, use the `color` type + `.to_str(fmt = ...)` (§4.5) | Original color string |

Notes:

- Even if the COMBO candidates are empty (dynamic candidates when no model is
  installed, etc.), writing the original value as-is skips the value check. Do
  not rewrite it merely because it is not among the candidates.
- A `DynamicEnum` parameter can be passed as a string equivalent to both
  enumerated and string widgets, but cannot be passed to a numeric widget
  (type error).
- Passing a parameter of a narrowed type (`int<64..=2048>`) to a widget is
  legal. A plain non-constant `int` parameter can also be passed to a widget
  as-is.

### 3.5 Handling seed

A `seed` type value is one of `random` / `fixed(<integer>)` /
`increment(<integer>)`.

- UI-form widget that had the control string `"randomize"` → `seed = random`
- UI-form widget whose control string was `"fixed"`, or API form →
  `seed = fixed(<original value>)` (the default that preserves reproducibility;
  propose changing it to `random` in the report)
- Do not use `increment` unless the original workflow contains that information

---

## 4. `.chanpuru` Minimal Specification (Range Completable in a Single File)

### 4.1 Skeleton

```chanpuru
use comfy.nodes as n;

// Graph description (consecutive comments immediately before pub graph become the recipe description).
pub graph my_workflow(
    prompt: str = "a cat sitting on a roof",
    negative_prompt: str = "blurry, low quality",
    width: int<64..=2048> = 1024,
    seed: seed = random,
) -> Image {
    let ckpt = n.CheckpointLoaderSimple(ckpt_name = "v1-5-pruned-emaonly.safetensors");
    let pos = n.CLIPTextEncode(text = prompt, clip = ckpt.clip);
    let neg = n.CLIPTextEncode(text = negative_prompt, clip = ckpt.clip);
    let latent = n.EmptyLatentImage(width = width, height = 512, batch_size = 1);
    let sampled = n.KSampler(
        model = ckpt.model, positive = pos, negative = neg,
        latent_image = latent, seed = seed, steps = 20, cfg = 7.0,
        sampler_name = "euler", scheduler = "normal", denoise = 1.0,
    );
    let image = n.VAEDecode(samples = sampled, vae = ckpt.vae);
    n.SaveImage(images = image, filename_prefix = "my_workflow");
    image
}
```

### 4.2 Declarations and Grammar Skeleton

- A file is a sequence of `use` declarations and declarations (`graph` / `fn`).
  The entry is the first `graph`. In conversion, use in principle
  `pub graph <name>(...) -> <return type> { ... }`
- The return type is optional. If there is a single main output, add `-> T`
  and return that value with a final expression (do not put `;` on the final
  expression). If there is no main output, both the return type and the final
  expression may be omitted
- Statements end with `;` (`let` statements, expression statements, `use`).
  `for` / `if` statements end with `}` and take no `;`
- All bindings are `let name = expression;` (a type annotation such as
  `let x: int = ...;` is also allowed). A bare `name = expression` is an error
  (CCP0107). Re-binding the same name updates the existing binding, so chains
  such as `let latent = n.KSampler(..., latent_image = latent, ...);` can be
  written. The right-hand side is evaluated before the update
- Identifiers are ASCII only (`[A-Za-z_][A-Za-z0-9_]*`). Keywords
  (`pub use as graph fn let for in if else true false`) cannot be used as
  binding names
- Comments are `//` only

### 4.3 Node Calls

- Calls use only the namespace-qualified form: `n.<ClassName>(<name> = <value>, ...)`
  (`use comfy.nodes as n;` is mandatory. A bare class name is CCP0203)
- **All arguments are named** (positional arguments are allowed only for the
  builtin math functions and `fixed` / `increment`. Violations are CCP0106).
  Argument order does not matter
- A missing required input is CCP0303, an unknown input name is CCP0304, and a
  duplicate specification is CCP0305
- A required input that has a default (AUTOGROW min=0, etc.) may be omitted.
  An omitted input uses the server default. In principle, do not write inputs
  that are not in the original JSON (writing them creates a diff from the
  original graph). However, there are cases such as DYNAMICCOMBO in §6 where
  emit fills in default values

### 4.4 Outputs and Variables

- The result of a **single-output** node can be bound directly to a variable:
  `let image = n.VAEDecode(...);` → the type of `image` is `IMAGE`
- The result of a **multiple-output** node becomes a record. Extract fields
  with field access: `ckpt.model` / `ckpt.clip` / `ckpt.vae` / `img.image` /
  `img.mask`. Field names are in principle the schema's `output_name`
  lowercased, and references are case-insensitive (`ckpt.Model` also resolves)
- There is no destructuring assignment (`let (a, b) = ...`) and no indexing
  (`x[0]`). The node itself is generated only once, and field references
  become links to the same node
- A node with **no output** (`SaveImage`, etc.; those with `output_node: true`)
  has no value, so do not bind it to a variable; write it as an expression
  statement: `n.SaveImage(images = image, filename_prefix = "out");`
- **An output-node call becomes the graph root**. A `graph` with no root is a
  compile error (CCP0401). A final expression alone is not sufficient
- Give variables meaningful names from the original node's `title` or
  downstream input names, and distinguish collisions with a suffix such as
  `_2`. In principle, bind even single-use nodes with `let` (for readability
  and for the debug correspondence table). Only obvious passthroughs may be
  inlined

### 4.5 Types / Map Outline

- Primitives (exact match, lowercase): `int` `float` `str` `bool` `seed` `color`
- Socket types: uppercase normalization of the schema type name (`IMAGE`,
  `MODEL`, `LATENT`, …). Nominal types with no implicit conversion
  (`int` → `float` promotion is the only exception)
- `list<T>`: constant lists, and values of AUTOGROW inputs
- Narrowed types: `int<64..=2048>`, `float<0.0..=1.0>`, `str<len>=1>`
- `Unchecked<T>`: an escape hatch that abandons value checking (range,
  enumeration). Normally do not use it; if you use it, state the reason in
  the report
- `color`: can only be created from a color string literal (`#rrggbb`, etc.).
  Stringification is only `.to_str(fmt = "hex")`, integer conversion is only
  `.to_int(fmt = "rgb24")` (no implicit conversion). In conversion, the
  default is to write color literals as strings as-is; parameterize them as
  `color` only when the user explicitly requests it

### 4.6 Expressions, Constants, and Control Syntax

- Literals: integer `42`, floating-point `1.5` / `1e-3`, string `"..."`,
  truth value `true` / `false`, list `[1, 2, 3]`, record literal
  `{field: expression, ...}` (mainly for multiple `fn` return values)
- Strings: ordinary strings cannot contain a real newline (a newline is `\n`).
  For multiple lines or embedded quotes, use a raw string: `r#"..."#`
  (no escapes, no interpolation). Unicode code points can also be written
  with `\u{1F600}`
- Arithmetic between compile-time constants is folded (`512 * 2`, etc.).
  Numeric operations containing runtime values (parameters, node outputs) can
  also be written and are automatically lowered to a `ComfyMathExpression`
  node: `let wide = width * 2 + 768;` (the explicit form is `math.mul(width, 2)`,
  etc., from `use math;`)
- **Comparison, logic, string concatenation, and f-string interpolation are
  constants only**. Putting a parameter in a condition or interpolation is
  CCP0314. An f-string has the form `f"scaled_{factor}"`, and only constants
  can be interpolated
- `for` / `if` are all compile-time expansion. The iteration target is a
  constant list or a range expression (`0..3`, `0..=2`), with a default upper
  bound of 256 items. A parameter cannot be an iteration target or a condition
  (exception: only a `bool` parameter with a default can be an `if` condition,
  becoming a recipe graph-switching toggle. Up to 4 such parameters. Propose
  this form only when the original workflow suggests "the presence of a node
  should be toggled", and do not use it by default)
- Match literal types to the schema input type: write a floating-point literal
  such as `7.0` for a FLOAT input and an integer for an INT input (there is
  `int` → `float` promotion, but this avoids confusion over the original
  JSON's `8` vs. `8.0` difference)

### 4.7 `fn` Helpers and Attributes

- `fn` is a helper that is inline-expanded at compile time. Recursive calls
  are not allowed (CCP0208). Calls also use named arguments only. When
  returning multiple values, annotate a record type:
  `fn load(f: DynamicEnum) -> {image: IMAGE, path: str} { {image: ..., path: f} }`
- `fn` extraction is not needed for a first conversion (exception: expand
  subgraphs as `fn` per §2.3). Extract only when the same subgraph repeats
  and can clearly be componentized; if you do not extract, leave that in the
  report
- Attributes (written immediately before a statement):
  - `@no_cse` — stops merging nodes with identical inputs (CSE). Attach only
    when the original workflow intentionally has multiple identical nodes
  - `@bypass(if = true)` — passes a same-type input through without generating
    the node (for bypass in §2.3)
  - `@mute(if = true)` — deletes the node
  - `@allow(CCP0508)` — suppresses only the specified diagnostic in that
    statement (the escape hatch in §6)
  - `@ui(...)` — UI hint for a `graph` parameter. Examples:
    `@ui(file, media = "image") image: DynamicEnum = "a.png"`,
    `@ui(slider) level: float<0.0..=1.0> = 0.5`, `@ui(toggle) hires: bool = true`
  - `@limit(unroll = 128)` — the `for` expansion limit

---

## 5. Conversion Procedure

1. **Determine the format** (§1.1) and **obtain the schema** (§1.2). Record
   the source of the schema used (for the report).
2. **Normalize** (§2): build a node table and resolve Reroute / Primitive /
   Note / subgraph / mute / bypass / unreachable nodes. Record what was resolved.
3. **Check every node against the schema**: confirm that every class is in the
   schema and that every input name and link destination slot matches the
   actual schema. If a class is missing, handle it per §2.3 and state it in
   the report.
4. **Select parameters** (§3): sort candidates (main knobs, prompts, file
   names, seed) from constants (structure, internal constants). Declare
   parameters with the original values as defaults.
5. **Decide the graph name and file name**: derive ASCII snake_case from the
   original file name or workflow title (`pub graph <graph name>`, file
   `<graph name>.chanpuru`). Transliterate non-ASCII titles, etc., or use
   `converted_workflow`, and state that in the report.
6. **Write out in topological order**: arrange nodes in dependency order so
   that input nodes (link sources) are `let`-bound before any use. Name
   variables following the policy in §4.4.
7. **Write output nodes as expression statements**. If the main output is
   determined to be a single one, return it with a final expression.
8. **Format and validate**: `comfyc fmt` → `comfyc check` → `comfyc compile`
   (§7). If diagnostics appear, fix them following the table in §7.2 and
   repeat until validation passes.
9. **Perform the equivalence check** (§7.1).
10. **Report** (§9).

---

## 6. Special Input Reference

| Input kind | How to write it in `.chanpuru` |
|---|---|
| **AUTOGROW** (`COMFY_AUTOGROW_V3`, e.g. `GLSLShader.images` / `floats`) | Pass `list<element type>` to the base name. In API form it arrives under expanded names such as `images.image0`, but write it as `[img1, img2]` (the compiler expands it). Ones with min=0 may be omitted |
| **DYNAMICCOMBO** (`COMFY_DYNAMICCOMBO_V3`, e.g. `GLSLShader.size_mode`) | The key is a string constant; write the selected choice's sub-inputs with dotted argument names: `size_mode = "custom", size_mode.width = 640`. Sub-inputs with defaults may be omitted (emit fills them in). A missing required sub-input of the selected choice is CCP0508, and writing a sub-input of a different choice is CCP0510. Only when intentionally leaving an unreachable missing sub-input, attach `@allow(CCP0508)` and state it in the report. If the key is not a constant, such as a parameter reference, the sub-inputs cannot be checked (CCP0509 warning) |
| **DYNAMICGROUP** (`COMFY_DYNAMICGROUP_V3`, e.g. `LoadLoraModel.loras`) | Dotted names with a row index: `loras.0.lora_name = "a.safetensors", loras.0.strength = 0.8, loras.1.lora_name = "b.safetensors"`. Rows are consecutive from 0. Fields with defaults may be omitted. A missing required field, an out-of-range row count, or a single-value specification is CCP0511 |
| **MATCHTYPE** (`COMFY_MATCHTYPE_V3` input, `"*"` type) | Connect normally. A CCP0601 warning is as specified and is not a problem |
| **socketless widget** (CURVE, etc.; JS editor inputs with object defaults) | The language has no object literals. **Omit** defaults that cannot be expressed, and state in the report that the server default was relied on. Things expressible as strings (colors, etc.) can be written normally |
| **remote COMBO** (candidates fetched dynamically from the server) | Write as a literal string (the value check is skipped) |
| **multiselect COMBO** | In the current specification, treated as an ordinary enum. If the value arrives as a list, do not convert it naively; first try the converted form and validate it, and if that fails, leave it in the report |
| **bool-enum** (two-value COMBO such as `enable`/`disable`) | In `.chanpuru`, write it as a `bool` literal / `bool` parameter, and emit converts it back to the original string (§3.4). Writing a string literal causes a type mismatch |
| **Brute-force workaround** | Only when you want to abandon value checking (range, enumeration), use a binding annotated with the `Unchecked<T>` type (e.g. after `let steps: Unchecked<int> = 0;`, pass it as `steps = steps`). Do not use it casually; if you use it, state the reason in the report |

---

## 7. Validation Procedure

### 7.1 Commands and Equivalence Check

Repository environment (PowerShell, current directory is the repository root):

```powershell
cargo run -p comfyc-cli -- fmt <name>.chanpuru
cargo run -p comfyc-cli -- check <name>.chanpuru --schema <object_info.json>
cargo run -p comfyc-cli -- compile <name>.chanpuru `
  --schema <object_info.json> --workflow --debug-map
```

- Exit codes: `0` success (including when only warnings are present) / `1`
  syntax or type error / `2` input/output or schema failure
- `compile` generates `<name>.prompt.json`. Check **semantic equivalence**
  with the original API form (node ids change, so do not compare as strings):
  1. Node count per class (if duplicate nodes are merged by CSE, identify the
     reason for the difference)
  2. Constant inputs of each node (unwrap `__value__` and compare. `7` and
     `7.0` are equivalent)
  3. Link structure: traverse in reverse from the output nodes and confirm
     that the `(class, slot number)` sequences match
  4. Parameterized values: confirm that the assembled result from the defaults
     matches the original (a `seed` parameter set to `random` is excluded from
     comparison because it is determined at generation time; state that)
  5. Judge whether each difference is "benign": pruning unreachable nodes,
     omitting default inputs, DYNAMICCOMBO default filling, and bool-enum to
     bool conversion (restored on emit) are benign. Anything else (constant
     value or structure differences) is a conversion mistake; fix it

### 7.2 When Diagnostics Appear (Common Ones)

| Code | Meaning and response |
|---|---|
| CCP0108 | Missing `;` at the end of a statement (also when `;` is attached to a final expression) |
| CCP0107 | Binding without `let` (`x = ...` → `let x = ...`) |
| CCP0106 | Positional argument (form `f(1, 2)` other than builtin functions). Make everything `name = value` |
| CCP0202 | Undefined node class (the schema is old / a custom node is not installed). If you wrote the class from the §0.3 inference, state in the report that `check` will not pass until the schema is synced. Do not rewrite it to a different node on your own (§2.3) |
| CCP0203 | Unqualified node call (missing `n.`) or an undefined namespace |
| CCP0204 | Module not found (should not happen in single-file conversion. Suspect a misspelled `use`) |
| CCP0301 / CCP0302 | Type mismatch. Typical causes: forgetting field access on a multi-output node (`img` instead of `img.image`), passing a constant to a socket input, writing a string to a bool-enum, etc. |
| CCP0303 | Missing required input (recheck the schema's required inputs. If it is not in the original JSON, check whether it is a §6 case) |
| CCP0304 | Nonexistent input name (check the spelling in the schema. Did you copy the JSON expanded name `images.image0` as-is?) |
| CCP0306 | Enumerated value not among the candidates (e.g. the file did not exist on the server when the schema was fetched. Do not rewrite the value itself; note the schema re-sync in the report) |
| CCP0307 | Numeric value out of range (recheck the schema's min/max and the original value) |
| CCP0313 | Nonexistent field (recheck the lowercasing of `output_name`) |
| CCP0314 | A parameter, etc., placed in an expression that must be a constant (`for` iteration target, `if` condition, f-string interpolation, comparison, string concatenation) |
| CCP0315 | A socket type, etc., declared as a `graph` parameter (receive images as a `DynamicEnum` file name + `LoadImage`) |
| CCP0401 | A `graph` with no output node (no `output_node: true` node as an expression statement) |
| CCP0508 / CCP0511 | Missing required DYNAMICCOMBO / DYNAMICGROUP sub-input (§6. If intentional, use `@allow`) |
| CCP0601 / CCP0606 | Warnings: connection to a `*` type / constant to a socket input. For CCP0606, suspect a missed Primitive replacement |

---

## 8. Conversion Example

Input (part of API form. LoadImage → ImageScaleBy → SaveImage):

```json
{
  "1": {"class_type": "LoadImage", "inputs": {"image": "photo.png"}},
  "2": {"class_type": "ImageScaleBy", "inputs": {
      "image": ["1", 0], "upscale_method": "nearest-exact", "scale_by": 2.0}},
  "3": {"class_type": "SaveImage", "inputs": {
      "images": ["2", 0], "filename_prefix": "comfyc_upscaled"}}
}
```

Output (an example that parameterizes `image` and `scale_by` following the policy in §3):

```chanpuru
use comfy.nodes as n;

// A classic processing graph that upscales the input image.
pub graph classical_upscale(
    image: DynamicEnum = "photo.png",
    scale_by: float = 2.0,
) -> Image {
    let loaded = n.LoadImage(image = image);
    let upscaled = n.ImageScaleBy(
        image = loaded.image,
        upscale_method = "nearest-exact",
        scale_by = scale_by,
    );
    n.SaveImage(images = upscaled, filename_prefix = "comfyc_upscaled");
    upscaled
}
```

Key points for reading:

- `LoadImage` has two outputs (IMAGE/MASK), so use field access `loaded.image`
- `LoadImage.image` is a COMBO input, so the parameter is `DynamicEnum`, not `str`
- `SaveImage` is an output node, so it becomes the graph root as an expression
  statement and is not bound to a variable
- The final expression `upscaled` is the return value (type-checked as `-> Image`)

---

## 9. Conversion Report Format

After conversion completes, report the following to the user:

```markdown
## Conversion Result
- Generated file: <path>
- Input format: API / UI / recipe distinction, source of the schema used
- Validation: pass/fail of check / compile, exit code, equivalence check
  result and breakdown of benign differences

## Parameterized items
- <name>: <original value> (<basis: where it is used>) …

## Kept as constants (main knobs intentionally not parameterized)
- ...

## Excluded / replaced items
- Reroute / Primitive / Note: …
- mute nodes (excluded): …
- bypass nodes (kept commented out, links rewired to pass through): …
- Pruned unreachable nodes: <id and class> …

## Approximations / unverified items
- Node classes inferred from input values with no schema (listed as
  "inferred / unverified")
- Omitted socketless widgets, boundary mapping of subgraph `fn` expansion,
  seeds randomized to `random`, and other points that may differ from the
  original
```

---

## Appendix: Command Cheat Sheet for the Repository Environment

```powershell
# Build (first time only)
cargo build --workspace

# Fetch the schema from the user's server (first time only, if a server exists)
cargo run -p comfyc-cli -- nodes sync --server http://127.0.0.1:8188

# Type check / compile / format
cargo run -p comfyc-cli -- check <name>.chanpuru --schema docs/fixtures/object_info.json
cargo run -p comfyc-cli -- compile <name>.chanpuru --schema docs/fixtures/object_info.json --workflow
cargo run -p comfyc-cli -- fmt <name>.chanpuru
```

If a built binary is available, use the `comfyc` command directly instead of
`cargo run -p comfyc-cli --`.

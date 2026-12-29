# 08. Design of input widgets for generate

> **From v2.0 onward, the language-side explicit specification is not the
> `widget.*` types but the `@ui(...)` hint + the primitive type `color`
> (normative: [`reference/language.md`](../../reference/language.md) §7).
> The type-constructor notation and `.get()` in §6 of this document were abolished.
> The descriptor format is unchanged, and the descriptor specification
> in §1-§5 of this document remains in force as-is (issue #40 retired recipe.json; the descriptor is its successor).
> For user-defined widgets not among the fixed kinds (`@ui(custom, ...)`) see
> [`10-custom-widgets.md`](10-custom-widgets.md).**
>
> Status: Implemented (deterministic specification via explicit widget types +
> generate support for checkbox / list / image / color / color chart. Inference removed).
> Prerequisite materials: [`03-json-format.md`](03-json-format.md) §4 (descriptor),
> [`02-architecture.md`](02-architecture.md) §7.2 (param is the sole source of information for UI generation).

---

## 1. Background and issues

The `/generate` page automatically generates a form from the descriptor's `params`. Previously,
JS inferred the widget from `type.kind` (str / int / enum / ...), and for colors and images
it relied on **heuristics based on parameter names, default values, and consuming input names**
(for colors, parsing names and default values; for images, extensions, class names, and input names).
Problems:

1. **Inference depends on names** — a field that should really be a color, such as
   `bg: str = "#000000"` (whose consuming widget is a COLOR widget), does not become a color UI
   unless its name contains `color`.
2. **The prompt shape for checkbox / list breaks** — even if a compiled default value is
   correct, when a raw input value is patched in without conversion:
   - list: in the ComfyUI API a raw array means a "link `[id, slot]`", so a
     literal list must be wrapped as `{"__value__": [...]}` (03 §2.2-7).
     If JS patches the collected array as-is, runtime validation rejects it.
   - bool-enum (a widget that absorbs a 2-value COMBO such as `enable`/`disable` into bool):
     in the language it is `bool`, but in prompt/workflow the string `"enable"` etc. is correct
     (01 §3.2.2). Constant literals are converted during lowering, but **param default values and
     bool values coming from generate are not converted**, so `true` ends up in the prompt and
     server validation (combo values must belong to the options) rejects it.
3. **Compatibility with workflow.json** — `widgets_values` is a position-dependent array, and
   adding "a composite widget used only for generate" shifts the order, so when opened in the GUI
   the values of all widgets are assigned shifted backward and break (§4).

## 2. Policy: decide by declaration alone (no inference)

Inference from names, default values, consuming class names, etc. was removed. The control kind is
decided by (a) the explicit widget type (§6) taking top priority, and (b) otherwise solely by
the mapping from the declared type (kind). The descriptor param `type` conveys exactly that:

| Field | Meaning |
|---|---|
| `kind` | Declared type kind (`bool` / `color` / `str` / `int` / `float` / `seed` / `enum` / `list`) |
| `widget` | Control kind (`checkbox` / `color` / `file` / `select` / `slider` / `number` / `text` / `seed` / `list`) |
| `on` / `off` | On/off strings of a bool-enum (only when identical at all use sites; needed to encode the value) |
| `format` | Output format for color (the `.to_str(fmt = ...)` specification; unspecified means `"hex"`) |
| `media` | File kind (`"image"` / `"audio"` / `"video"` / `"file"`) |
| `element_widget` | Widget for list elements (`"color"` / `"file"`). The element kind is the existing `element_kind` |

Mapping from the declared type (when there is no explicit widget type):

- `bool` -> checkbox (if `bool_map` is identical at all use sites, include `on`/`off`)
- `enum` -> select / `str` -> text / `seed` -> seed
- `int` / `float` -> slider if a range (min/max) exists, otherwise number
- `list<T>` -> list editor (`list<bool>` is a checkbox per element)

Override by explicit widget type:

- **checkbox**: `widget.checkbox` (on/off encoding follows the same rules as for declared types)
- **color**: `widget.color` (color picker; the output format is §6's `.to_str()`)
- **file / media**: `widget.image` / `widget.audio` / `widget.video` /
  `widget.file`; list versions are `widget.image_list`, etc.
- **color chart**: `widget.color_chart` (swatch input per element)
- **slider / number / select / text / list**: explicit versions of the mapping from declared types

JS displays based only on the descriptor's `widget` / `media` / `element_widget`
(there is no fallback inference).

## 3. Widget correspondence table

| Language param type | Descriptor `kind` | `widget` | Generate control | prompt.json value | workflow.json `widgets_values` |
|---|---|---|---|---|---|
| `bool` -> BOOLEAN widget | `bool` | `checkbox` | checkbox | `true` / `false` | `true` / `false` |
| `bool` -> bool-enum widget | `bool` | `checkbox` + `on`/`off` | checkbox (on/off words in the label) | String such as `"enable"` | Same string |
| `widget.color` (cannot be connected without `.to_str()`) | `color` + `format` | `color` | Text + native color picker | Format of `.to_str(fmt)` (default hex) | Normalized hex (frontend COLOR widget format) |
| `str` -> multiline STRING | `str` + `multiline` | `text` | textarea | String | String |
| `DynamicEnum` -> COMBO | `enum` | `select` | Dropdown | Selected string | Selected string |
| `widget.image` etc. -> COMBO / STRING | `enum` / `str` + `media` | `file` | File selection + upload + preview | File name | File name |
| `int` / `float` (with range) | `int` / `float` | `slider` | slider + numeric field | Number | Number |
| `int` / `float` / `seed` | `int` / `float` / `seed` | `number` / `seed` | Numeric field (+ 🎲 / randomize) | Number | Number (+ `"randomize"` when control_after_generate) |
| `list<T>` -> list widget | `list` | `list` | Per-element editor | `{"__value__": [...]}` | Raw array `[...]` |
| `widget.color_chart` | `list` + `element_widget:"color"` | `list` | color chart (row of swatches) | `{"__value__": ["#...", ...]}` | Raw array |
| `list<bool>` / `widget.list<bool>` | `list` + `element_kind:"bool"` | `list` | Per-element checkbox | `{"__value__": [true, ...]}` | Raw array |
| `widget.image_list` etc. | `list` + `element_widget:"file"` + `media` | `list` | Per-element file selection/upload/preview | `{"__value__": ["a.png", ...]}` | Raw array |

Responsibility for conversion to prompt:

- **At compile time** (`comfyc-emit`): the schema-bearing emit path
  (`to_prompt_json_with_schema`) looks at the consuming widget's `bool_map` and
  converts param values (defaults or substituted input values) to on/off strings.
  Lists are wrapped with `__value__` as before. Because every run recompiles with
  input values (issue #40), the same path handles both the defaults compile and runs.
- **Values normalization** (`comfyc-graph::lower::parse_param_values` + the web run
  path): input values are validated against declared types/ranges; color values are
  normalized to hex, list values become element sequences, and seed
  `control:"randomize"` is rolled by the server. Conversions are then applied by the
  compile path above according to the descriptor (no JSON patching).

## 4. Problems and countermeasures for workflow.json compatibility

`widgets_values` is a **position-dependent array in declaration order** and has no names. Therefore:

1. **The number of elements must not be changed**. Even if a generate-only widget (a swatch or a composite
   input) is added, it is a **display form** of a value under the "1 param = 1 widget input" rule,
   not an increase or decrease of entries. A color chart (per-element editing of a list) also
   remains a single list-value entry.
2. **The order must not be changed**. Emit keeps the existing rule of assembling in the schema's
   `input_order` order (including insertion of `"randomize"` for `control_after_generate`).
3. **The JSON type of the value must match what the widget expects**. For bool, a string in the bool-enum
   case; a hex string for COLOR; a raw array for list (no wrapping in workflow).
   Align with the existing conversion rules of `graph_const_to_widget`.
4. **A widget that cannot be represented occupies its position as empty**. Socketless
   object widgets such as CURVE are not yet supported by either the language or generate, and in workflow
   a `null` placeholder is inserted (an existing policy to prevent position shifts).
   Whether the frontend safely handles `setValue(null)` is an unverified known risk, stated
   here as outside the scope of generate widgets.
5. **Link inputs (including autogrow expansion) are out of scope for params**. A `list<T>` param cannot be passed
   to an AUTOGROW input and can only be written as a literal (language specification; the list editor's
   target is list-value widgets only). This constraint is also unchanged in the descriptor.

## 5. On compatibility

This project is in unreleased development, and has no fallbacks for backward compatibility
(old heuristics for old recipes, redundant fields for old JS, etc.).
The descriptor contains only fields from the current specification, and values are deterministically
derived from declarations.

- When the same param is used for both a BOOLEAN widget and a bool-enum widget,
  the value formats in prompt are incompatible (bool or string). In that case, do not include `on`/`off`
  and leave the value as bool (no ambiguous conversion). The workflow side is converted per use site,
  so that side is correct.

## 6. Explicit widget types (deterministic specification)

Inference depends on names, default values, and consuming sites, so the same declaration
can display differently. Therefore an explicit widget type is provided on the language side so that
**the declaration determines the control as-is**.
Parameters of plain types are also decided by the §2 mapping (depending only on the declared type), with no inference:

```chanpuru
pub graph g(
    outline: widget.checkbox<bool> = true,          // checkbox
    tint: widget.color = "#ffffff",                 // color control (hex)
    src: widget.image = "photo.png",                // image file selection
    pal: widget.color_chart = ["#ff0000", "#00ff00"], // color swatches (row of swatches)
    level: widget.slider<float<0.0..=1.0>> = 0.5,   // slider
    count: widget.number<int> = 3,                  // numeric field
) -> Image { ... }
```

- Syntax: both the abbreviated form `widget.<kind>` (the inner type is determined by the kind) and
  `widget.<kind><type>` are supported. Kinds are `checkbox` / `color` / `color_chart` /
  `image` / `audio` / `video` / `file` / `select` / `slider` / `number` /
  `text` / `list` / `image_list` / `audio_list` / `video_list` / `file_list`.
- A widget-type value can be used as-is as the inner type (transparent wrapper); when it must be made explicit
  at a use site it can be extracted with `.get()`. Both are the same value, and `.get()` is
  the identity (takes no arguments).
- Validation (CCP0317): kind/inner-type combinations (e.g. `widget.checkbox<str>`),
  omitted type arguments for `slider`/`number`/`list`, and default values that do not match the kind
  (a string that is not a color, extension mismatches, etc.) are rejected at compile time.
- In the descriptor it is recorded as `Param.widget` (kind name), and emit overrides the mapping from the declared type
  (§2) with the kind specification to decide `widget` / `media` / `element_widget` /
  `format`. There is no fallback inference in the generate-side JS.

### The color output format is decided on the chanpuru side

There are multiple string formats for colors, such as `#ffffff` / `0xffffff` / `hsv(...)`.
The widget side does not infer or automatically convert formats; instead, **at the use site call
`.to_str(fmt = ...)` to declare the format** (unspecified means `"hex"`):

```chanpuru
let overlay = n.TextOverlay(color = tint.get().to_str(fmt = "0x"), ...)
```

- A `widget.color` value is a color value type; there is no implicit conversion to string
  (passing it to a string widget without `.to_str()` is a type mismatch).
- The format name must be a compile-time constant string. Supported formats are
  `hex` / `hex_alpha` / `0x` / `0x_alpha` / `rgb` / `rgba` / `hsv` / `hsva`.
- Editor hints: the LSP / Web editor proposes members from the receiver's type
  (`tint.` -> `get` / `to_str`, `tint.get().` -> `to_str`, other `widget.*` types
  -> `get` only). After `.to_str(` the `fmt` argument name is a candidate, and after `fmt = "` the format names
  are candidates, and method names, `fmt`, and format values have hover and signature help
  (implemented in the `features` of `comfyc-lsp`; the language specification is
  [`01-language.md`](01-language.md) §5.10).
- Lowering records the format at the use site (`InputValue::Param.format`) and at the parameter declaration
  (`Param.format`). Using the same parameter in different formats is
  CCP0317 (ambiguous declarations are not allowed).
- The generate color picker only edits normalized hex; conversion is performed by
  emit (both defaults and values compiles) according to the descriptor's
  `format` (deterministic conversion derived from the declaration).
- workflow.json `widgets_values` contains the normalized hex expected by the frontend COLOR widget
  (the `.to_str` format is prompt-only).

## 7. Implementation locations

| Crate / file | Content |
|---|---|
| `comfyc-graph` | Color parsing/formatting, lowering of explicit widget types (`.get()` / `.to_str()`) |
| `comfyc-typeck` | `Ty::Widget` / `Ty::Color`, CCP0317 validation, type checking of `.to_str()` |
| `comfyc-emit` | Descriptor `widget` / `on` / `off` / `media` / `element_widget` / `format`, schema-bearing prompt emit |
| `comfyc-client` | HTTP/WS client only (JSON patching removed by issue #40) |
| `comfyc-graph` | values parsing/validation (`parse_param_values`), default substitution (`lower_file_with_values`) |
| `comfyc-web` (`generate.html`) | Display exactly as in the descriptor, color chart swatches, list bool checkboxes, bool labels, color picker |
| `comfyc-cli` / `comfyc-web` (`main.rs`) | Use of schema-bearing prompt emit |

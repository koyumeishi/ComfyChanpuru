# 10. User-defined widget (custom widget) design

> Status: Foundation implemented (branch `feat/custom-widgets`).
> `@ui(custom, plugin = "...", ...)` + the generate JS plugin registry + sidecar delivery.
> Also added the declarative new controls `@ui(textarea)` / `@ui(radio)` / `@ui(tags)`.
> Plugins are fixed to run only what the user has installed into the plugin directory of their own
> volition, and embedding into distributed artifacts was rejected (§5; issue #40 retired
> recipe.json, so the descriptor carries only the plugin id/options).
> Prerequisite materials: [`08-generate-widgets.md`](08-generate-widgets.md) (descriptor specification,
> workflow compatibility), [`03-json-format.md`](03-json-format.md) §4 (descriptor),
> normative: [`reference/language.md`](../../reference/language.md) §7.4.

---

## 1. Background and issues

ComfyUI custom nodes have many UIs that cannot be expressed with standard widgets
(curve editors, gradient editing, mask/bounding-box drawing,
2D pads, tag input, segmented choices, etc.). These are handled by node
frontend JS (LiteGraph widgets / DOM widgets), and the substance of the values is the
`widgets_values` / prompt input values.

To handle equivalent functionality in this project, there are the following three places to put things:

1. **Language side** — `@ui(...)` hints (existing; fixed list of kinds)
2. **Recipe descriptor** — `type.widget` etc. deterministically derived by the compiler
   (08 §2; inference already removed)
3. **Generate page** — JS that draws based on the descriptor

A "user-defined widget" means making it possible for a control that exists as a fixed kind in none of
these three layers to be written in JS by the user (or an LLM) and plugged in.

## 2. Options considered

### 2.1 Bring in ComfyUI custom-node JS as-is — Rejected (for now)

ComfyUI custom UIs are implemented by JS under `/extensions/<node pack>/` being
loaded when the frontend starts and hooking node creation, configuration, and serialization via `app.registerExtension()`
(`onNodeCreated` / `configure` / DOM widget `serialize`, etc.).

Reasons it cannot be reused as-is:

- **Runtime infrastructure dependency**: it presupposes the ComfyUI frontend (LiteGraph canvas,
  node object lifecycle, the `api` module), whereas this project's generate page is a "form that draws a list of descriptor params"
  and has no graph canvas. Reusing it would require embedding the entire frontend
  or writing an equivalent compatibility layer, and would also incur the cost of following ComfyUI versions.
- **Difference in value-passing form**: custom widget values include node-specific
  objects (e.g. CURVE point-sequence objects) stored in `widgets_values` as-is.
  The conversion that turns such a value into a form that can be safely substituted as a prompt input value
  differs per node, so it does not become a common foundation.
- **Difference in trust boundary**: custom-node JS is code of a "package installed on the server", and ComfyUI
  itself trusts and executes it.
  A `.chanpuru` recipe, by contrast, is a distributable, shareable artifact, and unconditionally executing embedded JS
  in the generate page's origin when a shared recipe is opened creates a path by which merely opening it can hit server APIs (`/api/run`, etc.) (§5).

However, the direction of "redefining a thin compatibility layer" is viable. This design's plugin API is
the ComfyUI DOM widget contract (draw into `element`, notify value changes,
respond to externally set values) cut out to be independent of LiteGraph.

### 2.2 Only add declarative controls — Partially adopted

Fixed kinds such as `@ui(textarea)` / `@ui(radio)` / `@ui(tags)` are safe and
verifiable, and worth filling in common forms first. However, drawing-oriented controls
(curves, masks, 2D pads) would require adding a built-in per kind, and in the end
porting each custom node's UI to this project side would continue indefinitely.
Fixed kinds are positioned as "the first group of plugins implemented on top of the foundation".

### 2.3 JS plugin registry + sidecar delivery — Adopted

Use the existing three layers as-is as the foundation, and draw unknown kinds with
**JS registered in a registry on the generate page**.

- The language only writes `@ui(custom, plugin = "<id>", <option> = <compile-time constant>, ...)`, and
  the declared type and default value remain as before (the §2 mapping of 08 applies unchanged).
- The compiler puts `widget: "custom"`, `plugin: "<id>"`, and
  `options: {...}` into the descriptor (`kind` / ranges / `on` / `off` / `format`, etc. are unchanged).
- A plugin's substance is a single JS file (`<id>.js`), distributed in the `widgets/` directory directly under the recipe search root or directly under the Recipe location (§4).
- The plugin API consists only of "a set of functions for editing values" and has
  no knowledge of network, graphs, or prompts (§3).
  Give an LLM the API contract and a template, and it can generate
  equivalent UI without Rust changes. This corresponds to the aim that "if the foundation is in place to a degree,
  the work can be handed off wholesale to an LLM".

## 3. Plugin API (v1)

A plugin is loaded as a classic script and only registers itself at load time
(drawing happens per param). It has the same "register first, used later" form as ComfyUI extensions,
but the registration target is this page's registry rather than `app.registerExtension`.

```js
// widgets/xy-curve.js
ComfycWidgets.register("xy-curve", function mount(el, ctx) {
  // el: container element dedicated to the plugin (created inside the param card)
  // ctx.value: current value (see "Value domain" below; treat as read-only)
  // ctx.options: JSON object synthesized from the extra arguments of @ui(custom, ...)
  // ctx.descriptor: the param type descriptor (kind / min / max / options, etc.; read-only)
  // ctx.name: parameter name
  // ctx.onChange(v): call when the value changes; the host validates and accepts it (§3.2)
  // return value: { setValue(v), destroy() } (optional, but setValue is recommended)
  //   setValue(v): called when the host replaces the value, e.g. applying a preset or reusing history
  //   destroy(): called when the form is rebuilt (for removing event listeners, etc.)
});
```

Registration only looks at id validation (format in §6 below) and the presence of the function,
and on violation warns and ignores it. Re-registering the same id is last-wins
(to make replacement during development easy; scripts are cached per page load).

The registered value may be either the mount function itself or an entry object of the form `{ mount, ... }`
(when it has additional public points; e.g. the color picker's `openPicker`, §11).
`ctx.api` is the host API bridge; see §10 for details.

### 3.1 Value domain = declared-type values

The values a plugin handles are **the declared-type values themselves**, and
prompt/workflow-level encoding is performed by the host and the compile/emit path as before:

| Declared type | Value passed to/from the plugin | Host-side encoding (as before) |
|---|---|---|
| `bool` | `true` / `false` | At bool-enum use sites, to `on`/`off` strings |
| `int` / `float` / `seed` | Number | As-is |
| `str` / `DynamicEnum` / enum | String | As-is |
| `color` | Color string (normalized hex recommended) | To the `.to_str` / `.to_int` format |
| `list<T>` | Array (elements are T values) | Wrapped in `{"__value__": [...]}` |

In other words, a plugin is something that "changes the editing form of the default value" and
creates no new value types or new prompt fields.
This is the basis of workflow / prompt compatibility (§7).

### 3.2 Host-side validation

Values passed via `ctx.onChange(v)` are validated against the descriptor's `kind` before being accepted
(invalid shapes are discarded and the previous value is retained):

- `bool` must be a boolean only, `int` / `seed` an integer, `float` a finite number
  (within the descriptor's `min` / `max` if present)
- `str` / `enum` a string
- `color` a string parseable as a color
- `list` an array, with each element validated according to its element kind (`element_kind`)

Validation exists "to protect the prompt shape from plugin bugs and malice"; it does not
guarantee the UI-level validity of the plugin itself
(e.g. how many points a curve minimally needs is the plugin's domain).

### 3.3 Fallback

If a plugin cannot be loaded (file missing, script error, no registration), a plain input field
(bool is a checkbox, list is JSON text, etc.) that can directly edit the param's value remains.
"Even without a plugin, the recipe can be opened and the default value used as-is" is the minimum
condition for compatibility, and becomes the degraded form of a recipe that later lost only its plugin.

## 4. Plugin distribution and discovery

The v1 distribution unit is a **sidecar JS file**:

```text
<recipe-dir search root>/
  widgets/
    xy-curve.js          # id = "xy-curve"
  image-basic/           # Recipe location
    txt2img.chanpuru     # declares @ui(custom, plugin = "xy-curve")
    widgets/
      xy-curve.js        # widgets/ directly under the location is also searched
```

- Search order: for each recipe-dir root, `widgets/` directly under the root first, then
  the `widgets/` of Recipe locations under the root (in scan order). The first one found is used.
- Delivery is `GET /api/generate/widgets/<id>.js`,
  listing is `GET /api/generate/widgets` (`{"widgets": ["<id>", ...]}`).
- A plugin id must match the file name
  (`[a-z0-9][a-z0-9_-]{0,63}`; validated on both the language side with `CCP0317` and the server side).

Future extension candidates (not implemented in v1):

- **Importing ComfyUI-side custom-node JS**: implement the §2.1 compatibility layer
  on top of the plugin API (value-conversion adapters held on the plugin side).
  Consider together with support for socketless widgets (CURVE, etc.) in object_info.

Note that **embedding plugins into a distributed recipe artifact was rejected** (decision of 2026-12-14; recipe.json itself was later retired by issue #40).
Only plugins the user has installed into the plugin directory are execution targets (§5).

## 5. Trust and security

A plugin runs **as-is in the generate page's origin**
(loaded via `<script src>`). This is equivalent to how the ComfyUI frontend handles
custom-node JS.

Trust premise (decision of 2026-12-14):

- Execution targets are **only sidecar files the user has installed into the plugin directory of their own volition**
  (`widgets/<id>.js`; the recipe-dir is the range explicitly specified by `--recipe-dir` / `$COMFYC_RECIPE_DIR`).
  They are "code of the person who placed them" and are treated at the same trust level as `.chanpuru` files.
- **Embedding into a distributed recipe artifact is rejected**. A `.chanpuru` recipe is a
  distributable, shareable artifact (value data), and no path is created by which opening it executes arbitrary JS.
  A recipe that needs a plugin leaves the plugin body to user-side installation,
  and when it is absent, operates with fallback inputs (§3.3) — that is the only compatible form.
  For this reason there is no mechanism for "safely executing untrusted JS", such as a sandbox iframe.

Host-side defenses (implemented in v1):

- Plugin id format validation (triple-checked on the language side, server side, and JS side; path elements are not accepted)
- Size limit on delivered files (1 MiB) and `X-Content-Type-Options: nosniff`
- `onChange` value kind validation (§3.2). There is no path by which a plugin writes
  directly into host input elements

The host API bridge to plugins (§10), under this trust premise, is provided not as a sandbox but as
an "API surface that avoids needing to know server URLs or host internals".
Exposure of generic `fetch` is still not done (targets are limited to the existing proxies).

## 6. Language-side specification

`@ui(custom, plugin = "<id>", <option> = <compile-time constant>, ...)`:

- `plugin` is required and must be a string compile-time constant in the §4 id format.
- The remaining arguments are JSON-serialized as `options` to the plugin.
  Only compile-time constant literals may be written (strings, integers, floats, booleans, lists,
  records, negative numbers); variable references and expressions are `CCP0317`.
  Duplicate names are also `CCP0317`.
- A name `media` is also treated as an ordinary option
  (special handling for file kinds does not apply under `custom`). The plugin side interprets it.
- There is no restriction on the declared type (any type declarable as a graph parameter is fine).
  However, `@ui` itself remains graph-parameter-only as before.
- Default-value validation is as usual (e.g. a `color` default value must be a color).

```chanpuru
pub graph g(
    // Edit a flat point sequence [x1, y1, x2, y2, ...] in a curve editor
    @ui(custom, plugin = "xy-curve", width = 220, height = 80)
    curve: list<float> = [0.0, 0.0, 0.5, 1.0, 1.0, 0.0],
) -> Image { ... }
```

Declarative controls added alongside (built-ins; not via plugins):

| Kind | Required declared type | Generate display |
|---|---|---|
| `@ui(textarea)` | `str` | Multi-line text (treated the same as the widget `multiline`) |
| `@ui(radio)` | `DynamicEnum` | Segmented radio-button group |
| `@ui(tags)` | `list<str>` / `list<DynamicEnum>` | Chip input (add/remove) |

## 7. Compatibility (invariants)

Introducing custom widgets changes none of the following:

1. **prompt.json**: params are filled with the current values, and a run substitutes input
   values into the param table before recompiling and emitting (no JSON patching, issue #40).
   Plugin values enter as declared-type values, and encoding conversion is as before (§3.1).
2. **workflow.json**: the element count and order of `widgets_values` derive from the schema's
   `input_order`, and generate-only display forms do not increase or decrease entries (08 §4). A custom widget is likewise only a display form under "1 param = 1 widget input".
3. **descriptor**: the only additions are the three fields
   `widget: "custom"` / `plugin` / `options` and the `widget` values of the new kinds (`textarea` / `radio` / `tags`).
   `kind` and default values are as before; there are no `json_path` paths in the descriptor.
4. **Environments without the plugin**: generation works with default values as-is via fallback inputs (§3.3).
   Even when the side distributing the recipe cannot bundle the plugin, compatibility is not lost.

## 8. Implementation locations

| Crate / file | Content |
|---|---|
| `comfyc-graph` (`Param.custom_widget`, `valid_widget_plugin_id`) | The single source of truth for plugin id format validation. Lowering converts `@ui(custom)` to `CustomWidget { plugin, options }` |
| `comfyc-typeck` | Validation of `@ui`'s new kinds and `custom` arguments (CCP0317) |
| `comfyc-emit` (`recipe.rs`) | Reflecting `plugin` / `options` and the new kinds into the descriptor |
| `comfyc-web` (`recipes.rs`, `main.rs`) | `GET /api/generate/widgets` listing and `<id>.js` delivery |
| `comfyc-web` (`generate.js`) | `ComfycWidgets` registry, script loading, value validation, drawing of the new controls (textarea / radio / tags / custom), host API bridge (§10), delegation of the color picker to a plugin (§11) |
| `recipes/widgets/xy-curve.js`, `examples/custom_widget.chanpuru` | A real plugin example (canvas curve editor) and a declaration example. Delivered as-is from the default recipe-dir (`./recipes`) |
| `recipes/widgets/color-picker.js` | The color picker (former generate built-in) bundled as a plugin (§11) |

## 9. Future extension candidates

- Importing ComfyUI-side custom-node JS (§2.1 compatibility layer; value-conversion adapters held on the plugin side)
- Combinations of SOCKETLESS widgets (CURVE and other object values) with the language expression and plugins
  (within the range that preserves the §7 invariant "values stay declared-type values")
- Completion and hover for plugin definitions in the Editor (currently only the generate screen draws them)
- Additional methods of the host API bridge (upload, node details, etc.; the not-yet-provided parts of §10)

Note that embedding plugins into a distributed recipe artifact has already been rejected (§4/§5) and is not included among the candidates.

## 10. Host API bridge (`ctx.api`) details

For scenes where editing values alone is insufficient (choosing an image file, drawing a mask,
re-fetching choices from the server), a plugin receives as `ctx.api` an entry point to connect to the host's (comfyc-web's) existing proxies.
Because of the §5 trust premise, this is provision of an API surface rather than access control, and a plugin need not know internal
server URLs or endpoint names.

### 10.1 Provided in v1 (implemented)

| Method | Return value | Underlying path | Intended use |
|---|---|---|---|
| `api.server()` | Current ComfyUI server URL (trailing `/` removed) | The server input on the generate page | Baseline before building image URLs, etc. Made a function rather than a fixed value at mount time because the latest value is needed even after the server input changes |
| `api.listInputFiles(kind)` | `Promise<string[]>` (list of file names) | `GET /api/generate/input-files?server=&kind=` (reuses the host-internal cached fetch) | File-selection custom widgets (custom-layout pickers, etc.). `kind` is `image` / `audio` / `video` / `file` |
| `api.comboOptions(className, inputName)` | `Promise<string[]>` (choices) | `GET /api/generate/combo-options?server=&class=&input=` | Radio/picker widgets that fetch choices determined at runtime (checkpoint lists, etc.). Rejects on failure (the caller decides the fallback) |
| `api.viewUrl(filename, subfolder, type)` | URL string of `/api/view?...` | Host proxy to ComfyUI `/view` (existing path that avoids Origin 403) | Widgets with preview images (mask/bounding-box editors, before/after comparison, etc.). Builds the URL only; no network |
| `api.notify(message)` | None | Display on generate's status line | Warnings and progress from the plugin side. An entry point so the plugin need not touch the host DOM directly |

Not provided (intentional non-provision as of v1):

- Generic `fetch` and access to arbitrary URLs (targets limited to the existing proxies above)
- Direct POST to ComfyUI (submitting `/prompt`, image upload) — these are tied to the generation flow and
  history recording, so no path is created for widgets to do them on their own initiative.
  When a file-selection widget also needs upload, do the same operation as the host-side existing
  Upload UI (the file-param tool) by explicitly adding it as an additional `api` method (do not generalize it).

### 10.2 Future addition candidates (rough order)

1. `api.nodeInfo(className)` — node input/output details (types, ranges, tooltips) via the `/api/node` proxy.
   Needed to draw on the plugin side widgets whose inputs change with selection, such as DYNAMICCOMBO sub-inputs. Read-only.
2. `api.uploadImage({name, dataUrl})`, or an upload helper dedicated to file-selection widgets — needed for widgets that draw and write out images (masks, etc.)
   to return a name readable by `LoadImage`. Writes are limited to uploading to ComfyUI's
   input folder, and only the resulting file name is returned on success.
3. `api.theme` — a snapshot of CSS variable values such as panel / accent.
   Plugins can read these themselves since execution is same-origin, but if a convention of "matching the host appearance" is wanted
   when generating with an LLM, there is value in providing it.
4. Reference to generation results (`api.latestOutput()`) — for widgets whose initial value is the last generated image
   (img2img masks, etc.). Read-only, returning existing history data; execution (submit) authority is not granted.

All of them stay closed within "reads, and writes that return a value (a file name)", leaving prompt construction, submission, and history operations
as the host's (generate screen's) domain.

## 11. Migration of the color picker to a plugin

The color picker formerly built into generate (Oklch panel + hue bar,
circle+triangle, RGB/HSL/Oklch/CMYK fields, Alpha, EyeDropper) was
migrated to the bundled plugin `recipes/widgets/color-picker.js`.

- The popover's DOM construction, drawing, and conversion helpers are self-contained in the plugin file.
  Styles use the `.colorPop*` / `.colorSwatchBtn` /
  `.colorRow` classes held by the host's `generate.css` (because v1 plugins' sole use site is this page).
- The plugin has two public points: `mount` for single-color parameters and
  `openPicker(anchor, value, onPick)`, which opens the popover from a color swatch (`list<color>`).
  Registration uses the entry-object form `{ mount, openPicker }` (§3).
- Host-side delegation rule: a `color`-type parameter (kind `color`) first
  attempts the `color-picker` plugin's mount, and on success hides the fallback
  text input. When the plugin is absent (plugin directory not installed, etc.),
  only the hex text input remains, and clicking a color swatch guides the user via status to the plugin's absence.
  Tracking of `applyValues` (preset/history reuse) is done via `setValue` on the mounted instance.
- Values remain normalized hex as before, and `.to_str` / `.to_int` format conversion is unchanged.
- This is the first case of "reimplementing an existing built-in on top of the plugin API", and
  the next built-in migration (e.g. generalizing image file selection) follows the same delegation rule.

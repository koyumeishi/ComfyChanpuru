# ComfyChanpuru Progress Summary

> Last updated: 2026-12-28 (issue #40 compile-per-run / recipe.json retirement / presets. Former name ComfyFlow / `.cfl` / `cfl`)
> The normative language specification is [`../reference/`](../reference/README.md);
> see [`design/01-language.md`](design/01-language.md) for the v1 design history
> and [`design/07-roadmap.md`](design/07-roadmap.md) for the roadmap.

## Project Overview

A toolchain that describes ComfyUI node graphs (workflow.json) in the typed
programming language `.chanpuru`, type-checks them with LSP, and compiles them
to `prompt.json` / `workflow.json` and, for generation apps, a descriptor (issue #40).

- Language name: **ComfyChanpuru**, extension `.chanpuru`, CLI `comfyc`
  (renamed 2026-12-10. Formerly ComfyFlow / `.cfl` / `cfl`. LSP is `comfyc-lsp`,
  Web is `comfyc-web`, crate prefix is `comfyc-`, diagnostic codes are `CCP0xxx`,
  the environment variable is `$COMFYC_OBJECT_INFO`, and legacy `$CFL_OBJECT_INFO`
  is also accepted for migration.
  Extension `.chanpuru` was chosen based on collision research (`.cfl` = IMVU product file,
  `.ccp` = used for three purposes); see design/01-language.md section 6 for details.
  Exception: the sample input image `cfl_test.png` keeps its old name because it is
  the actual filename on the ComfyUI/input side)
- Top-level declarations are `pub graph` (entry point) and `fn` (helper), plus
  file-scoped immutable constants `const` (no mutable globals)
- Output combines an implicit root (collection of output node calls) with a trailing expression return
- Final goal: a non-graph generation application with the language built in

## Repository Layout

| Crate | Role |
|---|---|
| `comfyc-schema` | `/object_info` normalization (type model, fingerprint, bool-enum absorption) |
| `comfyc-syntax` | lexer / rowan CST / AST lowering, range expression `a..b`, raw string |
| `comfyc-typeck` | type checking + constant evaluation (single pass), diagnostic codes CCP0xxx |
| `comfyc-graph` | AST to GraphIR lowering (CSE, unreachable pruning), autogrow expansion |
| `comfyc-emit` | prompt.json / workflow.json / descriptor output |
| `comfyc-fmt` | formatting via AST printer (idempotent) |
| `comfyc-cli` | `comfyc` binary (check/compile/run/fmt/nodes sync) |
| `comfyc-lsp` | LSP server (diagnostics, completion, hover, go-to-definition, formatting) |
| `comfyc-client` | ComfyUI API client (submit/history/WS progress) |
| `comfyc-web` | Web UI (ComfyChanpuru editor + ComfyUI execution `/`, recipe generation form `/generate`) |
| `comfyc-project` | loading and composing multi-file projects (module resolution, `pub` visibility) |
| `comfyc-dirs` | fixed directory resolution (OS-standard defaults, env/config overrides) + access policy + optional MXC layer |
| `comfyc-wasm` | compiler as a dependency-free WebAssembly module for the GitHub Pages editor (`webapp/`) |
| `comfyc-licenses` | third-party license collection for binary distribution (THIRD_PARTY_LICENSES.txt / licenses.json / CycloneDX SBOM; see licensing doc) |

Fixtures:

- `docs/fixtures/object_info.json` — schema obtained from a real ComfyUI (1114 classes)
- `docs/fixtures/workflows/` — 17 real workflows (16 blueprints + default_workflow).
  Tests verifying workflow generation from the official blueprints for
  GLSLShader / ResizeImageMaskNode (both using `COMFY_DYNAMICCOMBO_V3`) are in
  `crates/comfyc-cli/tests/templates.rs`
- `examples/classical_upscale.chanpuru` — example of a classical processing graph verified on a real server

## Verified Milestones

- **The M0-M5 foundation is implemented.** See [`design/07-roadmap.md`](design/07-roadmap.md) for details.
- Ran a classical processing graph on real ComfyUI (CPU, embeddable Python) and
  confirmed an exact match in the 32x32 output and workflow.json shape (blocker A resolved).
- Confirmed WebSocket progress display for `comfyc run` on a real server (falls back to history polling when the connection fails).
- All workspace tests pass (`cargo test --workspace`, 369 tests as of the 0.1.0-beta.1 freeze; recount from the `test result` lines).

## Compile-per-run, recipe.json retirement, and presets (Issue #40, 2026-12-27/28)

Design record: [`design/13-compile-per-run.md`](design/13-compile-per-run.md).

- **Language**: `lower_file_with_values` / `lower_decl_with_values` /
  `parse_param_values` substitute input values into the param table while keeping
  `Value::Param` identity intact (color `.to_str`, autogrow, seed). Param references
  in const contexts (`if` / `for` / ranges / const ops / f-string / `.len` / index)
  are generalized from bool-only to all types (defaulted params only; missing default
  is CCP0314). The bool-toggle `variants` machinery (`GraphVariant`, `variants`,
  `generate_variants`, `overrides`, `MAX_TOGGLE_PARAMS`) is removed.
- **emit**: `recipe.rs` renamed to `descriptor.rs`; `to_descriptor` returns only
  `params` + `outputs` + `meta` (no graph, `json_path`, `variants`, or source text).
  `to_recipe_json*` is gone. `comfyc-client` shrinks to the HTTP/WS client.
- **web**: `POST /api/generate/run` substitutes values and recompiles the `.chanpuru`
  per run (preview = compile only); `GET /api/generate/recipes/<id>` returns the
  descriptor; `examples/` was renamed to `presets/`; `POST /api/patch` and the recipe
  JSON paths are removed. Store v2 is `{version: 2, presets, history}`; library CRUD
  was renamed to `/api/generate/presets`; history records `{target, values, outputs}`
  and restore recompiles. Handoff carries `{source, graph, server, projectDir}`;
  Editor Artifacts drops the recipe tab; Generate forms come from the descriptor and
  no longer distinguish structural params.
- **external API**: `library:` and inline recipe JSON are retired; `recipeRef` is
  `tree:` only, inline `source` is gated by `--allow-inline-source`, and prompt
  generation uses the same values → recompile path.
- **CLI**: `compile --recipe` is removed; `run --set name=value` (repeatable) and
  `run --values <file>` compile with substituted values. `comfyc extract` handles
  workflow.json only.
- **docs/examples**: in-repo `*.recipe.json` and `examples/` presets were cleaned up;
  design docs 00/01/02/03/05/07/08/09/10/11/13 and user docs describe the descriptor
  and preset model. Remaining open points are listed in design 13 §15.

## Named enum types and `include_str` (Issues #49, #62, 2026-12-30)

- **Named enum types (#49)**: `enum Name { A, B, ... }` top-level declaration
  (lexer/CST/AST/fmt). Variants are plain strings; `Name.Variant` is a constant
  string typed as the enum. Enum types resolve in the type namespace of the
  declaring file (dotted type names stay abolished; cross-module variant values
  are usable via `lib.Name.Variant` with `pub enum`, rewritten at merge).
  Enum-typed `graph` params become selectors: `Param.enum_options` → descriptor
  `{kind: "enum", options}`; run values outside the variants are CCP0302;
  enum params connect to combo widgets whose candidate set is a superset of the
  enum (`spec.rs`). Diagnostics: unknown variant CCP0306, duplicates CCP0206,
  non-pub cross-module enum CCP0205 / missing CCP0202.
- **`include_str("...")` (#62)**: the project loader resolves
  `include_str("<relative path>")` at load time, relative to the `.chanpuru`
  file containing the call, and replaces the call with the file's UTF-8 text as
  a string literal (≤ 1 MiB; absolute paths and paths escaping the file's
  directory are rejected; all failures are CCP0204). Single-file analysis
  (WASM editor without project dir) reports CCP0204. `use` + `pub const`
  stays the way to share values between `.chanpuru` files; text assets such as
  prompts are embedded with `include_str`.
- **Rejected**: #50 (struct) — record literals/types already cover named
  packaging and struct-typed graph params cannot be UI inputs (CCP0315);
  #60 (`#[...]` attributes) — v2 deliberately has the single `@attr(...)` form
  and `@ui(slider, step = 8)` + `int<1..=100>` already expresses the example.

## Refined types abolished, ranges move to `@ui` (Issue #60 reopened, 2026-12-31)

Supersedes the "#60 rejected" note in the previous section.

- **Investigation**: refined types (`int<...>`, `float<...>`, `str<len...>`)
  had no practical use outside `graph` parameters — shipped examples used
  them only as widget-domain configuration, and the internal uses existed
  only as synthetic tests (one of which actually blocked flat-`int` params
  from flowing through annotated `let`s). So the syntax is abolished
  outright rather than kept as an internal-only feature.
- **Removal**: CST/AST `Refined` + `Refinement`/`NumLit`/`CmpOp`, typeck
  `Ty::Refined*` (assignability/subset/range-check machinery), graph
  `param_declared_range`, fmt/LSP type formatting. The old spelling is a
  syntax error (CCP0101). Widget-schema range checks (CCP0307) are
  unaffected.
- **`@ui(range = min..=max)`**: new `@ui` argument parsed in typeck
  (CCP0317 for malformed/non-numeric bounds, int/float only) and lowered in
  comfyc-graph (`ui_param_range` → `Param.min/max/max_exclusive`, feeding
  the existing descriptor intersection and run-value validation).
  `@ui(slider)` now requires `range = ...`; an out-of-range default is
  CCP0307. Examples (`recipe_params`, `ui_showcase` + regenerated workflow,
  web/LSP/graph/typeck tests) migrated.
- **Not adopted**: the `#[widget(...)]` spelling from #60. v1's second
  attribute form was arg-less `#[name]` only; v2's single `@attr(...)`
  form stays, with range/step gathered under `@ui`.

## Fixed directories, access restrictions, containers, WASM editor (2026-12-16)

Design record: [`design/12-dirs-sandbox-containers.md`](design/12-dirs-sandbox-containers.md);
user guide: [`../human/deployment.md`](../human/deployment.md).

- **Fixed directories** (`comfyc-dirs`, shared by CLI/Web/LSP): the user
  directory now also contains `lib/` (default module search), `inputs/`
  (reusable input assets), and `outputs/` (locally saved run results).
  Every directory resolves as flag > `COMFYC_*_DIR` env > `config.json`
  key > OS-standard default, with the source recorded. Settings dialogs
  show all paths with Open buttons and can change Library/Recipes/Inputs/
  Outputs live (`GET`/`POST /api/dirs`, `GET /api/open-directory`);
  Generate file params gained an input-asset picker, Editor results and
  Generate history gained "Save to outputs", `comfyc run` defaults to the
  fixed outputs dir, and `comfyc dirs [--open <kind>]` prints/opens them.
- **Access policy layer 1** (`comfyc-web --restrict-fs` /
  `COMFYC_RESTRICT_FS=1`): reads/writes limited to configured directories,
  ComfyUI servers limited to loopback + configured ones; out-of-policy
  project/lib requests are rejected or clamped. Audit fixes: ext-API
  temp cleanup containment check, fingerprint walk symlink-cycle guard.
- **Access policy layer 2 (experimental)**: `--mxc` re-launches the
  process under Microsoft Execution Containers (MXC) via the optional
  `mxc-sdk` feature (Windows), fail-closed with an explicit
  `--mxc-fallback` opt-out; the same policy is exportable as MXC schema
  1.0.0 JSON (`AccessPolicy::to_mxc_policy_json`).
- **Docker**: `Dockerfile` (multi-stage source build), 
  `Dockerfile.distroless` (CI musl binaries on Distroless), `compose.yaml`
  (GHCR image, data volume, token required), and
  `.github/workflows/container.yml` (release-only reusable workflow called
  from `release.yml` after the test gate; musl → GHCR with attestations;
  source image smoke-tested on each container run; PRs/main never build).
- **GitHub Pages WASM editor**: `crates/comfyc-wasm` is a
  dependency-free `extern "C"` compiler module so the plain
  `wasm32-unknown-unknown` build suffices; `webapp/` + `pages.yml`
  deploy a single-file `.chanpuru` → `workflow.json` editor.

## User Directory, Color Picker v3, and Tab Operations (2026-12-15)

Feedback responses:

- **User directory**: Prepare OS-standard per-user areas as the base for
  `comfyc-web` settings and state (`--user-dir` / `$COMFYC_USER_DIR`; default is Windows
  `%APPDATA%\ComfyChanpuru`, macOS `~/Library/Application Support/ComfyChanpuru`,
  Linux `$XDG_CONFIG_HOME/ComfyChanpuru`). At startup, prepare under it `config.json` (settings file),
  `object_info.json` (synced schema), `data/` (generate store),
  `projects/` (default project), and `recipes/` (user recipes and widgets).
  The default project is resolved in the order `--project-dir`,
  then `$COMFYC_PROJECT_DIR`, then `projectDir` in `config.json`, then `projects/`.
  Changes via `POST /api/project` are saved to `config.json` and restored on restart.
  If legacy `./.comfyc-web/generate-store.json` exists, it takes priority (so history is not lost in migration).
- **Color picker v3** (`recipes/widgets/color-picker.js`): Changed the default surface to the HSV
  saturation x value square, and made the Oklch surface match between displayed color and click result via
  CSS Color 4 chroma reduction (an independent implementation that binary-searches saturation toward the sRGB gamut
  at the same lightness and hue). Only the visible surface is drawn, the hue strip and hue ring
  bases are cached, and drag redraws go through rAF. Numeric fields apply on commit.
  Added a recently used colors row, an alpha checkerboard, placement at measured size,
  and acceptance of `#rgba`, space-separated `rgb()/hsl()`, and `oklch()`.
  Design references: MDN / CSS Color 4 / oklch.com (no code copied).
- **Editor tabs**: Close a tab on middle click (mousedown button===1)
  (some environments did not fire the previous auxclick-only handling because of autoscroll).
  Fixed a bug where the Untitled created when closing the last tab inherited the old buffer
  (`activateTab` buffer sync was copying old contents into the new tab).

## Scope, `if` Expressions, and Introduction of `const` (2026-12-14)

Unified the language scope rules to lexical scoping (Rust-style, prioritizing practicality):

- Every block is a scope, and `let` binds in the current block
  (shadowing). The previous rules — a constant-condition `if` branch leaking outward, and
  rebinding updating the nearest outer binding — are abolished. A `for` body also becomes a new scope
  per iteration (accumulation across iterations is not possible).
- Express conditional value substitution with an `if` expression (`let x = if c { ... } else { ... };`
  `else` is required, `else if` chains are allowed, and the branch trailing expression is the value).
- Accumulation across iterations uses Rust-style `let mut` plus assignment statements (`x = ...;` only targets a `let mut`
  binding; violations are CCP0107). List accumulation uses concatenation `+` (`acc = acc + [elem];`).
- There are no global variables; file-shared values are represented by immutable `const`
  (initializer must be a compile-time constant only. `pub const` can be referenced via module-qualified names).
- Migrated `examples/recipe_toggle.chanpuru` / `helpers.chanpuru` and related tests and docs.

## Round 29 Results and One-Way Compilation (Afterwards)

In Round 29, decompile to compile round-trips passed for 15 real workflow fixtures
(14 blueprints + default_workflow).
Afterwards, we decided **round-trips (decompile) are unnecessary**, removed them, and
simplified to one-way compilation from `.chanpuru` to JSON (see "One-Way Compilation" below).
Of the knowledge gained from round-trip verification, the following remains on the language side.

1. **Schema representation for AUTOGROW / DYNAMICCOMBO / socketless** (`comfyc-schema`)
   - Treat `COMFY_AUTOGROW_V3` as the language's `list<element type>`, and
     convert it during lowering to expanded names such as `images.image0`.
   - Treat `COMFY_DYNAMICCOMBO_V3` as an Enum of choice keys.
   - Treat `socketless` inputs (JS editor inputs such as CURVE/COLOR) as widgets, and
     omit default objects that cannot be represented, leaving them to server defaults.
2. **Handling of empty-candidate Enums**
   - A COMBO with no candidates (CustomCombo choices, loaders with no files placed, etc.) is
     treated as dynamic candidates and value checking is skipped (no CCP0306).

## One-Way Compilation

- Removed the `comfyc decompile` command, the `comfyc-decompile` crate, and round-trip tests.
  Existing workflows are expected to be migrated by an LLM or similar writing `.chanpuru`; the product
  specializes in one-way compilation from `.chanpuru` to JSON.
- Added `compile --debug-map` for debugging.
  It outputs a correspondence table (`<stem>.debug-map.json`) listing, per step in topological order,
  node id, class, source variable name, and input origins, so steps can be traced by pseudo-execution.
- Implemented raw strings (`r"..."` / `r#"..."#`) as multiline strings.
  See [`human/faq.md`](../human/faq.md) for details.

## Known Limitations and Remaining Work

- **DYNAMICCOMBO / DYNAMICGROUP sub-inputs can be expressed with dotted argument names.**
  Write them as `size_mode.width = 512`, `loras.0.strength = 0.8`, and
  missing required sub-inputs are CCP0508/CCP0511 (suppressible with `@allow`), while
  sub-inputs with defaults are filled in at emit time. In recipes, sub-input params carry a `variant` condition, and the generation form
  switches display based on the parent param's choices. MATCHTYPE outputs follow the linked input's type.
- **AUTOGROW validation centers on GLSLShader.** Across all fixtures, AUTOGROW/DYNAMICCOMBO appear in
  60 or more nodes, but the only form explicitly validated is compilation of the
  GLSLShader form (list argument).
- **Socketless object defaults (CURVE, etc.) are omitted.**
  Server-side defaults are used, so values may differ from the original workflow.
- **The language has no file loading.** Loading is done on the ComfyUI node side (see FAQ).
- **M2 completion criteria are not met.** Porting 20 executable real workflows and verifying equivalence on a real server
  were the original criteria; verification is still in progress.
- **LSP remaining work**: incremental parsing with salsa, code actions, confirmation in a real editor.
- **App remaining work**: complete seed control support. Persistence of edits is handled with localStorage
  (source and server URL). Syntax highlighting, hover, and completion are implemented in the
  Web editor (see "Web Editor / generate Improvements" below).

## Web Editor (comfyc-web) Addition

Added a ComfyChanpuru Editor to `comfyc-web` (technology choice: to work without Node,
embed a build-free single HTML file in the Rust binary and serve it).

- `/` — editor: edit, then debounced type checking via `/api/check` (clicking a diagnostic jumps to it),
  `/api/compile` for prompt/workflow/recipe preview, `/api/format` for formatting,
  and **Run**, where `/api/run` compiles server-side, submits via `comfyc-client`,
  and displays job (`GET /api/jobs/<id>`) progress and result images. **Open ComfyUI**
  opens the ComfyUI server in another tab.
- `/generate` — recipe generation form (`/api/patch`). Submission is unified on server-side jobs
  via `/api/submit` (result images also go through the `/api/view` proxy), avoiding
  ComfyUI Origin/Host check 403 errors that occur with direct browser calls.
  Recipes can be saved as a library and switched (loadable via file / paste (Ctrl+V onto the page or drop) / handoff from the Editor's **Send to Generate**
  ), and the previous recipe and per-recipe input values are restored automatically. On successful generation, input values,
  prompt, and image references remain in history, and the gallery allows enlargement, input inspection, and reuse
  (image bodies are not retained; ComfyUI `/view` is fetched each time. Store is
  `--data-dir` / `$COMFYC_WEB_DATA_DIR` / `./.comfyc-web/generate-store.json`).
- Schema is searched in the order `--schema` / `$COMFYC_OBJECT_INFO` /
  `./comfyui.object_info.json` / in-repository fixtures, and can be replaced after startup via
  `POST /api/nodes/sync` (fetched from server) or
  `POST /api/schema` (object_info upload).
- Left sidebar **Node Library**: node class search + details (`/api/node`) +
  call insertion. Display supports tree switching between Category (slash hierarchy) / Provider
  (`python_module`, retained in comfyc-schema) / Flat.
  Completion while typing shares `comfyc-lsp` `features` as a library, and
  `/api/completion` returns candidates with the same logic as the LSP.
- Samples are the 11 top-level files in `examples/` (classical_upscale / txt2img /
  img2img / helpers / recipe_* / ui_showcase / custom_widget / batch_list), plus the
  `multi_file/` and `shared_lib/` trees covered by CLI integration tests. The 11
  top-level samples are served via `/api/samples`, readable from the editor's Samples
  menu, and whether all of them compile is guaranteed by integration tests (the web
  test asserts the explicit expected list).
- Conditions for turning a graph into a generate form are documented in the Web UI section of the full feature reference
  (being a declared parameter, having a use site feeding a widget input,
  declaring `DynamicEnum` for enum widgets, etc.).

## Web Editor / generate Improvements (added 2026-12-10)

Adopted results from discussion with 2 subagents (editor: overlay highlight + hover; recipe: assuming a real user's
workflow) and implemented the following.

- **Editor syntax highlighting**: transparent textarea + overlay `<pre>` approach.
  A client-side tokenizer mirrors the lexer rules and contextually classifies type positions, `alias.Class`,
  argument names, declaration names, etc. Diagnostic ranges are wavy-underlined, and all occurrences of the cursor word are
  highlighted. Toggleable with the Highlight checkbox (remembered in localStorage).
- **Hover (type and definition info)**: `POST /api/hover` reuses the LSP `hover_at`.
  In addition to the previous classes and arguments, it now covers variable use sites (parameter declared type, inferred type of a `let`, and
  initializer expression), field output types such as `ckpt.model`, fn/graph signatures,
  and use aliases. **Ctrl+click / F12** jumps to the definition
  (`POST /api/definition`). Coordinate conversion uses the mirror layout approach.
- **Recipe range information**: `comfyc-graph::Param` retains a declaration's refined range
  (`int<64..=2048>`, etc.) and `list<T>` element type, and emit puts widget-side
  `min`/`max`/`step` (intersection across all use sites), `tooltip`, `multiline` (fixing a bug where it was previously always
  false), and `upload` into the descriptor.
- **Generate form**: numeric sliders + range validation, a dice button and random seed
  input write-back, a color picker (hex/`rgb()`/RGB list) with
  HSV sliders, a list editor, enum refresh-options button, and image parameter
  upload (selection/drag-and-drop/clipboard paste relayed to `POST /upload/image`) and
  thumbnails, plus a "use previous generation image as input" chain (`/use-as-input`).
- **Batch / sweep / autogeneration**: Extracted single generation into `runOne`, and implemented a queue that sequentially runs
  repetition (seed changed each time), numeric/enum/string sweeps (list specification or range steps), and
  capped autogeneration. Batch information is recorded in history.
  Per-recipe presets (localStorage) and Copy/Paste JSON for values were also added.

## Compile-Time Constant Arithmetic Cleanup (added 2026-12-10)

Filled holes in arithmetic (`+ - * / %` and unary `-`) on compile-time constants.

- Unified evaluation semantics in a shared evaluator in `comfyc-graph`, matching type checking and lowering.
  Division by zero, integer overflow, and non-finite floating-point results are reported as CCP0316 at
  `check` time (previously `check` passed and only compilation produced CCP0314).
- Parameter arithmetic inside an `fn` body no longer becomes CCP0314 at definition time; calling it with constant arguments
  propagates the result to a constant (widget range checks also apply to folded values).
  Calling with runtime arguments becomes CCP0314 at the call site. Runtime value arithmetic
  wording now guides toward math nodes such as `ComfyMathExpression`.
- Fixed range expression `..` precedence to be weaker than binary operators (`0..2 * 2` = `0..(2 * 2)`).
  The formatter also keeps parentheses when a range is an operand.
- Added exponential notation for floating-point literals (`1e3` / `1.5e-3`) (the Web editor
  tokenizer already supported it).
- Primitive-named node outputs (`INT`/`FLOAT`/`STRING`/`BOOLEAN`) are treated as language
  primitive types, enabling `ComfyMathExpression` outputs to connect to widgets.
  Also added support for `names`-form autogrow (expanded names such as `values.a`).

See design/01-language.md section 5.9 and the FAQ arithmetic Q for the specification.

## Basic Math Library (`comfy.math`) Addition (added 2026-12-10)

Runtime arithmetic is now provided as basic library functions.

```chanpuru
use comfy.math as math
let wide = math.mul(a = width, b = 2)   // runtime -> ComfyMathExpression node
let tall = math.div(a = 40, b = 2)      // constant -> folded to 20
```

- Provided functions: `add` / `sub` / `mul` / `div` / `mod` (arguments `a`/`b`), `neg` (argument `a`).
  Implemented as a compiler built-in namespace resolved by `use` path rather than alias name
  (supports type checking, lowering, and LSP completion. Constant operands are folded; runtime values
  lower to a `ComfyMathExpression` node, selecting the int/float result slot.
  CCP0503 if the node is absent from the schema).
- Unified `%` semantics to Python floor-mod (sign of the divisor)
  (to match constant folding and runtime nodes. Changed from the previous section's "sign of the dividend").
- The decision on ComfyUI dependency (constant path has no dependency; dependency targets are core nodes only;
  CCP0503 when missing; raw node direct calls kept as an escape hatch) is recorded in
  design/06-stdlib.md section 6.
- Math functions can also be written with positional arguments (`math.add(width, 768)`,
  mixable with keyword arguments). The positional-argument prohibition check (CCP0106) moved to the
  type checking layer because it depends on the callee, and remains prohibited for node / user function calls as before.
  As a bonus, built-in `fixed(42)` positional arguments now pass.

## Allowing Runtime Operators (added 2026-12-10)

Runtime values (graph arguments and node outputs) can now also be operands of
numeric arithmetic (`+ - * / %` and unary `-`). Operations involving runtime operands
lower to a `ComfyMathExpression` node (sharing the lowering path with the math library functions).
Constants may be mixed on either side (`width * 2 + 768` chains through
2 nodes).

Note: **in contexts requiring a compile-time constant, CCP0314 still applies as before**:
`for` iterables, range expression bounds (loop counts), `if` conditions, and f-string interpolation.
Comparison, logical operations, and string concatenation also remain constant-only. Division by a constant 0
produces CCP0316 even with runtime operands.

## Editor Hover Fix and generate Improvements (added 2026-12-10)

- **Hover boundary bug fix**: When hover was called at a word-start offset such as the class name in `n.CLIPTextEncode`, it grabbed the `.` token on the left within the boundary-inclusive range and returned no info.
  Fixed `token_at` to prefer half-open intervals (with the end as fallback), so details are returned even at class-name and argument-name
  head positions (shared by LSP / Web editor).
- **Generate screen**:
  - Unified the current recipe banner and recipe selection card into one card.
  - Made history a collapsible side pane (open/closed state kept in localStorage).
    The latest generation result is also shown in a separate **Last output** card
    (it also remains in history as before). Multiple image outputs are all shown as thumbnails
    (the server side also collects images from all output nodes).
  - For `list<str>` image parameters (multiple input images), added per-element file selection
    (server input file list), upload, thumbnails, and drop support.
    The "use a generated image as input" operation can also append to the list.
  - History cards now offer **Copy prompt** (copies prompt-type input values as-is)
    (Copy values / Reuse inputs remain as before).

## generate Layout Restructure and Editor Improvements (added 2026-12-10)

- **generate layout**: Unified recipe-related UI (current banner + library selection + file/paste) into
  a compact single row at full width across the top of the screen. Output (Last output) sits in the right column,
  and history became an overlay on top of it (opened/closed with the History button, state saved).
  Parameters are displayed as individual cards.
- **Multiple Raw\<str\> image candidates/preview fix**: Rewrote `populateFileSelects` to reuse elements (update only select options without replacing the select) plus immediate per-parameter
  thumbnail updates, refreshing all image candidates after upload / Use as input
  (previously candidates from the second onward stayed stale).
- **Editor cursor drift countermeasure**: Changed highlight-layer sync from scroll to transform,
  eliminating clamp differences from scrollbar width differences. Matched font/margin/ligature exactly to the
  textarea. No replacement with a library (CodeMirror, etc.)
  (keeping the single-file, build-free configuration).
- **Vim mode (subset)**: Provided with a toggle. Supports Esc/i, hjkl, w/b/e, 0/$/^,
  gg/G, x/dd/yy/p/u, and leaves completion-popup display and Ctrl/Meta combinations to
  the usual shortcuts. State is saved in localStorage.
- **Added samples**: `examples/recipe_params.chanpuru` (param type catalog) and
  `examples/recipe_images.chanpuru` (multiple Raw\<str\> image inputs),
  registered in the Samples menu.

## DynamicEnum / Unchecked\<T\> Introduction (added 2026-12-10)

Revised the naming of the escape hatch `Raw<T>`, which abandons value checking.

- **`DynamicEnum`** (new): A type for connecting a graph argument to an enum widget (file-path COMBOs, samplers, and other enumerations).
  The candidate set is not closed at compile time, and in recipes it becomes an enum dropdown. Replaces the main use of the former `Raw<str>` argument.
- **`Unchecked<T>`**: The canonical name for the generic value-check bypass (such as deviating from a numeric range).
  The old name `Raw<T>` continues to be accepted as an alias (display name unified to Unchecked).

## Generalized File Inputs (media-type support) (added 2026-12-10)

Generalized generate file-parameter detection, candidate fetching, upload, and preview from image-only to
media-type support (image / audio / video).

- Detection infers the type from the destination class and input name (LoadImage / LoadAudio / LoadVideo families and
  input names such as `audio` / `video`), the parameter name, and extensions in defaults and choices.
  File inputs of custom nodes are also covered
  (non-media candidates such as checkpoints remain plain enums as before).
- Server `/api/generate/input-files` can specify the kind with the `kind` query, and
  collects candidates by extension from COMBO choices of all classes (LoadImage family returns all as before).
- Uploads support per-kind `accept`, drop/paste detection, and server-side
  extension allowlists (images + audio + video). Previews use
  `<img>` / `<video>` / `<audio>` elements per kind.
- Also fixed a problem where tiny_http switched responses over 32KB to chunked transfer and chunk boundaries split
  multibyte UTF-8 characters (fixed Content-Length with `with_chunked_threshold(usize::MAX)`).
  A bug that surfaced as page size grew.

## Embedding and Restoring Pre-Compilation Source (added 2026-12-11)

`comfyc compile --workflow/--recipe` now by default embeds the full `.chanpuru` source compiled from and
metadata (base name, graph name, schema fingerprint, full-text sha256, byte count) in a place that does not affect execution
(format `comfyc-source/1`, 03 sections 3.3/4).

- workflow: Duplication between a frontend-only `Note` node (excluded in prompt conversion because of `isVirtualNode`; visible in the GUI) and the canonical `extra.comfyc.source`. `properties.comfyc_source` carries metadata only.
- recipe: `source` field + `meta.source_*`. The `graph` itself is kept identical to the prompt.
- Never embed in `prompt.json` (unknown classes fail server validation).
  Embedding comments in JSON (JSONC-ification) was also rejected: the ComfyUI frontend loads with plain
  `JSON.parse`, so comments become syntax errors
  (the `parseJsonWithNonFinite` fallback does not strip comments either).
  All recipe consumers are likewise strict JSON.
- Omit embedding with `compile --no-embed-source`. Restore with `comfyc extract <workflow|recipe.json>`
  (default output destination is the metadata filename; existing files are not overwritten without `--force`.
  Warns on sha256 mismatch). If GUI save dropped `extra`, restore is also possible from the `Note` widget.
- The Web editor compile response (workflow/recipe) embeds the same data.

## Explicit generate Input Widgets (added 2026-12-11)

The compiler now makes `widget` (checkbox / color / file / select / slider /
number / text / seed / list) and `on`/`off`, `media`, and `element_widget` explicit in the recipe descriptor,
so generate chooses controls from the destination widget specification rather than name and extension heuristics (design:
[`design/08-generate-widgets.md`](design/08-generate-widgets.md)).

- **checkbox**: A `bool` param (BOOLEAN widget / bool-enum-absorbed widget) is a
  checkbox. Bool-enums display on/off words (enable/disable, etc.) as labels and are
  converted to strings in the prompt (previously the param default was emitted as a boolean as-is,
  failing server combo validation).
- **color / color chart**: A `str` param to a COLOR widget (socketless) becomes a
  color control, and a list of color strings (a `list<str>` whose defaults are all colors) becomes
  a per-element swatch row (color chart). The schema retains `WidgetSpec.color`.
- **image / file**: Media determination (destination class, input name, extension, upload) is done
  on the Rust side and placed in the descriptor as `widget:"file"` + `media`.
  File selection for list elements is also explicit via `element_widget:"file"`.
- **list**: `list<bool>` is a checkbox per element. Runtime patching now wraps list values as `{"__value__": [...]}` in
  `apply_params`, fixing the problem where a plain array was interpreted as a link (also effective for old recipes).
- Compatibility with workflow.json: Because `widgets_values` is position-dependent, generate
  widgets are limited to the display form "1 param = 1 widget input", with element counts and order unchanged. Object widgets such as CURVE remain unsupported, keeping the existing policy of leaving their positions empty (08 section 4).

## Explicit Widget Types Added (added 2026-12-11)

Because control determination depended on inference from names, defaults, and destinations, explicit widget types were added to the language (design: [`design/08-generate-widgets.md`](design/08-generate-widgets.md) section 6).

- Syntax: `widget.checkbox<bool>` / `widget.color` / `widget.color_chart` /
  `widget.image` / `widget.audio` / `widget.video` / `widget.file` /
  `widget.select` / `widget.slider<float<0.0..=1.0>>` / `widget.number<int>` /
  `widget.text` / `widget.list<T>` (abbreviations also allowed). Added dotted type names to the grammar.
- Values are usable transparently as the inner type, and `.get()` is also accepted as the identity.
  Mismatches between kind and inner type/default are rejected at compile time with CCP0317.
- Lowering records the kind in `Param.widget`, and emit determines the descriptor preferring explicit over inferred.
  Inference is the fallback for parameters without explicit types and for old recipes.

## Removing Inference and Deciding Color Format on the chanpuru Side (added 2026-12-11)

Because there is no release yet, there is no backward compatibility, and all inference from names, defaults, and destinations was removed.

- Deleted emit media/color inference (detect_media, etc.) and schema COLOR retention.
  The descriptor is determined solely by explicit widget types or a mapping from declared types.
- Deleted generate-side heuristics (names, extensions, default parsing) and the HSV auto-conversion tool
  (automatic write-back between HSV/RGB formats). The color picker edits normalized hex only.
- Introduced the color value type `widget.color`; the output format is decided by the use site via `.to_str(fmt = ...)`,
  (hex / hex_alpha / 0x / 0x_alpha / rgb / rgba / hsv / hsva).
  Lowering records the format, and emit and `apply_params` convert.
  Differing formats for the same parameter are CCP0317.
- File lists are declared with explicit kinds such as `widget.image_list`.

## Editor Member Completion and Method Hints (added 2026-12-11)

In response to feedback that complex forms like `tint.get().to_str()` are understood but there are no hints while typing,
added member completion after `.` (implemented in `comfyc-lsp` `features`). The same logic works in the LSP and Web editor
(`/api/completion`).

- **Member variables**: Infers the receiver type and offers candidates for multi-output node fields
  (`ckpt.clip`, etc.), record-type parameter / `fn` return value fields, and
  immediately after a node call (`n.Foo(...).`). Positions where parser recovery erased the receiver (such as `tint.` at block end) are picked up by text scanning.
- **Member functions**: Proposes `.get()` for `widget.*`, and `.to_str(fmt = ...)` for `widget.color` / color values. Even in chains such as `tint.get().`, it tracks each step's
  type to offer the next method. In the Web editor, confirming a method appends `(`.
- **Argument and format names**: `.to_str(` offers the `fmt` argument, and `.to_str(fmt = "` offers format names
  (`hex` / `0x` / ..., narrowed by the prefix inside the string).
  No candidates are offered inside `.get()`.
- **hover / signature help**: Added hover explanations for the `.get` / `.to_str` method names, the `fmt` argument name,
  and format-value strings. LSP signature help also covers methods,
  math functions, and user `fn` (works even without a schema).
- Added `(` / `,` / `=` to LSP completion trigger characters.

See the language specification [`design/01-language.md`](design/01-language.md) section 5.10 and
[`human/faq.md`](../human/faq.md) "What can be written after `.`" for common questions.

## Language Specification v2.0 Finalized (added 2026-12-11)

In response to criticism that it was "Rust-like but semicolons optional and widgets special-cased", the language was reorganized as a formal language. **There is no backward compatibility.** The normative specification is [`reference/README.md`](../reference/README.md)
(grammar EBNF, semantics, diagnostic table, tutorial: [`../human/tutorial.md`](../human/tutorial.md)).

- **Unified statement terminators**: `let` statements, expression statements, and `use` require `;` (CCP0108); trailing expressions and
  `for`/`if` statements take no `;`; no empty statements. The formatter can supply missing `;` / `let`.
- **Abolished `widget.*` types**: Types returned to plain types, and UI kinds were separated into `@ui(...)` hints
  (slider/number/checkbox/text/color/color_chart/select/file/file_list).
  `.get()` was deleted. Color became the primitive type `color`, and `.to_str(fmt = ...)` is the sole conversion point.
  The recipe descriptor format is unchanged, and `Param.widget` is synthesized from hints.
- **Resolving dual specifications**: Attributes have one form `@attr(args)` (`#[...]` abolished); truth values are
  `true`/`false` only; the `Raw[T]` alias and `DynamicEnum<...>` spelling were abolished;
  dotted type names were abolished. Unknown type constructors are CCP0318, unknown attributes CCP0209.
- **Semantics fixes**: Exclusive refined-type upper bounds are also respected in type checking. Implicit assignment from flat
  `int`/`float`/`str` to refined types is prohibited. Bare node calls are
  CCP0203 (qualification required). Output nodes in dead branches are excluded from CCP0401 determination, and
  output nodes inside `fn` count as roots on the caller side. Declaration recursion cycles are CCP0208.
- Migrated all tests, bundled examples, FAQ, and README to v2 notation (`cargo test --workspace` all passing).

## Color Numeric Output, Color Picker, and UI Samples (added 2026-12-11)

- **Added `.to_int(fmt = ...)`**: A conversion point outputting a color as an integer. Formats are
  `rgb24` (default, 0xRRGGBB) / `rgba32` (0xRRGGBBAA) / `argb32` (0xAARRGGBB).
  Recorded in the descriptor `format` as e.g. `int:rgba32`; emit (prompt/workflow) and
  `apply_params` convert to numeric JSON. Mixing a string format for the same parameter is CCP0317.
- **Replaced the generate color picker with a custom implementation**: Removed the native color input and made it a popover with
  an Oklch Lightness x Chroma surface (out-of-sRGB-gamut shown desaturated) + hue bar and
  RGB / HSL / Oklch / CMYK gradient sliders + numeric inputs, Alpha,
  hex input, and eyedropper (EyeDropper API) (design reference: oklch.com).
  Values are still held as normalized hex, and conversion to the output format follows the graph-side specification.
- **Added `@ui(toggle)`**: A `bool` parameter can be shown as a switch (on/off encoding is the same as
  checkbox). The descriptor `widget` is `toggle`, and the generation UI renders it as a switch.
- **Added UI showcase sample `examples/ui_showcase.chanpuru`**: A comprehensive example declaring all control kinds
  (slider/number/checkbox/bool-enum/select/seed/color/numeric color/file/image list/
  color swatches/list\<bool\>). Bundled compiled outputs
  (`.prompt.json` / `.workflow.json` / `.recipe.json`) and registered in the Web editor Samples list. Loaded into /generate in a browser and verified picker display, HSL/Oklab switching, and hex reflection on a real machine.

## generate Screen Improvements and bool Toggle Branching (added 2026-12-11)

- **generate layout**: Made the recipe area a collapsible panel
  (after loading it folds to a one-line summary, maximizing the widget area; open/closed state saved).
  The left input column became an independently scrolling pane, scrolling independently of the right Last output / History (desktop widths only; mobile keeps the previous vertical stacking).
  The Parameters heading + Generate button are sticky-fixed at the top of the left pane.
  The input/output boundary is draggable (keyboard arrows left/right, double-click to reset),
  and the width is saved. The dice button is now seed-only.
- **Editor auto-compilation**: Send to Generate always compiles the latest source before sending (never sends an edited stale recipe), and Run compiles first to refresh Output / diagnostics (does not run on failure).
- **Batch explanations**: Added dynamic help per mode (`#batchModeHelp`) describing what each mode does, and fixed text at the bottom of the batch panel describing the execution model (sequential execution, History consumption, meaning of Stop, and details of each mode). Also added a "Sweep bool" mode comparing bool ON/OFF.
- **bool toggle branching (`if` condition bool param)**: Allowed an `if` condition on a bool param with a default as a recipe toggle. Compilation deterministically generates one graph using the declared default, and bundles `variants` (per-toggle-value graph/params/outputs) into the recipe. `apply_params` selects the matching variant for the toggle value and patches it, and in generate the toggle param is shown as a switch.
  No default is CCP0314 (with guidance), and at most 4 toggles. Added sample
  `examples/recipe_toggle.chanpuru`.

## Multiple Files and Shared Library (added 2026-12-12)

Made `pub` declarations practical as "definition reuse". Previously `pub` existed syntactically only, with
no mechanism for multiple files or shared libraries.

- **Modules**: A `use` path that is not `comfy.*` resolves as a user module to a
  `.chanpuru` file (search order: importer, then entry point, then
  `--lib-path` / `$COMFYC_LIB_PATH`. `<path>.chanpuru` and `<path>/mod.chanpuru`).
  Calls are qualified form only, such as `ops.scale_by(...)`.
- **Visibility**: Only `pub fn` / `pub graph` can be called from another module.
  Access to private declarations is CCP0205, undiscovered modules CCP0204
  (both attributed to and shown in the original file).
- **Implementation** (`comfyc-project` crate): Loads all modules and merges them into a single composed File
  (renaming dependency declarations, rewriting qualified calls, and shifting Spans).
  Type checking, lowering, and node id generation keep the previous APIs, with ids based on the entry graph name.
  CLI `check` / `compile` / `run` support `--lib-path` (repeatable),
  and diagnostics are rendered per file. Transitive dependencies, circular loading, and
  direct `--graph` compilation of a `pub graph` inside a library are also supported.
- **Embedding and restore**: Embeds dependency modules with relative paths in workflow/recipe `comfyc-source/1`, and
  `comfyc extract` writes back the whole tree
  (recompilable as-is after restore). `extract` also auto-creates the parent output directory now.
- **Samples**: `examples/multi_file/` (transitive dependencies app -> pipeline -> image_ops and
  libpath_app) + `examples/shared_lib/prompt_ops.chanpuru` (distribution library).
  Compilation success is guaranteed by integration tests.
- **Limitations**: The LSP / Web editor use a single buffer and cannot read modules (guidance via CCP0204).
  `comfyc fmt` is per-file. There is no re-export (`pub use`); substitute with a wrapper `pub fn`.

See [`reference/language.md`](../reference/language.md) section 11 for the specification,
[`human/tutorial.md`](../human/tutorial.md) section 11 for the tutorial, and
[`human/faq.md`](../human/faq.md) for Q&A.

## Web / LSP Project Support (added 2026-12-12)

Made the previously single-buffer Web editor and LSP able to read multi-file projects.

- **Web**: When a project directory is determined at startup via `--project-dir` /
  `$COMFYC_PROJECT_DIR`, or at runtime via `POST /api/project` or the Editor **Project** input, the edit buffer is treated as that directory's entry point, loading dependency modules to check, compile, and run (using `comfyc-project` `load_project_from_source`). Search paths can be added via `--lib-path` /
  `$COMFYC_LIB_PATH` / `libPaths`. Diagnostics for dependency files are also returned with filenames (`external: true`), not attached to buffer lines.
  Dependency-module embedding into workflow/recipe uses the same format as the CLI.
- **LSP**: Resolves a document's real path as the entry point and publishes diagnostics to each file's
  URI (cleared with empty diagnostics when a dependency drops out). Search roots are the document's
  directory, the workspace root, and `$COMFYC_LIB_PATH`.
  Completion, hover, and go-to-definition remain single-file analysis.

## bundle to recipe Rename and Recipe Tree Management (added 2026-12-12)

Renamed the generation-app artifact from `bundle` to **recipe** (no acceptance of the old format because unreleased). Operation abolished the two-stage Pack/Profile selects and
shows the directory hierarchy directly as a tree.

- **Recipe**: Old `*.bundle.json` -> `*.recipe.json` (`comfyc compile --recipe`,
  `to_recipe_json`, APIs `/api/generate/recipes`, history and store items also
  `recipeId` / `recipeName`). Server-side store save/load was split into
  `/api/generate/library`. Consecutive comment lines immediately before a `pub graph` become
  `meta.description`
- **Recipe tree**: Place recipe groups + `README.md` + generation examples (`examples/<stem>-<label>.<image>` + `.values.json`) in hierarchy folders per model and purpose.
  Recursively scans under `comfyc-web --recipe-dir` / `$COMFYC_RECIPE_DIR` (default `./recipes`), and from the collapsible tree in the `/generate` left sidebar, selecting a leaf also applies the generation example. Saved libraries are also listed in the same sidebar.
  Sample: `recipes/image-basic/`
- **Preset**: Per-recipe input value sets (as before; generation example values use the same format)

## Record Literals and Generate UX Improvements (added 2026-12-12)

- **Record literals**: Added the expression `{field: expression, ...}`. `fn` can now annotate a record type to
  return multiple values (e.g. `-> {image: IMAGE, path: str}`).
  Duplicate fields are CCP0206, unknown field references CCP0313
- **Copy feedback**: Editor Output Copy and Generate Copy buttons temporarily show "Copied" on success and "Copy failed" on failure
- **Image destination selection**: For Use as input from history or file paste/drop, if there are multiple image parameters, a dialog lets the user choose the destination
- **Color picker**: Added a ring + triangle (HSV) surface selectable alongside the Oklch surface
  (choice remembered in localStorage)

## Subagent Hands-On Review and Diagnostic/Consistency Improvements (added 2026-12-14)

Had 3 subagents actually use the CLI / DSL and collected critical reviews,
fixing verified findings (branch `feat/subagent-dsl-review-ux`).

- **Enabled bool-toggle compound conditions (unimplemented part of specification section 5.2)**: `if a && b` / `!a` /
  `a || b` / `a == true`, etc. were rejected with CCP0314 (binary/unary operations during condition checking
  diagnosed first). When an expression is recognizable as a toggle expression, condition-side diagnostics are now rolled back,
  allowing variant generation to proceed.
- **Consistency between `check` and `compile`**: (a) Output-format conflicts for color params are now detected as CCP0317 in the type checking layer too (previously only the lowering layer, so `check` passed). (b) Runtime `list<T>` parameters to autogrow are CCP0314 even in `check` (previously failed only at compile time.
  Specification section 6.2 was updated to match the implementation). (c) Constant-only operations such as string concatenation inside an `fn` template are now CCP0314 at the call site when called with runtime arguments from a graph
  (previously compile only reported them at the definition site. No false diagnostics during template checking).
- **Diagnostic suggestions**: Added "did you mean" for class names, input names, parameter names, variable names, enum values, fields, and
  namespaces. Enum value errors (CCP0306) now show a candidate list (when few)
  or the total count alongside. An unspecified `--graph` name no longer silently falls back to the first graph; it fails with exit code 2, showing available names and candidates.
- **Suppressing diagnostic duplication/cascades**: Suppressed stacking of missing-required-input errors (CCP0303) for positional arguments, and collapsed duplicate issuance of the same diagnostic in the type checking layer.
- **Range display fixes**: Replaced Rust Debug leaks such as `Some(16)..=Some(16384)` with the `16..=16384` form. Fixed refined string type display `str<len in 1..=>` to the `str<len>=1>` form.
- **Unused warning CCP0403 (new, warning)**: Warns on unused `let` bindings and graph/fn
  parameters (`_`-prefixed names suppress it. Rebinding determination happens at scope end).
  Prevents unused params from remaining as dead controls in recipes.
- **Suppressed CCP0402 for variant-only nodes**: Withdraw "unreachable" warnings for nodes that appear in recipe variants even if unreachable in the default graph.
- **Specification sync**: Documented tuple literals, constant indexing, and `.N` positional access in
  `spec/grammar.md` / `spec/language.md` / FAQ (already implemented, but the normative specification called them "nonexistent syntax").

Verification: `cargo test --workspace` all passing. Remaining items raised in review (runtime string concatenation,
type conversion methods, container terms (`.len`, etc.), parser-recovery cascades, empty-schema validation) are
untouched and remain as items after "Next Work Order" below.

## Implementing Remaining Items (added 2026-12-14)

From items left by the previous section's review, implemented verified high-value ones
(continuation of branch `feat/subagent-dsl-review-ux`).

- **Runtime string concatenation**: Allowed runtime operands for `str + str`, lowering to a `StringConcatenate`
  node (CCP0503 if absent). f-string interpolation remains constant-only
  (runtime interpolation via `StringFormat` was skipped because truth-value notation differs from Python).
- **Numeric conversion methods**: Added `.to_int()` / `.to_float()` / `.to_str()` to `int`/`float`, and
  `.to_int()` to `seed`. Constants are folded; runtime values lower via the `ComfyMathExpression` result-slot selection. Runtime numeric-to-string is CCP0314 because no conversion node exists.
  LSP completion, signature help, and hover also support them (no `fmt` candidates for numeric receivers).
- **Container `.len`**: Folds `.len` of constant lists, strings, and tuples as a constant.
  `.len` of a runtime list parameter is CCP0314 (length is not fixed at compile time).
- **Hex integer literals** `0x...` (allowed with `_` separators; accepted in lexer, parser, and refined bounds).
- **Statement/expression span fixes**: Leading trivia of CST nodes such as bare expression statements was included, so
  diagnostic ranges started at the previous statement's end; now they start at the first significant token.
- **Reversed range diagnostic**: Reports `5..2` as CCP0316 "reversed range" rather than "expansion limit exceeded".
- **Validation of the `comfy.*` namespace**: Diagnoses `use comfy.foo` other than `comfy.std` / `comfy.math` with CCP0203 (previously silently passed).
- **Schema validation improvements**: Rejects schemas containing no nodes (empty or different shape) early with CCP0501.
  Separated guidance for invalid JSON versus missing files.
- **`comfyc check --format json`**: Emits diagnostics as machine-readable JSON to standard output
  (for CI / agents. Exit code same as normal mode).

Verification: `cargo test --workspace` all passing. Ran a classical processing graph containing string concatenation on real ComfyUI (CPU) and confirmed `StringConcatenate` node execution and 32x32 output
(no model execution). Remaining items: runtime f-string interpolation, runtime comparison/logical operations, destructuring assignment, and parser-recovery cascade suppression, etc.

## User-Defined Widget Infrastructure (added 2026-12-14)

As an expansion of widget inputs, added infrastructure to plug in controls not among the fixed kinds via JS plugins (branch `feat/custom-widgets`, design:
[`design/10-custom-widgets.md`](design/10-custom-widgets.md)).

- **Policy**: Rejected directly reusing ComfyUI custom node frontend JS because the LiteGraph compatibility layer and version tracking are heavy, and adopted a plugin API that cuts the DOM widget contract free of LiteGraph dependency (`ComfycWidgets.register(id, mount)`).
  Plugins only edit values (no API/network), and values are always declared-type recipe-level values, so prompt / workflow shape is unchanged
  (keeping the existing compatibility rule of treating defaults as inputs). Purpose: handing an LLM this contract and a template lets it build equivalent UI without Rust changes.
  Without a plugin, a fallback input for editing values directly remains.
- **Language**: Added `@ui(custom, plugin = "<id>", ...)` (plugin required, id format
  `[a-z0-9][a-z0-9_-]{0,63}`, options constant literals only, no duplicates, all CCP0317). Also added declarative kinds `@ui(textarea)` / `@ui(radio)` / `@ui(tags)`.
- **Descriptor**: Added `widget: "custom"` + `plugin` / `options`, with
  `kind`, ranges, `on`/`off`, and `format` as before. `apply_params` encoding conversion remains
  kind-driven, so it works for custom too (guaranteed by tests).
- **Delivery**: Plugins are `widgets/<id>.js` sidecars directly under the recipe-dir root or directly under the Recipe location.
  `GET /api/generate/widgets` (list) and
  `GET /api/generate/widgets/<id>.js` (delivery. 1MiB size cap, nosniff, no-store).
  Embedding JS in recipes was skipped for trust-boundary reasons (a future extension premised on a sandbox iframe + opt-in).
- **generate**: Implemented lazy loading of plugin scripts, `ctx.onChange` kind validation, and
  rendering of textarea / radio / tags. As a real example, added the canvas curve editor
  `recipes/widgets/xy-curve.js` (editing a flat `list<float>` point sequence) and
  `examples/custom_widget.chanpuru` (registered in Samples).
- **Unsupported**: Language representation of `socketless` object inputs (CURVE, etc.) themselves,
  host API bridging to plugins (image preview, etc.), plugin definition completion in the Editor,
  and recipe-embedded plugins. All remain as extension candidates in 10 section 9.

## Fixed Plugin Premise, Host API Bridge, and Color Picker Migration (added 2026-12-14)

Decisions and follow-through implementation for the previous section's infrastructure (branch `feat/custom-widgets` continuation, design:
[`design/10-custom-widgets.md`](design/10-custom-widgets.md) sections 5/10/11):

- **Rejected recipe embedding**: Fixed the premise that plugins run only when the user intentionally installs them in their plugin directory. No path executes JS merely by opening a shared recipe (no sandbox-iframe embedding either).
- **Implemented host API bridge (`ctx.api`) v1**: `server()` / `listInputFiles(kind)` /
  `comboOptions(class, input)` / `viewUrl(file, subfolder, type)` / `notify(msg)`.
  Targets are limited to existing comfyc-web proxies; no generic fetch, prompt submission, or upload permissions are granted (further candidates in 10 section 10.2).
- **Migrated the color picker to a plugin**: Extracted the generate body's popover implementation
  (Oklch surface, ring+triangle, RGB/HSL/Oklch/CMYK, Alpha, EyeDropper) to
  `recipes/widgets/color-picker.js`, registering it as `{mount, openPicker}` entries.
  `color`-type parameters try this plugin's mount, and color swatches delegate to `openPicker` via `hostOpenColorPicker`. If absent from the plugin directory, falls back to hex text input. Host-retained color helpers are kept minimal for validation and swatch display (`parseColorString` / `hexOf` / `setColorSwatch`) only.

## Namespace Reorganization and math / string Expansion (added 2026-12-14)

Implemented the discussion in research memo [`research/official-stdlib-candidates.md`](research/official-stdlib-candidates.md)
sections 2.4/4.0. No backward compatibility because unreleased.

- **Namespace rename**: `comfy.std` -> **`comfy.nodes`** (a mirror of the server `/object_info`,
  including not only ComfyUI core but also custom node packs; not a curated official node set),
  `comfy.math` -> **bare reserved name `math`**, and newly added **`string`** is also a bare reserved name.
  `comfy.*` is a reserved prefix for direct ComfyUI connection only, and bare `math` / `string` cannot be used as user module names (sub-paths such as `math.foo` are also CCP0203).
  Old names `comfy.std` / `comfy.math` are explicitly diagnosed with CCP0203.
- **math expansion**: Added `abs` / `min` / `max` / `clamp` (arguments `a`/`b`/`c`) / `sqrt` /
  `floor` / `ceil` / `round` (ties-to-even, matching Python) / `pow` (always float) /
  `log` / `log2` / `log10` / `sin` / `cos` / `tan`. Runtime values
  lower to the `ComfyMathExpression` expression language (the simpleeval function set), with the result slot selected by the function's result type (`sqrt(int)` is FLOAT). `gcd` / `lcm` are int-only and constant-only
  (absent from the expression language, so runtime operands are CCP0314).
- **New string**: `concat` / `format` / `substring` / `length` / `trim` /
  `convert_case` / `replace` / `contains` / `compare` / `join` /
  `regex_match` / `regex_extract` / `regex_replace`. Constants are folded with the shared evaluator
  (matching lowering-node semantics such as Python slices and code-point counts),
  and runtime values lower to nodes in `comfy_extras.nodes_string` (CCP0503 if absent).
  `format` / `join` `values` must be list literals (length resolved at compile time).
  `format` accepts string values only (avoiding mismatches in runtime conversion of truth values and numbers),
  and regex functions always lower to nodes (no constant folding because of Python syntax).
  Constant `mode` is vocabulary-validated; out-of-vocabulary is CCP0306.
- **LSP / Web**: Completion, argument-name completion, signature help, and type inference support the new builtins
  (math result-type rules, string parameter table). In project resolution,
  `math` / `string` are excluded from file-resolution targets.
- Golden outputs (`examples/classical_upscale.*`, `ui_showcase.*`,
  `recipes/image-basic/*`) were regenerated to match the renames.
- Specification is recorded in [`reference/language.md`](../reference/language.md) sections 5.3/6.1/11.1,
  and design decisions in [`design/06-stdlib.md`](design/06-stdlib.md) section 6.

## Next Work Order (proposal)

1. (Done) Incorporated DYNAMICCOMBO/DYNAMICGROUP sub-input representation
   (dotted argument names + `@allow` + recipe variant conditions + MATCHTYPE type following).
   Only runtime verification on a real server remains.
2. Collect more executable workflows and verify compile + execution equivalence at a scale of about 20.
3. Proceed to M3 finishing touches (salsa incremental, code actions) and app persistence.

## Repository Operations

- Ran `git init` on 2026-12-09 (branch `main`).
- Commit changes in small units (schema / type checking / tests / documentation, etc.).
- `.gitignore` excludes `tmp/` and `target/`. Build output goes to Cargo's
  standard `target/` directory (`.cargo/config.toml` sets nothing; see README
  Development). An old `C:\comfyc-target` / `C:\cfl-target` cache, if present,
  is no longer used and can be deleted.
- Line endings are unified to LF via `.gitattributes`.




## Documentation reorganization and i18n (added 2026-12-16)

- `docs/` was reorganized by audience x language, with English as the primary language and a Japanese mirror of identical structure.
  - `docs/en/human/` / `docs/ja/human/` — for end users (user guide / FAQ / tutorial / licensing)
  - `docs/en/agent/` / `docs/ja/agent/` — for agents and contributors (convert guide / design / research / progress)
  - `docs/en/reference/` / `docs/ja/reference/` — the normative language specification (grammar / language)
  - Screenshots live in `docs/assets/`; real-schema fixtures in `docs/fixtures/` (moved from the old `docs/research/fixtures/`; code and test references updated accordingly), both language-neutral.
- The root README is English-first (`README.md`) with a Japanese edition (`README.ja.md`), kept concise with a pre-release notice; the detailed former README lives at `docs/en/README.full.md` / `docs/ja/README.full.md`. Indexes are `docs/README.md` / `docs/README.ja.md`.
- The Web UI (Editor / Generate) now defaults to English with an EN/JA selector in the top bar (persisted in localStorage as `comfyc-ui-lang`). Static text is fully localized, and formerly Japanese dynamic messages moved into `t()` dictionaries. Dynamic messages that were already English stay English in Japanese mode (known limitation).
- Screenshots (`docs/assets/user-guide/`) still show the pre-i18n UI; re-capturing them is a future task.
- All `.md` files are UTF-8 (no BOM) by convention. On Windows PowerShell, always pass `-Encoding UTF8` when reading/writing (mixing with Shift_JIS causes mojibake and errors).
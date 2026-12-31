# Changelog

All notable changes to ComfyChanpuru are recorded here.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/);
versions follow [Semantic Versioning](https://semver.org/).

> **Compatibility policy (beta):** ComfyChanpuru has had no stable release yet,
> so **no backward compatibility is guaranteed** — the language, recipe format,
> and web APIs may change incompatibly between beta releases. Pin the exact
> version you use and re-check this file on upgrade.

## [Unreleased]

- **Refined types abolished; ranges move to `@ui` (#60, reopened)**: the
  `int<1..=100>` / `float<0.0..1.0>` / `str<len>=1>` refined type spellings are
  removed (writing them is now a syntax error, CCP0101). Investigation showed
  they were only ever used on `graph` parameters to configure the input
  widget, with no practical use in `fn` / `let` / `const` annotations. A
  parameter's accepted range is now declared next to `step` in the `@ui`
  hint: `@ui(slider, step = 8, range = 1..=100)`. `@ui(slider)` requires a
  `range = ...`; defaults outside it are CCP0307 and run values outside it
  are rejected by parameter name. Widget schema ranges are unchanged.
  (The originally proposed `#[widget(...)]` spelling was not adopted: the
  single `@attr(...)` form stays, and the range/step configuration simply
  gathers under `@ui`.)
- **Named enum types (#49)**: `enum CharacterStyle { Pop, Realistic, Anime }`
  declares a named enum type; `CharacterStyle.Pop` is a string constant of
  that type (comparisons, `if` conditions, f-strings, string widgets).
  An enum-typed `graph` parameter becomes a **selector** in the generate form
  (`kind: "enum"` with the variants as options), defaults and run values must
  be one of the variants, and an enum whose variants match a combo widget's
  vocabulary can be wired to that widget. Diagnostics: unknown variant
  CCP0306, duplicate enum/variant CCP0206, cross-module `lib.Enum.Variant`
  (requires `pub enum`; non-`pub` CCP0205, missing CCP0202). Enum type names
  resolve only in the declaring file (dotted type names remain abolished).
- **`include_str("...")` text embedding (#62)**: the project loader reads the
  UTF-8 text file at load time (path relative to the `.chanpuru` file that
  contains the call, ≤ 1 MiB, no absolute or directory-escaping paths) and
  substitutes it as a string literal — e.g. keeping long prompts in
  `prompts/base.txt` and `const BASE_PROMPT: str = include_str("prompts/base.txt");`.
  Failures and use in single-file analysis (WASM editor) are CCP0204.
- **Cancel a running run / generation (#64)**: the running item now appears at
  the head of the Editor run queue and the Generate queue list (including batch
  runs), each with its own Cancel action. Cancelling calls the new
  `POST /api/jobs/<id>/cancel` endpoint, which sets `cancelRequested` and calls
  ComfyUI `/interrupt` (note: `/interrupt` stops the whole ComfyUI queue, so a
  parallel job on the same server would also stop); the job then finishes as
  `cancelled`. Cancelling while still compiling cancels right after submit.
  The external API's `DELETE /api/ext/v1/generations/<id>` now does the same
  instead of returning 501.
- **Generate mode remembers the last recipe (#65)**: the last used recipe
  (tree recipe, library preset, or pasted/handoff `.chanpuru` source with its
  graph/project directory) plus parameter/widget values and seed modes are
  kept in `localStorage` (`comfyc-generate-last-session`) and restored on
  reload; pending edits are flushed when the page is hidden/closed. This also
  fixes the last-tree-recipe id never being written.

- **Editor Results pane adopts the Generate output/history UI (#46)**: the
  Editor's Results tab is now laid out like Generate's output pane — a
  **Last output** card shows the selected run's representative output scaled
  to fit, with metadata (file · time · duration · prompt id) and a per-output
  Save button; the session **Run history** below it is toggleable from a
  fixed-size icon button, resizable by dragging its boundary (ratio persisted,
  double-click to reset), filterable by text (name / output filename / status /
  #id), and paginated (10 per page with Prev/Next controls). The bottom panel
  gained a maximize button that expands it over the editor area (persisted),
  mirroring Generate's output maximize, and the result lightbox gained the
  left/right screen-edge page navigation and a zoom-percentage meta line.

- **Generate commentable textarea / output pane / queue UX (#54, #55, #57)**:
  `@ui(commentable_textarea)` auto-height is capped at 10 rows (further lines
  scroll), a gutter line toggle no longer jumps the view to the text cursor,
  and re-showing the input pane after maximizing the output no longer
  collapses the widget to height 0. The output pane now cycles
  dock → maximize → close from a single fixed-size button, and the history
  toggle lives only on Last output as a fixed-size icon button (the header
  toggle and the history-pane Close button are removed). The Generate queue
  panel is now anchored to the Parameters header (it previously positioned
  against the document and could open off-screen), and clicking a queued
  item opens its detail (values snapshot) with a Cancel action; the Editor
  run queue got the same clickable detail.

- **Linux directory layout (#56)**: following the XDG Base Directory
  Specification, only configuration (`config.json`, `object_info.json`)
  stays under the config directory on Linux; `data/`, `projects/`, `lib/`,
  `recipes/`, `inputs/` and `outputs/` default to
  `$XDG_DATA_HOME/ComfyChanpuru` (else `~/.local/share/ComfyChanpuru`).
  Explicit `--user-dir` / `$COMFYC_USER_DIR` keeps the single-tree layout,
  and a legacy `<userDir>/data/generate-store.json` remains the default
  data directory so existing history is not lost.

- **Generate seed controls and direct `.chanpuru` input**: the Generate sidebar can open a `.chanpuru` file or accept pasted/edited source (optional graph and project directory) and build its parameter form. Seed widgets have **Random each run / Fixed / Increment each run** modes; the mode defaults to the source declaration (`random`, `fixed(...)`, or `increment(...)`). Random rerolls and reflects the used seed after a foreground Run; Increment advances the displayed value after a successful run. Seed mode preferences are stored locally per form while presets/history continue to store the actual numeric seed in the shared values format.

- **Compile-per-run, recipe.json retirement, and preset management (#40)** (breaking):
  execution no longer passes a compiled recipe or patches JSON. A run substitutes
  `values` (`{"<paramName>": <value>}`) into the param table and recompiles the
  `.chanpuru` each time (~100ms). `recipe.json` / `to_recipe_json*` /
  `comfyc compile --recipe` / `json_path` patching / bool-toggle `variants` and
  `apply_params` are removed. `comfyc-emit` now emits a **descriptor** (`params` +
  `outputs` + `meta`, no graph); Generate builds its form from it, and
  `POST /api/generate/run` compiles with input values per run. Param references in
  const contexts (`if` / `for` / ranges / const ops / f-string / `.len` / index) are
  allowed for all types with declared defaults, so structural changes are no longer
  limited to bool toggles. The store is v2 (`{version: 2, presets, history}`),
  library CRUD became `/api/generate/presets`, recipe `examples/` became `presets/`
  (served at `/api/generate/recipes/<id>/presets/<file>`), history stores
  `{target, values, outputs}` and restores by recompiling, and editor handoff carries
  `{source, graph, server, projectDir}`. External API drops `library:` and inline
  recipe JSON (`--allow-inline-source` gates inline source). The CLI drops
  `compile --recipe` and adds `run --set name=value` / `run --values <file>`;
  `comfyc extract` handles workflow.json only. Committed `*.recipe.json` artifacts
  were removed.

- **Generate output / history UX (#41–#45)**: both the input/output and output/history boundaries are now drag-resizable by ratio (persisted, double-click to reset); Last output images/videos are scaled to fit inside the output pane; the enlarged output viewer (lightbox) no longer shows spurious scrollbars when the image fits, supports clicking the left/right screen edges to switch images and mouse-wheel zoom; history is capped at the 100 most recent entries (oldest discarded from memory) with paginated loading (`?page=&perPage=`) and Prev/Next page controls.

- **Generate/Editor header & pane UX**: unified the common header (brand + mode badge + mode switch link + Settings gear icon) across Editor and Generate; replaced Generate's Split/Inputs/Outputs selector with output-pane collapse / dock / maximize buttons; made the expanded diagnostics log resizable by dragging its top edge (persisted); removed `position: sticky` from the Parameters header and shrank it so it scrolls with the widgets.

- **Generate diagnostics bar**: replaced the large always-visible `#status` box in Parameters with a slim collapsible bottom diagnostics bar (latest message in one line; click to expand a scrollable log with Clear/Close). Errors auto-expand the bar and show an error badge. Removed the redundant "recipe received from the editor" status message.

- **UI cleanup**: removed the Editor's `Input widgets / hints` and `Graph input widgets (recipe params)` sidebar sections (the `Widgets` reference mode in API Reference remains), and removed the duplicate `▶ Generate` button from Generate's Parameters header (the top-bar button is now the only Generate control).

- **Editor widget reference (#15)**: the API Reference sidebar now has a `Widgets`
  mode listing primitive parameter types, `@ui(...)` widget kinds (including custom
  widget plugins and `@subgraph`) with signatures and descriptions before any graph
  argument uses them. Search filters the list, click shows details, double-click
  inserts the syntax at the cursor.

- **Subgraph workflow output (#33)**: `@subgraph` on a `pub graph` allows building
  a non-Run-shaped (function-like) graph as a workflow. The return value's node
  output(s) are exposed on the boundary of a UI-format `definitions.subgraphs`
  definition (with graph parameters as `proxyWidgets`), so the result can be
  inserted into another ComfyUI workflow as a subgraph or used to debug a function.
- **Explicit parameter `step` (#38)**: `@ui(<kind>, step = 0.1)` (or `step = 8`)
  lets `int` / `float` graph parameters specify the number field / slider step,
  overriding the schema step of the connected widget.
- **Commentable textarea widget (#32)**: `@ui(commentable_textarea)` renders a
  multi-line text area in Generate with a breakpoint-like gutter; clicking a
  line number toggles that line on/off, and inactive lines are excluded from the
  value used at run time.

- **Fully qualified builtin node calls (#12)**: `comfy.nodes.<Class>(...)` now works in
  addition to `use comfy.nodes as n; n.<Class>(...)` — in type checking, lowering,
  diagnostics, completion, hover and syntax highlighting. `use` still provides the
  shorter alias, and other `comfy.*` paths remain invalid.
- **Editor Run history (#23)**: the Results panel now keeps a session-only list of
  past runs (up to 50). Selecting an entry shows its outputs, status and error;
  the list has a Clear button and is not persisted across reloads.
- **Generate header stability and scrollable errors (#7, #27)**: long errors are
  contained in a fixed-height scrollable status box (highlighted in red), and
  progress / status / enqueue queue changes no longer shift the input widgets
  below the sticky header. The queue is now a popover anchored to the header.
- **Settings modal layout (#14)**: aligned two-column rows, styled textareas,
  monospace path chips and sticky header/footer in both Editor and Generate.
- **Generate enqueue (#22)**: pressing ▶ Generate (or Ctrl+Enter) while a generation is
  in progress now enqueues it (FIFO) instead of being ignored, just like Editor Run.
  Each request snapshots the form values and recipe at enqueue time; waiting runs are
  listed with a per-row Cancel button.
- **Processing time (#10)**: jobs and history entries now record the elapsed time
  (`durationMs`), displayed in Generate's status / history / detail / Last output /
  lightbox and in Editor's Run status and Console log.
- **Last output (#16)**: the representative output (graph return-value sink) is now
  displayed large (up to the output pane width / 70vh), with the remaining outputs
  shown as smaller thumbnails below (hidden in Compact mode).
- **Generate history Compact mode (#8, #13)**: fixed the hidden "more outputs — Details"
  hint so other outputs stay reachable in Compact mode; Download / Save to outputs now
  use the representative output.
- **Bug fixes (#18, #19, #20)**: Generate forms again render every exposed graph
  parameter (a local `t` in `buildForm` shadowed the i18n function `t()`, which
  aborted the form at the first toggle param with `t is not a function`); the
  Editor now records which buffer produced the artifacts so Build / Build & Open
  never silently reuses the last-built buffer's recipe after switching tabs;
  Editor Run now embeds parameter values (a fresh random seed for
  `seed = random`, declared defaults otherwise) before submitting the prompt, so
  required widget inputs are present in the ComfyUI prompt.
- **Web editor Run**: pressing Run (or Ctrl+Enter) while a run is in progress now
  enqueues another run instead of being ignored. Queued runs start in FIFO order
  after the current one finishes, using the source captured at enqueue time; the
  button shows the number of pending runs and stays clickable. Waiting runs are
  listed in the Results panel with a per-row Cancel button, so any single queued
  run can be dropped without touching the currently executing one.
- **Generate history Compact mode**: a toggle in the history tools hides the recipe
  name, parameters, and actions so only outputs are shown. The representative output
  is the graph's return-value sink (`PreviewImage` / `PreviewAudio`) when present;
  the other outputs remain reachable through Details. The primary node is recorded
  with the history entry (`primaryNode`).
- **Generate history UX**: removed the redundant Expand button (thumbnails already
  open the lightbox), the ambiguous Use as input action (output→input chaining stays
  on image parameters as "Use latest output"), and Re-run (it resubmitted the same
  prompt with the same seed — use Reuse inputs + Generate instead).
- **Editor sidebar**: the API Reference now lists the selected node's input widgets
  and their hints (type, default, options, range, tooltip, `control_after_generate`,
  multiline/upload/socketless/dynamic/remote, bool on/off) alongside the node
  details. `/api/node` exposes `inputOrder` and the extra widget fields.

## [0.1.0-beta.2] — pending tag

- **ComfyUI URL split** (`COMFYUI_INTERNAL_URL` / `COMFYUI_PUBLIC_URL`,
  `--comfy-server` / `--comfy-public-url`): backend API calls now always use
  the internal address (e.g. `host.docker.internal:8188` in Docker) while the
  browser only sees the public one (e.g. `localhost:8188`). The old
  `COMFYC_COMFY_SERVER` is still accepted as a legacy alias for the internal
  URL. The web editor no longer persists the server address in localStorage;
  it is seeded from the server config via `GET /api/comfy-url`.
- **Formatter** (`comfyc fmt` / LSP / Web): raw string literals (`r"..."`,
  `r#"..."#`) are now preserved verbatim — newlines, content, and hash
  count stay as written instead of being collapsed into a single escaped
  line.
- **Compile**: constant lists passed to `COMFY_AUTOGROW_V3` inputs whose
  element is `forceInput` are lowered to `PrimitiveFloat`/`PrimitiveInt`/
  `PrimitiveString`/`PrimitiveBoolean` nodes linked to the expanded rows —
  the same shape real ComfyUI workflows (e.g. GLSLShader float sliders)
  use.
- **Agent conversion guide** (`docs/en|ja/agent/convert-workflow.md`): when
  object_info is unavailable, infer node classes (including custom-node
  classes absent from the schema) from the shape and values of inputs instead
  of stopping; bypassed nodes are kept in commented-out state with downstream
  links rewired to pass through; UI-form subgraphs are expanded as `fn`
  helpers.

## [0.1.0-beta.1] — beta freeze (pending tag)

First beta. Highlights since the pre-release development line:

- **Language `.chanpuru` v2.0** (normative spec in `docs/en/reference/`):
  typed ComfyUI graphs with `pub graph` entry points, inline-expanded `fn`
  helpers, compile-time `for`/`if`, lexical scoping with `let mut`,
  file-scope `const`, record literals, refined numeric types, `@ui(...)`
  generate-form hints, and the bare `math`/`string` libraries
  (`use math;`, `use string;`).
- **CLI `comfyc`** — `check` (incl. `--format json`), `compile`
  (`prompt`/`workflow`/`recipe` + embedded source, `extract`), `run`,
  `fmt`, `nodes sync`, `dirs`; multi-file projects and shared libraries
  via `--lib-path`.
- **LSP `comfyc-lsp`** — diagnostics, completion (incl. members),
  hover, go-to-definition, signature help, formatting.
- **Web UI `comfyc-web`** — editor (`/`) with live diagnostics and
  Run, generation form (`/generate`) with recipe tree, history,
  batch/sweep, custom JS widget plugins; external REST API
  (`/api/ext/v1/*`, token-authenticated); fixed OS-standard user
  directories; `--restrict-fs` access policy (experimental MXC layer).
- **Distribution** — Windows/Linux archives with checksums and
  GitHub build-provenance attestations, third-party license bundle +
  CycloneDX SBOM, GHCR distroless container image, GitHub Pages WASM editor.
- Verified execution of sample graphs on a real ComfyUI (CPU).

### Security hardening in this beta cut

- Editor API browser-attack guards: Host allowlist / same-origin Origin
  checks and rejection of non-JSON `Content-Type` on JSON endpoints when
  the header is present (the API token still protects only
  `/api/ext/v1/*` — see deployment docs).
- Strict ComfyUI `server` URL validation (origin only) on the editor
  endpoints that fetch from the server; `--restrict-fs` can no longer
  be bypassed via `POST /api/dirs`.
- ComfyUI custom header values are masked in API responses.
- Bounded request bodies and `/api/view` downloads; parser/evaluator
  nesting and compile-time expansion budgets (CCP0109 / CCP0404) so
  pathological inputs fail with diagnostics instead of crashing.

### Known limitations

- Socketless widget object defaults (CURVE etc.) are omitted; language-level
  representation of such values is unsupported.
- AUTOGROW/DYNAMICCOMBO validated mainly against the GLSLShader template.
- LSP: salsa incremental parsing, code actions, real-editor confirmation pending.
- Binaries are not code-signed (SmartScreen warnings expected).
- ComfyUI server URLs must be origins (`http://host:port`); path-prefixed
  proxy URLs (e.g. `https://host/comfyui`) are rejected by the editor API.

[0.1.0-beta.2]: https://github.com/koyumeishi/ComfyChanpuru/releases/tag/v0.1.0-beta.2
[0.1.0-beta.1]: https://github.com/koyumeishi/ComfyChanpuru/releases/tag/v0.1.0-beta.1

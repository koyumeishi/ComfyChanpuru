# 13. Compile-per-run, recipe.json retirement, and preset management (Issue #40)

> This document records the design decisions of 2026-12-27. **Implemented** (steps 1–6
> across 2026-12-27/28; recipe.json/variants cleanup and documentation completed).
> Issue #40 ("design review": stop passing a compiled recipe, compile the
> `.chanpuru` each time) is adopted in full, accepting breaking changes
> since the project is pre-release.
>
> Prerequisites: [`03-json-format.md`](03-json-format.md) §4 (recipe format —
> **retired by this document**), §4.1 (recipe tree — survives with changes),
> [`08-generate-widgets.md`](08-generate-widgets.md) (descriptor / widget
> descriptors), [`09-editor-mode-ui.md`](09-editor-mode-ui.md) (Editor
> deliverable definition — revised), [`10-custom-widgets.md`](10-custom-widgets.md)
> (plugins and descriptors), [`11-external-rest-api.md`](11-external-rest-api.md)
> (D8 / external API).

## 1. Background and decision

The current model is "compile once, then patch JSON at run time": recipe.json
carries each param's `json_path`, and `apply_params` patches values in.
Structural variation is limited to bool params used in `if` conditions, with
every combination pre-enumerated as `variants` (≤ 4 toggles = 2^n embedded
graphs). Non-bool params cannot influence structure at all; loop counts,
thresholds, and string branching are inexpressible.

Measured (release build, including process startup and file writes):

```text
txt2img 110ms / recipe_params 83ms / recipe_toggle 83ms / ui_showcase 84ms
```

A single compile takes under 100ms — negligible against image generation.
Therefore the intermediate artifact (recipe.json) is removed and the
canonical execution becomes **recompiling with defaults replaced by input
values** (decided 2026-12-27):

- generate mode becomes a mode that **references a `.chanpuru` and focuses
  only on input widgets and generated outputs** (the design of receiving a
  recipe is retired)
- Execution = compile with defaults replaced by inputs → prompt → submit to
  ComfyUI via `comfyc-web` as today (indirect submission via `/api/submit`
  + jobs is kept)
- Unnecessary CLI pieces may be removed as well

## 2. Terminology

| Term | Meaning |
|---|---|
| **recipe** | One `.chanpuru` published to generate (the original). Persistence is `.chanpuru` files only (directory and API path names are unchanged) |
| **descriptor** | The form definition obtained from a defaults compile (`params` + `outputs` + `meta`). Successor of recipe.json; **contains no graph** |
| **values** | A JSON object of param name → value. A **single shared format** across generate form / presets / history / external API / CLI |
| **preset** | A named values set for a recipe (+ optional preview media). The core use case: keeping several input variants (prompts, output sizes, …) for one workflow |
| **history** | A run record `{recipe reference, values, outputs}`. Restore = recompile from source + values |

## 3. Execution model

```text
.chanpuru (params = compile-time constants with declared defaults)
   ├─ check / editor / descriptor generation … deterministic compile on defaults
   │    (same invariant as the old toggle mechanism)
   └─ run … compile again with defaults replaced by input values → prompt.json
             → POST /api/submit (via comfyc-web) → ComfyUI
```

- **Determinism**: check and editor diagnostics compile deterministically on
  declared defaults (the existing invariant is kept). Only runs evaluate on
  actual values.
- **Performance**: a run compiles exactly one entry (~100ms). Sweeps of N
  items = N compiles (negligible vs generation time). The defaults compile
  for descriptors keeps the existing files+schema fingerprint cache
  (`recipes.rs`). No cache is needed on the run path (a values-hash keyed
  cache could be added later if ever necessary).

### 3.1 Language generalization — allow param references in const contexts, all types

- Scope: `if` conditions / `for` iterators / constant arithmetic / f-string
  interpolation / `.len`. `if width > 1024`, `for i in 0..count`,
  `for x in list_param`, `"{prompt} {style}"`, `items.len` all become writable.
- The bool-only toggle special-casing (`bool_formula_branch` toggle collection,
  `MAX_TOGGLE_PARAMS`, `variants` generation) is **removed entirely**,
  replaced by the general mechanism.
- The "params used in const contexts need a default value" requirement is
  generalized from bool-only to all types (CCP0314 message updated).
- There are two parallel const-eval implementations to generalize:
  `comfyc-typeck` (`check/pure.rs`, `check/stmt.rs`) and `comfyc-graph`
  (`lower/expr.rs`, `lower/stmt.rs`). Both get the same rule (evaluate on
  defaults).
- Run-time runaway protection is provided by the existing budgets: unroll
  ≤ 256 (`DEFAULT_UNROLL_LIMIT`), expand 2M, 100k nodes, 4MiB strings,
  100k list items. Exceeding them surfaces as a diagnostic → run failure.
- Replaced values are validated against declared types (`int<1..=50>` etc.)
  at bind time. The compiler is the final line of defense, so the
  duplication with descriptor validation is acceptable.

### 3.2 Implementation seam — replacing defaults in the param table

Values are injected by **replacing defaults in the param table**, not by
rebinding Values (decided 2026-12-27):

- Before lowering, replace the defaults in the param table (the `Builder`'s
  `self.params`, `builder.rs:run_inner`) with the actual values; the
  identities `Value::Param` / `Value::ColorParam` / `Value::SeedParam` stay
  untouched.
- Rationale: the color param's `.to_str(fmt=…)` format methods
  (`lower/call.rs`), autogrow param rows (`lower/autogrow.rs`), and seed
  binding all depend on param identity and would break under `Value::Const`
  binding (the old `Builder.overrides` approach). With table replacement the
  existing plumbing (emit default filling, format conversion, seeds) works
  against real values unchanged.
- Const-context evaluation reads the param table (generalizing what the old
  `bool_formula_branch` eval already did).
- The old `Builder.overrides` (bool binding) and `generate_variants` are
  removed.
- New entry points: `lower_file_with_values(file, schema, graph, values)` plus
  the "values → replacement values" normalization helper (§6), shared by CLI
  and web.

## 4. Retirement list (breaking)

| Retired | Where it lives today |
|---|---|
| **The recipe.json format itself** (03 §4) | `to_recipe_json*` (`comfyc-emit/recipe.rs`), `comfyc compile --recipe`, source embedding into recipes (workflow embedding §3.3 **stays**) |
| **The variants machinery** | `GraphVariant` / `graph.variants` / `generate_variants` / `MAX_TOGGLE_PARAMS` / `toggle_params`, emit's `variants` output, the param's `toggle` field |
| **json_path patch execution** | `apply_params` / `select_recipe_variant` / the `json_path`・`json_paths` fields (`comfyc-client`), `POST /api/patch` (`generate_api.rs`) |
| **The `structural` flag** | **Not adopted** (decided). With compile-every-run there is no patch-consistency problem, and generate mode never shows a graph, so there is nowhere to surface the distinction. If needed later it can be added additively to the descriptor |
| **Store's recipe JSON snapshots** | library (saved) / history storing the recipe body → source snapshot + values (§7) |
| **Editor handoff's recipe JSON** | `editor.js`'s `{recipe, server}` → `{source, graph, server}` |
| **External API's inline recipe JSON** | Removed from D8's three forms. Inline `source` remains behind a flag gate (`--allow-inline-recipe` → `--allow-inline-source`) |
| **The `examples/` directory convention** | Renamed to `presets/` (§7). The bundled `<stem>.recipe.json` is also retired |
| **In-repo *.recipe.json files** | `examples/*.recipe.json`, `recipes/image-basic/*.recipe.json`, etc. |
| **Generate UI's recipe-related displays** | The variants count (`generate.js`), recipe JSON inspection paths |

## 5. Descriptor (successor of recipe.json)

Returns only the projection needed for form generation. Effectively
recipe.json minus the graph, `json_path`, and `variants`:

```json
{
  "comfyc_version": "0.1.0",
  "schema_fingerprint": "sha256:…",
  "meta": {"name": "txt2img", "description": "…", "source_filename": "txt2img.chanpuru"},
  "params": [
    {"index": 0, "name": "prompt", "type": {"kind": "str", "multiline": true}, "default": ""},
    {"index": 3, "name": "seed",  "type": {"kind": "seed"}, "default": null, "control": "randomize"},
    {"index": 4, "name": "cfg",   "type": {"kind": "float", "min": 0.0, "max": 20.0, "step": 0.1}, "default": 7.0}
  ],
  "outputs": [{"node": "txt2img/SaveImage#0", "kind": "image"}]
}
```

- The `type` descriptors (`on`/`off`, `format`, `element_widget`, `widget`,
  plugin-related fields) keep the 08-generate-widgets / 10-custom-widgets
  specifications **as-is**.
- Generated from a defaults compile (relocate `comfyc-emit`'s `recipe_params` /
  `recipe_outputs` / `param_type_descriptor` from `recipe.rs` to
  `descriptor.rs`). Caching follows the existing `recipes.rs` fingerprinting.
- `schema_fingerprint` is informational (every run revalidates against the
  current schema anyway).
- Actual outputs after a run (counts can vary with structural params) come
  from the run compile's result.

## 6. Values format and normalization

- **Single format** `{"<paramName>": <value>}` shared by every path (decided):
  generate form / bundled presets / user presets / history / external API
  `values` / CLI `--values <file>` (same as the examples' `.values.json`).
- Normalization (values → param-table replacements) is driven by the
  descriptor and centralized server-side. The conversions that lived in
  `apply_params` merge here:
  - checkbox bool-enum → `bool` (emit shapes on/off strings per widget)
  - color → normalized hex (output format converted by emit per the
    `.to_str(fmt=…)` declaration)
  - list → element sequence (autogrow rows expand during lowering)
  - file/media → the `<subfolder>/<name>[temp]` annotated form (D10 in doc 11)
  - seed `control: "randomize"` → **the server rolls the seed and passes it
    as a value** (decided; same rule as `jobs.rs` today)
- Surfacing violations: type/range/enum violations become param-named
  diagnostics. In the external API, value-caused failures are 422
  `validation_failed`; structure-caused failures (unroll exceeded, compile
  error) are 422 `compile_failed` + diagnostics.

## 7. Preset management (replacing the library)

Use case: **keep several input sets for one workflow (`.chanpuru`) — different
prompts, output sizes, and so on — and switch between them.** So the units of
management are "a recipe (the `.chanpuru` original) plus the multiple input
setting files derived from it", and the old library (saving recipe snapshots)
is repurposed as **preset management**.

### 7.1 The three kinds of values and where they live

| Kind | Actual entity | Location |
|---|---|---|
| **bundled preset** | `<name>.values.json` (+ same-basename media = generated-example preview) | `presets/` directly under the recipe's directory (renamed from `examples/`) |
| **user preset** | `{id, name, target, values, createdAt}`. `target` is a tree recipe id or a handoff source | the store (successor of the old library; the API is renamed library → presets too) |
| **history** | run record `{target, values, outputs}`. Restore = recompile from source + values (decided). Provide a "save as preset" action | the store |

- A bundled preset requires a values.json; same-basename media is an optional
  preview. Whether to keep media-only entries (the old "generated examples")
  in the listing is a minor implementation-time decision.
- Recipes persist as `.chanpuru` files only (the tree directories). The store
  holds only presets and history. Editor-derived material arrives via
  handoff (one-shot, §9) or by saving a `.chanpuru` into a recipe directory
  (future work).
- Store v2: `{version: 2, presets: […], history: […]}`. Old library recipe
  snapshots are discarded (a best-effort migration extracting values from
  embedded sources into presets is optional).

### 7.2 UI

- Open a recipe → build the form from the descriptor → apply values via the
  preset picker (bundled + user, merged) → Run.
- **Because every run compiles, the UI does not distinguish which params
  affect structure** (per the no-`structural` decision).
- Prompt preview uses the same compile-with-values path as Run.

## 8. Web API changes (comfyc-web)

| API | Change |
|---|---|
| `GET /api/generate/recipes` | Kept. The response is a descriptor-derived summary (`examples` → `presets`) |
| `GET /api/generate/recipes/<id>` | Recipe body → **descriptor response** |
| `GET /api/generate/recipes/<id>/presets/<file>` | Renamed from `examples/<file>` (serves values / preview media) |
| `POST /api/generate/run` (new) | `{recipeId or handoff/source, values}` → compile with values → prompt → job. `POST /api/patch` is removed |
| `POST /api/generate/presets` CRUD (new) | Renamed/replaced library CRUD (`{target, values, name}`) |
| `POST /api/generate/handoff` | Body becomes `{source, graph, server}` (recipe JSON retired) |
| history | Records become `{target, values, outputs}`; restore uses the same path as run |
| `POST /api/run` (editor Run) | Kept (compile on defaults + random seed → submit) |

The browser never compiles (server only). Indirect submission to ComfyUI
via `/api/submit` + jobs stays as-is.

## 9. Editor mode

- Handoff: `{source, graph, server}`. Unsaved buffers and multi-file
  projects pass source + modules with the same ProjectContext treatment as
  `/api/run`.
- The recipe tab in Artifacts is removed (prompt / workflow stay). Doc 09's
  "the Editor's main deliverable is the Recipe" is revised to "the deliverable
  is the `.chanpuru` itself".
- `/api/run` stays as-is (a values entry point can be added later).

## 10. CLI (comfyc)

| Kind | Items |
|---|---|
| Kept | `check` / `compile` (prompt, `--workflow`) / `fmt` / `nodes` / `dirs` / `extract` (**workflow.json only**; the recipe path is removed) |
| Removed | `compile --recipe`, the recipe part of `--no-embed-source` |
| Added | `run --set <name>=<value>` (repeatable) and `run --values <file>` — same values format as §6. Compile with replaced defaults → execute |

`comfyc-client` drops `apply_params` / `select_recipe_variant` and shrinks to
**enqueue / poll / download against ComfyUI**.

## 11. Crate impact table

| crate | Change |
|---|---|
| `comfyc-graph` | add `lower_file_with_values`; default replacement in the param table; allow params in const contexts (`lower/expr.rs`, `lower/stmt.rs`); remove `variants`/`GraphVariant`/`generate_variants`/`overrides` (bool binding) |
| `comfyc-typeck` | generalize const evaluation in `check/pure.rs`, `check/stmt.rs` the same way; generalize the default-value requirement to all types |
| `comfyc-emit` | `recipe.rs` → `descriptor.rs` (params/outputs/meta only). Remove `to_recipe_json*`, variants output, recipe source embedding |
| `comfyc-client` | remove the `apply_params` family; shrink to the HTTP client |
| `comfyc-web` | `recipes.rs` (descriptor + presets rename), `generate_api.rs` (drop `handle_patch` → run-compile), `jobs.rs` (compile with values), `store.rs` (v2: presets + history), `ext_api/*` (internal swap, vocabulary kept), `editor.js` / `generate.js` |
| `comfyc-cli` | as §10 |
| docs | as §12 |

## 12. Migration, tests, and documentation updates

- Delete in-repo `*.recipe.json` (under examples/ and recipes/).
- Tests: rewrite `comfyc-emit` recipe tests as descriptor tests; delete
  `comfyc-client` `apply_params` tests; replace patch/variants cases in
  `comfyc-web/tests/app.rs` with run-compile cases; add CLI `run.rs` cases
  for `--set`/`--values`; add `comfyc-graph`/`comfyc-typeck` tests for value
  replacement and generalized const-context params (if thresholds, for
  counts, list params, range violations, unroll overflow).
- Docs: replace 03 §4 with this document's §5; update §4.1 to the `presets/`
  convention; drop the `*.recipe.json` row from 00-overview's deliverables;
  remove `json_path` wording from 08; revise the deliverable definition in
  09; note the unchanged descriptor shape in 10; update 11's D8 (drop
  `library:`, `--allow-inline-source`); README / CHANGELOG.
- Store v2 migration (§7.1).

## 13. Implementation order (handoff)

1. **Language side**: `comfyc-graph` + `comfyc-typeck` — param table
   replacement, const-context generalization, variants removal (at this
   point the `recipe_toggle` example should still work with toggle params in
   `if`, now without variants)
2. **emit**: relocate `recipe.rs` → `descriptor.rs`; shrink `comfyc-client`
3. **web**: run-compile endpoint, descriptor responses, store v2, presets
   rename; swap `generate.js` / `editor.js`
4. **external API**: swap create/descriptor/params internals; drop `library:`
5. **CLI**: remove `--recipe`; add `run --set` / `--values`
6. Docs, examples, and in-repo artifact cleanup

Each stage can keep the workspace's tests green (1–2 are pure library
changes; 3–5 are incremental server/CLI swaps).

## 14. Decision record (2026-12-27)

| Item | Decision |
|---|---|
| Execution model | Retire recipe.json receiving. Execution = recompile with defaults replaced by input values (Issue #40 adopted in full; breaking changes accepted) |
| generate mode | Reference `.chanpuru`; focus only on input widgets and generated outputs |
| seed `control:"randomize"` | The server rolls the seed and passes it as a value |
| history restore | Recompile from source + values (a schema-drift failure with diagnostics is the correct behavior) |
| `structural` flag | **Unnecessary — not emitted** (meaningless once every run compiles) |
| values format | Unified single format `{"<paramName>": <value>}` across all paths |
| Terminology & management | recipe = the `.chanpuru` original / **preset** = multiple derived input sets. The library is repurposed into preset management |
| Keeping the term "recipe" | "recipe" continues to mean the `.chanpuru` unit, not an artifact (avoids renaming churn in dirs and API paths) |

## 15. Remaining open points (decide lightly during implementation)

- ~~Whether to keep media-only entries (old "generated examples") in the
  presets listing (§7.1)~~ — implemented: media-only and values-only entries are both listed as presets
- Whether to expose a `preset:` ref in the external API (optional, since
  values can be passed directly) — not implemented (open)
- An editor feature to save a `.chanpuru` into a recipe directory (future) — open
- Preset import/export UI (the file format being shared makes transfer
  itself trivial) — open

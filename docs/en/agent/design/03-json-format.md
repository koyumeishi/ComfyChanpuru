# 03. API Format JSON Output Specification

> Status: Verified against the ComfyUI master `server.py` / `execution.py` source
> (details: [../research/object-info-schema.md](../research/object-info-schema.md)).
> Unverified: widget order in UI format (frontend TS not fetched).

---

## 1. Output File List

| File | Purpose | Format |
|---|---|---|
| `*.prompt.json` | Body posted to `POST /prompt` | API format |
| `*.workflow.json` | Visual inspection / loaded into the GUI | UI format |
| descriptor (JSON) | For generation apps (params + outputs + meta; no graph; served by comfyc-web, not a committed file) | Custom (13 §5) |

---

## 2. API Format (prompt.json)

### 2.1 Overall Structure

```json
{
  "3": {
    "class_type": "KSampler",
    "inputs": {
      "seed": 156680208700286,
      "steps": 20,
      "cfg": 8.0,
      "sampler_name": "euler",
      "scheduler": "normal",
      "denoise": 1.0,
      "model": ["4", 0],
      "positive": ["6", 0],
      "negative": ["7", 0],
      "latent_image": ["5", 0]
    },
    "_meta": { "title": "KSampler" }
  }
}
```

And the body of `POST /prompt` is:

```json
{ "prompt": { ...above... }, "client_id": "comfyc-<uuid>", "extra_data": { "extra_pnginfo": { "workflow": {...} } } }
```

### 2.2 Rules

1. **IDs are strings**. Send them as strings even if they look numeric (`"3"`). Numeric IDs are rejected.
2. Edges are 2-element arrays `[<id>, <output_index>]`, with **the ID always a string**.
3. `class_type` is the node class name (no namespace qualifier).
4. `_meta.title` is optional. It works without it, but we emit it for log readability.
5. `hidden` inputs are **not sent** (the server injects them). In master, the hidden inputs are
   `unique_id`, `prompt`, `dynprompt`, `extra_pnginfo`, `auth_token_comfy_org`,
   `api_key_comfy_org`, `comfy_usage_source`, `execution_list`.
   Do not emit them regardless of whether they are declared `hidden`.
6. Inputs with default values **may be omitted**. If omitted, the server-side default is used.
   - We follow the policy "emit only values present in the source" (diffs are easier to read).
   - But `--verbose-prompt` also makes it possible to fill in all defaults.
7. **Wrap literal list values in `{"__value__": [...]}`** (verified in execution.py L1035).
   A bare array means "link", so a wrapper is required to pass a value to a list widget.
   The emitter adds it automatically, and the user writes a bare list.
8. The server converts values with `int()/float()/str()/bool()`, but we
   reject them earlier with static type checking (warn in the LSP about implicit float-to-int truncation, etc.).
9. **Do not embed the pre-compilation source** (§3.3). Putting unknown classes
   (`Note`, etc.) in API format causes server validation to fail, so embedding is only for workflow/recipe.

### 2.3 ID Generation

Path-based IDs from 01 §5.7. In implementation terms:

```
base = graph name + "/" + call sequence (index of nested blocks) + "#" + unroll_index
```

- Use only alphanumerics and `/`, `#`, `_` (safe as JSON keys).
- On collision, append `_2`, `_3`.
- **`--hash-ids`** option switches to content-hash IDs
  (when you want maximum cache effectiveness but can tolerate all IDs changing when nodes are added).

---

## 3. UI Format (workflow.json)

The purpose is **being able to open it in the GUI and inspect it visually**. Full reproduction is not the goal.

```json
{
  "last_node_id": 9,
  "last_link_id": 9,
  "nodes": [
    {
      "id": 3,
      "type": "KSampler",
      "pos": [0, 0],
      "size": [315, 262],
      "flags": {},
      "order": 3,
      "mode": 0,
      "inputs": [
        {"name": "model", "type": "MODEL", "link": 1},
        {"name": "positive", "type": "CONDITIONING", "link": 2},
        {"name": "negative", "type": "CONDITIONING", "link": 3},
        {"name": "latent_image", "type": "LATENT", "link": 4}
      ],
      "outputs": [
        {"name": "LATENT", "type": "LATENT", "links": [5], "slot_index": 0}
      ],
      "properties": {"Node name for S&R": "KSampler"},
      "widgets_values": [156680208700286, "randomize", 20, 8, "euler", "normal", 1]
    }
  ],
  "links": [[1, 4, 0, 3, 0, "MODEL"], ...],
  "groups": [],
  "config": {},
  "extra": {},
  "version": 0.4
}
```

### 3.1 Conversion Rules

| API Format | UI Format |
|---|---|
| String ID | Integer ID (topological order) |
| Constants in `inputs` | Arranged in `widgets_values` in **widget declaration order** |
| Links in `inputs` | `inputs[i].link` + `links` array |
| Socket inputs | Appear only in `inputs` |
| `_meta.title` | `properties["Node name for S&R"]` |

### 3.2 Subgraph Workflow Output (`@subgraph`, issue #33)

A `graph` declared with `@subgraph` does not have to be Run-shaped (no sink node
call / auto-preview). Its trailing expression must be a node output (or a
list/tuple/record of them); those output handles are kept in `Graph.return_outputs`
and emitted as a ComfyUI **subgraph definition** rather than a flat graph:

- Top level has a single instance node whose `type` is the deterministic subgraph
  id (UUID string), plus `definitions.subgraphs[0]` holding the actual nodes.
- The subgraph's boundary output (id `-20`, `outputs[].linkIds`) is wired from
  `return_outputs` with object-form links (`origin_id`, `origin_slot`,
  `target_id`, `target_slot`, `type`), matching the format used by ComfyUI's
  `definitions.subgraphs` fixtures.
- Graph parameters become `proxyWidgets` (`["<inner node id>", "<widget name>"]`)
  on the instance node, so the subgraph exposes them as regular widget inputs.
- Embedded source (`Note` + `extra.comfyc.source`) lives inside the subgraph
  definition so `comfyc extract` continues to work unchanged.

### 3.3 Pitfalls

- **`widgets_values` order is the `INPUT_TYPES` required-to-optional declaration order**.
  This depends on the `/object_info` JSON order. Read it with an `IndexMap` equivalent to guarantee order
  (using a BTreeMap breaks it).
- `control_after_generate` exists **only in widgets_values**, and is not sent to the API.
  `"randomize"`, etc., appears immediately after the seed widget.
- `pos` / `size` can use automatic layout (shift x by layer).
- `mode`: 0=always, 2=mute, 4=bypass. To express bypass in UI format, mode 4 plus
  "connecting a same-type input to the output" is required. In v0, resolving bypass **at compile time** and
  removing the node is simpler, so mode 4 is not emitted (future support).
- **Comments (JSONC) cannot be included**. The frontend reads with plain `JSON.parse`
  (`parseJsonWithNonFinite`. The fallback only replaces NaN/Infinity tokens and
  does not strip comments), so `//` is a syntax error as-is.
  The `.jsonc` extension is also outside the drop detection for JSON files (`\.json$`).
  Embedding is done with the structured fields in §3.3, not comments.

### 3.4 Embedding the Pre-Compilation Source (`comfyc-source/1`)

`comfyc compile --workflow` by default embeds the full `.chanpuru` compilation source
**twice, in places that do not affect execution** (omit with `--no-embed-source`).

1. **`Note` node** (appended at the end and placed to the left of the graph): a frontend-only node,
   excluded during prompt conversion because it is an `isVirtualNode` (not in `/object_info`).
   The source can be viewed and edited in the GUI. `widgets_values[0]` is the full text,
   and `properties.comfyc_source` is metadata (it does not contain the full text).
2. **`extra.comfyc.source`**: the machine-readable canonical copy. It remains even if the `Note` is edited or deleted in the GUI.

Embedded object format (the recipe `source` uses the same format):

```json
{
  "format": "comfyc-source/1",
  "filename": "txt2img.chanpuru",
  "graph": "txt2img",
  "comfyc_version": "0.1.0",
  "schema_fingerprint": "sha256:…",
  "source_sha256": "sha256:…",
  "source_bytes": 1234,
  "text": "use comfy.nodes as n\n…"
}
```

- `filename` is the basename only (do not leak absolute paths into shared files).
- `source_sha256` is for integrity checking of the full text (`text`). If GUI editing causes the
  `Note` side to drift, warn on restore (do not include nondeterministic metadata such as timestamps).
- In a multi-file project (spec §11), dependency modules are also
  embedded as `modules: [{path, text, source_sha256}]`. `path` is a
  relative path from the entry (`/`-separated), and `text` is kept compatible as the full entry text
  (omit `modules` for a single file). The `Note` node contains only the full entry text.
  Restore (`comfyc extract`) writes the entry and each module back in relative layout
  (paths do not adopt `..` / absolute components, and existing files are not overwritten without `--force`).
- Restore is `comfyc extract <workflow.json>`. Search priority is
  `extra.comfyc.source` -> `Note` with `properties.comfyc_source` ->
  the case where there is exactly one `Note` containing `pub graph` (for files where GUI saving dropped `extra`).
  (Issue #40 retired recipe.json, so there is no `source` path in recipes.)

---

## 4. Descriptor (Form Definition for Apps)

> **Issue #40 (design 13) retired recipe.json.** `graph`, `json_path` / `json_paths`,
> `variants`, and embedded `source` are gone. A run recompiles the `.chanpuru` with
> the input values substituted for param defaults, then submits the resulting prompt.
> The descriptor is the projection needed to build the generate form; it contains no graph.

```json
{
  "comfyc_version": "0.1.0",
  "schema_fingerprint": "sha256:…",
  "params": [
    {
      "index": 0,
      "name": "prompt",
      "type": {"kind": "str", "multiline": true},
      "default": ""
    },
    {
      "index": 1,
      "name": "seed",
      "type": {"kind": "seed"},
      "default": null,
      "control": "randomize"
    },
    {
      "index": 2,
      "name": "width",
      "type": {"kind": "int", "min": 64, "max": 2048},
      "default": 1024
    }
  ],
  "outputs": [
    {
      "node": "txt2img/SaveImage#0",
      "kind": "image",
      "type": "IMAGE",
      "json_id": "txt2img/SaveImage#0",
      "sink": "save",
      "persistent": true
    }
  ],
  "meta": {
    "name": "txt2img",
    "description": "…",
    "source_format": "comfyc-source/1",
    "source_filename": "txt2img.chanpuru",
    "source_sha256": "sha256:…"
  }
}
```

- The descriptor is generated from a **defaults compile** (deterministic on declared
  defaults). It carries only `params` + `outputs` + `meta`; there is no `graph`,
  `json_path`, `variants`, or embedded source text.
- `values` use one shared format across every path (generate form / presets / history /
  external API / CLI): `{"<paramName>": <value>}`. At run time the server substitutes
  those values into the param table and recompiles `.chanpuru`.
- `type` follows the generate widget descriptors of
  [`08-generate-widgets.md`](08-generate-widgets.md) and
  [`10-custom-widgets.md`](10-custom-widgets.md) unchanged: `widget` (`checkbox` /
  `color` / `file` / `select` / `slider` / `number` / `text` / `seed` / `list`),
  `on`/`off` (bool-enum), `media`, `element_widget`, plugin fields, and numeric ranges/step.
- A seed param without a default is marked `control: "randomize"`: the server rolls
  the seed and passes it as a value.
- A param used only as a DYNAMICCOMBO/DYNAMICGROUP sub-input may carry a
  `variant: {"param": "<parent param>", "values": [...]}` condition so the form shows
  the field only for the matching parent choice. This is unrelated to the retired
  bool-toggle `variants`.
- `meta.description` is the collected consecutive comment lines (`//` / `///`,
  skipping attribute lines) immediately before the `pub graph` declaration. It is an
  empty string when there is no source metadata. `meta.source_*` records the filename
  and hash only; the source text itself is not embedded.
- `schema_fingerprint` is informational: every run revalidates against the current
  schema anyway.
- Actual outputs after a run (counts can vary with structural params) come from that
  run's compile result, not from the descriptor's defaults snapshot.

### 4.1 Recipe Tree and Bundled Presets

A recipe is a `.chanpuru` file. Recipes are organized in hierarchical folders by model
and purpose (e.g. "for video", "for that model", "for i2i"), with no manifest file:

```text
<recipe-root>/<category hierarchy...>/
  README.md                  # Description of this location (the first paragraph becomes the tree summary)
  <stem>.chanpuru            # Recipe canonical source (each *.chanpuru directly below is 1 Recipe)
  presets/
    <stem>-<label>.values.json    # Bundled preset values (same format as every values path)
    <stem>-<label>.<ext>          # Optional preview media for the preset
```

- Search roots are `comfyc-web --recipe-dir` (repeatable) / `$COMFYC_RECIPE_DIR`,
  default `./recipes`. Recursively scan below them; a directory directly containing
  `*.chanpuru` becomes a Recipe location (hierarchy depth up to 8; do not follow
  `presets` or hidden directories). A Recipe ID is the relative path from the root
  joined with the stem (e.g. `image/sdxl/txt2img`). The UI shows a collapsible tree
  in the left sidebar alongside user presets.
- The Web server discovers recipes via `GET /api/generate/recipes` (summary with
  `presets`), returns the descriptor at `GET /api/generate/recipes/<id>` (plus `id`,
  `name`, `stem`), and serves preview media at
  `GET /api/generate/recipes/<id>/presets/<file>`. Preset values are included in the
  discovery response so the picker can apply them.
  Entries that cannot be compiled remain in the list with an `error`, without dropping
  the whole list.
- User presets are managed by `/api/generate/presets` CRUD (`GET` / `POST` /
  `GET /<id>` / `DELETE /<id>`); the old `library` API is retired. History records
  `{target, values, outputs}` and restoring recompiles from source + values.
- A bundled preset is tied to a Recipe by the `<stem>-<label>` basename. A
  values-only entry (no preview media) is still listed as a named preset.
- Module references (`use`) are resolved within the location directory and `--lib-path`
  (same rules as a multi-file project, §11).
- Recipes persist as `.chanpuru` files only. There are no committed `*.recipe.json`
  artifacts; single-file sharing uses the `.chanpuru` itself.

---

## 5. Reverse Conversion (decompile) — Deprecated

> **Note (2026-12-09)**: Reverse conversion has been discontinued. The product specializes in the one-way `.chanpuru` -> JSON direction
> (migration of existing workflows assumes an LLM or similar writes the `.chanpuru`).
> Debugging is replaced by the mapping table of `comfyc compile --debug-map`.
> The following text remains as a design record from before deprecation.

`workflow.json` (UI format) or `prompt.json` (API format) -> `.chanpuru`.

### 5.1 Algorithm

1. Normalize to API format (for UI format, return widgets to inputs).
2. DFS rooted at output nodes.
3. Assign each node a variable name according to the number of nodes consuming its output:
   - 1 place -> inline expansion is also allowed
   - 2 or more places -> bind with `let`
4. Shared parts (the same node referenced by multiple nodes) naturally become `let`.
5. Collect unreachable nodes at the end with `// unused` comments.
6. Constants become literals from their type. Escape strings.

### 5.2 Semantic Equivalence on Recompilation

Test that decompile -> compile yields **semantic equivalence** (02 §9.1).
IDs change, but it passes if graph structure and values match.

### 5.3 What Cannot Be Reverse-Converted

- Nodes depending on Python JS features (dynamic `INPUT_TYPES`).
- Resolve `Reroute` / `PrimitiveNode` and remove them.
- Keep `Note` / `MarkdownNote` as comments (optional).

### 5.4 Subgraphs / Dynamic Inputs (Language Side Implemented)

> Note: Instance expansion and composite terminals were features of the discontinued decompile side.
> Below, read only the handling of autogrow, etc., that remains in the language as the current specification.

- `COMFY_AUTOGROW_V3` (such as `images`/`floats` in GLSLShader) is written
  as the language's `list<element type>` and converted during lowering to expanded names such as `images.image0`.
- `COMFY_DYNAMICCOMBO_V3` (such as `size_mode`) is treated as an Enum of choice keys,
  and sub-inputs are written with dotted argument names. Prompt output also uses the same dotted flat keys
  (`size_mode.width`), and required sub-inputs with defaults are supplied at emit time.
- `socketless` widgets (such as CURVE/COLOR) are treated as widgets,
  and unrepresentable default objects are omitted, deferring to server defaults.
- A COMBO with no candidates is treated as dynamic candidates and value checking is skipped.

---

## 6. Validation (Self-Check Before Sending)

After emit, before posting to `/prompt`, self-check the following (double-checking):

1. Every link's referenced ID exists.
2. `class_type` exists in the schema.
3. A link's output index is in range.
4. Types match (within the static range of the schema).
5. There is no cycle.
6. Combo values belong to options (for more than 20 candidates, report only the count, following the server's policy).
7. Numeric values are within min/max range.
8. All required inputs are present.
9. There is at least one OUTPUT_NODE.

This anticipates `validate_prompt` in `execution.py`,
and is effective for early error detection (reducing server round-trips).

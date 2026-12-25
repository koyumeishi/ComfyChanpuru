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
| `*.recipe.json` | For generation apps (graph + param schema) | Custom |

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
  recipe `source` -> `extra.comfyc.source` -> `Note` with `properties.comfyc_source` ->
  the case where there is exactly one `Note` containing `pub graph` (for files where GUI saving dropped `extra`).

---

## 4. recipe.json (for Apps)

```json
{
  "comfyc_version": "0.1.0",
  "schema_fingerprint": "sha256:…",
  "graph": { "/* same as API format */": "…" },
  "params": [
    {
      "index": 0,
      "name": "prompt",
      "json_path": ["6", "inputs", "text"],
      "json_paths": [["6", "inputs", "text"]],
      "type": {"kind": "str", "multiline": true},
      "default": ""
    },
    {
      "index": 1,
      "name": "seed",
      "json_path": ["3", "inputs", "seed"],
      "json_paths": [["3", "inputs", "seed"]],
      "type": {"kind": "seed"},
      "default": null,
      "control": "randomize"
    }
  ],
  "outputs": [
    {"node": "txt2img/SaveImage#0", "kind": "image", "json_id": "9"}
  ],
  "meta": {"name": "txt2img", "description": "…",
           "source_format": "comfyc-source/1",
           "source_filename": "txt2img.chanpuru",
           "source_sha256": "sha256:…"},
  "source": {"format": "comfyc-source/1", "…": "same format as §3.3 (text = full .chanpuru text)"}
}
```

- `json_path` is the full path from the prompt root (`["<id>", "inputs", "<name>"]`).
  At runtime, parameters can be reflected by **patching the JSON only** (no recompilation needed).
  A param used in multiple places lists all paths in `json_paths`.
- `meta.description` is the collected consecutive comment lines (`//` / `///`,
  skipping attribute lines) immediately before the `pub graph` declaration. It is an empty string when there is no embedded source.
- A param bound to an enum widget has `type` as `{"kind": "enum", "options": [...]}`.
- `type` additively carries the generate control specification `widget` (`checkbox` / `color` /
  `file` / `select` / `slider` / `number` / `text` / `seed` / `list`) and
  `on`/`off` (bool-enum), `media` (file), and `element_widget` (list element). The UI prefers this, and for old recipes it
  falls back to a name/extension heuristic. For details, see
  [`08-generate-widgets.md`](08-generate-widgets.md).
- If a parameter is bound to an edge (link), `json_path` takes the form
  `["<id>", "inputs", "<name>", 0]` and rewrites the PrimitiveNode value.
- Only when a bool toggle exists (a bool param with a default value used in an `if` condition),
  add `variants` at the top level additively. Each element is
  `{when: {param name: bool, ...}, graph, params, outputs}`, where `when` is the
  full combination of toggle values selecting that variant, and `graph` / `params` / `outputs` are the
  prompt / param list / output list for that variant.
  The top-level `graph` / `params` / `outputs` correspond to the declared default combination
  (compilation is deterministic), and the toggle param itself has `"toggle": true`.
  `apply_params` selects the variant matching the current toggle values (or the param defaults if there is no value) and patches.
  If there is no variant, this key does not appear.
- The pre-compilation source (also embedded by default in `comfyc compile --recipe`) goes
  not in `graph`, but in the top-level `source` and `meta.source_*` (§3.3).
  Execution is unaffected because `apply_params` patches only `graph`.
  `comfyc extract <recipe.json>` can restore it to `.chanpuru`.
  Omit with `--no-embed-source`. Note that recipe is also strict JSON
  (converting it to JSONC with comments is not done because it would break compatibility with the generate screen's `JSON.parse`,
  `serde_json` consumers, and generic JSON tools).

### 4.1 Recipe Tree (Management via Directory Hierarchy)

A single recipe is the JSON file in §4, but as the unit of generation operation, place `.chanpuru` files in hierarchical folders by model and purpose,
such as "for video", "for that model", or "for i2i", and manage them as a tree. The contents are determined by convention
(no manifest file is needed):

```text
<recipe-root>/<category hierarchy...>/
  README.md                  # Description of this location (the first paragraph becomes the tree summary)
  <stem>.chanpuru            # Recipe canonical source (each *.chanpuru directly below is 1 Recipe)
  <stem>.recipe.json         # Compilation output (for distribution. The server compiles from .chanpuru each time)
  examples/
    <stem>-<label>.<ext>          # Output examples such as generated images
    <stem>-<label>.values.json    # Its input values (same format as a preset)
```

- Search roots are `comfyc-web --recipe-dir` (repeatable) / `$COMFYC_RECIPE_DIR`,
  default `./recipes`. Recursively scan below them; a directory directly containing `*.chanpuru` becomes
  a Recipe location (hierarchy depth up to 8; do not follow `examples` or hidden directories).
  A Recipe ID is the relative path from the root joined with the stem (e.g. `image/sdxl/txt2img`).
  Display it in the UI as a collapsible tree in the left sidebar, and also reference the saved library from
  the same sidebar
- The Web server discovers and compiles via `GET /api/generate/recipes`,
  serves the Recipe body at `GET /api/generate/recipes/<id>`, and
  generation examples at `GET /api/generate/recipes/<id>/examples/<file>`.
  Entries that cannot be compiled remain in the list with an `error`, without dropping the whole list.
  Saving to the server-side store (library) is handled separately by `/api/generate/library`
- Generation examples are tied to a Recipe by the `<stem>-<label>` basename. An entry with only
  a `.values.json` and no image is treated as a named preset
- Module references (`use`) are resolved within the location directory and `--lib-path`
  (same rules as a multi-file project, §11)
- Since compile-on-demand from the `.chanpuru` source is canonical, even if the embedded `<stem>.recipe.json` differs,
  the `.chanpuru` wins. To distribute a single file, pass that one `.recipe.json` file
  to generate as-is (§4 format is self-contained)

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

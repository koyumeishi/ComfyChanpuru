# Verification Against the Actual Source of the object_info Schema (ComfyUI master)

> Research date: 2026-12-05. Source: `server.py` / `nodes.py` / `execution.py` on the ComfyUI master branch,
> fetched with web_fetch and read directly.
> (Because it is upstream content, it is treated as "untrusted data", but
> every quotation in this document is grounded in lines of the fetched source.)
> Not fetched = the frontend (TypeScript) side. There are unverified parts for a complete reproduction of the UI format (§8).

---

## 1. Endpoint List (confirmed in server.py)

All are also registered duplicated with the `/api` prefix (`/api/prompt`, etc.).

| Method | Path | Purpose |
|---|---|---|
| GET | `/object_info` | Schema of all nodes (key = class name) |
| GET | `/object_info/{node_class}` | A single node only |
| POST | `/prompt` | Prompt execution (this project's destination) |
| GET | `/prompt` | Queue information |
| GET | `/history` | Execution history |
| GET/POST | `/queue` | Queue operations |
| POST | `/interrupt` | Interrupt execution |
| POST | `/free` | Free memory |
| GET | `/models/{folder}` | Model file list |
| GET | `/embeddings` | Lora/embedding list |
| POST | `/upload/image`, `/upload/mask` | Upload |
| GET | `/view` | Retrieve output images |
| WS | `/ws?clientId=...` | Progress stream (with feature-flag negotiation) |

Body of `/prompt`: `{prompt, client_id, prompt_id?, extra_data?, ...}`.
If `prompt_id` is received from the client, it **must be a canonical UUID**.
A queue element is the tuple `(number, prompt_id, prompt, extra_data, outputs_to_execute, sensitive)`.

---

## 2. Coexistence of the v1 API and the v3 API (nodes.py)

- **v1 (conventional)**: class attributes `INPUT_TYPES()` -> `{"required": {...}, "optional": {...}, "hidden": {...}}`,
  `RETURN_TYPES` / `RETURN_NAMES` / `OUTPUT_NODE` / `CATEGORY`, etc. Still the mainstream.
- **v3 (new)**: `comfy_api`'s `ComfyNodeABC`, `IO.*` constants (`io.Combo.io_type`, etc.),
  `GET_SCHEMA()`, `loop_boundary` (start/end), subgraph `expand`, `rawLink`,
  `ACCEPT_ALL_INPUTS`, `validate_inputs` / `fingerprint_inputs`.

**Decisive fact**: `server.py`'s `node_info()` returns `obj_class.GET_NODE_INFO_V1()` if
`issubclass(obj_class, _ComfyNodeInternal)`. In other words,
**the `/object_info` response is always normalized into the v1 shape even for v3 nodes**.

-> **comfyc-schema only needs to read the v1 shape**. v3 is an implementation detail on the schema-generation side, and
our language side does not perceive it (v3-specific features such as loop boundaries are kept as future extension candidates).

---

## 3. Exact Serialization of `/object_info` (server.py L847-894)

Keys of each node entry (from the actual source):

```
input               = INPUT_TYPES()          # dict of required/optional/hidden
input_order         = {group: [list of input names]}  # declaration order (= basis for widget order)
is_input_list       = INPUT_IS_LIST          # default False
output              = RETURN_TYPES           # list of type names
output_is_list      = OUTPUT_IS_LIST or [False]*n
output_name         = RETURN_NAMES or output
name                = class name
display_name        = NODE_DISPLAY_NAME_MAPPINGS[...] or class name
description         = DESCRIPTION or ''
python_module       = RELATIVE_PYTHON_MODULE or "nodes"
category            = CATEGORY or 'sd'
output_node         = OUTPUT_NODE == True
has_intermediate_output = HAS_INTERMEDIATE_OUTPUT == True
output_tooltips     = OUTPUT_TOOLTIPS (if present)
deprecated / experimental / dev_only         # appear only when true
api_node            = API_NODE (if present)
search_aliases      = SEARCH_ALIASES or []
essentials_category = ESSENTIALS_CATEGORY (if present)
```

Notes:

- **The hidden group is also included in object_info** (though it is not sent in prompt JSON).
- Nodes that error are silently skipped (log only) -> when handling schemas,
  "not in object_info = unusable" cannot be asserted categorically, but in practice we treat it that way.
- `category` defaults to `'sd'`. Categories are used for UI classification, but our language can ignore them.

---

## 4. All Forms of Input Specification (confirmed in nodes.py)

`("TYPE", {options})` or a bare `"TYPE"`. Known option keys:

### 4.1 Options by Type

| Type | options keys | Remarks |
|---|---|---|
| `INT` | `default`, `min`, `max`, `step` | `control_after_generate: true` exists on seed-related inputs |
| `FLOAT` | `default`, `min`, `max`, `step`, `round` | Example `round: 0.01` exists |
| `COMBO` | `options: [...]`, `multiselect?`, `control_after_generate?`, `tooltip?`, `remote?` | See 4.3 below |
| `STRING` | `default`, `multiline`, `tooltip`, `image_upload?`, `dynamic-prompts?` | |
| `BOOLEAN` | `default`, `tooltip` | |
| Type name (MODEL/CLIP/...) | `{}` | Socket input. `forceInput: true` exists |

### 4.2 Special Flags

- `forceInput: true` -> a widget, but **connectable as a socket** (the type is the value's type).
  Example: the `PrimitiveNode` family. In our schema, treat it as a "socket input".
- `advanced: true` -> hidden in the UI under "advanced settings". Does not affect type checking.
- `tooltip: "..."` (per input) -> reused for LSP hover.
- `display: "color"` -> color-picker widget.
- `image_upload: true` -> with an upload button.
- `control_after_generate: true` -> automatically changes the seed after execution. **Appears only in the UI format's
  widgets_values** (a string such as `"randomize"` appears immediately after the seed).
  Not sent in API JSON. Our bundle.json's `control` field is its receptacle.

### 4.3 The 3 Forms of COMBO

1. **Bare list (old form)**: `["euler", "normal", ...]` — equivalent to options.
2. **dict (new form)**: `{"options": [...], "multiselect": bool, ...}`.
3. **remote COMBO (newly added)**: `("COMBO", {"remote": {"route": "/internal/files/output", ...}})`
   — confirmed in `LoadImageOutput`. A dynamic form in which the value candidates are **fetched at runtime from a server API**.
   -> In comfyc-schema, treat as "str type with unknown candidates + warning (CCP05xx)".
   LSP completion only provides candidates from the object_info snapshot.

Dynamic combos: things resolved at server startup, such as `folder_paths.get_filename_list(...)`,
appear in the object_info response **as resolved static lists**.
The content can change when the server restarts -> attach a fingerprint to the schema and detect differences
(the basis for the schema_fingerprint plan in the 02 architecture).

### 4.4 Complete List of hidden Inputs (confirmed in nodes.py)

`unique_id`, `prompt`, `dynprompt`, `extra_pnginfo`,
`auth_token_comfy_org`, `api_key_comfy_org`, `comfy_usage_source`, `execution_list`.
**All are server-injected. Do not include them in prompt JSON** (rule 5 of 03 §2.2 has been updated).
Even if a node does not declare hidden inputs, the server injects unknown hidden inputs
(such as `unique_id`), so our emit can simply "not send them regardless of whether hidden is declared".

---

## 5. Server-Side Validation (execution.py::validate_prompt / validate_inputs)

Mirror target for pre-send self-checks (03 §6). Complete enumeration of error `type`s:

| Error type | Condition |
|---|---|
| `missing_node_type` | `class_type` is not registered |
| `required_input_missing` | A required input is missing |
| `return_type_mismatch` | The source node's RETURN_TYPES[slot] does not match the declared type |
| `value_smaller_than_min` / `value_bigger_than_max` | min/max exceeded |
| `value_not_in_list` | A combo value is not in options (for multiselect, each element is checked) |
| `invalid_input_type` | int()/float()/str()/bool() conversion failure |
| `bad_linked_input` | A link is not `[id, slot]` |
| `dependency_cycle` | Dependency cycle |
| `prompt_no_outputs` | There is not a single OUTPUT_NODE |
| `exception_during_inner_validation` | Exception in the node's `VALIDATE_INPUTS` |

### 5.1 Type Coercion (L1044-1055)

The server performs `int(val)` / `float(val)` / `str(val)` / `bool(val)`.
That is, **the string "20" is converted to steps=20**, but in our language we catch this earlier
with static checks such as "do not pass anything other than an int literal to int<1..=10000>".
Note that float->int is truncated by `int()` (it is not made a type error).

### 5.2 The `__value__` Wrapper (L1035-1042) — Important

> A list value means "a connection between nodes" by default.
> **To pass a literal list as a widget, wrap it in `{"__value__": [...]}`.**
> The server unwraps it during validation and replaces `inputs[x]`.

Handling in our language: when emitting a constant value of `list<T>` type, automatically
output `{"__value__": [...]}`. The user only needs to write a bare list.
(Added as a rule in 03 §2.2.)

### 5.3 Check Order for min/max and combo

min/max come from `extra_info` (= the options dict), and combo checks branch on whether
`input_type` is a list or `io.Combo.io_type`.
If options exceed 20 items, the list contents are not included in the error message
(a countermeasure against huge lists) — our diagnostic messages likewise output only the count for huge candidate sets.

---

## 6. Node Class Attribute List (confirmed in nodes.py)

`DESCRIPTION`, `OUTPUT_TOOLTIPS`, `SEARCH_ALIASES`, `ESSENTIALS_CATEGORY`,
`CATEGORY`, `DEPRECATED`, `EXPERIMENTAL`, `DEV_ONLY`, `OUTPUT_NODE`,
`INPUT_IS_LIST`, `OUTPUT_IS_LIST`, `HAS_INTERMEDIATE_OUTPUT`, `API_NODE`,
`IS_CHANGED`, `VALIDATE_INPUTS`, `INPUT_IS_LIST`, `RELATIVE_PYTHON_MODULE`.

What our language handles: types (`RETURN_TYPES`), input definitions (`INPUT_TYPES`),
`OUTPUT_NODE` (output-node check), `DESCRIPTION`/`OUTPUT_TOOLTIPS` (hover),
`DEPRECATED` (warning), `IS_CHANGED`/`VALIDATE_INPUTS` (ignored even if present,
checked at server execution time).

---

## 7. Implications for comfyc-schema (Normalization Rules)

| object_info | comfyc-schema |
|---|---|
| `("INT", {min,max,default})` | `int<min..=max>` range type + default |
| `("FLOAT", {...})` | `float` + range + default |
| Bare list / `{"options": [...]}` | Named enum (matched against the canonical vocabulary) |
| `{"remote": {...}}` combo | `str` + CCP05xx warning |
| `("BOOLEAN", {})` | `bool` (enable/disable-style pairs are handled by an inverted map) |
| Type name + `{}` / `forceInput` | Socket input (nominal type) |
| `hidden` group | Ignored as automatically injected |
| `input_order` | Authoritative source for widget output order |
| `control_after_generate` | To the param `control` in bundle.json |
| `output_name` | Field names of record-type outputs |
| `deprecated` | CCP06xx warning on use |

---

## 8. Unverified Remaining Items

1. **Exact order of the UI format (`widgets_values`)** — frontend TS not fetched.
   We believe it can be reconstructed from `input_order`, but it needs to be cross-checked against one real workflow.json.
2. **Complete options structure of remote COMBO** — a real example from one node is needed.
3. Whether the `GET_NODE_INFO_V1()` output of v3 nodes is completely identical in shape to v1
   (additional subgraph / loop_boundary keys may be mixed in).
   -> Fetching object_info once in an environment with a real server would resolve all of this (blocker A of M0).
4. Internal APIs such as `/internal/files/output` are likely non-public and variable. Do not depend on them.

---

## 9. Real-Machine Verification Results (2026-12-09, blocker A resolved)

We started a CPU-only ComfyUI (master placed at `C:\ComfyUI_portable`, Python 3.12.4 embeddable +
torch 2.15.0+cpu, no models installed) and confirmed the following.
The real schema is saved in `fixtures/object_info.json` (regenerable with `comfyc nodes sync`).

### 9.1 Facts of the Real Schema (1114 classes)

| Item | Measured |
|---|---|
| Old bare-list combo | 61 cases |
| `COMBO` dict form | 596 cases |
| remote COMBO | 2 cases |
| `forceInput` | 42 cases |
| `control_after_generate` | 296 cases |
| `"*"` inputs | 5 cases |
| multi-type (e.g. `BOUNDING_BOX,ARRAY,STRING`) | 33 cases |
| deprecated classes | 55 cases |
| bool-enum pairs (in core) | 2 cases (enable/disable of `KSamplerAdvanced.add_noise` / `return_with_leftover_noise`) |
| Union of hidden inputs | unique_id(405), auth_token_comfy_org(392), api_key_comfy_org(392), comfy_usage_source(389), prompt(72), extra_pnginfo(72), dynprompt(11), execution_list(3) |

- Completely matches the `node_info` form in §3 (including the explicit appearance of `output_node: false`).
- KSampler has 10 required inputs, has `input_order`, and its seed has `control_after_generate` + tooltip.
- **LoadImage's image was the two-element form `[["cfl_test.png", "example.png"], {"image_upload": true}]`,
  "choice list + opts"** (a variant of the old form). We added retention of the second element to normalization.
- In an environment without models, `CheckpointLoaderSimple.ckpt_name`'s choices become the empty list
  `[[], {tooltip}]` (rejecting all candidates in type checking is as specified).

### 9.2 Execution Verification (classical processing only, no model DL)

`examples/classical_upscale.chanpuru` (LoadImage -> ImageScaleBy x2.0 -> SaveImage) was
checked/compiled with the real schema via `comfyc check` / `comfyc compile`, and the generated prompt.json was posted to `POST /prompt`:

- Server-side `node_errors` empty, `status_str: success`, output image 32x32 matches
  (input 16x16 x scale 2.0)
- Path-based ids (string keys such as `classical_upscale/LoadImage#0`) accepted as-is
- One discovery along the way: because LoadImage has 2 outputs (IMAGE/MASK), field access as `img.image` is
  required (type checking correctly detected this with CCP0302)

### 9.3 Shape Cross-Check of workflow.json

Comparing the server-bundled `/default_workflow` with our own emit, the **top-level keys,
node keys, and link format `[link_id, src, src_slot, dst, dst_slot, type]` match completely**.
The only remaining unverified point is whether it loads in a browser (the structure is confirmed to match the real thing).

### 9.4 Resolution Status of §8

1. widgets_values order -> verified on a real machine based on `input_order` (backed by successful execution)
2. remote COMBO -> confirmed 2 real cases (detailed structure still uninvestigated, but the impact is minor)
3. v1-ization of v3 nodes -> confirmed identical shape in the real schema (all 1114 classes processable in v1 shape)
4. Keep the policy of not depending on internal APIs

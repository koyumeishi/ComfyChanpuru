# 02. Architecture

> The normative language specification is [`reference/README.md`](../../reference/README.md). The old notation (`.get()`, etc.) in this document is the v1 record.

> Status: draft. The implementation stack (§8) is being selected.

---

## 1. Overall picture

```
┌──────────────────────────────────────────────────────────────┐
│ Editor (VSCode / Web)                                         │
│   textDocument/didChange ──► LSP ──► diagnostics, completion  │
└──────────────────────────────────────────────────────────────┘
                                  │ (LSP over stdio)
┌─────────────────────────────────▼────────────────────────────┐
│ comfyc-lsp (server)                                           │
│   document store (VFS) / incremental parse                    │
├──────────────────────────────────────────────────────────────┤
│ comfyc-analyzer (core library)                                │
│   lexer → parser → AST → HIR → typeck → graph IR → emit       │
│                        ▲                                      │
│                        │ Schema DB                            │
│              ┌─────────┴──────────┐                           │
│              │ object_info.json   │ ← fetched/updated from ComfyUI │
│              └────────────────────┘                           │
└──────────────────────────────────────────────────────────────┘
                                  │
                    ┌─────────────┴─────────────┐
                    ▼                           ▼
          prompt.json (API)            descriptor (form definition, no graph)
                    │
                    ▼
          ComfyUI HTTP API  (/prompt, /ws, /history)
```

---

## 2. Crate layout (in Rust)

| Crate | Responsibility | Dependencies |
|---|---|---|
| `comfyc-syntax` | lexer, parser, AST, lossless CST via rowan | Minimal |
| `comfyc-schema` | `object_info` → type model / enum types / refined types, version management | serde |
| `comfyc-hir` | AST → HIR (name-resolved, type-annotated) | syntax, schema |
| `comfyc-typeck` | Type checking, constant evaluation (const-eval), diagnostics | hir, schema |
| `comfyc-graph` | HIR → graph IR (nodes/edges/parameter holes), topological ordering, id determination | typeck |
| `comfyc-emit` | Graph IR → prompt.json / workflow.json / descriptor (params + outputs + meta) | graph |
| `comfyc-fmt` | Formatter | syntax |
| `comfyc-cli` | `comfyc` (`compile` / `check` / `fmt` / `run` / `nodes sync`) | All |
| `comfyc-lsp` | LSP server | All of analyzer |
| `comfyc-client` | ComfyUI HTTP/WS client (queue, progress, history, image fetching) | graph |
| `comfyc-web` | Generation app (UI + comfyc-client + compile-per-run execution) | client |

**Design principle**: make the `comfyc-analyzer` family **pure libraries with no I/O**.
Then the same code goes into (a) the CLI, (b) the LSP, (c) WASM in the browser, and (d) the app.

---

## 3. Compilation pipeline

```
bytes
  │ lexer (logos / handwritten)
  ▼
tokens
  │ parser (recursive descent + Pratt)
  ▼
CST (rowan)  ──────────────► formatter / semantic tokens
  │ lower
  ▼
AST (typed, owned)
  │ resolve (scopes, use statements, function signatures)
  ▼
HIR
  │ const-eval & typeck (mutually recursive in a single pass)
  ▼
THIR (typed, constants folded)
  │ graph build (node emission, DCE, topological ordering)
  ▼
GraphIR  ──► emit ──► prompt.json / workflow.json / descriptor
```

### 3.1 Why separate CST and AST

- LSP edit tolerance: a CST can always be built even from broken source → completion works.
- The formatter runs on the CST (preserving comments and whitespace).
- The AST is a simplified owned structure for semantic analysis.

### 3.2 Why perform constant evaluation and type checking at the same time

A constant expression can appear as an argument, as in `KSampler(steps = 20 + 5)`, so
the constant value must be determined at type-checking time. Therefore:

- Carry a `ConstValue` in the type-checking result (`ty + Option<ConstValue>`).
- A non-constant expression (`Handle`) carries only a type.
- Range and enum checks are performed strictly only when a constant is present; otherwise they are judged by type.

### 3.3 Diagnostics

`comfyc-typeck` **collects and returns** diagnostics (it does not stop at the first error).
Each diagnostic has:

```rust
struct Diagnostic {
    span: Span,              // source position
    code: DiagCode,          // e.g. CCP0101
    severity: Error | Warning | Hint,
    message: String,
    labels: Vec<(Span, String)>,
    fixes: Vec<Fix>,         // quickfix (LSP code action)
}
```

The error-code table is `docs/en/agent/design/04-diagnostics.md`.

---

## 4. Schema DB (`/object_info`)

### 4.1 Fetching and caching

```
comfyc nodes sync --server http://127.0.0.1:8188
```
- Fetch `GET /object_info` and save it as `comfyui.object_info.json`.
- Also record a **fingerprint**: `sha256(sorted(class_name + input structure))`.
- The server's `object_info` can change on every startup, so at LSP startup
  query the server and, if the fingerprint changed, **notify + show the diff**.
- If the server cannot be reached, run on the cache (type checking is possible offline).

### 4.2 Normalization

The raw JSON of `/object_info` varies in how it is written (`[[...]]` old format vs the `["COMBO", {options}]` new format,
multi-type strings `"FLOAT,INT"`, `"*"`). Normalize it once:

```rust
enum InputKind {
    Socket { ty: TypeRef },              // socket connections only
    Widget { ty: TypeRef, widget: WidgetSpec },  // values and links both allowed
    Hidden { origin: HiddenOrigin },
}

struct WidgetSpec {
    default: Option<ConstValue>,
    range: Option<Range>,        // min/max/step/round
    options: Option<Vec<ConstValue>>,  // COMBO
    multiline: bool,
    upload: bool,                // image_upload
    dynamic: bool,               // dynamic combo (file list, etc.)
}
```

Normalization rules (verified against the ComfyUI master source — details in
[../research/object-info-schema.md](../research/object-info-schema.md)):
- `["INT", {min,max,default}]` → `Widget{ ty: int<min..=max>, ... }`
- Bare list `["a","b","c"]` / `["COMBO", {options:[...]}]` → `Widget{ ty: enum{...} }`
- `["COMBO", {"remote": {...}}]` (new format) → `str` + CCP05xx warning (candidates unknown)
- `["IMAGE", {}]` → `Socket{ IMAGE }`
- `"FLOAT,INT"` → `Union(float, int)`
- `"*"` → `Any`
- `forceInput: true` → drop the widget and treat it as a `Socket`
- The `hidden` group (`unique_id`, `prompt`, `dynprompt`, `extra_pnginfo`,
  `auth_token_comfy_org`, `api_key_comfy_org`, `comfy_usage_source`, `execution_list`)
  cannot be set from the language (auto-injected). Never emit it, regardless of whether it is declared.
- `input_order` is the authoritative source of widget output order (read with `preserve_order`).
- `control_after_generate: true` → the descriptor param's `control` (not exposed in the API).
- `tooltip` (per input) / `DESCRIPTION` / `OUTPUT_TOOLTIPS` → LSP hover.
- `DEPRECATED: true` → CCP06xx warning when used.
- v3 API nodes are also **returned in v1 form** via `GET_NODE_INFO_V1()`, so
  the schema side only needs to parse the v1 form.

### 4.3 Handling dynamic combos

There are two systems (verified):
1. **Resolved at server startup** (`folder_paths.get_filename_list`, etc.):
   a static list appears in object_info, but its contents can change on server restart
   → handled by fingerprint diff detection (02 §4.4).
2. **remote COMBO** (`{"remote": {"route": ...}}`, confirmed with LoadImageOutput):
   candidates do not appear in object_info. Accept them as `str` in source, and **do not check the values**
   (existence checking is the optional `comfyc check --online`).
In the future, provide a file-reference literal such as `image = @input.foo.png`.

### 4.4 Schema version and compatibility

- Embed `schema_fingerprint` in the descriptor.
- At startup, the app compares it with the server's fingerprint, and on mismatch warns + prompts to recompile.
- To detect deletion or renaming of custom nodes, output the **set difference of class names** to diagnostics.

---

## 5. Graph IR

```rust
struct Graph {
    nodes: Vec<Node>,
    params: Vec<Param>,          // holes replaced by the app
    outputs: Vec<NodeId>,        // output nodes
}

struct Node {
    id: NodeId,                  // deterministic string id
    class: ClassRef,             // "KSampler" / "impact.FaceDetailer"
    inputs: BTreeMap<InputName, InputValue>,
    // provenance: span in the source (for hover / go-to-definition / reverse lookup)
    origin: Option<Span>,
    aliases: Vec<Span>,          // other occurrence positions merged by CSE
}

enum InputValue {
    Const(ConstValue),
    Link { node: NodeId, slot: u8 },
    Param { index: u32 },
    Defaulted,                   // omitted (not emitted in JSON)
}
```

### 5.1 Topological ordering and id determinism

- Order is deterministic by "DFS postorder".
- Ids are generated from source paths (01 §5.7).
- CSE is a separate layer (01 §5.7). Assign path ids first, then merge.
- **Output:** `prompt.json` is `{"<id>": {"class_type": ..., "inputs": {...}}}`.
  Since ids are a JSON object, their order has no meaning, but sort them when emitting to make diffs easier to read.

### 5.2 Reachability

A node unreachable from any output node **warns at compile time** (`unused node`).
ComfyUI does not execute it either, so this prevents wasted debugging time.

### 5.3 Cache efficiency

- Stable node ids → ComfyUI's execution cache works.
- Constants are also determined deterministically from the source → the same hash for the same input.
- When `seed` is `random`, **do not fix a random number at compile time**.
  Instead, the app fills it in each time as a `param` (or generates it at send time with a `randomize` specification).
  This expresses "the graph is the same, only the seed differs".

---

## 6. LSP features

| Feature | Implementation | Priority |
|---|---|---|
| diagnostics (parse/type/range/combo) | typeck | P0 |
| completion (node names, argument names, enum values, members) | schema + resolve | P0 |
| hover (node description, argument description, type) | schema (`description`, `tooltip`) | P0 |
| signature help (argument list, required marks) | schema | P0 |
| go-to-definition (variables, use, node definitions) | resolve | P0 |
| document symbols (graph list) | AST | P1 |
| semantic tokens (color-coded by socket type) | CST | P1 |
| code action (did-you-mean, type-conversion node insertion, argument completion) | typeck | P1 |
| inlay hints (argument types, output types, ids) | THIR | P1 |
| formatting | comfyc-fmt | P1 |
| rename (variables, graph names) | resolve | P2 |
| compile-on-save → JSON preview | emit | P1 |
| Graph preview (Mermaid / canvas) | graph | P2 |
| ~~Reverse: JSON → source (decompile)~~ | Abolished (one-way) | — |

### 6.1 Completion UX (most important)

At the position `n.CheckpointLoaderSimple(ckpt_name = "|")`:

1. Show the `ckpt_name` combo candidates (the model list) **filtered by file name**.
2. Attach category labels (checkpoints / loras …) to candidates.
3. For an invalid value, show "3 nearest candidates" in diagnostics.

At the position `n.|`:

1. Fuzzy-search node names (`KSampl` → `KSampler`, `KSamplerAdvanced`).
2. Group by category (`sampling`, `loaders`).
3. Prioritize recently used nodes.

At the position `n.KSampler(|)`:

1. Unspecified `required` arguments first, `optional` ones after.
2. Do not show arguments already specified.
3. Show each argument's type and default in its label.

At the `.` position after a variable or call (`ckpt.|`, `tint.|`, `tint.get().|`):

1. Infer the receiver's type and present member candidates: fields of a node-output record, fields of a
   record type, `widget.*`'s `.get()`, a color's `.to_str(fmt = ...)`, etc.
   (chained calls are supported too).
2. At `.to_str(|)`, show the `fmt` argument name; at `.to_str(fmt = "|")`, show format names
   (`hex` / `0x` / ...). Hover / signature help show the same information.

### 6.2 Coordination with the server

When `--server` is specified at LSP startup:

- Fetch `GET /object_info` (fingerprint comparison).
- Refresh combo candidates with `GET /models`, `/embeddings`.
- After that, do not poll; change detection happens only via the manual command (`comfyc nodes sync`) or
  when `--watch-schema` is specified.

> A design that queries the server for completion candidates every time is slow. **Holding the schema locally** is the right answer.

---

## 7. Generation app (final form)

### 7.1 Layout

```
┌────────────────────────────────────────────┐
│ UI (Web / Tauri / egui)                    │
│  ├ parameter panel  ← descriptor.params (auto-generated from types) │
│  ├ preview / gallery ← /view, /history       │
│  ├ queue status       ← /ws (progress, executed)     │
│  └ source editor (optional) ← comfyc-lsp (WASM or separate process)│
├────────────────────────────────────────────┤
│ comfyc-runtime                                 │
│  ├ values → substitute defaults → recompile .chanpuru → prompt.json │
│  ├ POST /prompt (client_id)                 │
│  ├ WS subscription → progress to UI                      │
│  └ fetch results (/history, /view)               │
└────────────────────────────────────────────┘
```

### 7.2 The meaning of "not graph mode"

The user does not touch nodes. What they touch is **only the parameters the recipe exposes**.
Therefore the descriptor's `params` schema is the sole source of information for UI generation:

```json
{
  "params": [
    {"name": "prompt", "type": "str", "multiline": true, "default": ""},
    {"name": "width",  "type": "int", "range": {"min": 64, "max": 2048, "step": 8}, "default": 512},
    {"name": "seed",   "type": "seed", "default": "random", "control": "randomize"},
    {"name": "sampler_name", "type": "enum", "options": ["euler", "dpmpp_2m"], "default": "euler"}
  ],
  "outputs": [{"node": "txt2img/SaveImage#0", "kind": "image", "type": "IMAGE"}]
}
```

→ The app can auto-generate a form from this JSON. The type information becomes the UI as-is.

`outputs` gets one entry per graph return node and per call to an output node (`SaveImage`, etc. with `output_node`).
`kind` is derived from the node's output type (the raw type is kept in `type`), and the correspondence is:

| kind | Corresponding output type | Handling of the execution result |
|---|---|---|
| `image` | `IMAGE` | Display as an image file |
| `mask` | `MASK` | (Alone, it is not made into a file; it normally becomes an `image` via an image-conversion node) |
| `audio` | `AUDIO` | Display/play as an audio file |
| `video` | `VIDEO` | Display/play as a video file |
| `text` | `TEXT` / `STRING` | Display as a link to a text file |
| `int` / `float` / `bool` | `INT` / `FLOAT` / `BOOLEAN` | Scalar value (no file output) |
| `latent` | `LATENT` | Value for internal wiring (no file output) |
| `model` / `clip` / `vae` / `conditioning` / `controlnet` | `MODEL` / `CLIP` / `VAE` / `CONDITIONING` / `CONTROL_NET` | Values for internal wiring (no file output) |
| `value` | Anything else | Refer to the raw type in the `type` field |

Outputs for which a file is produced at execution time (images, videos, audio, text) are collected in the history entry's
`images` array as `{filename, kind, url, ...}` (the key name stays `images` for compatibility,
and entries are distinguished by `kind`). For a composite output node (e.g. a checkpoint
loader's `MODEL/CLIP/VAE`), the kind of a return value is determined by the type of the referenced slot.

`IMAGE` is a _batch (tensor) value in ComfyUI_, and one output can contain multiple images.
Entries in `outputs` are per sink node, so the number of generated files
need not match the number of entries. A `list<Image>` return value is sinked per element,
so the file count is the sum of "element count × each element's batch size".

### 7.3 Runtime parameter filling

`param` is `InputValue::Param { index }` in the graph IR.
At runtime, resolve `index → actual value` and assemble `prompt.json`.
**Compile once, execute any number of times** — this is the performance point.

---

## 8. Implementation stack (being selected)

Requirements:

- Runs on Windows (currently only Rust is installed).
- Runs as an LSP server.
- Better still if the core also runs in a browser (WASM) (for the in-app editor).
- Writing the parser/type checker must not be painful.

Candidates and evaluation are in `docs/en/agent/design/05-stack.md` (finalized reflecting the research results).

Provisional policy: **Rust core + WASM + a thin shell**.
Reasons: (a) it builds immediately in the current environment, (b) single-binary distribution, (c) the same code is shared across
the CLI/LSP/app, and (d) there are proven LSP components such as rowan/salsa.

---

## 9. Test strategy

| Layer | Method |
|---|---|
| lexer/parser | `insta` snapshots (input → CST S-expression) |
| Type checking | Table-driven: `tests/typeck/*.chanpuru` + expected diagnostics (`//~ ERROR CCP0102`) |
| Codegen | Golden: `tests/codegen/*.chanpuru` → `*.prompt.json` |
| One-way compile | Golden comparison of `.chanpuru` → prompt.json (round-trip abolished) |
| LSP | Integration test that launches `tower-lsp` over stdio and streams JSON-RPC |
| Schema | Fixture several versions of a real server's `object_info` |
| Regression | Corpus of 20 real workflows |

### 9.1 Semantic equivalence comparison

JSON ids can differ, so compare after **normalization**:
1. Renumber ids sequentially in topological order.
2. Sort keys.
3. Compare floating-point values with a `1e-6` relative error.
4. An omitted widget default is treated as equivalent if it is "the same as the server-side default".

---

## 10. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Custom-node types are untrustworthy (`*`, dynamic INPUT_TYPES) | Fails at runtime even if type checking passes | Warn on `any`, verify against a real server with `comfyc check --online` |
| Runtime type change of `OUTPUT_IS_LIST` | Static type diverges from the actual value | Make `list<T>` explicit in the type; dedicated type for `INPUT_IS_LIST` nodes |
| No subgraph support | Flattening is painful for large workflows | Absorb with language-side functions (inline expansion) |
| Node-id instability | Cache misses | Path-based ids (01 §5.7) |
| Specification change of UI-format workflow.json | workflow.json output breaks | Treat the API format as canonical, and the UI format as best-effort |

# 11. REST API for external software (recipe generation POST -> result buffer)

> Status: **Phase 1 implemented** (2026-12-15, `crates/comfyc-web/src/ext_api.rs`).
> The decisions in this document are consolidated in §2. Implementation phases are in §14.
> Implemented scope: health / recipes / descriptor / temp upload / asynchronous generation (+ `?wait=` synchronous) /
> output binary / Problem Details / strict validation / Bearer authentication / fixed server + allowlist /
> concurrency control (Phase 1 portion) / defaulting normal Image widgets to temp + persistence option.
> Remaining for Phase 2: multipart one-shot, zero-file buffer via a bundled custom node,
> ZIP output, cancellation, full long polling.
>
> Prerequisites: [`03-json-format.md`](03-json-format.md) §4 (recipe format),
> [`08-generate-widgets.md`](08-generate-widgets.md) (param descriptor),
> [`02-architecture.md`](02-architecture.md) (responsibilities of the generation app).
>
> Design process: independent opinions were collected from subagents from four perspectives: API design / security / external software UX / operations and implementation, and conflicting recommendations were adjudicated in §2 (adjudication log in §15).
> The ephemeral nature of inputs was revised following design review findings (§6.1, §15).

---

## 1. Purpose and premises

### 1.1 Use cases

From external software (plugins for image editing software, batch processing, desktop apps, etc.),
call ComfyChanpuru's recipe generation mode over REST and **send an image buffer and
receive the filtered buffer**. Typical flow:

1. The editing software turns the selection / layer into a PNG byte sequence
2. POST a recipe (e.g. brightness/contrast adjustment, img2img) and parameters
3. After completion, obtain the result image byte sequence and paste it back as a layer

Generation itself (txt2img, etc., with no input image) is also handled by the same API.

### 1.2 Existing assets (re-verified)

The new API is not built from scratch. Existing `comfyc-web` (tiny_http, default
`127.0.0.1:8765`, `crates/comfyc-web/src/main.rs:69-73`) already has the following:

| Component | Current state | Basis |
|---|---|---|
| Asynchronous execution | `POST /api/submit` -> `202 {jobId}`, execution on a separate thread, progress prefers WS + history polling (250ms) fallback | `jobs.rs:141-179`, `jobs.rs:87-128`, `comfyc-client/src/lib.rs:201-252` |
| recipe -> prompt | `apply_params` patches to `json_path(s)` (including bool-enum on/off, color format, list `__value__` wrapping) | `comfyc-client/src/lib.rs:440-527` |
| Input upload relay | Raw byte body -> ComfyUI `/upload/image` (hand-built multipart) | `generate_api.rs:438-481`, `comfyc-client/src/lib.rs:295-352` |
| Result retrieval | `/api/view?job=` proxy, output collection across `images/gifs/audio/files/text/videos` + `kind` annotation | `jobs.rs:321-416`, `jobs.rs:436-495` |
| Recipe discovery | Two systems: tree (`GET /api/generate/recipes[/<id>]`) and library (`/api/generate/library`) | `recipes.rs:24-87`, `generate_api.rs:92-162` |
| Precedent for limits | upload 32MiB (`MAX_UPLOAD_BYTES`), recipe 2MB, history 200 items, timeout default 600s, clamp `1..=3600` | `http.rs:19`, `store.rs:14-20`, `jobs.rs:44-48` |

Conversely, what is missing for external use: authentication (all `/api/*` unauthenticated, `main.rs:561-667`),
a multipart receiving parser (no dependency in the workspace), size-limited JSON reading
(`read_json` is unbounded, `http.rs:4-16`), a limit on output download
(`download_view` reads unbounded, `comfyc-client/src/lib.rs:264-287`),
job limits / TTL / concurrency control (`jobs.rs:113-117` only inserts),
machine-readable errors (blanket `{"error":"..."}` strings), and a means of cancellation.

### 1.3 Non-goals (not done in v1)

- Having external software POST directly to ComfyUI (this API acts as the proxy)
- **Persistently placing** input images in ComfyUI's input directory (default is ephemeral temp, §6.1)
- Rewriting output sinks (automatic Save->Preview conversion). Output persistence is the recipe author's responsibility (§9.3)
- Transcoding output (format conversion). The output format is decided by the recipe's graph (§9.4)
- Passing the paste-back position (bbox) in an image editing application (the plugin itself holds it)
- Streaming / chunked responses / keep-alive (the current substrate is fixed `Connection: close`
  + fixed Content-Length, `http.rs:48-61`. A future task, §16)
- Built-in virus scanning, built-in TLS termination (§12.5)

---

## 2. Decision summary (adjudication)

| # | Decision | Rationale (summary) |
|---|---|---|
| D1 | The namespace is **`/api/ext/v1/`**, coexisting without modification with existing `/api/*` (for the browser UI). `POST /generate` is not adopted | `GET /generate` is already occupied by an HTML page (`main.rs:572-574`). Aligning with the existing `/api` namespace rather than `/v1/*` alone makes collisions with future distribution/proxy prefixes less likely |
| D2 | Execution is **asynchronous `202` + polling as the canonical form**. A synchronous shortcut `POST ...?wait=<seconds>` (with an upper bound) is provided alongside, falling back to 202 on timeout | Generation defaults to 600s and allows up to 3600s (`jobs.rs:44-48`), which is hard to reconcile with synchronous HTTP. However, the synchronous form is also needed for short recipes + editing-software UX. An unbounded boolean `?wait=true` is not adopted |
| D3 | Input defaults to **ephemeral (temporary)**. For recipes with file input (LoadImage family), upload to ComfyUI's **temp directory** and have LoadImage read it via the annotated filename `<subfolder>/<name>[temp]` (no custom node required, §6.1). **Base64 buffer input** (via a bundled custom node that creates IMAGE directly from STRING, zero files) is a Phase 2 opt-in. Client transfer may use two-step upload / JSON+base64 / multipart (Phase 2), and the server normalizes these to temp placement / buffer binding | Uploading persistently to input is a storage and security liability. Temp is a scratch area that ComfyUI wipes entirely at startup, and LoadImage accepts the `[temp]` annotation in `VALIDATE_INPUTS` (verified in ComfyUI source, §6.1). On the other hand, neither standard ComfyUI nor the local object_info fixture has a generic base64->IMAGE node, so zero-file operation would require installing a bundled node and cannot be the canonical form for the first phase |
| D4 | Output defaults to a **JSON manifest (`outputs[]`) + a URL per output**. Direct binary return is allowed only "when synchronous mode completes and there is a single output file". ZIP only on explicit request. Base64 embedding and multipart/mixed responses are not the default | This is the only form that can handle multiple outputs and a mix of non-image outputs in one request. The single-image case editing software most welcomes is covered by synchronous binary |
| D5 | In the new namespace, errors are **RFC 9457 Problem Details** (`application/problem+json`). Extensions carry `code` / `retryable` / `errors` (per param). Existing `/api/*` `{"error":...}` is left unchanged | Machine-readable code + human-readable text + per-param detail can be returned simultaneously. Mapping to C#'s `ProblemDetails` is also easy |
| D6 | The ComfyUI server is **fixed in server-side configuration** (`--comfy-server`). The request's `server` is optional, and is accepted only if it equals the fixed value or is included in the `--allow-server` exact-match allowlist | An arbitrary request `server` is an SSRF foothold (current `valid_server_url` checks only the scheme prefix, `http.rs:36-46`). Having external software write two URLs is also bad UX |
| D7 | Authentication is a **Bearer token** (`Authorization: Bearer`). Token is optional on loopback bind (Host validation + Origin validation always applied). **Non-loopback bind without a token fails to start** (fail-closed) | Currently unauthenticated. Unauthenticated remote exposure must not be permitted. Details in §12 |
| D8 | Recipes take a **registered id (`tree:` / `library:` namespaced ref) as the canonical form**. Inline recipe JSON and `.chanpuru` source specification are allowed only with the explicit `--allow-inline-recipe` flag. Direct prompt specification is not included in v1 | Inline recipe = arbitrary node execution = code execution rights in the ComfyUI process (`validate_recipe` checks only that the graph is non-empty, `store.rs:307-333`). It is not passed by default |
| D9 | Params follow a contract of **passing declared-type JSON values as-is**. Conversion (on/off, color format, `__value__` wrapping) remains the responsibility of the server's `apply_params`. **Unknown param names, type mismatches, and out-of-range values are rejected with 422** (intentionally different from the current "ignore" behavior) | The division of responsibilities in 08 §3 becomes the API contract. This prevents accidents where a typo silently runs with default values |
| D10 | Input is placed in the **temp area (`comfyc-ext/<request UUID>/` subfolder) + server-generated name** (`comfyc-api-<128-bit random>.<ext>`), with `overwrite=false`, and is passed into the prompt in the annotated form `<subfolder>/<name>[temp]`. The original filename is not saved. Output sinks follow the recipe's declaration (Preview family = ephemeral temp, Save family = persistent, the recipe author's responsibility, §9.3) | The current original-name + `overwrite=true` + direct placement in input (`generate_api.rs:473`) permits overwrite, guessing, and permanent residue. Per-request subfolders also unitize cleanup under same-FS operation |
| D11 | Concurrency is a **semaphore + bounded queue** (defaults: concurrent 2, queue 8, excess is 429 + `Retry-After`). 1 request = 1 input (one per file param) / multiple outputs allowed. Batch generation amplification is excluded by contract | Currently unlimited spawn (`jobs.rs:118`). On a single GPU, queuing matches reality |
| D12 | External API generation is **not recorded in UI history by default** (`--record-history` opts in). Job ids are unguessable random form, and referencing a job requires the same token | History `values` contains prompt text (`jobs.rs:292-293`). The current policy of not storing image byte sequences (`store.rs:9-11`) is maintained |
| D13 | Implementation **adds a new module `ext_api.rs` to the same binary**. It is not split into a separate process | Avoids duplicating schema / store / jobs. §14 |

---

## 3. Architecture and processing flow

```
External software                    comfyc-web (this API)             ComfyUI
    |                                    |                                |
    |-- GET /api/ext/v1/health --------->|                                |
    |-- GET /api/ext/v1/recipes -------->|                                |
    |-- GET .../recipes/tree/<id>/descriptor (params/outputs preview)     |
    |                                    |                                |
    |-- POST /api/ext/v1/uploads ------->|  magic bytes / dimension check |
    |    (raw bytes, Content-Type)       |-- POST /upload/image type=temp >| (temp/comfyc-ext/<uuid>/)
    |<-- {uploadId} ---------------------|                                |
    |                                    |                                |
    |-- POST /api/ext/v1/generations --->|  recipe resolution -> strict validation
    |    {recipeRef, values, inputs,     |  apply_params -> prompt        |
    |     Idempotency-Key}               |  (file params in [temp] annotated form)
    |                                    |-- POST /prompt --------------->|
    |<-- 202 + Location + Retry-After ---|                                |
    |                                    |   (WS progress or history polling)
    |-- GET /api/ext/v1/generations/<id> |<-------------------------------|
    |<-- {status, progress, outputs[]} --|                                |
    |-- GET .../outputs/<index> ------->|  -- GET /view ---------------->|
    |<-- binary (ETag, no-store) --------|                                |
```

With the synchronous shortcut (`?wait=`), instead of `202` it waits and, if complete, returns the result directly
(binary for a single output, manifest JSON for multiple), and returns 202 if not yet complete (§8).

The internal division of responsibilities on the server remains as currently: this API performs only "resolution, validation, and mapping";
execution reuses existing `spawn_run_job` (`jobs.rs:87-128`), conversion reuses `apply_params`,
and upload/download reuse `comfyc-client` (§14).

---

## 4. Endpoint list

| # | Method & path | Purpose | Phase |
|---|---|---|---|
| 1 | `GET /api/ext/v1/health` | Liveness + version + whether ComfyUI is connectable (URL is not exposed) | 1 |
| 2 | `GET /api/ext/v1/recipes` | Recipe list (tree + library unified, with ref) | 1 |
| 3 | `GET /api/ext/v1/recipes/tree/<id>/descriptor` | Parameter definitions, output preview (including sink kind), auto-generated JSON Schema | 1 |
| 4 | `GET /api/ext/v1/recipes/library/<id>/descriptor` | Same as above (library recipe) | 1 |
| 5 | `POST /api/ext/v1/uploads` | Ephemeral upload of an input file (raw bytes, placed in temp) -> `uploadId` | 1 |
| 6 | `POST /api/ext/v1/generations` | Create a generation job (asynchronous by default, `?wait=` synchronous, `Idempotency-Key`, multipart is Phase 2) | 1 (multipart is 2) |
| 7 | `GET /api/ext/v1/generations/<jobId>` | Get status, progress, and manifest (polling). `?wait=<seconds>` enables long polling | 1 (long polling is 2) |
| 8 | `GET /api/ext/v1/generations/<jobId>/outputs/<index>` | Get a single output's binary (ETag / 304) | 1 |
| 9 | `GET /api/ext/v1/generations/<jobId>/outputs?format=zip` | ZIP of all outputs (only on explicit request) | 2 |
| 10 | `DELETE /api/ext/v1/generations/<jobId>` | Cancellation request (ComfyUI `/interrupt`. The constraint that it stops everything is documented, §8.3) | 2 |
| 11 | `DELETE /api/ext/v1/uploads/<uploadId>` | Request to forget an upload (on the same FS the actual file is also deleted; remotely, only the registry entry is removed, §6.4) | 2 |

Existing `/api/*` (for UI) continues to exist for the time being. Migration is in the future (§14.4).

---

## 5. Discoverability (discovery)

External software needs only the following three things first.

### 5.1 `GET /api/ext/v1/health`

```json
{ "status": "ok", "version": "0.1.0-beta.2", "apiVersion": "v1",
  "comfyui": { "connected": true } }
```

Existing `GET /healthz` returns only the `"ok"` text, and neither version nor connection state can be obtained over HTTP
(`main.rs:575-577`, `main.rs:62-66`). A plugin's "connection test" button needs only this one endpoint. ComfyUI's URL is not returned (internal information). For connection determination, reuse the existing
`GET /api/backend`'s `/system_stats` 3-second probe (`editor_api.rs:37-65`).

### 5.2 `GET /api/ext/v1/recipes`

A unified view of the tree (`recipes.rs:24-34`) and the library (`generate_api.rs:92-104`).
Each element has `{ref, name, description, paramCount, kind}`, and `ref` becomes the generation request's `recipeRef` as-is:

- Tree: `tree:image/sdxl/txt2img` (id is relative path + stem, `03-json-format.md:281`,
  canonical form is `.chanpuru`, compiled on each occasion, `recipes.rs:54-87`)
- Library: `library:recipe-<seq>-<nanos>` (`generate_api.rs:137`)

The reason for namespacing is to avoid collisions between tree ids containing slashes and library ids.

### 5.3 descriptor (`GET .../recipes/<ns>/<id>/descriptor`)

Tree ids contain `/`, so they are received URL-encoded as a single segment
(same treatment as the existing `handle_recipe_subpath`, which decodes the whole and joins it, `recipes.rs:39-52`).

Rather than the full recipe text (graph + full `.chanpuru` source), return only the **projection needed by an external client**.
The projection can be generated mechanically from the descriptor
(already present in `type`, as in the table at `docs/en/agent/design/08-generate-widgets.md:46-53`).

```json
{
  "ref": "tree:image/sdxl/img2img",
  "name": "img2img",
  "description": "img2img graph that redraws the input image ...",
  "params": [
    { "name": "prompt", "kind": "str", "widget": "text", "required": true },
    { "name": "image", "kind": "enum", "widget": "file", "media": "image", "required": true },
    { "name": "denoise", "kind": "float", "widget": "slider",
      "default": 0.6, "min": 0.0, "max": 1.0 },
    { "name": "seed", "kind": "seed", "default": null }
  ],
  "outputs": [ { "kind": "image", "node": "img2img/PreviewImage#0", "sink": "preview", "persistent": false } ],
  "variants": [ { "when": { "use_hrfix": true }, "outputs": [ ... ] } ],
  "inputSchema": { "$schema": "...", "type": "object", "properties": { ... } },
  "meta": { "source_sha256": "...", "schema_fingerprint": "sha256:..." }
}
```

- `min` / `max` / `max_exclusive` / `step` already exist in the emitted descriptor's `type`
  (`crates/comfyc-emit/src/recipe.rs:383-432`), so project them as-is
  (also used for validation, §7.3). The implementation exists; it is merely absent from 08's field table.
- `outputs` can vary per variant (`03-json-format.md:244-252`), so
  include an output preview per toggle value. For each output, attach the sink kind (`sink`: `preview` / `save` / other) and
  `persistent` (Save family = true, Preview family = false), so the client knows before execution whether the result
  will be placed temporarily in temp or persisted to output (§9.3).
  The plugin can also know before execution "whether a transparent image will be returned".
- `inputSchema` is a JSON Schema auto-generated from the descriptor (enum->`enum`,
  int->`integer` + min/max, file->reference object form). Hand-written OpenAPI is
  not adopted because it goes stale per recipe. OpenAPI for the fixed endpoint portion
  may be prepared separately at implementation time, but the tables in this document (§4/§10) are authoritative.
- Cache: `ETag` is the composition of `source_sha256` + `schema_fingerprint`.
  On `If-None-Match` match, 304.
- Known gap: the update source for dynamic choices (model lists, etc.), `comboSource {class, input}`, is not in the
  descriptor (current `combo-options` requires a class/input specification,
  `generate_api.rs:592-621`). Adding it to params is under consideration for Phase 2 (§16).

---

## 6. Input upload (`POST /api/ext/v1/uploads`)

### 6.1 Placement: why temp (ephemeral) instead of persistent input

ComfyUI's `LoadImage` fundamentally reads files in the input directory by name, but
attaching an annotation suffix `[temp]` / `[output]` / `[input]` to the filename lets it read
from that area (`folder_paths.annotated_filepath`). Validation is
such that `LoadImage.VALIDATE_INPUTS` checks the existence of the annotated path,
and this input is exempt from the generic combo candidate check, so a `[temp]`-annotated value
passes. Also `/upload/image` accepts `type=temp` and writes to the temp directory
(all verified in ComfyUI master `nodes.py` / `folder_paths.py` / `server.py` /
`execution.py`, as of 2026-12-15).
The temp directory is a scratch area that is wiped entirely when ComfyUI starts (`cleanup_temp_filesystem()` in `main.py`).

Therefore the external API's upload **never writes to input**, but places files under a per-request
subfolder `comfyc-ext/<request UUID>/` with server-generated names, and binds
`<subfolder>/<name>[temp]` as the prompt param value. This way:

- Input files do not permanently remain in the ComfyUI environment (they disappear at next startup. Under same-FS operation they can also be
  deleted immediately after job completion, §6.4)
- Existing LoadImage-family recipes can be used unchanged (no custom node required)
- Per-request subfolders prevent referencing or overwriting other clients' files

For complete zero-file operation (making a base64 string directly into IMAGE as a buffer valid only for that prompt), a node that decodes from STRING input is required, but
no such generic node exists in standard ComfyUI or in the local object_info fixture.
Therefore buffer transfer via a bundled custom node is a Phase 2
opt-in, and the canonical form for the first phase is the temp placement above (§7.4).

### 6.2 Form

The request is **the raw byte sequence itself** (same form as existing `/api/generate/upload-image`,
`generate_api.rs:438-439`). The query's `filename=` / `server=` are abolished and moved to headers:

| Header | Required | Meaning |
|---|---|---|
| `Content-Type` | Yes | Media type (`image/png`, etc.). 415 if it does not match the magic-byte validation |
| `Authorization: Bearer ...` | Conditional (§12) | |
| `X-Filename` | Optional | Hint for the extension only. **Never used as the saved name** (§6.3). If absent, determined from `Content-Type` |

201 response:

```json
{ "uploadId": "comfyc-api-9f2c...(128-bit hex).png", "mediaType": "image/png",
  "bytes": 123456, "width": 2048, "height": 1536 }
```

`uploadId` is an abstract reference to the temp placement destination, referenced from the generation request's `inputs`
(§7.1). The server resolves the placement destination from the uploadId and, when binding into the prompt,
converts it to the annotated form `<subfolder>/<name>[temp]` (the annotated form is not exposed to the client).
The server-side registry holds uploadId -> {placement destination, creation time, token identifier}, and
on reference verifies that it is the same token (another client cannot reuse someone else's uploadId).

### 6.3 Validation and naming (Must)

- **Magic bytes** must match `Content-Type` / extension (PNG/JPEG/WebP/GIF/BMP/AVIF,
  audio is WAV/MP3/FLAC/OGG, video is MP4/WebM/MOV, etc.). Current validation by extension alone
  (`generate_api.rs:451-459`) lets polyglots through as-is, so strengthen it.
  The allowed set is taken from existing `media_kind_of_filename` (`generate_api.rs:302-311`) as canonical,
  and add text family (txt/md/json/csv, aligned with the output-side classification at `jobs.rs:329`)
  (with the current image/audio/video restriction, files for text params cannot be carried).
- **Pre-check of dimensions and pixel count**: parse headers only (PNG IHDR, JPEG SOF, WebP, GIF, BMP).
  Limits are total pixels 64MP, one side 16384px, animations have a frame-count limit (compile-time constants).
  Even 32MiB of compressed data can expand to several GB via a pixel bomb, so reject before full decoding.
- **Placement is temp + server-generated name** (`comfyc-ext/<request UUID>/comfyc-api-<128-bit random>.<normalized ext>`,
  `type=temp`, `overwrite=false`) (D10). The current client's `upload_image` hard-codes
  `type=input` (`comfyc-client/src/lib.rs:325`), so a type parameter is required
  (the overwrite parameter is already supported, `comfyc-client/src/lib.rs:330`).
- The bound value in the prompt is `<subfolder>/<name>[temp]`. LoadImage-family nodes
  accept this annotated form via `VALIDATE_INPUTS`, but validation differs per node,
  so before binding check whether the descriptor's use-site class permits the annotated form, and
  for classes that cannot accept it (nodes where generic COMBO validation applies), do not bind and return 409
  `ephemeral_not_supported` (see §16).
- Size limit is pre-decode byte count, **32MiB** (following existing `MAX_UPLOAD_BYTES`,
  `http.rs:19`). Excess is 413. Empty body is 400.

### 6.4 Cleanup

| Target | Default handling |
|---|---|
| Input files placed in temp | Wiped entirely at ComfyUI startup (temp specification). **Optional**: under operation where comfyc-web and ComfyUI share the same FS, delete the per-request subfolder after the job ends (with a grace period) (`--comfy-temp-dir` configured). For a remote ComfyUI there is no means of deletion, so the contract explicitly states "remains in temp until next startup" |
| Preview-family output files | Likewise temp. After client retrieval, deletable if on the same FS (optional). Remotely, remains until next startup |
| Save-family output files | Persisted to output. **The recipe author's responsibility** (§9.3). The external API does not rewrite them |
| Existing file references (`filename` in `inputs`) | The targets are files the client originally placed on the server; this API explicitly does not and cannot delete them |

`DELETE /uploads/<id>` (Phase 2) is a request to remove the entry from the uploadId registry, and
under same-FS operation also deletes the actual file. Remotely, explicitly state "no erasure guarantee".

---

## 7. Generation request (`POST /api/ext/v1/generations`)

### 7.1 JSON manifest (canonical form)

```json
{
  "recipeRef": "tree:image/sdxl/img2img",
  "values": { "prompt": "watercolor", "denoise": 0.6, "seed": 42 },
  "inputs": {
    "image": { "uploadId": "comfyc-api-9f2c....png" },
    "mask_image": { "filename": "already-on-server.png" },
    "style_images": [ { "uploadId": "..." }, { "$base64": "...", "mediaType": "image/png" } ]
  },
  "server": "http://127.0.0.1:8188",
  "timeoutSecs": 600
}
```

- **Separate `values` and `inputs`.** `values` holds declared-type literals (§7.3),
  `inputs` is exclusively for file/buffer references (`uploadId` / existing filename on the server /
  `$base64`). The transfer method (temp placement / buffer binding) is decided by the recipe-side param's
  use-site node, and is not chosen by the client (§7.3, §7.4).
  For compatibility, also accept the current UI form of putting a filename string directly into `values` for a file param
  (`08-generate-widgets.md:83`), except that if the same param is also in `inputs`, return 422.
- **`server` is optional** (D6). If omitted, the configured `--comfy-server` is used. A value matching neither the fixed value nor the allowlist is
  **403 `server_not_allowed`**. URL normalization (forbid userinfo / query /
  fragment, path is `/` only) is applied to both the fixed value and the allowlist
  (the current `valid_server_url` prefix check alone lets
  `http://127.0.0.1@evil/` through, `http.rs:36-46`).
- `timeoutSecs` defaults to 600 and is clamped to `1..=3600` (inheriting existing practice `jobs.rs:44-48`).

### 7.2 How a recipe is specified (mutually exclusive)

Exactly **one** of `recipeRef` / `recipe` / `source`. Multiple specifications are 422
`ambiguous_recipe` (do not leave ambiguity about 'which one took effect').

| Field | Meaning | Default |
|---|---|---|
| `recipeRef` | `tree:<id>` / `library:<id>` (§5.2) | **Canonical form**. Resolution and compilation are server-side (`recipes.rs:54-87`) |
| `recipe` | Inline recipe JSON (`03-json-format.md:193-259` form) | Only with `--allow-inline-recipe` (D8). `validate_recipe` (`store.rs:307-333`) + verification that every `class_type` exists in the schema |
| `source` | `.chanpuru` source string | Only with `--allow-inline-recipe`. The server compiles with the current schema (existing `/api/run` path, `jobs.rs:13-82`). Schema not loaded is 409 `schema_not_loaded` |

Direct prompt JSON specification is **not included** in v1 (existing `/api/submit` remains for UI only.
See the warning in §12.4, though).

### 7.3 Param value contract and validation (fail-closed)

**Principle: the client passes declared-type JSON values. Conversion to prompt form is the server's responsibility**
(`08-generate-widgets.md:91-100`, `apply_params` `lib.rs:459-511`).

| Declared type `kind` | JSON value to pass | Server-side conversion / validation |
|---|---|---|
| `bool` | `true` / `false` | At bool-enum use sites, convert to on/off strings (`lib.rs:460-472`) |
| `color` | `"#rrggbb"` normalized hex | Convert to descriptor `format`, invalid values are 422 (`lib.rs:473-503`) |
| `str` | String (with a length limit, §11) | As-is |
| `int` / `float` / `seed` | Number. Numeric strings `"20"` are 422 (no implicit conversion) | Range validation against `type.min/max/max_exclusive` (§5.3) |
| `enum` | Choice string | Not in descriptor `options` is 422 |
| `list` | Bare array (do not wrap) | Wrap into `{"__value__": [...]}` (`lib.rs:504-509`). Validate length and element types |
| file (`widget:"file"`, `media`) | Reference in `inputs`, or as compatibility a filename string in `values` | The transfer method is decided by the use-site node: for the LoadImage family, bind to the temp-placed annotated form `<subfolder>/<name>[temp]`, and do not apply enum candidate checks (§6.1). `list<file>` is an array of references (`08-generate-widgets.md:89`). An "arbitrary filename on the server" reference is treated in an allowlist-like manner (§12) |

Validation rules (Must, D9):

- **Unknown param names are 422** (current `apply_params` silently ignores them, `lib.rs:450-452`.
  Strictness is an intentional change; validation is placed first on the `ext_api` side in §14).
- Type mismatches are 422. In particular, **array values for non-list types must always be rejected** (arrays are interpreted as links
  `[id, slot]`, `03-json-format.md:63-65`. Link injection countermeasure).
- Unspecified params remain at graph defaults as before (`continue` at `lib.rs:450-452`).
  However, an unspecified param that is `required` in the descriptor (declared without a default) is 422.
- `seed` is the u64 range. If unspecified, remains the graph default / null (the server does not supply randomness.
  Randomization in the generation UI is the client's job. Opt-in supplementation is under consideration for Phase 2, §16).

Division of validation responsibility: the server validates recipe shape, param types/ranges, file reference existence, and size limits.
Prompt semantics such as node consistency are delegated to ComfyUI, and if rejected, mapped
to 502 as `prompt_rejected` (§10).

### 7.4 Unifying client transfer and base64 buffer (Phase 2 bundled node)

In addition to the two-step upload in §6, from the client's perspective the following transfers are also accepted.
Whichever form is used, the server normalizes to §6.1's temp placement (Phase 1).

- **JSON+base64 one-shot**: Accept `{"$base64": "...", "mediaType": "image/png"}` in
  `inputs`, and the server decodes -> validates -> places in temp -> binds into that prompt.
  The client need not be aware of the upload endpoint.
  The post-decode total limit is the same value as raw bytes, **32MiB** (excess is 413), and
  reject early by encoded length (memory estimate §14.2). The overall JSON manifest limit is
  1MiB without base64, 48MiB with base64.
- **multipart one-shot (Phase 2)**: A form that bundles a JSON part (`manifest`) + file parts
  (part name = param name, repeated same name for lists) in `multipart/form-data` with `POST /generations`.
  For the "throw the canvas as-is" one-round-trip UX of image editing software.
  There is no multipart parser server-side, so this is Phase 2; if implemented,
  "buffer everything first, then resolve" to eliminate part-order dependence.

**Complete zero-file buffer transfer (Phase 2, opt-in)**: Introduce into ComfyUI's `custom_nodes` a bundled custom node
(e.g. `LoadImageFromBase64`) that generates IMAGE/MASK tensors directly from STRING (base64) input, and have the recipe author
declare a buffer param (`str` type + that node) instead of a file param.
For a param in this form, never place the image as a file; bind the base64 literal
as-is as the prompt widget value. The decision condition is the descriptor's use-site
class, and in an environment without that class in `object_info`, return 409
`buffer_node_missing` to prompt installation. Existing LoadImage recipes do not
automatically take this path (variants are exclusively for bool toggles).
Note: base64 literals remain in prompt JSON / ComfyUI history, so
per §12 keep history recording OFF by default, and do not return the body externally
even when querying history via promptId.

---

## 8. Execution model

### 8.1 Asynchronous (canonical form) and the `?wait=` synchronous shortcut

- `POST /generations` (default) -> **202** + `Location: /api/ext/v1/generations/<jobId>`
  + `Retry-After: 2`. Body is `{id, status, recipeRef, createdAt}`.
  Based on the form of existing `job_to_json` (`jobs.rs:377-416`), use a dedicated serializer that returns the manifest (§9.1)
  with `images` renamed to `outputs`.
- `POST /generations?wait=<seconds>` -> wait synchronously up to `<seconds>` seconds, and if complete,
  return the final representation directly. If not complete, **return 202** (do not make it an error).
  The cap is **600 seconds** (clamp the client specification, notify via `Preference-Applied`).
  While held synchronously, a tiny_http thread is occupied (`main.rs:264-267`), so keep the cap low.
- Also accept `Prefer: respond-async` (RFC 7240), and give `Prefer` priority over the query.
  Return `Preference-Applied: respond-async` in the response.
- Polling `GET /generations/<id>` is **200 + JSON** whether running, succeeded, or failed
  (success/failure is expressed by the body's `status`). In Phase 2, add `?wait=<seconds>` long polling
  (cap 30 seconds).
- Progress `progress {value, max, node}` is progress inside a node, not a percentage of the whole graph
  (`comfyc-client/src/lib.rs:569-576`). On the editing-software side, a "node running 12/20" label
  + indeterminate bar is the accurate representation.

### 8.2 Idempotency and concurrency

- **`Idempotency-Key` header support.** Return the existing job for the key + body-hash pair
  (202 + `Idempotent-Replayed: true` if in-flight, 200 with the same manifest after completion),
  and the same key with a different body is 422 `idempotency_conflict`. Retention is an in-memory TTL of 1 hour
  (because jobs themselves are in-memory only. Document that a job's lifetime is the server's lifetime).
  A POST without a key runs anew each time (explicitly recommend attaching one as a double-click countermeasure).
- **Concurrency control**: semaphore default 2 + bounded queue 8. Include the queue-wait state `queued` in
  the manifest. Excess is **429 + `Retry-After`**. Internal UI jobs are
  excluded from counting for the time being (common gate in Phase 3, §14). Do not go queueless direct:
  currently there is unlimited spawn (`jobs.rs:118`) + per-job WS + 250ms polling, which is
  very wasteful against the reality of a serialized GPU.

### 8.3 Cancellation and timeouts (Phase 2 notes)

- `DELETE /generations/<id>` calls ComfyUI `/interrupt`. **However, `/interrupt` stops
  the whole queue** (ComfyUI has no per-job cancellation API), so
  state in the contract that "generation by other clients also stops", and the success response is 202
  (no guarantee of immediate stop).
- When `timeoutSecs` is exceeded, the prompt on ComfyUI keeps running (current
  `wait_for_completion` merely returns Err and does not interrupt,
  `comfyc-client/src/lib.rs:134-138`). Therefore include `promptId` in the timeout error
  and make explicit that it "may still be running". Duplicate execution is prevented by the idempotency key.

---

## 9. Result representation

### 9.1 Manifest (default)

```json
{
  "id": "gen-...", "status": "succeeded", "message": "done",
  "promptId": "...", "progress": null, "error": null,
  "outputs": [
    { "index": 0, "kind": "image", "filename": "x.png", "subfolder": "",
      "type": "output", "node": "9", "mediaType": "image/png",
      "url": "/api/ext/v1/generations/gen-.../outputs/0" }
  ]
}
```

- `kind` follows the existing classification (image/video/audio/text/file, `jobs.rs:321-332`) as canonical.
- In v1, unify on `outputs` and do not retain the existing `images` name (existing `/api/jobs` is unmodified).
- `width` / `height` are added in Phase 2 via header parsing (the same parser as at upload).
  In recipes including resizing, output actual size differs from input, which the editing software needs for paste-back decisions.
- Do not include `entry` (the full ComfyUI history). An external client is complete with `outputs` alone.

### 9.2 Binary retrieval

`GET /generations/<id>/outputs/<index>` -> the byte sequence itself. Header contract:

- `Content-Type`: from extension. The current estimation table covers only png/jpg/webp/gif/mp4 (`http.rs:68-83`),
  so extend it to avif/bmp/audio/text (without it, client kind discrimination breaks).
- `ETag: "<sha256-hex>"` (strong ETag. Outputs are immutable) + `If-None-Match` -> 304.
- `Content-Disposition: attachment; filename*=UTF-8''...` (RFC 5987).
- `Cache-Control: no-store`, `X-Content-Type-Options: nosniff` (§12).
- When synchronous mode (`?wait=`) completes and there is a single output artifact, return this binary directly
  as the POST response (based on content negotiation such as `Accept: image/*`).
  With multiple outputs, do not return binary directly; return the manifest.
- ZIP (only when `?format=zip` is explicit): total limit 256MiB. Do not return it for the default `Accept: */*`.

### 9.3 Output sinks and persistence (the recipe author's responsibility)

Output placement is decided by the recipe's sink node. This API does not rewrite it.

- **Preview family** (`PreviewImage` / `PreviewAudio`, etc.): writes to ComfyUI's temp directory
  (an `output_node`, but not saved to output). Because it disappears at next startup it is
  ephemeral, and is the recommended sink for recipes intended for the external API.
  In chanpuru, if an output node is not explicitly specified and an `IMAGE` / `AUDIO` value is returned,
  the Preview family is synthesized as the automatic sink (`docs/en/agent/design/01-language.md:124-127,524-527`).
- **Save family** (`SaveImage` / `SaveVideo` / `SaveText`, etc.): persisted to output.
  Whether to keep it or not is the responsibility of whoever prepares the recipe, and this API merely
  announces and makes explicit, via the descriptor's `outputs[].sink` and the manifest's `persistent` flag, that fact.
  Automatic conversion rewriting the prompt (Save->Preview) is not performed by default
  (to avoid side effects on versioning and naming rules (the sequence in `filename_prefix`)).
- The current bundled recipe examples (`recipes/image-basic/*.chanpuru`) use explicit `SaveImage`,
  so they persist. Recipes expected to run ephemerally from the external API should
  be written by returning values without explicitly specifying a sink.

### 9.4 Formats and metadata (explicitly documented as limitations)

- The output format is decided by the recipe's graph (SaveImage, etc.). A future extension could have
  `outputs[].format` declared in the descriptor, but **server-side transcoding is not performed in v1**.
  If the client specifies something different from the declaration, do not silently convert; return 422 (§16).
- Input PNGs are passed to ComfyUI input as-is, so ICC/EXIF remain in the file, but
  the decode->re-encode round trip inside ComfyUI normally loses output-side ICC/EXIF.
  Document this as a known v1 limitation. In Phase 3, consider opt-in ICC chunk carry-over
  (`icc: "input" | "strip"`, chunk copy without decoding) (§16).
- Alpha retention depends on recipe composition and the API does not guarantee it. Adding an `alpha` preview to the descriptor's file param
  is a proposal in §16.

---

## 10. Error design

In the new namespace, **RFC 9457 Problem Details** is the canonical form
(`Content-Type: application/problem+json`).

```json
{ "type": "https://comfychanpuru.example/problems/validation",
  "title": "Validation failed", "status": 422,
  "detail": "values.steps must be an integer",
  "code": "validation_failed", "retryable": false,
  "errors": { "steps": "expected int, got string" } }
```

Principle: the three-part set of machine-readable `code` + human-readable `detail` + structured `errors`.
**Keep `detail` generic and do not return internal URLs, paths, or full exception text** (emit those only to the server log).
Currently URL echoing and full exception returns are rampant (`generate_api.rs:51-53`, `jobs.rs:315`), but
switch in the new API.

| Situation | HTTP | `code` | retryable | Notes |
|---|---|---|---|---|
| JSON syntax error, missing required field | 400 | `bad_request` | No | |
| server outside the fixed value / allowlist | 403 | `server_not_allowed` | No | D6 |
| recipeRef / jobId / uploadId / output index does not exist | 404 | `not_found` | No | Other clients' ids are also unified to 404 (§12) |
| `Content-Type` mismatch (e.g. JSON where multipart is expected) | 415 | `unsupported_media_type` | No | |
| Declared-type mismatch, unknown param, enum non-membership, out of range, invalid color, missing reference, multiple recipe specifications | 422 | `validation_failed` / `ambiguous_recipe` | No | Per-param detail in `errors` |
| `source` cannot be compiled because the schema is not loaded | 409 | `schema_not_loaded` | No | Existing is 400 (`jobs.rs:50-60`). In v1, 409 as a precondition conflict |
| Buffer transfer but the bundled node is not in ComfyUI | 409 | `buffer_node_missing` | No | §7.4. Show installation steps in `detail` |
| Binding to a node that does not permit the temp annotated form | 409 | `ephemeral_not_supported` | No | §6.3 |
| Recipe compilation failure (when `source` is used) | 422 | `compile_failed` | No | With a `diagnostics` extension field |
| Body/image/output exceeds a limit | 413 | `payload_too_large` | No | Existing precedent `generate_api.rs:463` |
| Cannot connect to ComfyUI | 502 | `comfyui_unreachable` | Yes | |
| ComfyUI rejected the prompt | 502 | `prompt_rejected` | No | Per-node error summary in `errors` |
| Execution failed in history | 502 (synchronous) / 200+failed (asynchronous) | `execution_failed` | Maybe | Model-not-loaded cases go here |
| Job timeout itself | 504 (synchronous) / 200+failed (asynchronous) | `generation_timeout` | Maybe (with promptId) | §8.3 |
| Queue full | 429 + `Retry-After` | `too_many_requests` | Yes | §8.2 |
| Same Idempotency-Key with a different body | 422 | `idempotency_conflict` | No | |
| Unsupported `Accept` request | 406 | `not_acceptable` | No | |
| Invalid/missing token (when required) | 401 | `unauthorized` | No | |
| Unexpected internal error | 500 | `internal` | Maybe | |

When a job becomes `failed` in synchronous mode, return 502 (`execution_failed`,
with a `jobId` extension field) so synchronous clients need not interpret job JSON.
Asynchronously, express the same fact as 200 + `status:"failed"`.

The current flattening of `ClientError` kinds (`comfyc-client/src/lib.rs:17-30`: Http / WebSocket /
PromptRejected / ExecutionFailed / Timeout / Json) into strings (`jobs.rs:315`) is, in the new API,
mapped to the table above.

---

## 11. Feature limitation list (v1 contract)

| Item | Limit (default) | Basis / notes |
|---|---|---|
| upload body | 32MiB / file | Following `MAX_UPLOAD_BYTES` (`http.rs:19`) |
| JSON manifest | 1MiB (48MiB when combined with base64) | New size-limited reading as a countermeasure to unbounded `read_json` (§14) |
| base64 inline / buffer | Post-decode total 32MiB | §7.4. Excess is pre-judged by encoded length |
| Image dimensions | One side <=16384px, total pixels <=64MP, frame-count limit (compile-time constant) | Pixel bomb countermeasure (§6.3) |
| Output, 1 file | 64MiB | Premised on adding a limited version to `download_view` (§14). Same level as the 64MiB precedent for examples distribution (`recipes.rs:120`) |
| Output ZIP total | 256MiB | Phase 2 |
| Param strings | <=10000 characters (in-code constant) | Not flagged |
| Param lists | <=100 elements, with element-type validation | As above |
| recipe | Registered ids only by default. Inline is a 2MB limit (`MAX_RECIPE_BYTES`, `store.rs:18`) + node count <=500 (compile-time constant) | D8 |
| Concurrency | Concurrent 2, queue 8, excess 429 | D11. Changeable via `--max-concurrent` / `--max-queue` |
| Execution timeout | Default 600s, clamp `1..=3600` | Inherits `jobs.rs:44-48` |
| Synchronous hold (`?wait=`) | Cap 600s | §8.1 |
| 1 request | Input is 1 file per param, outputs may be multiple as defined by the recipe | Exclusion of batch amplification (D11). Processing multiple images means the client POSTs multiple times |
| Job retention | In-memory only, finished jobs cleaned up at 200 items / 1 hour | Currently unlimited insert (`jobs.rs:113-117`). Cleanup is implemented lazily (§14). On restart jobIds expire (history resolution is not done by default, except when §13's opt-in recording is used) |
| Residue of input / Preview output | Placed in temp, so erased at next ComfyUI startup. On the same FS, deletable after job end (optional, §6.4). Remotely, remains in temp until next startup | No persistent placement to input (D3/D10) |
| Save-family output | Persisted to output | The recipe author's responsibility (§9.3) |
| Output format | Decided by the recipe. No server-side transcoding | §9.4 |
| Metadata | Output ICC/EXIF is lost in principle | §9.4 |
| Connection | keep-alive not possible (`Connection: close`), chunked requests not possible (Content-Length required) | Explicitly document the current constraints of `http.rs:48-61` as the contract |
| Cancellation | `/interrupt` stops the whole queue | §8.3 |
| Authentication scope | One token (splitting generation-only vs inline-permitted is future work) | §12 |

---

## 12. Security design

> Important asymmetry: **even if only the new API is hardened, bypass is possible while existing `/api/submit` (arbitrary prompt execution possible, `jobs.rs:141-179`),
> `/api/view?server=` (arbitrary server + arbitrary file retrieval possible, `jobs.rs:436-495`),
> and `/api/run` remain unauthenticated.**
> The boundary is determined by "the weakest reachable surface". Following up in §12.4 is mandatory.

### 12.1 Authentication and bind rules (Must)

- Bearer token (`Authorization: Bearer <256-bit random>`), constant-time comparison.
  Do not embed the token in the query (log leakage). Supply prefers the environment variable
  `COMFYC_API_TOKEN`, with `--api-token` second (CLI arguments remain in history, so warn).
  Auto-generation and file saving are not performed in v1 (write the generation procedure in the documentation).
- **Non-loopback bind (`--host 0.0.0.0`, etc.) without a token fails to start**.
  The only exception is the explicit flag `--allow-unauthenticated-remote` + warning log.
- Token optional on loopback bind. However, always apply the following.

### 12.2 Browser coexistence (Must)

- **Host allowlist validation**: 403 for anything other than the bind destination's loopback name/IP + port (DNS rebinding countermeasure.
  Currently no Host validation).
- **Origin / Sec-Fetch-Site validation**: with an Origin present + a mutating method, allow only same-origin.
  Without an Origin (non-browser = external software), allow. CSRF countermeasure (cross-site POST via simple request).
- Confirm that the peer is loopback when there is no token (Should. Confirm at implementation time whether the peer address
  can be obtained from tiny_http, §16).

### 12.3 Upstream (ComfyUI) handling (Must)

- Fixed `--comfy-server` + `--allow-server` exact-match allowlist (D6).
  URL normalization rejects userinfo/query/fragment, and allows only `/` as path.
- Do not operate with an arbitrary server permitted by blacklist alone
  (evadable via DNS names, hex IPs, embedded IPv6, etc. Do not provide
  dangerous flags such as `--allow-any-server`; if used, specify it explicitly on the configuration side).
- Post-DNS-resolution private-IP checking (TOCTOU) is not performed in v1 (ureq re-resolves, so it cannot be fully closed off.
  Explicitly state that the allowlist substitutes for it).
- Isolation of temp placement: placement destinations are limited to per-request subfolders (`comfyc-ext/<request UUID>/`).
  Annotated-form bound values (`<subfolder>/<name>[temp]`) are generated by the server, and the client cannot
  specify an arbitrary temp path. This provides defense in depth together with ComfyUI's `is_within_directory` guard. Same-FS deletion is limited to when `--comfy-temp-dir` is configured (no deletion requests to a remote FS).

### 12.4 Follow-up to existing endpoints (Must)

- On non-loopback bind, require the same token for existing `/api/*`
  (or fail to start). Document that this API must not be remotely exposed without that.
- Also fix existing holes in Phase 3: an overall limit on `read_json`, job
  limits + TTL, randomizing `new_id` (currently predictable from seq + nanos,
  `main.rs:530-537`), handoff TTL, and `/api/view` filename validation.

### 12.5 Logs, response headers, TLS

- **Audit log** (stderr, one line per request): time, request id, token identifier
  (fingerprint = first 8 hex digits of sha256. See below), recipe ref, input bytes / mediaType / dimensions,
  param name list, result, elapsed time, promptId, output bytes, error code.
  **Never record image byte sequences, base64, prompt bodies, or the Authorization header.**
  For buffer transfer, also exclude the base64 body's hash (length only).
- Response headers: `X-Content-Type-Options: nosniff`, `Cache-Control: no-store`.
- TLS is not built in (tiny_http is plaintext). On remote bind, document that a reverse proxy for
  TLS termination / VPN / SSH tunnel is mandatory, and warn at startup.
- Token rotation with two tokens (`COMFYC_API_TOKEN_PREVIOUS`, Should).

---

## 13. Configuration list

| Setting | Environment variable | Default | Notes |
|---|---|---|---|
| `--comfy-server` | `COMFYUI_INTERNAL_URL` (legacy: `COMFYC_COMFY_SERVER`) | `http://127.0.0.1:8188` | Backend-only ComfyUI upstream for API calls; fixed upstream for the new API (request-side `server` only within the allowlist) |
| `--comfy-public-url` | `COMFYUI_PUBLIC_URL` | `http://localhost:8188` | Address exposed to the browser (settings UI / "Open ComfyUI"); never used for upstream API calls |
| `--allow-server` (repeatable) | `COMFYC_ALLOW_SERVER` (PATH separated) | Empty | Exact-match allowlist |
| `--comfy-temp-dir` | `COMFYC_COMFY_TEMP_DIR` | Unset (no deletion, erasure at startup only) | For cleanup under same-FS operation (§6.4) |
| `--api-token` | `COMFYC_API_TOKEN` | Unset (allowed on loopback only, §12.1) | env preferred |
| `--previous-api-token` | `COMFYC_API_TOKEN_PREVIOUS` | - | Rotation grace (Should) |
| `--allow-unauthenticated-remote` | - | Disabled | Dangerous flag |
| `--allowed-host` (repeatable) | `COMFYC_ALLOWED_HOST` | Auto-derived from bind | Host validation |
| `--allow-inline-recipe` | - | Disabled | Dangerous flag (D8) |
| `--max-concurrent` / `--max-queue` | `COMFYC_EXT_MAX_CONCURRENT`, etc. | `2` / `8` | §8.2 |
| `--max-input-bytes` | `COMFYC_MAX_INPUT_BYTES` | 33554432 | §11 |
| `--max-output-bytes` | - | 67108864 | §11 |
| `--max-image-pixels` / `--max-image-dimension` | - | 67108864 / 16384 | §6.3 |
| `--max-timeout-secs` | `COMFYC_API_TIMEOUT_SECS` | 600 | Clamp cap for client specification |
| `--record-history` | - | Disabled | Opt-in to put external generation in UI history (D12) |
| `--audit-log <path>` | `COMFYC_AUDIT_LOG` | stderr | §12.5 (Should) |

Details of param validation (constants for string length, list length, etc.) are not flagged but kept as in-code constants,
and flags are narrowed to operational limit values (suppressing configuration surface bloat).

---

## 14. Implementation plan

### 14.1 Phase 1 (minimal, achievable without new crates)

Only combinations of existing components: raw-byte upload placed in temp (two-step) + asynchronous generation + polling +
single-output binary + descriptor/health + strict validation + fixed server + semaphore.

| File | Change | Scale |
|---|---|---|
| `crates/comfyc-web/src/ext_api.rs` (new) | upload (type=temp) / generations create and get / outputs delivery / recipes descriptor / health | approx. 450 lines |
| `crates/comfyc-web/src/http.rs` | `read_json_limited` (take(limit+1) version), header retrieval helpers, extension of the Content-Type estimation table | approx. 60 lines |
| `crates/comfyc-web/src/main.rs` | `mod ext_api`, 4 routing arms, `ExtConfig` / inflight in `State`, argument group (§13) | approx. 60 lines |
| `crates/comfyc-web/src/jobs.rs` | Add `created_at` / `finished_at` to `Job`, `prune_jobs` (200 items / 1 hour), queue state | approx. 60 lines |
| `crates/comfyc-web/src/generate_api.rs` | Extract upload processing into a common internal function (shared with the existing handler) | approx. 20 lines replaced |
| `crates/comfyc-client/src/lib.rs` | Parameterize the type of `upload_image` (currently fixed to input), add `download_view_limited` | approx. 35 lines |
| `crates/comfyc-web/tests/app.rs` | Add round-trip test using a mock ComfyUI + limit validation tests | approx. 150 lines |

Note on annotated-form binding: a mock ComfyUI performs no validation, so in tests
record on the mock side and verify that "the upload is sent with type=temp and the prompt param value is in `[temp]` annotated form". Acceptance by a real ComfyUI is verified (§6.1), but
per-use-site-class permissibility checks (§6.3's `ephemeral_not_supported`) are
determined by whether the schema has `VALIDATE_INPUTS`.

Memory estimate (current premise of full Vec approach): peak approx. 64MiB per upload
(body Vec + multipart assembly Vec), approx. 107MiB via the base64 path (§7.4).
At concurrency 2, approx. 214MiB is the guideline cap, which grounds the limit values in §11.

Test policy: the existing mock (`POST /prompt` /
`upload/image` / `history` / `view` responses at `tests/app.rs:554-640`) can be reused almost as-is.
Add small changes to give the mock failure modes (prompt 400, delay), and add
413 / 429 / unknown-param 422 cases. Pure functions (validation, prune, token verification,
recipe resolution) are covered by unit tests.

### 14.2 Phase 2 (convenience forms and zero-file buffer)

- **Bundled custom node** (place a Python node pack equivalent to `LoadImageFromBase64`
  in the repository and document the procedure for placing it in `custom_nodes`):
  presence detection via `object_info`, binding of buffer params, `buffer_node_missing` 409.
  This enables transfer as "an image buffer valid only for that prompt, via base64".
- multipart one-shot reception (§7.4). Consider adding a lightweight parser dependency
  (a hand-written parser makes boundary intrusion, quoted filenames, and per-part limits heavy to handle).
- Temp normalization of base64 inline (§7.4. The `base64` crate is already transitively locked via ureq, so promotion alone should suffice).
- `?wait=` synchronous direct binary return (§9.2), long polling, ZIP output.
- Cancellation `DELETE` (with the constraint in §8.3), adding `comboSource` to the descriptor,
  adding output `width`/`height`, opt-in random supplementation when seed is unspecified.
- Post-job deletion under same-FS operation (`--comfy-temp-dir`).

### 14.3 Phase 3 (hardening)

- Follow-up to existing `/api/*` (§12.4): token requirement on non-loopback, applying limits to all
  `read_json` calls, randomizing job ids, a common gate for all jobs.
- Apply `download_view_limited` to existing `handle_view` as well.
- ICC chunk carry-over (opt-in, §9.4), `-virus-scan-cmd` hook (Could).
- Bundled documentation of a recommended reverse-proxy configuration with TLS termination.

### 14.4 Versioning

The workspace version is `0.1.0-beta.2` (beta, no backward-compatibility
guarantee yet — see `CHANGELOG.md`), so
breaking changes to internal `/api/*` are acceptable. On the other hand, treat `/api/ext/v1` as a **contract from the moment it is published**: within v1,
additive only (fields may be added; deletion, renaming, and type changes require creating v2), and freeze the error form and status semantics.

---

## 15. Adjudication log (adoption/rejection of the four perspectives' opinions)

| Topic | Disagreement among opinions | Adjudication |
|---|---|---|
| Execution model | UX and some favor synchronous one-shot, API design favors asynchronous canonical with `?wait=` alongside. Operations favors asynchronous only for Phase 1 | **Asynchronous canonical + `?wait=<seconds>` bounded synchronous** (D2). Unbounded `?wait=true` rejected |
| Input form | multipart favored (UX) / two-step favored (API design, operations) / base64 limited to small items (API design) | **Two-step with temp placement as canonical; multipart and zero-file buffer in Phase 2** (D3, §7.4). base64 is accepted as a one-shot transfer that the server normalizes to temp |
| Input residue | Original proposal was "document persistent placement to input". Review pointed out ephemerality | **Temp placement by default and abolish persistent placement** (§6.1). Complete zero-file (bundled node) is a Phase 2 opt-in |
| Output sink | Original proposal mentioned only output format. Review proposed temporary Preview output | **Sink is the recipe author's responsibility, and Preview=ephemeral / Save=persistent is announced in the descriptor** (§9.3). No automatic rewriting |
| Path | `/v1/generations` (API design) / `/api/ext/v1/...` (operations) / `/api/generate/run` (UX) | **`/api/ext/v1/`** (D1). `/generate` collides with the page and `run` is a verb, so both rejected |
| Error form | Problem Details (API design) / `{error:{code,retryable,params}}` (UX) | **Fusion form: Problem Details + `code`/`retryable`/`errors` extensions** (D5) |
| Output | JSON manifest default + single binary (API design) / JSON alone suffices (UX-leaning) | Adopted the API design proposal (D4) |
| server specification | Fixed + allowlist (security, operations, UX agree) | **Fixed + allowlist** (D6) |
| Authentication | Optional on loopback + Host/Origin validation (security, UX) / disable if unset (operations Phase 1 proposal) | **Optional on loopback, mandatory remotely (fail-closed)** (D7). The operations proposal "503 if unset" is absorbed as startup failure only when remote |
| recipe specification | id only (security) / three forms side by side (API design) / id + upload binding (UX) | **id as canonical; inline and source behind a dangerous flag** (D8) |
| History recording | Always record with meta (operations) / OFF by default (security) | **OFF by default, opt-in** (D12). Privacy takes precedence over restart resilience |
| Concurrency | Unlimited is fine (API design Phase 1) / 429 (operations) / semaphore + bounded queue (security) | **Semaphore 2 + queue 8, excess 429** (D11) |
| Presence of min/max in descriptor | "Absent, so it should be added" (UX) | **Actually emitted** (`crates/comfyc-emit/src/recipe.rs:383-432`). Used for projection and validation (§5.3) |

---

## 16. Open issues and future work

- **Permissibility of the temp annotated form**: for COMBO inputs of nodes without `VALIDATE_INPUTS`,
  a `[temp]`-annotated value may fail the candidate check (§6.3). A determination method from the schema
  (presence of class attributes) and real-machine verification are needed.
- **Maintenance of the bundled custom node**: the buffer node is Python code on the ComfyUI side,
  and following ComfyUI core API changes becomes a continuing task. Documenting placement and update procedures is needed.
- **Descriptor's `comboSource`**: the update source (class/input) for dynamic choices is absent from the descriptor. Consider an additive addition to emit in Phase 2.
- **Output `width` / `height`**: not held at collection time. Addable with a header parser (shared with upload validation)
  (Phase 2).
- **ICC carry-over / format negotiation**: `icc: "input"|"strip"` opt-in and
  `outputs[].format` declaration to be considered in Phase 3 (§9.4).
- **Alpha preview**: whether a recipe discards transparency cannot be known from the API.
  Adding `alpha` to the descriptor is a future proposal.
- **Whole-queue stopping by ComfyUI `/interrupt`**: an upstream constraint that per-job cancellation is impossible.
  Until per-job cancellation arrives on the ComfyUI side, handle it with a contractual cautionary note.
- **Whether tiny_http can obtain the peer address**, **means of accessing request headers**:
  confirm at implementation time (affects the Should determination in §12.2).
- **Streaming / keep-alive / chunked**: requires discarding the current substrate's full Vec + `Connection: close`
  (`http.rs:48-61`), so treat it as a separate-phase task.
- **Token scope splitting** (generation-only vs inline-permitted): future proposal.

---

## 17. Client examples

Premise: `comfyc-web` is running at `http://127.0.0.1:8765` and ComfyUI at
`http://127.0.0.1:8188`. When a token is used, attach to each request
`Authorization: Bearer ...` (not needed by default on loopback).

### 17.1 curl (two-step -> asynchronous -> get result)

```bash
# 1) Upload the input image (raw bytes. Placed ephemerally in temp server-side)
curl -s -X POST http://127.0.0.1:8765/api/ext/v1/uploads \
  -H "Content-Type: image/png" --data-binary @selection.png
# -> {"uploadId":"comfyc-api-....png", ...}

# 2) Start generation (with idempotency key)
curl -si -X POST http://127.0.0.1:8765/api/ext/v1/generations \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: photoshop-2026-001" \
  -d '{"recipeRef":"tree:image/sdxl/img2img",
       "values":{"prompt":"watercolor","denoise":0.6},
       "inputs":{"image":{"uploadId":"comfyc-api-....png"}}}'
# -> 202, Location: /api/ext/v1/generations/gen-..., Retry-After: 2

# 3) Poll, and once complete fetch the output bytes
curl -s http://127.0.0.1:8765/api/ext/v1/generations/gen-...
curl -s -o result.png http://127.0.0.1:8765/api/ext/v1/generations/gen-.../outputs/0
```

When exactly one result is wanted synchronously (for short recipes):

```bash
curl -s -X POST "http://127.0.0.1:8765/api/ext/v1/generations?wait=90" \
  -H "Content-Type: application/json" -H "Accept: image/png" \
  -d '{"recipeRef":"tree:image/sdxl/img2img","values":{"prompt":"a cat"}}' \
  -o result.png   # If complete within 90 seconds, the image bytes are returned; if exceeded, a 202 JSON is returned
```

### 17.2 Python (stdlib only)

```python
import json, time, urllib.request, uuid

BASE = "http://127.0.0.1:8765"

def run_recipe(png: bytes, values: dict) -> bytes:
    # 1) Raw-byte upload (placed in temp server-side, not persisted)
    req = urllib.request.Request(
        BASE + "/api/ext/v1/uploads", data=png, method="POST",
        headers={"Content-Type": "image/png"})
    with urllib.request.urlopen(req, timeout=120) as r:
        upload_id = json.load(r)["uploadId"]

    # 2) Asynchronous generation (with idempotency key)
    body = json.dumps({
        "recipeRef": "tree:image/sdxl/img2img",
        "values": values,
        "inputs": {"image": {"uploadId": upload_id}},
    }).encode()
    req = urllib.request.Request(
        BASE + "/api/ext/v1/generations", data=body, method="POST",
        headers={"Content-Type": "application/json",
                 "Idempotency-Key": str(uuid.uuid4())})
    with urllib.request.urlopen(req, timeout=30) as r:
        job_url = r.headers["Location"]

    # 3) Polling (respect Retry-After)
    while True:
        with urllib.request.urlopen(BASE + job_url, timeout=30) as r:
            s = json.load(r)
        if s["status"] == "succeeded":
            break
        if s["status"] == "failed":
            raise RuntimeError(s["error"])  # Branch on the Problem Details code
        p = s.get("progress") or {}
        print(f"running node={p.get('node')} {p.get('value')}/{p.get('max')}")
        time.sleep(2)

    # 4) Result bytes
    with urllib.request.urlopen(BASE + s["outputs"][0]["url"], timeout=120) as r:
        return r.read()
```

### 17.3 C# (assuming an image-editing-software plugin, outline)

```csharp
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;

var http = new HttpClient { BaseAddress = new Uri("http://127.0.0.1:8765") };

// 1) upload: raw bytes (ByteArrayContent, Content-Type = image/png)
using var up = new HttpRequestMessage(HttpMethod.Post, "/api/ext/v1/uploads");
up.Content = new ByteArrayContent(File.ReadAllBytes("selection.png"));
up.Content.Headers.ContentType = new MediaTypeHeaderValue("image/png");
var upResp = await http.SendAsync(up); upResp.EnsureSuccessStatusCode();
var uploadId = JsonDocument.Parse(await upResp.Content.ReadAsStringAsync())
    .RootElement.GetProperty("uploadId").GetString();

// 2) generation -> polling -> get bytes (same shape as §17.2)
//    On error, map application/problem+json to a dedicated DTO (with Code/Retryable/Errors).
```

For Phase 2's multipart one-shot, put a JSON part + a `ByteArrayContent(png, "image/png")` file part in `MultipartFormDataContent`.

---

## 18. Related documents

- [`03-json-format.md`](03-json-format.md) §4 - recipe format (`graph` / `params` /
  `variants` / `outputs`). Canonical source for this API's `values` / descriptor projection
- [`08-generate-widgets.md`](08-generate-widgets.md) - param types and the division of responsibilities for prompt conversion
- [`02-architecture.md`](02-architecture.md) §7.2 - params are the sole information source for UI generation
  (this API's discovery is built from the same information source)
- [`00-overview.md`](00-overview.md) - roadmap (M5) and deliverables list

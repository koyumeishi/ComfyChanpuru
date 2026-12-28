# 00. ComfyChanpuru — Overview and Roadmap
<!-- For the renaming note, see the corresponding decision in §6 (01-language.md §6) and PROGRESS.md -->

A typed language + LSP + compiler for writing ComfyUI node graphs **in text**.
Ultimately, build an "image generation app that does not touch nodes" with this language built in.

> Language name: **ComfyChanpuru** / extension `.chanpuru` / CLI name `comfyc`
> (Renaming finalized 2026-12-10. Initially ComfyFlow / `.cfl` / `cfl`, finalized 2026-12-09.
> For the reason for choosing the extension, see [01-language.md](01-language.md) §6)

---

## Why build it

ComfyUI workflows are essentially **typed dataflow DAGs**,
serialized to JSON and sent to the HTTP API.
So they should be expressible in a "typed text language", and that would:

| GUI pain point | Solved by the language |
|---|---|
| Unreadable as nodes multiply | `let` bindings, functions, modules |
| Type-mismatched connections only discovered at runtime | **The LSP points them out immediately on save** |
| Copy-pasting the same processing (hires fix, etc.) | In one place with functions + loops |
| Hunting through combo options one by one | Completion, typo correction |
| Unreadable diffs (JSON) | Text diffs |
| Parameters cannot be exposed | Explicitly exposed with `param` → becomes the app's UI |

The existing ComfyScript (Python) is a "runtime library for a dynamic language", so
it cannot perform static checking. By **separating graph construction (compile time) from graph execution (generation time)**,
the construction side can be given a complete static type system — this is the core of this project.

---

## Deliverables

| Kind | Contents |
|---|---|
| `comfyc` (CLI) | `check` / `compile` / `extract` / `fmt` / `nodes sync` / `run` |
| `comfyc-lsp` | Diagnostics, completion, hover, go-to-definition, formatting |
| `*.prompt.json` | ComfyUI API format (`POST /prompt`) |
| `*.workflow.json` | UI format that can be opened in the GUI |
| descriptor (JSON) | For generation apps (params + outputs + meta; no graph, served on demand) |
| Generation app | Opens a `.chanpuru`, builds the parameter UI from its descriptor, recompiles per run with input values, and executes |

---

## Documentation

| File | Contents |
|---|---|
| [01-language.md](01-language.md) | Language specification (type system, syntax, semantics) |
| [02-architecture.md](02-architecture.md) | Crate layout, pipeline, LSP features |
| [03-json-format.md](03-json-format.md) | Output JSON specification |
| [04-diagnostics.md](04-diagnostics.md) | Diagnostic code list and messages |
| [05-stack.md](05-stack.md) | Implementation language and crate selection |
| [06-stdlib.md](06-stdlib.md) | Standard library (helper functions) policy |
| [07-roadmap.md](07-roadmap.md) | Milestones |
| [11-external-rest-api.md](11-external-rest-api.md) | Design proposal for an external REST API (recipe generation POST → result buffer) |
| [13-compile-per-run.md](13-compile-per-run.md) | Compile-per-run, recipe.json retirement, preset management (Issue #40; implemented) |
| `../research/` | Research notes (prior art, API realities, type rules) |

---

## Roadmap (summary)

| M | Contents | Completion condition |
|---|---|---|
| **M0** | Schema acquisition and the graph IR skeleton | `/object_info` → typed model, handwritten IR → prompt.json |
| **M1** | Parser + type checking | Text → type error detection (no LSP, CLI only) |
| **M2** | Complete JSON output | 20 real workflows compile → execute with the same result |
| **M3** | LSP | Completion, diagnostics, and hover work in VSCode/Neovim |
| **M4** | Reverse translation — **abolished** | Removed with the move to one-way compilation (debugging replaced by `--debug-map`) |
| **M5** | Recipe + generation app | Can generate images with an auto-generated parameter UI |

---

## Current status

- [x] Environment research (Rust only / no ComfyUI server)
- [x] Language design draft (3 syntax proposals, type system, semantics)
- [x] Architecture design
- [x] JSON output specification
- [x] Diagnostics catalog
- [x] Detailed research on prior art ([priorart-comfyscript.md](../research/priorart-comfyscript.md))
- [x] Crates finalized ([rust-stack.md](../research/rust-stack.md) — versions pinned)
- [x] Verification of the actual schema ([object-info-schema.md](../research/object-info-schema.md) —
      directly verified master's server.py / nodes.py / execution.py)
- [ ] Reconciling object_info / workflow.json on a real server
      (**M0 blocker A**: already replaced by real-server verification. Only the full
      confirmation that 20 real workflows compile→execute with the same result remains)
- [x] Final syntax decision — Proposal A (Rust-style + keyword arguments), ComfyFlow/.cfl,
      graph+fn two kinds, implicit root + trailing-expression return (01 §6, 2026-12-09.
      Name renamed to ComfyChanpuru/.chanpuru on 2026-12-10)
- [x] M0 skeleton — Cargo workspace + `comfyc-schema` (object_info normalization + fingerprint) /
      `comfyc-graph` (graph IR) / `comfyc-emit` (prompt.json + UI-format workflow.json).
      100 tests pass (whole workspace. Includes drift-detection tests against the
      examples' prompt/workflow output)
- [x] Verification on a real server (blocker A resolved) — Used CPU ComfyUI for real-machine verification.
      Normalization and compile succeeded for the 1114-class real schema, and confirmed
      execution of a classic processing graph (POST /prompt → 32×32 output) and an exact match of the workflow.json shape
      ([object-info-schema.md](../research/object-info-schema.md) §9)
- [x] M1 partway — `comfyc-syntax` lexer + AST parser (12 tests),
      `comfyc-typeck` type checking + constant evaluation (12 tests),
      `comfyc-cli check` (codespan display, 3 integration tests).
      Fully migrated to rowan CST (builder + AST lowering. Verification of 20 samples in progress on a real machine)
- [x] Everything except the M2 completion condition — `comfyc-graph::lower` (expansion/path ID/CSE/pruning) +
      `comfyc compile` (prompt.json + UI format) + `comfyc-fmt`.
      Round-trip test infrastructure was removed with the move to one-way compilation and replaced with golden comparison of compile.
      The M2 completion condition (porting 20 real workflows) is carried out together with real-server reconciliation
- [x] M4 abolished — reverse translation (decompile) was removed with the move to one-way compilation.
      Debugging is replaced by the `compile --debug-map` mapping table
- [x] `comfyc nodes sync` — fetch and save `/object_info` with ureq (rustls), and
      show fingerprint diffs (2 integration tests)
- [x] M3 almost complete — `comfyc-lsp` server skeleton + diagnostics publishing (150ms debounce) +
      formatting + completion + hover + signature help + go-to-definition +
      document symbols.
      Remaining: incremental parsing with salsa and real-editor verification
- [x] M5 foundation — `comfyc-client` (submit / history / download / WebSocket progress) +
      `comfyc run` (WS progress display, automatic fallback to history polling) +
      Web app `comfyc-web` (descriptor → auto-generated form → values → recompile → execute → display).
      E2E-verified on a real server. Issue #40 retired recipe.json in favor of compile-per-run
      and repurposed the library as preset management. Remaining: the app's appearance and persistence

# 07. Roadmap

> Status: The M0-M5 foundations are implemented. Blocker A (real server) was
> resolved by verification on a real CPU ComfyUI installation, and B (syntax)
> and C (crates) are also resolved.
> Remaining work is the M2 completion condition (20 real workflows), M3 finishing
> touches (salsa incremental parsing, code actions), and the app's appearance
> and persistence.
>
> See [`progress.md`](../progress.md) for progress details.
> In Round 29, the decompile -> compile round-trip passed for 15 real workflows
> (14 blueprints + default_workflow) (with subgraph expansion and autogrow support).

---

## Unresolved prerequisites

| # | Item | Impact | Interim measure |
|---|---|---|---|
| A | No local ComfyUI (`/object_info` cannot be fetched) -> **Resolved**: CPU ComfyUI used for real-machine verification (2026-12-09) | — | — |
| B | Syntax options undecided -> **Resolved**: Option A adopted (2026-12-09) | — | — |
| C | Actual crate versions not yet fixed -> **Resolved**: pinned (`../research/rust-stack.md`) | — | — |

---

## M0: Schema foundation and hand-written IR (equivalent to 1 week)

**Purpose**: Convert `/object_info` into a type model and confirm that correct
`prompt.json` output is produced from a hand-written graph IR. There is no language yet.

- [x] `comfyc-schema`: normalization of `object_info.json` -> `SchemaSet`
  - combo old/new formats, multi-type, `forceInput`, `hidden`, ranges
- [x] `comfyc-schema`: fingerprint computation (structural sha256)
- [x] `comfyc-graph`: definitions of `Graph` / `Node` / `InputValue`
- [x] `comfyc-emit`: `Graph` -> API-format JSON (including id determinism)
- [x] `comfyc-emit`: `Graph` -> UI-format JSON (`widgets_values` order verified with fixtures)
- [x] Tests: a known small classic processing graph runs on a real server, and
  the shape of workflow.json matches the real thing exactly (verified with the ImageScaleBy
  example. txt2img was not run because the model was not installed)

**Completion condition**: JSON emitted from a hand-written IR is sent to ComfyUI and
produces an image (achieved on a real server; confirmed with a classic processing graph)

**Risk**: The order of `widgets_values` in UI format. This can only be confirmed on a real machine.

---

## M1: Lexing, parsing, and type checking (equivalent to 2-3 weeks)

- [x] `comfyc-syntax`: token definitions, hand-written lexer (with diagnostics)
- [x] `comfyc-syntax`: lossless CST via rowan (builder + switch to AST lowering completed)
- [x] `comfyc-syntax`: recursive-descent + Pratt parser, error recovery (simple synchronization version)
- [x] `comfyc-hir`: name resolution (use / variables / functions) — implemented ahead of schedule by integrating it into `comfyc-typeck` (making it an independent crate is a follow-up)
- [x] `comfyc-typeck`: type checking + constant evaluation (single pass with mutual recursion)
- [x] `comfyc-typeck`: range/enumeration constant checking
- [x] `comfyc-cli check`: diagnostics displayed with `codespan-reporting` (switched from ariadne because of byte spans)
- [ ] Tests: table-driven tests in `//~ ERROR CCP03xx` format

**Completion condition**: With about 20 samples, type errors are detected correctly, and
correct samples pass with no errors.

**This is the crux.** Solidify the mutually recursive design of type checking and
constant evaluation first.

---

## M2: Completing code generation (equivalent to 1-2 weeks)

- [x] `comfyc-graph`: HIR -> GraphIR (node emission, inline expansion, DCE) — implemented ahead of schedule with a `lower` module that goes directly from the AST
- [x] `comfyc-graph`: reachability check (CCP0402) — pruning + warning
- [x] `comfyc-emit`: API format / UI format (recipe is M5)
- [x] `comfyc-cli compile` (prompt.json + `--workflow`)
- [x] `comfyc-fmt` — formatting with an AST printer (comment preservation comes with the rowan CST migration)
- [x] Round-trip test infrastructure (semantic equivalence comparison in 02 §9.1) — **abolished** (removed when things were made one-way, replaced with golden comparison for compile)

**Completion condition**: Port 20 real workflows to `.chanpuru` by hand, and the
compile result is semantically equivalent to the original.

---

## M3: LSP (equivalent to 1-2 weeks)

- [x] `comfyc-lsp`: server skeleton (initialize / didOpen / didChange / publishDiagnostics)
- [ ] Incremental parsing (cache the CST with salsa)
- [x] Diagnostic debouncing (150ms)
- [x] completion: node names / argument names / enum values / variable names
- [x] hover: node descriptions, argument types and ranges, output names
- [x] signature help: distinction between required/optional (follows even while an argument name is being typed)
- [x] formatting (documentFormatting) — implemented by calling `comfyc-fmt`
- [x] go-to-definition: variables, use aliases, graph/fn declarations, parameters
      (including jumping from the middle of a word and jumping from the declaration itself; flat approximate resolution)
- [x] document symbols — use->NAMESPACE, graph->MODULE, fn->FUNCTION,
      parameters, let, and for variables output hierarchically
- [ ] code action: did-you-mean, type-conversion node insertion, adding required arguments

**Completion condition**: In Neovim (or VSCode), completion and diagnostics work at a
practical speed. Diagnostics appear within 100ms while typing.

---

## M4: Reverse conversion (equivalent to 1 week) — Abolished

> Note (2026-12-09): Reverse conversion was abolished and simplified to one-way
> compilation. Debugging is done with the correspondence table from `compile --debug-map`.
> The following is retained as history.

- [x] `comfyc-decompile`: API format / UI format -> `.chanpuru` (+ `comfyc decompile`) (abolished)
- [x] Automatic variable name generation (meaningful names: `ckpt`, `pos`, `latent`, `image`) — guessed in the order role -> consuming input name -> output type
- [x] Commenting out unreachable nodes — left as `//` comment lines at the end
- [x] Round-trip tests (decompile -> compile -> equivalence) — both prompt and workflow paths tested

**Completion condition**: Convert about 10 workflow.json files in circulation, and
recompilation makes them equivalent.

---

## M5: recipe and generation app (equivalent to 2-3 weeks)

- [x] `comfyc-emit`: descriptor (params + outputs + meta); recipe.json retired by issue #40
- [x] `comfyc-client`: client for `/prompt`, `/history`, `/view`
- [x] App: automatic parameter-form generation from a recipe (`comfyc-web` Web version v0)
- [x] App: progress display (WS `executing`, etc.; implemented in `comfyc run`, falls back to polling when not connected)
- [x] App: gallery (grid of generation results; persistence is future work)
- [ ] App: seed `control_after_generate` (fixed/randomize/increment/decrement)

**Completion condition**: Without touching any nodes at all, continuous generation is
possible with a workflow defined in text.

---

## After M6 (ideas)

- Graph preview (visualize compile results with Mermaid / canvas)
- "Replace just one node and re-run" style differential-build-like execution
- Batch / grid generation (Cartesian product of parameters)
- Schema extension for custom nodes (Python-side helpers)
- Package management (`comfyc.toml`)
- In-browser editor (core compiled to WASM + Monaco/CodeMirror)

---

## Effort estimate

| M | Estimate | Cumulative |
|---|---|---|
| M0 | 1w | 1w |
| M1 | 2-3w | 3-4w |
| M2 | 1-2w | 4-6w |
| M3 | 1-2w | 5-8w |
| M4 | 1w | 6-9w |
| M5 | 2-3w | 8-12w |

**At M2 completion, the value "create workflows without writing JSON" emerges.**
With LSP added in M3, the experience becomes "faster than the GUI".

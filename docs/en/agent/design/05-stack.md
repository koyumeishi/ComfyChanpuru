# 05. Implementation Stack Selection

> Status: **Provisional decision (Rust core)**. Actual crate versions are determined from the research results.

---

## 1. Constraints (Measured)

| Item | Measured Value |
|---|---|
| OS | Windows (PowerShell 5.1) |
| Installed | **git 2.56.0 / cargo+rustc 1.100.0** only |
| Not installed | node, npm, pnpm, python, deno, bun, go, choco/scoop/uv |
| ComfyUI server | None locally (8188/8189/8000/3000: no response) |

-> The only option that "works today with no additional installation" is **Rust**.

---

## 2. Comparison of Language Candidates

| Viewpoint | Rust | Python | Go |
|---|---|---|---|
| Immediacy (current environment) | ◎ Installed | △ Installation required | △ Installation required |
| LSP components | ◎ tower-lsp / lsp-types | ◎ pygls | ○ glsp (thin) |
| Incremental parsing (CST/incremental) | ◎ rowan + salsa (rust-analyzer track record) | △ Hand-written or tree-sitter dependency | △ Hand-written |
| Single-binary distribution | ◎ | △ (embed required) | ◎ |
| Core reuse in the browser (WASM) | ◎ | × (effectively impossible) | ○ (TinyGo only / normally impossible) |
| Cost of writing a parser/type checker | ○ (good fit with ADT + enum) | ◎ (short) | ○ |
| Generation app (GUI) | ◎ (Tauri/egui) | ○ (PySide) | ○ (Wails) |
| Custom node type extraction (Python side) | ○ (via JSON) | ◎ (direct import possible) | ○ (via JSON) |

### Decision: **Rust**

- Deciding factor 1: It builds immediately in the current environment (the others require installation first).
- Deciding factor 2: The core (parse -> typeck -> emit) can be **compiled to WASM and reused in the in-app editor**.
  Choosing Python closes off this path.
- Deciding factor 3: There is a finished product, rowan + salsa, for "incremental computation for LSP".
  Since the LSP is the primary requirement, this is non-negotiable.

### Areas Where Python Is Used Alongside

Custom node type information may **only be fully obtainable on the Python side**
(`INPUT_TYPES` is dynamic, `VALIDATE_INPUTS` is a Python predicate).
Therefore, as an optional auxiliary tool:

```
A small extension running on ComfyUI (custom_nodes/comfyc_schema_dump/)
  -> Exposes a "detailed schema" extending /object_info over HTTP
```

will be prepared in the future. However, v0 proceeds with plain `/object_info` (no added dependencies).

### Why Go Is Not Chosen

- The LSP library (glsp) is thin, and there is no off-the-shelf incremental parser.
- WASM support is limited to TinyGo, which is severely constraining in practice.
- Its advantages (build speed, concurrency) do not apply to this problem.

---

## 3. Rust Workspace Layout

```
Cargo.toml (workspace)
crates/
  comfyc-syntax/      lexer, CST (rowan), parser, AST, syntax errors
  comfyc-schema/      object_info -> type model, normalization, fingerprint, fixtures
  comfyc-db/          salsa database definitions (input: source/schema / derived: CST, HIR, types)
  comfyc-hir/         AST -> HIR (name resolution)
  comfyc-typeck/      type checking + constant evaluation + diagnostics
  comfyc-graph/       HIR -> GraphIR (node emission, DCE, topological sorting, ID assignment)
  comfyc-emit/        GraphIR -> prompt.json / workflow.json / recipe.json
  comfyc-fmt/         formatter
  comfyc-cli/         `comfyc` binary
  comfyc-lsp/         LSP server binary
  comfyc-wasm/        wasm-bindgen wrapper (for the browser)
  comfyc-client/      ComfyUI HTTP/WS client (future)
  comfyc-web/         generation app (future)
xtask/             development tasks (snapshot updates, etc.)
editors/vscode/    thin LSP client (future)
```

**Dependency direction is one-way**: syntax <- hir <- typeck <- graph <- emit.
`comfyc-db` holds the salsa query definitions, and upper-layer crates provide the implementations
(the rust-analyzer pattern of "the DB is an interface, the implementation is separate").

---

## 4. Major Crates (Decided)

Actual versions and rationale are in `docs/en/agent/research/rust-stack.md`.

| Purpose | Adopted | Version | Notes |
|---|---|---|---|
| Lossless CST | `rowan` | 0.17.0 | Do not take 0.18.0-alpha.2 (stable release for edition 2021) |
| Incremental computation | `salsa` | 0.28.5 | `default-features=false, features=["macros","accumulator"]` |
| LSP | `tower-lsp-server` | 0.23.0 | The upstream tower-lsp has stalled since 2023. 0.24.0-rc is risky due to a type-crate change |
| Lexing | **Hand-written** | — | For diagnostic quality. `logos` not adopted |
| Parsing | **Recursive descent + Pratt** | — | For error recovery. `chumsky` not adopted |
| Diagnostic rendering | `codespan-reporting` | 0.13.1 | `ariadne` also acceptable |
| Snapshots | `insta` + `expect-test` | 1.49.0 / 1.5.1 | |
| Serialization | `serde_json` | 1.0.154 | **`preserve_order` required** |
| CLI | `clap` | 4.6.9 | |
| Errors | `thiserror` / `anyhow` | 2.0.21 / 1.0.104 | |
| File watching | `notify` | 8.2.2 | native only |
| WASM | `wasm-bindgen` | 0.2.130 | WASM builds only |

### 4.1 `serde_json` `preserve_order` Is Required

Because the `/object_info` input declaration order determines the `widgets_values` order,
using a `BTreeMap` breaks UI-format output. Enable the `indexmap` feature.

### 4.2 salsa WASM Support

The default features of `salsa` are `salsa_unstable, rayon, macros, inventory, accumulator`.
`inventory` uses linker constructor sections, so **it does not work on wasm32-unknown-unknown**.
-> Set `default-features = false, features = ["macros", "accumulator"]` and
use salsa's manual registration path (the salsa CI has a "Manual Registration" job).

### 4.3 Isolating LSP Types

`tower-lsp-server` 0.24.0-rc.1 plans to switch the type crate from `ls-types` to `gen-lsp-types`.
The next stable release would break imports, so
**confine LSP types to the single file `comfyc-lsp/src/adapter.rs`**.

### 4.4 MSRV

- salsa 0.28.5 requires `rust-version = "1.88"` / edition 2024, CI lower bound 1.95.
- rowan 0.17.0 is edition 2021.
- Satisfied by the local **Rust 1.100**. Write `rust-version = "1.95"` in the workspace.

---

## 5. Build and Distribution

```powershell
cargo build --release                 # First build takes about 5-10 minutes
cargo test --workspace
cargo insta review                    # Approve snapshots
```

- Binaries: `comfyc.exe` (CLI) / `comfyc-lsp.exe` (LSP).
- The VSCode extension is only an LSP client (about 20 lines of TypeScript).
  However, node is not available in the current environment, so **building the extension comes later**.
  First verify operation with clients that can drive `comfyc-lsp` directly, such as Neovim / Emacs / Helix.
- Make `comfyc lsp --stdio` directly callable by hand for debugging.

---

## 6. Undecided Items

- [x] Current `salsa` version and API shape -> 0.28.5 / `#[salsa::input]` `#[salsa::tracked]` `#[salsa::db]`
- [x] Recommended LSP crate -> `tower-lsp-server` 0.23.0
- [x] Latest rowan version and edition requirements -> 0.17.0 / edition 2021 / MSRV 1.95 (due to salsa)
- [x] WASM size estimate -> 300-600 KB (gzip 120-250 KB)
- [ ] On-hardware check of UI-format `widgets_values` order with a real workflow (ComfyUI server required)

-> Research results are in `docs/en/agent/research/rust-stack.md`.

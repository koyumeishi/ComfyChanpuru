# Research Memo: Rust Stack (Actual Crate Versions)

> Fetched: 2026-11-20 / Source: crates.io API + GitHub API.

---

## 1. Actual Version List

| crate | Latest (date) | Status | Remarks |
|---|---|---|---|
| `rowan` | **0.17.0** (2026-08-02) / 0.18.0-alpha.2 | stable, maintained | Transfer: ChayimFriedman2 (repo is rust-analyzer/rowan). edition 2021 |
| `salsa` | **0.28.5** (2026-09-24) | active but pre-1.0 "experimental" | The 0.28 line = successor to salsa-2022 |
| `tower-lsp` | 0.20.0 (2023-08-11) | **stale** (last commit 2023-03-15) | Downloads are many (3.29M recent) but the code is dead |
| `tower-lsp-server` | **0.23.0** (2025-12-07) / 0.24.0-rc.1 | active (push on 2026-09-11) | Community fork. Used by Biome/Oxc/Harper/ast-grep/Veryl |
| `async-lsp` | 0.2.4 (2026-04-24) | maintained | Good design (ordered notifications, `&mut self`) but a lot of plumbing |
| `lsp-types` | 0.97.0 (2024-06-04) | effectively **abandoned** | Upstream stopped on 2024-07-09 |
| `lsp-server` | 0.10.0 (2026-10-08) | active | rust-analyzer's own synchronous version |
| `logos` | 0.16.1 (2026-01-30) | stable | `#[derive(Logos)]` |
| `chumsky` | 0.14.2 (2026-11-17) | active (repo moved to codeberg) | combinator |
| `ariadne` | 0.6.0 (2025-10-28) | stable | char-span |
| `codespan-reporting` | 0.13.1 (2025-10-22) | stable | byte-index |
| `insta` | 1.49.0 (2026-10-03) | active | `.snap` |
| `expect-test` | 1.5.1 (2026-11-10) | active | inline updates |
| `serde_json` | 1.0.154 (2026-10-11) | active | |
| `bincode` | 3.0.0 (2025-12-16) | active | Breaking redesign in 3.0 |
| `postcard` | 1.1.3 (2025-07-24) | active | no_std serde |
| `wasm-bindgen` | 0.2.130 (2026-10-30) | active | |
| `wasm-pack` | 0.15.1 (2026-10-30) | active | host tool |
| `wasm-opt` | 0.116.1 (2024-03-31) | **stale** | Better to use the Binaryen CLI directly |
| `notify` | 8.2.2 (2026-11-15) | active | |
| `watchexec` | 8.4.4 (2026-10-06) | active | |
| `anyhow` | 1.0.104 | active | |
| `thiserror` | 2.0.21 | active | |
| `clap` | 4.6.9 (2026-11-20) | active | |

---

## 2. Design Conclusions

### A. salsa can be used outside rust-analyzer. But it is "experimental"

- `salsa` 0.28.x on crates.io is **salsa-2022 (new design)**.
  The old `#[salsa::query_group]` disappeared in the 0.16+ rewrite.
- Current macro names (confirmed in examples/calc):
  `#[salsa::input]` / `#[salsa::tracked]` / `#[salsa::interned]` /
  `#[salsa::accumulator]` / `#[salsa::db]`, derive `salsa::SalsaValue`.
- Field attributes are `#[returns(deref)]` / `#[returns(copy)]` / `#[tracked]`.
  The old `#[return_ref]` / `#[id]` are **abolished**.
- Minimal example:

```rust
#[salsa::input(debug)]
pub struct SourceFile { #[returns(deref)] pub text: String }

#[salsa::tracked]
pub fn parse(db: &dyn salsa::Database, f: SourceFile) -> Ast { .. }

#[salsa::db]
#[derive(Default, Clone)]
struct Db { storage: salsa::Storage<Self> }
#[salsa::db] impl salsa::Database for Db {}

// let f = SourceFile::new(&db, src);
// parse(&db, f);
// f.set_text(&mut db).to(new);
// parse::accumulated::<Diagnostic>(&db, f)
```

- Tracked/interned structs carry `<'db>`.
- Diagnostics are collected with `accumulator` (`::accumulated::<T>()`).

### B. The LSP framework is **tower-lsp-server 0.23.0**

- The original `tower-lsp` has had zero releases since 2023-08-11 (last commit 2023-03-15).
  Download counts are still high, but it is **not maintained**.
- `tower-lsp-server` is an active fork. 0.23.0 (2025-12-07), 0.24.0-rc.1 (2026-09-11).
- **Pin to 0.23.0**. 0.24.0-rc.1 makes the breaking change of switching the type crate
  from `ls-types` to `gen-lsp-types`.
- `async-lsp` 0.2.4 has a superior design, but its ecosystem is small and there is a lot of plumbing.
- **Use LSP types through a thin adapter module** (because imports will break in the next stable).

### C. MSRV

- salsa 0.28.5 is `rust-version = "1.88"`, edition **2024**.
  The repository CI uses 1.95 as the floor.
- rowan 0.17.0 is edition 2021, with no `rust_version` specified.
- **Local Rust 1.100 satisfies both**. The practical floor is **1.95** (salsa-driven).

### D. wasm32-unknown-unknown Is Realistic. But There Is One Trap

- rowan / logos / chumsky / serde_json / codespan-reporting / anyhow / thiserror all
  build on wasm32-unknown-unknown (pure computation, no fs, no threads).
- **salsa is the trap**: its default features are
  `salsa_unstable, rayon, macros, inventory, accumulator`.
  `inventory` registers ingredients in a linker constructor section, but
  wasm32-unknown-unknown does not support this. `rayon` also demands threads.
  -> Set `default-features = false, features = ["macros", "accumulator"]` and
  use the **manual registration path** (salsa's CI has a "Manual Registration" job).
- Things that must not go into the wasm artifact:
  `notify`/`watchexec` (OS watchers), `tower-lsp-server`/`lsp-server`/`async-lsp`
  (tokio's `rt-multi-thread`/`io-std`/stdio), `wasm-pack`/`wasm-opt` (host tools).
- Size estimate: with `-Oz` + `wasm-opt -Oz`,
  minimal `wasm-bindgen` + `serde_json` ~= 100-150 KB.
  rowan CST + parser + name resolution + a small type checker gives **~= 300-600 KB .wasm
  (120-250 KB gzipped)**.
- **The LSP server stays a separate native binary**, sharing the core crates.

---

## 3. Pinned Dependencies (Cargo.toml)

```toml
rowan = "0.17.0"            # do not take 0.18.0-alpha.2
salsa = { version = "0.28.5", default-features = false, features = ["macros", "accumulator"] }
tower-lsp-server = "0.23.0" # bundles ls-types 0.0.6. Avoid 0.24.0-rc.1
tokio = { version = "1", features = ["rt-multi-thread", "macros", "io-std", "io-util", "sync"] }
serde = { version = "1.0", features = ["derive"] }
serde_json = { version = "1.0.154", features = ["preserve_order"] }  # <- required
logos = "0.16.1"
chumsky = "0.14.2"
codespan-reporting = "0.13.1"   # ariadne 0.6.0 by preference
insta = "1.49.0"                # + expect-test 1.5.1
postcard = { version = "1.1.3", features = ["use-std"] }  # more stable than bincode 3.0
notify = "8.2.2"                # native only
anyhow = "1.0.104"
thiserror = "2.0.21"
clap = { version = "4.6.9", features = ["derive"] }
wasm-bindgen = "0.2.130"        # wasm builds only
```

Host tools (commands, not dependencies): wasm-pack 0.15.1, and wasm-opt via the Binaryen CLI directly.

### `preserve_order` in `serde_json` Is Required

`/object_info`'s input declaration order determines the order of `widgets_values`.
Switching to `BTreeMap` breaks UI-format output (03 §3.2).

---

## 4. The 2 Riskiest Dependencies

1. **salsa 0.28.5**
   - pre-1.0, with a rewrite history, self-described as "experimental".
   - Macro/attribute churn is intense
     (`#[return_ref]` -> `#[returns(deref)]`, `SalsaValue` derive, `<'db>`).
   - MSRV moves fast (1.85 -> 1.88 -> 1.95).
   - Countermeasure: **isolate it behind 1 crate (`comfyc-db`)** and keep bumps to small diffs.
     In the worst case, structure it so it can be replaced with hand-written memoization.
2. **tower-lsp-server 0.23.0**
   - 0.x. It plans to swap the type crate in 0.24.0-rc.1 -> imports will break in the next stable.
   - Countermeasure: **confine LSP types to a thin adapter module**.

(Runner-up: the `wasm-opt` crate has been untouched since 2024-03-31. Call the Binaryen CLI directly.)

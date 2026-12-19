# Contributing

## Build & test

```sh
cargo build --workspace
cargo test --workspace
cargo fmt --check --all
```

> **⚠️ Formatting requirement**: All code must be formatted with `cargo fmt --all` before committing. The CI will automatically reject PRs that fail the format check.

Requirements: a current stable Rust toolchain (see `rust-toolchain` in CI
workflows; no `rust-toolchain.toml` is pinned yet) and, optionally, a
ComfyUI server for `run` / `nodes sync` (tests use fixtures/mocks and do
not need one).

## Working style

- Keep changes in small, focused commits (schema / type checking / tests /
  documentation, etc.), following the existing code and docs structure.
- This repository is bilingual: `docs/en/` is primary and `docs/ja/` mirrors
  it. When you change one language's docs, mirror the change in the other
  (same relative paths, same structure).
- User-facing behavior changes belong in `CHANGELOG.md` under `[Unreleased]`;
  language/diagnostic changes also belong in the normative spec under
  `docs/en/reference/` (+ ja mirror).
- New diagnostic codes must be registered in the spec's §9 table.

## Pre-release

See `docs/en/human/licensing.md` §5 (version bump + `Cargo.lock`,
tag `vX.Y.Z`, prerelease tags are marked as GitHub prereleases).

# Licensing & Distribution

This document summarizes what is required license-wise to distribute ComfyChanpuru as binaries, and the mechanism that automatically collects dependency licenses, bundles them with the distribution, and proves that the artifacts were built by GitHub Actions.

> **Disclaimer**: This document is not legal advice. Consult a professional if you need a final check before distribution.

## 1. This project's license: MIT

- The [LICENSE](../../../LICENSE) at the repository root is normative (MIT License, Copyright (c) 2026 koyumeishi).
- All workspace crates inherit `[workspace.package] license = "MIT"` (each `Cargo.toml` has `license.workspace = true`).
- The `examples/`, `recipes/`, and the HTML/CSS/JS embedded in `comfyc-web` are all original code written for this project and are also MIT.

### Can it be MIT? (Dependency verification results)

From the resolution graph in `cargo metadata`, only the dependencies actually linked into the binaries were extracted per target platform, and their license expressions were classified (from the output of `comfyc-licenses`; breakdown for 143 components targeting Windows).

| License expression | Count | Handling |
|---|---:|---|
| `MIT OR Apache-2.0` / `Apache-2.0 OR MIT` | 90 | Use under MIT. Bundle the full texts of both. |
| `MIT` | 20 | Bundle the full text. |
| `Unicode-3.0` | 18 | Bundle the full text (satisfies the attribution condition). |
| `Unlicense OR MIT` | 3 | Use under MIT. Bundle the full texts of both. |
| `Apache-2.0 OR ISC OR MIT` / `ISC` | 4 | Bundle the full texts. |
| `Apache-2.0 AND ISC` (ring) | 1 | Bundle multiple files (LICENSE / LICENSE-BoringSSL / LICENSE-other-bits). |
| `Apache-2.0` only (codespan-reporting, sync_wrapper) | 2 | Bundle the full Apache-2.0 text (and the NOTICE file, if present). |
| `(MIT OR Apache-2.0) AND Unicode-3.0` (unicode-ident) | 1 | Bundle all three full texts (MIT / Apache-2.0 / Unicode-3.0). |
| `BSD-2-Clause OR Apache-2.0 OR MIT` (zerocopy) | 1 | Bundle the full texts. |
| `Zlib` (foldhash) | 1 | Bundle the full text. |
| `MIT-0` (borrow-or-share) | 1 | Bundle the full text. |
| `Apache-2.0/MIT` (version_check) | 1 | The old crates.io notation (meaning OR). Bundle both full texts, and normalize to `MIT OR Apache-2.0` in the SBOM. |

Conclusion:

- **No copyleft (GPL / LGPL / MPL, etc.) dependencies are included in the distribution target.**
  `r-efi` has an OR expression `MIT OR Apache-2.0 OR LGPL-2.1-or-later`, but it is not reachable on the distribution targets (Windows / Linux / macOS), and in any case the MIT alternative can be chosen.
- Therefore, **licensing the original code as MIT raises no problem, and binary distribution is possible.**
  However, a distributed binary is a composite of "MIT-licensed original code + the third-party components above,"
  and the distribution must bundle the full third-party license texts (next section).
  Describing it as "the entire binary is MIT" would be inaccurate.

### Data files in the repository

- `docs/fixtures/` (ComfyUI's `object_info.json` and official blueprint workflow JSON) is
  reference data for research and testing, and is **not included in the release archives**.
  (The container images are the exception: both Dockerfiles bundle
  `docs/fixtures/object_info.json` so the web UI works out of the box.)
  Users are expected to fetch the schema from their own ComfyUI server with `nodes sync`.
- `webapp/sample-schema.json` is `/object_info` output captured from ComfyUI
  v0.47.0 (built-in nodes only, no third-party custom nodes; commit
  `cd68b4ffd666a7da1c5ac98db6a4ec173ff473a7`). It contains ComfyUI node
  metadata, so it is distributed under ComfyUI's GPL-3.0 terms
  (`webapp/LICENSE-ComfyUI.txt`), not the project's MIT license; see
  `webapp/THIRD_PARTY_NOTICES.md`. It is bundled with the GitHub Pages static
  editor, not with the CLI/LSP release archives.
- Generated artifacts such as `examples/*.prompt.json` are output of the project's own code and have the same status as the
  `.chanpuru` sources included in the distribution's `examples/`.

## 2. Automatic collection of dependency licenses (`crates/comfyc-licenses`)

Rather than tracking versions and licenses by hand, they are generated automatically on every build.

```powershell
# Default: output to dist/licenses/ for the host this binary was built on
cargo run -p comfyc-licenses

# Specify the target explicitly (used by GitHub Actions)
cargo run -p comfyc-licenses -- --target x86_64-unknown-linux-gnu --out-dir dist/licenses --strict
```

Behavior:

1. Run `cargo metadata --format-version 1 --locked` and obtain the resolution graph
   (a saved JSON file can also be read with `--metadata <file>`).
2. From the workspace binary crates, follow the reachable external packages,
   deciding reachability with the target triple's `cfg(...)` predicates.
   `dev` dependencies are always excluded (they are not in the binary), and `build` dependencies are excluded by default
   (they can be included with `--include-build-deps`).
   Unknown `cfg` keys fall on the "include" side to avoid missed notifications.
3. Read the full texts from the `LICENSE*` / `COPYING*` / `NOTICE*` files in each package's published archive
   (and from files named by `license_file`).

Output files (under `--out-dir`):

| File | Contents |
|---|---|
| `THIRD_PARTY_LICENSES.txt` | Human-readable notices. Bundles the full license texts of all components. |
| `licenses.json` | Machine-readable manifest (name, version, license expression, repository, purl, whether the full text is present). |
| `sbom.cyclonedx.json` | CycloneDX 1.5 SBOM (with `pkg:cargo/...` purls). |

With `--strict`, the command fails with exit code `2` if even one component is missing a license expression or a full text. It is always enabled in the CI license job and the release workflow.

## 3. Release bundle contents

The GitHub Actions release workflow (`.github/workflows/release.yml`) is triggered by a `v*` tag (e.g. `v0.1.0`),
builds for three platforms, and bundles the following into a single archive.

```
comfy-chanpuru-<tag>-<target>/
├── comfyc[.exe]              # CLI
├── comfyc-lsp[.exe]          # LSP server
├── comfyc-web[.exe]          # Web UI (with examples etc. embedded)
├── LICENSE                   # This project's MIT license
├── THIRD_PARTY_LICENSES.txt  # Bundled full texts of dependency licenses
├── licenses.json             # Machine-readable manifest
├── sbom.cyclonedx.json       # SBOM
├── README.md                 # Archive-specific first-run guide (packaging/README-bundle.md)
├── examples/*.chanpuru       # Samples to try first (top level)
├── examples/multi_file/      # Multi-file project samples
├── examples/shared_lib/      # Shared library sample
└── recipes/                  # Bundled recipe tree (the web UI's default ./recipes search root)
```

Formats: `.zip` for Windows, `.tar.gz` for Linux / macOS.
Checksums are collected in the `SHA256SUMS.txt` release asset.

## 4. Proving "built by GitHub Actions"

For each archive, GitHub **Artifact Attestations** (build provenance) issue a proof that
"this file was generated by GitHub Actions from this commit of this repository."
No signing-key management is needed, and the attestation is stored on GitHub.

To verify (requires the [GitHub CLI](https://cli.github.com)):

```powershell
# Verify integrity with the checksum
Get-FileHash .\comfy-chanpuru-v0.1.0-x86_64-pc-windows-msvc.zip -Algorithm SHA256
# Must match the corresponding line in SHA256SUMS.txt

# Verify provenance
gh attestation verify .\comfy-chanpuru-v0.1.0-x86_64-pc-windows-msvc.zip --repo koyumeishi/ComfyChanpuru
```

If `--repo` is omitted, verification uses the current repository for `./<file>`.

## 5. Release procedure

1. Bump `[workspace.package] version` in `Cargo.toml` to match the tag (without the
   `v` prefix; e.g. `0.1.0-beta.1` for tag `v0.1.0-beta.1` — the binaries' `--version`
   output comes from the crate version), then regenerate `Cargo.lock`
   (e.g. `cargo check --workspace` without `--locked`) and commit both files together:
   every build uses `--locked`, so a `Cargo.toml`-only bump fails immediately.
   The release workflow now verifies tag == workspace version up front and fails fast
   on a mismatch. (`comfyc_version` in recipe/workflow artifacts is the independent
   artifact *format* version in `comfyc-emit` and does not track the release version.)
2. Tag `vX.Y.Z` and push (or run the Actions `Release` workflow manually and enter the tag name).
   Tags containing `-` (e.g. `v0.1.0-beta.1`) are published as GitHub prereleases.
   The release workflow runs the full test suite (release gate job) before building,
   and the container workflow smoke-tests the Distroless image before pushing it.
3. The workflow builds for three platforms, collects licenses (strict mode),
   packages, computes checksums, issues provenance, and creates the GitHub Release.

To simulate only the packaging locally:

```powershell
cargo build --release -p comfyc-cli -p comfyc-lsp -p comfyc-web
cargo run -p comfyc-licenses -- --strict --out-dir dist/licenses
# Stage and archive with scripts/package-bundle.sh (e.g. in Git Bash)
```

In everyday CI (`.github/workflows/ci.yml`), in addition to `cargo test --workspace`, the license settings on all crates and the dependency-license collection (strict mode) for all three targets are verified.

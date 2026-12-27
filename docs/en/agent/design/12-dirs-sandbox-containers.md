# 12. Fixed directories, access policy, MXC, containers, and the WASM editor

User-facing summary: `docs/en/human/deployment.md`. This note records the
implementation decisions.

## 1. One resolver (`comfyc-dirs`)

All fixed locations are resolved by the `comfyc-dirs` crate, shared by
`comfyc` (CLI), `comfyc-web`, and `comfyc-lsp`:

- User directory defaults to the OS-standard per-user location
  (Windows `%APPDATA%\ComfyChanpuru`, macOS `~/Library/Application
  Support/ComfyChanpuru`, Linux `$XDG_CONFIG_HOME`/`~/.config`).
- Subdirectories: `data`, `projects`, `lib`, `recipes`, `inputs`,
  `outputs`, plus `config.json` / `object_info.json` at the root.
- Per-directory priority: CLI flag > environment variable > `config.json`
  key > default. Env names are `COMFYC_USER_DIR`, `COMFYC_WEB_DATA_DIR`,
  `COMFYC_PROJECT_DIR`, `COMFYC_LIB_DIR`, `COMFYC_RECIPES_DIR`,
  `COMFYC_INPUTS_DIR`, `COMFYC_OUTPUTS_DIR` — the Docker-friendly path
  when no config file is editable. Each resolution records its source
  (`arg`/`env`/`config`/`default`/`legacy`) for `/api/dirs` and `comfyc dirs`.
- Backward compatibility: a legacy `./.comfyc-web/generate-store.json`
  still wins over the default data directory; `config.json:projectDir`
  keeps its "must exist" rule in `comfyc-web`; `POST /api/project`,
  `--lib-path`, `--recipe-dir`, and `$COMFYC_LIB_PATH` semantics are
  unchanged. The fixed `lib/` directory is appended to module search
  paths (explicit paths keep priority).

Runtime changes go through `POST /api/dirs` (persisted to `config.json`,
applied immediately, except `dataDir` which needs the store reopened).
`GET /api/open-directory?kind=…` only accepts the fixed kinds — the
browser can never ask the server to open an arbitrary path.

Input assets: `inputs/` is the local staging area for frequently used
media. `GET /api/generate/input-assets` lists media files under it
(containment-checked, symlink escapes excluded) and
`POST /api/generate/upload-asset` relays one to ComfyUI with the usual
temp/persist placement. Outputs: `POST /api/outputs/save` fetches a run
result from ComfyUI and stores it under `outputs/` with a sanitized
basename; `comfyc run` defaults its download directory to the same place.

## 2. Access policy (layer 1)

`AccessPolicy` (in `comfyc-dirs`) is the single allowlist model: read
roots, write roots, allowed ComfyUI server origins (loopback always
allowed). Paths are normalized before comparison (absolute-ized,
`.`/`..` resolved, existing prefixes canonicalized so symlinks and
Windows case differences cannot escape). `comfyc-web --restrict-fs`
enforces it at the egress/ingress points: project/lib setting, compile
project context (request-supplied paths outside the policy are clamped),
run/submit/view, upload/use-as-input, input-file listing, combo options,
and nodes sync. The external REST API already had its own allowlist;
the policy includes its configured servers.

Audit fixes landed with this layer: the ext-API temp cleanup now
verifies the normalized path is inside `<comfyTemp>/comfyc-ext/` before
`remove_dir_all` (server-supplied subfolders may contain `..`), and the
compile fingerprint walk tracks visited directories so symlink cycles
terminate.

## 3. MXC (layer 2, Windows, experimental)

MXC = Microsoft Execution Containers (`mxc-sdk` 1.2). Integration is an
optional `mxc` feature (Windows target dependency, off by default)
exposing `mxc::wrap_self_with_mxc(policy, argv)`:

- Supervisor pattern: the process re-executes itself under MXC with
  stdio inherited, then exits with the child's code. A
  `COMFYC_MXC_ACTIVE=1` marker prevents re-entry loops.
- Policy mapping: readwrite = write roots + temp dir; readonly = read
  roots + the executable and its directory; network egress default-deny
  with loopback and configured server IP literals; ingress deny except
  host loopback (the local browser). Hostname servers cannot be expressed
  in MXC's CIDR model and are skipped with the proxy route left to MXC's
  own configuration.
- `platform_support()` + `probe()` run before spawning; any failure is
  an error (fail-closed). `--mxc-fallback` is the explicit escape hatch.
  Both binaries share the helper; the CLI additionally scans argv for
  `--server`/`--schema`/`--lib-path`/`--out*` to widen the policy.
- `AccessPolicy::to_mxc_policy_json()` emits the same policy as a
  schema-1.0.0 document for `wxc-exec` / auditing without the SDK.
- MXC's required telemetry on supported builds is documented in the
  deployment guide.

## 4. Containers

- `Dockerfile`: multi-stage source build → `debian:bookworm-slim` runtime
  (curl health check, non-root `appuser`, `/data/comfyc` volume).
- `Dockerfile.distroless`: prebuilt musl binaries from CI
  (`dist/docker/`) on `gcr.io/distroless/static-debian12:nonroot`;
  `/data/comfyc` is pre-created owned by uid 65534 so named volumes
  inherit write access.
- `compose.yaml`: GHCR image, loopback-published port, token via env,
  `host.docker.internal` for a host-side ComfyUI, data volume, read-only
  `./recipes` overlay. ComfyUI itself is deliberately not containerized
  (GPU/models stay on the host).
- `.github/workflows/container.yml`: reusable, release-triggered workflow
  (called by `release.yml` after the test gate) — musl build → Distroless
  push to GHCR with attestations; `latest` follows stable releases only.
  A manual run (`workflow_dispatch`) with no `tag` input builds the selected
  branch/commit and pushes it as `pre` (push is on by default there).
  The source Dockerfile is built and smoke-tested on every run of this
  workflow (healthz + pages). Main pushes and PRs never build images.
- Both images bind `0.0.0.0`, so the existing non-loopback token
  requirement (fail-closed) applies unchanged; directory locations are
  set with `COMFYC_*_DIR` env vars (see §1).

## 5. WASM editor (`comfyc-wasm` + `webapp/`)

The pure compiler crates (syntax/schema/typeck/graph/emit) have no
I/O, which makes a browser build straightforward. `comfyc-wasm` is a
dependency-free `extern "C"` module (alloc/free/compile over byte
buffers) — no wasm-bindgen, no JS imports — so CI is a plain
`cargo build --target wasm32-unknown-unknown`. It runs the same
single-file pipeline as `comfyc-web` (parse → typeck → lower → emit
workflow+prompt with source embedded) and returns structured
diagnostics. `webapp/` is a static page (source editor, schema loader,
downloadable outputs); `.github/workflows/pages.yml` builds and deploys
it to GitHub Pages. Multi-file projects and execution are out of scope
for the page by design.

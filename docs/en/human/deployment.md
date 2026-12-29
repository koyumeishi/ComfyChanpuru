# Deployment: fixed directories, containers, and access restrictions

Where ComfyChanpuru keeps its projects, libraries, recipes, input assets,
and outputs; how to run it in Docker; and how to restrict it to only the
places you configured. The Japanese edition is
[deployment.md](../../ja/human/deployment.md).

## 1. Fixed directories (OS-standard locations)

All of the toolchain's own files live under one **user directory**, chosen
at the OS-standard per-user location by default:

| OS | Default user directory |
|---|---|
| Windows | `%APPDATA%\ComfyChanpuru` |
| macOS | `~/Library/Application Support/ComfyChanpuru` |
| Linux | `$XDG_CONFIG_HOME/ComfyChanpuru`, else `~/.config/ComfyChanpuru` |

**On Linux**, following the XDG Base Directory Specification, only
configuration lives in that directory; everything else defaults to the
XDG data home (`$XDG_DATA_HOME/ComfyChanpuru`, else
`~/.local/share/ComfyChanpuru`). So `.config` ends up holding just
`config.json` and `object_info.json`. If `--user-dir` / `$COMFYC_USER_DIR`
is given explicitly, the old single-tree layout under it is kept, and a
legacy `<userDir>/data/generate-store.json` still takes priority as the
default data directory so history is not lost in migration.

The user (config) directory:

```text
config.json        Settings (directory overrides live here too)
object_info.json   Node schema imported via Sync nodes / upload
```

The data directories (under the user directory, or the XDG data home on
Linux by default):

```text
data/              Generate store (recipe library + history)
projects/          Default project directory (.chanpuru sources)
lib/               User library modules (.chanpuru) — searched by default
recipes/           Your recipe tree (widget plugins included)
inputs/            Input assets: images/audio/video you reuse often
outputs/           Run results saved from the Editor / Generate pages
```

These directories are created automatically at startup. Nothing else is
written to disk by `comfyc-web` (uploads are relayed through ComfyUI;
generated media stays on the ComfyUI server until you save it locally).

### Overriding locations

Every directory can be moved. Resolution order, highest first:

1. **CLI flag** — `--user-dir`, `--data-dir`, `--project-dir`, `--lib-dir`,
   `--inputs-dir`, `--outputs-dir` (`comfyc-web`); `--lib-path` remains
   available as an additional search path everywhere.
2. **Environment variable** — `COMFYC_USER_DIR`, `COMFYC_WEB_DATA_DIR`,
   `COMFYC_PROJECT_DIR`, `COMFYC_LIB_DIR`, `COMFYC_RECIPES_DIR`,
   `COMFYC_INPUTS_DIR`, `COMFYC_OUTPUTS_DIR`. This is the recommended way
   in Docker, where there may be no editable config file.
3. **`config.json`** in the user directory — keys `projectDir`, `dataDir`,
   `libDir`, `recipesDir`, `inputsDir`, `outputsDir`.
4. **Default** — `<userDir>/<name>` as above (the data directories default
   to the XDG data home on Linux when `userDir` itself is the OS default).

Notes:

- The Settings dialogs (Editor and Generate) show every resolved path with
  its source, let you change Library / Recipes / Inputs / Outputs, and
  persist changes to `config.json` (`GET`/`POST /api/dirs`). `dataDir`
  cannot change at runtime because the generate store is already open —
  set it at startup instead.
- `comfyc dirs` prints the resolved locations from the CLI;
  `comfyc dirs --open <kind>` opens one in your file manager.
- Recipe *search roots* (`--recipe-dir` / `$COMFYC_RECIPE_DIR`) are
  separate from the fixed `recipes/` directory: when neither is given,
  both the fixed `recipes/` and the bundled `./recipes` are searched.

### Input assets and outputs

- Put frequently used images/audio/video in `inputs/`. On the Generate
  page, file parameters get an asset picker fed from that directory
  (`GET /api/generate/input-assets`); choosing one uploads it to ComfyUI
  (`POST /api/generate/upload-asset`) respecting the usual temp/persist
  placement. Files outside `inputs/` are never served.
- Run results stay on the ComfyUI server. **Save to outputs** (Editor
  results, Generate history cards) copies a result into `outputs/` on the
  `comfyc-web` host (`POST /api/outputs/save`).
- `comfyc run` (CLI) downloads outputs into the fixed `outputs/`
  directory by default (`--out-dir` still overrides).

### Open directory buttons

Settings rows have **Open** buttons (`GET /api/open-directory?kind=…`).
Only the fixed kinds are accepted (`user`, `data`, `projects`, `lib`,
`recipes`, `inputs`, `outputs`, `project`) — the server will not open an
arbitrary path from the browser. Inside a container there is no GUI, so
the button simply reports the path.

## 2. Restricting access to configured places only

Design goal: the app should only touch files and network addresses you
configured beforehand. Two layers, used independently or together:

### Layer 1 — in-process access policy (`--restrict-fs`)

`comfyc-web --restrict-fs` (or `COMFYC_RESTRICT_FS=1`) enforces an
allowlist inside the app:

- **Reads** are limited to the fixed directories above plus the configured
  project directory, `--lib-path` entries, recipe search roots, and
  `$COMFYC_LIB_PATH`. Requests trying to point the project/library at
  other locations are rejected (403) or clamped to the configured values.
- **Writes** are limited to the fixed directories.
- **Network**: ComfyUI servers must be loopback or explicitly configured
  (`--comfy-server`, `--allow-server`, `COMFYC_ALLOW_SERVER`, and the
  external API's fixed server). Run/submit/view/upload/sync requests to
  other addresses are rejected with 403.

This is cooperative enforcement — it constrains the app's own code paths,
which is the right boundary for a local tool driven by your browser, but
it is not an OS sandbox.

### Layer 2 — MXC on Windows (experimental, optional)

[Microsoft Execution Containers (MXC)](https://github.com/microsoft/mxc)
is a policy-driven OS sandbox: a workload may only touch the directories
and network addresses its policy grants, everything else is denied by the
operating system. ComfyChanpuru can re-launch itself inside MXC:

```powershell
cargo build --release -p comfyc-web --features mxc
.\target\release\comfyc-web.exe --mxc            # fail-closed if MXC is unavailable
.\target\release\comfyc-web.exe --mxc --mxc-fallback   # warn and continue unrestricted (not recommended)
```

- Requires a build with the `mxc` feature (`mxc-sdk` crate) and a host
  with MXC support (specific Windows 11 builds; check
  <https://github.com/microsoft/mxc>). Some hosts also need a one-time
  admin-run host preparation (`wxc-host-prep.exe`) — the app never runs
  that for you.
- The generated policy grants read access to the fixed directories,
  project/lib/recipe roots and the executable, write access to the user /
  data / inputs / outputs directories (plus the temp dir), and network
  egress to loopback plus any configured ComfyUI server given as an IP
  literal (MXC rules are CIDR-based; hostnames need a proxy setup, see the
  MXC docs). Ingress from loopback (your browser) is allowed.
- **Fail-closed**: if the host cannot enforce the policy, startup aborts
  instead of silently running unrestricted. `--mxc-fallback` is the
  explicit opt-out.
- Note: on supported builds MXC sends a small set of required diagnostic
  events to Microsoft regardless of consent settings (see the MXC
  telemetry documentation). Keep this in mind for privacy-sensitive use.
- The same policy can be exported without the SDK for auditing or for the
  external `wxc-exec` runner: `AccessPolicy::to_mxc_policy_json()`
  (schema `1.0.0`) in the `comfyc-dirs` crate.

The CLI accepts the same flags (global `--mxc` / `--mxc-fallback`, or
`COMFYC_MXC=1`): `comfyc --mxc compile …`, `comfyc --mxc run …`, etc. On
non-Windows builds `--mxc` is unavailable.

## 3. Docker

Two images, for two use cases:

| Dockerfile | Contents | Use |
|---|---|---|
| `Dockerfile` | Multi-stage build from source (`rust` → slim runtime with curl for health checks) | Local development / building from a checkout |
| `Dockerfile.distroless` | Prebuilt static musl binaries on `gcr.io/distroless/static-debian12:nonroot` | Distribution via GHCR (built by GitHub Actions) |

Both run `comfyc-web --host 0.0.0.0 --port 8765` as a non-root user with
`COMFYC_USER_DIR=/data/comfyc`. Because the in-container bind is
non-loopback, startup **requires** `COMFYC_API_TOKEN` (fail-closed).

> **Token scope (important):** `COMFYC_API_TOKEN` authenticates only the
> external REST API (`/api/ext/v1/*`). The editor/generate API (`/api/*`
> used by the web UI) has no token authentication; it relies on the
> loopback bind plus Host/Origin checks against browser-based attacks.
> Keep the published port loopback-only (the compose default), or put an
> authenticated reverse proxy in front before exposing the port to any
> network you do not fully trust. `--restrict-fs` limits filesystem and
> ComfyUI-server targets but is not a substitute for authentication.
> Recipe widget plugins run as same-origin JavaScript — treat recipe
> packs from untrusted sources as code.

### Quick start (compose)

```sh
export COMFYC_API_TOKEN=$(openssl rand -hex 16)   # or put it in .env
docker compose up -d
```

`compose.yaml` pins the beta image tag (`0.1.0-beta.2`, published when the
`v0.1.0-beta.2` tag is pushed; `latest` tracks the
newest stable release, not betas), mounts a named volume at `/data/comfyc`,
publishes `127.0.0.1:8765` (loopback on the host). ComfyUI itself is not
containerized here because it needs your GPU and models, so two addresses
are configured: `COMFYUI_INTERNAL_URL` is where the container calls the
ComfyUI API (`host.docker.internal:8188`, reached via `extra_hosts`), and
`COMFYUI_PUBLIC_URL` is the address the browser sees (`localhost:8188`,
used by the settings UI and "Open ComfyUI"). The browser cannot reach
`host.docker.internal`, so keeping the two separate lets both work.
`COMFYC_COMFY_SERVER` is still accepted as a legacy alias for the internal
URL. Override any directory with `COMFYC_*_DIR` env vars.
The recipes bundled in the image are used as-is; to use your own tree,
mount it read-only over `/app/recipes` (see the commented lines in
`compose.yaml`; the path must exist before `docker compose up`).

Publishing on all interfaces: change the port mapping to `"8765:8765"`.
Note the token-scope warning above: this exposes the unauthenticated
editor API to your network — use an authenticated reverse proxy.
When publishing beyond loopback, pass `--allowed-host <your-hostname>`
if you access the UI by a non-loopback hostname (Host check).

### Building from source

```sh
docker build -f Dockerfile -t comfy-chanpuru-web:dev .
docker run --rm -p 127.0.0.1:8765:8765 \
  -e COMFYC_API_TOKEN=change-me \
  -e COMFYUI_INTERNAL_URL=http://host.docker.internal:8188 \
  -e COMFYUI_PUBLIC_URL=http://localhost:8188 \
  --add-host host.docker.internal:host-gateway \
  -v comfy-data:/data/comfyc comfy-chanpuru-web:dev
```

### GHCR distribution image

`.github/workflows/release.yml` calls `.github/workflows/container.yml`
only after the tag/version check and the full test suite pass, so images
are built for releases (and explicit manual runs), not on every main push
or PR. The container workflow builds static musl binaries, stages them
into `dist/docker/`, builds `Dockerfile.distroless`, smoke-tests the loaded
image (health check + page fetch) and only then pushes
`ghcr.io/koyumeishi/comfy-chanpuru-web` with semver tags and build-provenance
attestations (`latest` tracks the newest stable release; beta releases get
only their exact semver tag). Manually running `container.yml`
(`workflow_dispatch`) with an empty `tag` builds the selected branch/commit
and pushes it with the `pre` tag (`push=false` for a local build and
smoke test only). The source `Dockerfile` is also built and
smoke-tested on every container workflow run. The distroless image bundles
`comfyc`, `comfyc-lsp`, the recipe tree, license texts/SBOM, and the fixture schema.

## 4. GitHub Pages: browser-only editor (WASM)

For a no-install taste of the language, `webapp/` is a minimal
single-file editor that compiles `.chanpuru` → `workflow.json` in the
browser with WebAssembly (`crates/comfyc-wasm`, dependency-free
`extern "C"` ABI — no wasm-bindgen). `.github/workflows/pages.yml`
builds it and deploys to GitHub Pages. It needs an `object_info.json`
schema loaded in the page (a sample schema with ComfyUI v0.47.0 built-in
node definitions, no third-party custom nodes, is bundled); execution on
a ComfyUI server is out of scope there — the desktop `comfyc-web` and
CLI cover that.

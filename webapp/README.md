# ComfyChanpuru Web (WASM) — static editor

A minimal, single-file `.chanpuru` → `workflow.json` converter that runs
entirely in the browser. The Rust compiler (`comfyc-wasm`) is compiled to
WebAssembly; there is no server and nothing leaves the page.

Hosted on GitHub Pages by `.github/workflows/pages.yml` (builds the wasm
module, stages this directory, deploys). For local preview:

```sh
cargo build --release --target wasm32-unknown-unknown -p comfyc-wasm
cp target/wasm32-unknown-unknown/release/comfyc_wasm.wasm webapp/
python3 -m http.server --directory webapp 8000   # then open http://localhost:8000
```

Type checking needs a ComfyUI node schema (`object_info.json`): fetch it
from your ComfyUI server (`http://127.0.0.1:8188/object_info`) or with
`comfyc nodes sync`, then load it in the page. A bundled sample schema
(`sample-schema.json`) contains the built-in node definitions from ComfyUI
v0.47.0 (no third-party custom nodes). See `THIRD_PARTY_NOTICES.md` for its
source and license.

Scope: single-file projects only (no multi-file module resolution, no
ComfyUI execution). For the full editor/generator use `comfyc-web`.

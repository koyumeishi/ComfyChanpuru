# ComfyChanpuru (beta)

This archive contains prebuilt binaries — no Rust toolchain or `cargo build`
is needed. It includes `comfyc` (CLI), `comfyc-lsp` (language server),
`comfyc-web` (Web UI editor + generation form), sample `.chanpuru` files
under `examples/`, bundled recipes under `recipes/`, the MIT `LICENSE`,
and full third-party license texts (`THIRD_PARTY_LICENSES.txt`,
`licenses.json`, `sbom.cyclonedx.json`).

> The binaries are not code-signed yet. On Windows, SmartScreen may show a
> warning ("More info" → "Run anyway"). On macOS, run
> `xattr -dr com.apple.quarantine <this dir>` once after extracting.

## First run

1. Start your ComfyUI server (default `http://127.0.0.1:8188`).
2. Fetch the node schema from it (the archive deliberately does not bundle
   a snapshot, which would go stale):

   ```sh
   ./comfyc nodes sync --server http://127.0.0.1:8188
   ```

   (On Windows use `comfyc.exe`.) Alternatively, use **Sync nodes** in the
   web editor below — no CLI step is required then.

3. Launch the Web UI editor (recommended):

   ```sh
   ./comfyc-web
   # -> open http://127.0.0.1:8765/
   ```

   Load a sample from the toolbar's **Samples**, or a file from
   `examples/`, then press **▶ Run**.

## CLI quick reference

```sh
./comfyc check examples/classical_upscale.chanpuru
./comfyc compile examples/classical_upscale.chanpuru --workflow --recipe
./comfyc run examples/classical_upscale.chanpuru --server http://127.0.0.1:8188
./comfyc fmt examples/classical_upscale.chanpuru
```

`./comfyc-lsp` serves LSP over stdio for editor integration.

Settings and state live in the OS-standard user directory
(`%APPDATA%\ComfyChanpuru` on Windows, `~/Library/Application Support/ComfyChanpuru`
on macOS, `$XDG_CONFIG_HOME/ComfyChanpuru` — or `~/.config/ComfyChanpuru` when
unset — on Linux); override with
`--user-dir` / `$COMFYC_USER_DIR`. See the upstream repository documentation
for the full user guide, language specification, and deployment notes.

# Security Policy

## Reporting a vulnerability

Please report vulnerabilities privately via
[GitHub Security Advisories](https://github.com/koyumeishi/ComfyChanpuru/security/advisories/new)
("Report a vulnerability") instead of opening a public issue.
You should receive an acknowledgement within a few days.
Please include: affected version/commit, component (CLI / LSP / comfyc-web
editor API / external REST API / container image), reproduction steps,
and the impact you observed.

## Supported versions

Only the most recent beta release receives security fixes. There is no
stable release yet, and compatibility between beta releases is not
guaranteed (see `CHANGELOG.md`).

## Deployment guidance (summary)

- `comfyc-web` binds loopback by default. Its editor/generate API is
  **not token-authenticated** (`COMFYC_API_TOKEN` protects only
  `/api/ext/v1/*`); Host/Origin checks mitigate browser-based attacks
  but are not authentication. Do not expose the port to untrusted
  networks — use an authenticated reverse proxy for non-loopback setups.
- `--restrict-fs` restricts files and ComfyUI servers the app may touch;
  it is a cooperative application-level policy, not an OS sandbox
  (experimental MXC layer aside).
- Recipe widget plugins (`@ui(custom, ...)`) execute as same-origin
  JavaScript. Treat recipe packs from untrusted sources as code.
- The binaries are not code-signed; verify downloads with
  `SHA256SUMS.txt` and `gh attestation verify` (see
  `docs/en/human/licensing.md`).

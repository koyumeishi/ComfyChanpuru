# ComfyChanpuru Editor Mode — UI Design and Implementation Correspondence

ComfyChanpuru Editor is designed not as a frontend for operating ComfyUI, but as an IDE for
developing reusable Recipes from a DSL.

- **Editor is where you create. Generate is where you use.**
- The DSL Editor is the center of workflow definition. No Node Canvas / bidirectional editing is introduced.
- The Editor's main deliverable is the `.chanpuru` itself (issue #40 retired `recipe.json`).
  Generate builds its form from the descriptor and recompiles the source per run.
  `prompt.json` is for Run, and `workflow.json` is for pasting by hand into the ComfyUI Web app.
- ComfyUI is treated as a backend and is not placed on the everyday path.

The implementation is `crates/comfyc-web/src/editor.html` / `editor.css` / `editor.js`
(inlined into a single HTML file at startup).

## Layout

```text
┌──────────────────────────────────────────────────────────────────────┐
│ ComfyChanpuru  Project / workflow.chanpuru   [Build & Open in Generate] │
├────┬───────────────┬──────────────────────────────────────────────────┤
│ ◧  │ Explorer      │  workflow.chanpuru                              │
│ ◨  │ API Reference │  1  let model = ...                             │
│    │               │                                                  │
├────┴───────────────┴──────────────────────────────────────────────────┤
│ Problems  Console  Artifacts  Results                [⛶] [⌄] │
├──────────────────────────────────────────────────────────────────────┤
│ LSP Ready · ComfyUI Connected                     Ln 28, Col 12│
└──────────────────────────────────────────────────────────────────────┘
```

| Area | Role | Initial display |
|---|---|---|
| Header / Toolbar | Project information and primary operations | Always |
| Activity Bar + Left Sidebar | Explorer / API Reference | API Reference shown (switchable / collapsible) |
| Main Editor | DSL editing (largest area; multiple files edited simultaneously in tabs; tabs increase when a file is opened / a sample is loaded) | Always |
| Bottom Panel | Problems / Console / Artifacts / Results | Hidden (height draggable; Results maximizable) |
| Status Bar | DSL / LSP / Backend status, cursor position | Always |

## Meaning of operations

| Operation | Meaning |
|---|---|
| **Build & Open in Generate** (Primary) | Hand off the latest source (`{source, graph, server, projectDir}`) to Generate mode and open it; Generate builds the form from the descriptor and recompiles per run (this is the Editor's single workflow) |
| **Build** | Only generate `prompt.json` / `workflow.json` (no execution or navigation). No rebuild if unchanged since the last build |
| **Run** (Secondary) | Compile the DSL, POST `prompt.json` to the ComfyUI API, and check that the `.chanpuru` works |
| **Copy Workflow** | Copy `workflow.json` to the Clipboard |
| **Open in ComfyUI** | Copy `workflow.json`, then open the ComfyUI Web app (pasting is done by the user) |
| Format / Check | Editing aids (LSP diagnostics go to the Problems panel) |

Checking the exposed input form is done in Generate mode itself, so there is no
Recipe Preview (right Inspector) inside the Editor. Artifacts shows `prompt.json` and
`workflow.json` only; the recipe JSON tab is removed (issue #40).

The Results tab follows Generate's output pane composition (issue #46): progress /
status / queue at the top, a **Last output** card showing the selected run's
representative output scaled to fit (with metadata and per-output save), and the
session **Run history** below it — toggleable from a fixed-size icon button,
resizable by dragging the boundary (ratio persisted, double-click to reset),
text-filterable, and paginated. The panel can be maximized over the editor area
from the tab bar, mirroring Generate's output maximize, and the result lightbox
supports screen-edge page navigation and a zoom-percentage meta line.

## Backend placement

Backend URL / Sync Nodes / Schema File / Project Directory are consolidated in the Settings
dialog (gear icon). Only the connection status is shown in the Status Bar
(`LSP Ready · ComfyUI Connected` — LSP is a built-in feature of comfyc-web,
ComfyUI is the connection status of the backend server). Connection status is updated by a liveness check
every 5 seconds (`GET /api/backend` -> ComfyUI's `/system_stats`), and promptly switches to
"ComfyUI Unavailable" when the server stops. Communication errors to comfyc-web itself are also
shown in the Problems panel (not swallowed). "Open in ComfyUI" is performed
from the ComfyUI button in the header (copies the output and opens the Web app).

## Recipe description (doc comment)

Consecutive comment lines immediately before a `pub graph` become the
`meta.description` of the descriptor and are shown as the description on the Generate mode screen.
`///` is recommended as the doc comment (following the Rust convention).
For compatibility, comment lines starting with `//` are picked up in the same way.

```chanpuru
/// Generates an image from text.
pub graph txt2img(prompt: str = "...") -> Image { ... }
```

The generation flow is completed by "Build & Open in Generate". Exposed parameters
are the Generate mode form itself; values fixed inside the DSL (Internal Parameters) do not appear
in the form.

## Visual Design System

Dark-first. Deep Charcoal `#171A21` / Charcoal `#202631` /
Muted Slate `#303A49` / Accent Blue `#4C8DFF` / Success `#42C99A` /
Primary Text `#DCE3ED`. Corner radius is 4-6px, the UI font is Inter-family,
and code uses JetBrains Mono-family fonts (all falling back to system fonts).

## Implementation phase correspondence

- **Phase 1** (information design and layout): make the central Editor the protagonist, abolish the right Output ->
  Bottom Panel, move Backend settings to Settings.
- **Phase 2** (Recipe-centered development experience): unify the main path into "Build & Open in Generate"
  (based on feedback, no Recipe Preview in the right Inspector),
  switching between outputs (`prompt` / `workflow`) within Artifacts.
- **Phase 3** (IDE experience): LSP Hover/Completion/Diagnostics as before in
  the editor + Problems, sidebar / panel resizing and state persistence.

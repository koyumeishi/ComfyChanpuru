# ComfyChanpuru Documentation

English is the primary language of this repository. Every document under
`docs/en/` has a Japanese counterpart under `docs/ja/` with the same
structure; pick whichever you read more comfortably. The root
[README](../README.md) is English-first as well — see
[README.ja.md](../README.ja.md) for the Japanese edition.

## How the docs are organized

Documents are separated by **audience** first, then mirrored by language:

| Section | Audience | Contents |
|---|---|---|
| [`en/human/`](en/human/) | End users of the toolchain | User guide, FAQ, tutorial, licensing/distribution |
| [`en/agent/`](en/agent/) | LLM agents and contributors/developers | Workflow-conversion guide for agents, design docs, research memos, progress log |
| [`en/reference/`](en/reference/) | Shared (users writing `.chanpuru` and implementers) | The normative language specification (grammar + semantics) |
| [`assets/`](assets/) | Shared, language-neutral | Screenshots used by the user guide |
| [`fixtures/`](fixtures/) | Shared, language-neutral | Real `/object_info` schema and official blueprint workflows used as test/example inputs (`--schema docs/fixtures/object_info.json`) |

The Japanese tree mirrors this exactly under [`ja/`](ja/)
([`ja/human/`](ja/human/), [`ja/agent/`](ja/agent/), [`ja/reference/`](ja/reference/)).

## Documents

### For humans (end users)

| English | Japanese | What it is |
|---|---|---|
| [User guide](en/human/user-guide.md) | [ユーザーガイド](ja/human/user-guide.md) | Install → first graph → Web Editor / Generate, with screenshots |
| [Full feature reference](en/README.full.md) | [全機能リファレンス](ja/README.full.md) | Detailed CLI, Web UI, recipe, and Generate reference (former root README) |
| [FAQ](en/human/faq.md) | [FAQ](ja/human/faq.md) | Anticipated questions and answers about the language and toolchain |
| [Tutorial](en/human/tutorial.md) | [チュートリアル](ja/human/tutorial.md) | Learn `.chanpuru` basics by reading working examples |
| [Licensing & Distribution](en/human/licensing.md) | [ライセンスと配布](ja/human/licensing.md) | MIT license, bundled dependency licenses, release-bundle procedure |
| [Deployment](en/human/deployment.md) | [デプロイ](ja/human/deployment.md) | Fixed OS-standard directories, env/config overrides, Docker/GHCR images, `--restrict-fs` and MXC access restrictions, GitHub Pages WASM editor |

### For agents and contributors

| English | Japanese | What it is |
|---|---|---|
| [Workflow conversion guide (for LLM agents)](en/agent/convert-workflow.md) | [変換ガイド](ja/agent/convert-workflow.md) | Single-file contract for converting a ComfyUI workflow JSON into `.chanpuru` |
| [Progress log](en/agent/progress.md) | [進捗まとめ](ja/agent/progress.md) | Development status, verified milestones, known limitations |
| [Design documents](en/agent/design/00-overview.md) | [設計ドキュメント](ja/agent/design/00-overview.md) | Overview (00), language design (01), architecture (02), JSON formats (03), diagnostics (04), stack choice (05), stdlib policy (06), roadmap (07), generate widgets (08), Editor UI (09), custom widgets (10), external REST API (11), fixed directories/access policy/containers/WASM (12), compile-per-run/recipe retirement/presets (13) |
| [Research memos](en/agent/research/object-info-schema.md) | [調査メモ](ja/agent/research/object-info-schema.md) | ComfyUI `/object_info` schema verification, prior art (ComfyScript), Rust stack versions, `COMFY_DYNAMICCOMBO_V3` handling, official-stdlib candidates |

### Reference (normative specification)

| English | Japanese | What it is |
|---|---|---|
| [Language specification](en/reference/README.md) | [言語仕様](ja/reference/README.md) | Index of the normative spec; positioning and design principles |
| [Grammar (EBNF)](en/reference/grammar.md) | [文法](ja/reference/grammar.md) | Lexical rules, EBNF grammar, precedence, statement termination |
| [Types & semantics](en/reference/language.md) | [型と意味論](ja/reference/language.md) | Types, name normalization, scope, constant evaluation, calls, parameters/UI hints, attributes, diagnostic codes, modules |

In case of a contradiction between the documents, the normative
specification under `reference/` wins; `agent/design/` records rationale
and history.

## Web UI language

The Web Editor and Generate pages default to English, with Japanese
available from the **EN/JA selector** in the top bar. The choice is stored
in `localStorage` (`comfyc-ui-lang`) and applies to that browser. Static
interface text is fully localized; some dynamically generated log/status
messages that were already English remain English in Japanese mode (English
is the base language).

## Repository layout notes

The root [README](../README.md) (and its Japanese edition
[README.ja.md](../README.ja.md)) is the project's concise front door. The
detailed feature reference lives at [en/README.full.md](en/README.full.md) /
[ja/README.full.md](ja/README.full.md) (formerly the root README). Recipe
bundles under `recipes/` carry their own `README.md` (English) /
`README.ja.md` (Japanese) where needed.

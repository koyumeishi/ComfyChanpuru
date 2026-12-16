# Research and Consideration on Supporting COMFY_DYNAMICCOMBO_V3

> Research date: 2026-12-12. Based on reports from three subagents (investigation within the
> repository / investigation on the ComfyUI main body side / design comparison) and on
> verification against the actual server code of `C:\ComfyUI_portable\ComfyUI` (ComfyUI 0.47.0).
> This document is a research and consideration memo; implementation is not yet carried out.
>
> **Update (later the same day)**: Implemented the recommended approach (Phase 1 + Phase 2). Added
> dotted kwarg names (`size_mode.width`), recursive retention of sub-input specifications,
> default-value completion, and `@allow(CCPxxxx)` suppression. Phase 3 (dedicated type / new
> language expression) has not been implemented. See Phase 1/2 in §5 for details.
>
> **Phase 3 update**: After trying the current approach as-is, we decided that a new record
> literal is not needed, and resolved the remaining items in minimal form: (1) type tracking for
> MATCHTYPE outputs (integration with output_matchtypes), (2) expressing DYNAMICGROUP with dotted
> names of the form `<group>.<index>.<field>` (CCP0511), (3) `variant` conditions on bundle
> sub-input params and display switching in generated forms.
> Verification by execution on a real server has not yet been performed.
> We also added minimal support for `COMFY_MATCHTYPE_V3` (inputs are sockets accepting a list of
> types, outputs are `*`) and a verification test (`crates/comfyc-cli/tests/templates.rs`) that
> generates a workflow from the official blueprints (GLSLShader / ResizeImageMaskNode).
> Related: item 1 of "Next work order" in `docs/en/agent/progress.md` (decide whether to incorporate
> the DYNAMICCOMBO sub-input expression into the language),
> `docs/en/agent/research/object-info-schema.md`, and the dynamic-inputs section of `docs/en/human/faq.md`.

---

## 1. Summary of Conclusions

1. **The current implementation is complete up to "Enum of choice keys"**. `crates/comfyc-schema/src/lib.rs:416-451`
   extracts `options[].key` and turns it into an Enum. However, sub-inputs are retained only by
   **name** in `DynamicComboChoice.sub_input_names` and are not consumed anywhere in
   typeck / lowering / emit / LSP / Web (dead data).
2. **The real scale is not small**. In the real schema (`docs/fixtures/object_info.json`, 1114 classes),
   top-level DYNAMICCOMBO inputs number **258 / 239 classes (22%)**, with 1012 choices and
   2830 sub-inputs. The breakdown is 149 with widget-only sub-inputs, 69 mixed with sockets,
   56 mixed with AUTOGROW, and 5 containing nested DYNAMICCOMBO (10 nested locations).
   Required sub-inputs number 2663 (of which 1994 have defaults, 669 do not), and optional
   sub-inputs number 167.
3. **As-is, cases break even when merely "selecting"**. The ComfyUI server reads the choice key for v3 nodes
   and, if the required sub-inputs of that choice are missing from the prompt, rejects it with
   `required_input_missing` (there is no automatic completion with defaults at the validation stage.
   `execution.py:1025-1037`).
   For example, writing only `size_mode = "custom"` fails server validation because width/height are missing.
   Also, the partner API node group (227/258 cases originating from `comfy_api_nodes`) has required
   sub-inputs such as `prompt` inside the `model` choices, so at present only the key can be written
   and these nodes are effectively unusable.
4. **There are real cases of bool absorption misfiring**. There are **34** DYNAMICCOMBOs in the fixtures whose keys
   form a binary pair such as `on/off`, `false/true`, or `enable/disable`, and these are being
   collapsed to the `bool` type via the current `enum_or_bool_widget` (e.g.,
   `TextGenerate.sampling_mode`, `Bria*Node.moderation`). This includes cases that have sub-inputs.
5. **The wire format is settled** (backed by the actual server code + main-body tests + real blueprint examples).
   - API prompt JSON: flat dotted keys. `{"size_mode": "custom", "size_mode.width": 512}`.
     Socket children are ordinary links `[id, slot]`, and nesting uses dotted chains (`format.codec.encoding.crf`).
   - UI workflow JSON: only the children of the selected option are lined up by dotted name in `inputs[]`, and
     `widgets_values` is a position-dependent array in which the widget values of the children follow
     immediately after the parent key string.
   - Arguments to `execute()`: reconstruction into a nested dict happens on the server side (`build_nested_inputs`).
     The generation side does not need to produce the nested form.
6. **Recommendation: phased introduction**. Phase 1 fills the holes in the current (b) (exclude bool absorption,
   fully retain sub-input specifications, emit completion for required sub-inputs that have defaults,
   make diagnostics explicit), Phase 2 settles the language surface so sub-inputs can be written
   (dotted kwarg is the recommended candidate), and Phase 3's dedicated type + new language expression
   only if necessity is proven.

## 2. What COMFY_DYNAMICCOMBO_V3 Is (facts on the main-body side)

- The definition is in the ComfyUI v3 node API (`comfy_api.latest`):
  `io.DynamicCombo` (`comfy_api/latest/_io.py:1237-1288`, `io_type="COMFY_DYNAMICCOMBO_V3"`).
  The Python type is `dict[str, Any]`.
- V1 / V2 do not exist. `_V3` is interpreted not as "third generation" but as a generation marker for the
  group of dynamic input types dedicated to the v3 API (alongside `COMFY_AUTOGROW_V3`,
  `COMFY_DYNAMICSLOT_V3`, `COMFY_DYNAMICGROUP_V3`, `COMFY_MATCHTYPE_V3`, `COMFY_MULTITYPED_V3`, etc.).
- In object_info it is represented as `["COMFY_DYNAMICCOMBO_V3", {"options": [{"key": ..., "inputs": {"required": {...}, "optional": {...}}}, ...]}]`.
  A choice's `inputs` is an ordinary input definition itself, and can be a widget, a socket, or
  a nested DynamicCombo / Autogrow.
- **What is dynamic is not the list of choices but "the set of sub-inputs that appear"**. Choice keys are determined
  statically when the schema is built (a different thing from a remote COMBO). When the selected key changes, the
  frontend swaps the child widgets/sockets (child names are `${parent name}.${child name}`).
- The DynamicCombo body itself has no `default` / `control_after_generate` parameters.
  The frontend's initial selection is the first key (bundle observation). INT children and the like can have these individually.
- Note on server validation: in this version's `execution.py`, the explicit check for a selected key not being in options
  (`value_not_in_list`) does not apply to DynamicCombo (because `_expand_schema_for_dynamic` adds nothing, the parent
  falls out of the valid set). The implication is that key validity is worth guaranteeing on the language side (CCP0306).
- The dict passed to `execute()` has the habit of containing the discriminant key under the same name:
  `size_mode["size_mode"] == "custom"` (`nodes_glsl.py:776`),
  a three-level nest of the form `format["codec"]["encoding"]` (`nodes_video.py`'s SaveVideo).

Representative examples: `GLSLShader.size_mode` (`comfy_extras/nodes_glsl.py:712-735`,
`from_input` / `custom` + `width`/`height`), `ResizeImageMaskNode.resize_type`
(9 choices, including the socket child `match: IMAGE,MASK`), `SaveVideo.format -> codec -> encoding`
(3-level nest, with `crf` at the leaf), and the partner API node group under `comfy_api_nodes`
(prompt / resolution / AUTOGROW and the like inside `model` choices).

Custom nodes use it in KJNodes (`LTXVAddGuideMulti`, explicitly stating "requires ComfyUI 0.8.1 and frontend 1.33.4 or later").
In rgthree-comfy / VideoHelperSuite / ComfyUI-Manager, it was not found within the searched scope.

## 3. Current Code Support Status (facts within the repository)

| Layer | Current handling | Basis |
|---|---|---|
| schema | `options[].key` is turned into an Enum. Sub-inputs are retained by name only (required/optional distinction, type, default value, range, forceInput, and nesting are discarded). `dynamic_choices` has zero consumers | `crates/comfyc-schema/src/lib.rs:83-86,109,416-451` |
| typeck | Ordinary Enum validation only (constant not among candidates -> CCP0306, plain `str` -> CCP0302). No checks for sub-input existence, type, or requiredness. Unknown argument names are CCP0304 | `crates/comfyc-typeck/src/check.rs:2626,2974-3019` |
| language surface | There is no way to write sub-inputs. Argument names are single identifiers only (no dotted argument names), and there are no record literals | `crates/comfyc-syntax/src/parser.rs:203-218`, `docs/en/reference/grammar.md:75,118`, `docs/en/reference/language.md:57-58` |
| lowering | Only autogrow is expanded into the `images.image0` form. There is no expansion code for dynamiccombo | `crates/comfyc-graph/src/lower.rs:1571-1608` |
| emit (prompt) | Graph inputs pass through as-is. No default-value completion for missing inputs (`{"size_mode":"custom"}` alone is output) | `crates/comfyc-emit/src/lib.rs:233-271` |
| emit (workflow) | `widgets_values` is accumulated with one input per slot. No insertion of sub-values | `crates/comfyc-emit/src/lib.rs:457-484` |
| LSP | Key completion works via Enum. Hover shows only the generic `"enum"` display. No completion or hover for sub-inputs | `crates/comfyc-lsp/src/features.rs:1197-1207,1309-1325` |
| Web | There are two raw-JSON parsers that bypass normalization, and they cannot pick up `{key, inputs}` object arrays (they become empty / `[object Object]`). `combo_options_from_object_info` also has an inconsistency: it returns object arrays as-is | `crates/comfyc-web/src/main.rs:983-1009,2345-2369` |

Test coverage reached: schema's `normalizes_autogrow_dynamiccombo_and_socketless`
(Enum conversion and `dynamic_choices.is_some()` only) and the CLI compile
`size_mode = "from_input"` case only. The `custom` choice, sub-input type checking,
missing required sub-inputs, nesting, and bool-absorption cases are all uncovered.

Adjacent unhandled types: `COMFY_MATCHTYPE_V3` (8 cases) and `COMFY_DYNAMICGROUP_V3` (2 cases) have
no references in the code and fall back to the unknown-type fallback (`Socket{raw type name}`).
In particular, MATCHTYPE may cause connections to be rejected on type mismatch, and this needs to be proven.

## 4. Comparison of Options

Premise: (b) is already implemented. The question is not "whether to newly support it" but
"how far to formalize (b) and step into sub-inputs".

| Aspect | (a) Pass through as unknown type | (b) Treat keys as Enum [current] | (c) Resolve the choice and validate/expand down to sub-inputs | (d) Dedicated handler + new language expression end to end |
|---|---|---|---|---|
| Content | Socket fallback | Key validation only | When the key is a constant, settle the choice, retain sub-inputs, validate conditionally, and lower with dotted expansion keys | New `TypeRef`/`Ty` variant + new syntax such as record literals, all the way to bundle/Web forms |
| Effort | Effectively zero (a regression from current) | Implemented. Remaining work is hole-filling | Medium. Schema retention extension + typeck conditional checks + lower/emit expansion-name support | Large. Spans syntax/AST/CST/fmt/typeck/graph/emit/LSP/Web/spec documents |
| Risk | High. Values disappear and completion also dies. Current sources break | Medium. Missing required sub-inputs are rejected by the server (§1-3) | Medium to high. Cannot validate with non-constant keys; same-name/different-type and collisions; recursion needed | High, but closes as a language. Breaking change unless string shorthand is kept |
| Backward compatibility | x | o Current source as-is | o Possible if the key-string way of writing is kept | x if records become mandatory. Shorthand co-use is mandatory |
| V4 resilience | Low (silently demoted to Socket) | Low to medium (exact type-name matching only) | Medium (can be moved toward prefix matching + shape-driven) | High |
| Expressible range | Almost none | Practically usable only for choices without sub-inputs | Most cases fixed by a constant key (including widget/socket/autogrow/nesting) | Up to non-constant keys + conditional sub-inputs |

Keeping the existing form of retaining in `WidgetSpec` as `TypeRef::Enum` is the same as the AUTOGROW
precedent of `spec.autogrow`, and is also correct from the viewpoint of serde compatibility (`lib.rs:106-109`).
Adding a new variant to `TypeRef` carries a risk of failing to read old serialized SchemaSets
(though persistence uses only fingerprint strings, so the impact is limited).

## 5. Recommendation: Phased Introduction

Reason: the benefit of (b), "early detection of keys", already exists, and the remaining benefit (being able to write
sub-inputs) does not have its prerequisites in place for a one-shot implementation because the language surface design is
undecided. There is a successful AUTOGROW pattern of "retain -> validate -> expand", so the same form can be followed.

### Phase 1 — Formalize and fill holes in the current (b) (small scale, including bug fixes)

1. **Exclude bool absorption from dynamiccombo**. There is real harm in the 34 cases, so this is a fix, not a precaution.
   At a minimum, "do not absorb if any choice has sub-inputs".
2. **Fully retain sub-input specifications**: `sub_input_names: Vec<String>` ->
   per-child specifications (type, required/optional, default value, range, tooltip, etc.)
   retained by reusing `normalize_spec` recursively. This also resolves the fingerprint blind spot
   (inability to detect changes in type or default value).
3. **Emit completion for required sub-inputs that have defaults**: since the server rejects missing required
   sub-inputs, for the selected choice, required sub-inputs with defaults are emitted with their
   default values completed using dotted keys.
   This alone makes most widget-only choices (such as GLSLShader `custom`) work.
   Required sub-inputs without defaults (a considerable part of the 669, mainly socket children) should have their
   "cannot be written" status made explicit via diagnostics (whether warning or error is to be decided, §6).
4. Fix Web combo-options to extract the key string from `{key}` (resolve the drift between the two raw-JSON parsers).
5. Show in LSP hover that it is a dynamiccombo, and show sub-input names.
6. Generalize type-name matching to the `COMFY_DYNAMICCOMBO_` prefix (V4 insurance).
   Decide the common policy for unknown `COMFY_*` types (such as Any with a warning) after proving MATCHTYPE.

### Phase 2 — Make sub-inputs writable (c)

Language surface candidates:

- **(i) Flat kwarg** (`width = 512`): can be written with the existing syntax as-is, but top-level collisions of sub-input names
  really exist (`SaveVideo.format`'s child `codec` vs the top-level `codec` input, 7 cases). It becomes ambiguous
  independent of the choice, so it is not recommended.
- **(ii) Dotted kwarg** (`size_mode.width = 512`): a small grammar extension allowing dotted chains in argument names.
  It is isomorphic to the wire format (`size_mode.width`), has no collisions, and
  the consistency with autogrow expansion names (`images.image0`) can be kept. LSP completion is also natural with "parent name.".
  **Recommended candidate**.
- **(iii) Record / discriminated union literal**: the most closed as a language, but
  it involves introducing a new record literal (the current specification says "annotation only"). Move to Phase 3.

Changes for (c): recursive retention in the schema (building on Phase 1-2 above), in typeck
"only when the key is a constant", conditional checks of the selected sub-inputs' requiredness, type, and range
(non-constant keys skip validation + warning), in lowering, recursively applying the autogrow-precedent dotted expansion
(including AUTOGROW children, socket children, and nested dynamiccombos), in
emit, allowing expansion names and inserting into the workflow's `widgets_values` in
"parent key -> child widget values" order (the order is settled in §1-5), and in
LSP, completing sub-inputs after `parent name.`.

### Phase 3 — (d) only if needed

Only if it is proven that non-constant keys + conditional sub-inputs (including editing in bundle/generate forms) are
required in real workflows. Introducing a new language expression and simultaneously resolving
`COMFY_DYNAMICGROUP_V3` (the equivalent of list\<record\>) is also decided at this stage.

## 6. Unresolved Items and Items to Decide

1. **Language surface**: is Phase 2 okay with (ii) dotted kwarg?
2. **Diagnostic strength**: how to handle, during the current-(b) period, cases where a required sub-input cannot be written / is
   missing (continue with a warning and rely on default completion, or stop with an error).
3. **Non-constant keys**: when the key is determined dynamically by a `DynamicEnum` argument or `for` expansion,
   is skipping sub-input validation + a warning enough, or should it be banned as a type?
4. **bundle/generate**: should dynamiccombo sub-inputs be editable in generated forms?
   If so, conditional display is needed (forms currently have only static param descriptors).
5. **Whether default completion is desirable**: the Phase 1-3 emit completion matches the frontend behavior of always
   sending all widget values, but how far should implicit defaults be allowed when sub-inputs
   are not specified explicitly?
6. **Handling of adjacent types**: should `COMFY_MATCHTYPE_V3` / `COMFY_DYNAMICGROUP_V3` be included
   in the same phase? MATCHTYPE may cause connections to be rejected as-is, so proving it comes first.
7. **Same name, different type**: there is only 1 case of type mismatch across choices for the same sub-input name
   (`TopazVideoEnhanceV2.upscaler_model.creativity` FLOAT/COMBO).
   With (c)'s conditional checks, this can be resolved once the choice is settled, so the real harm is small.
8. **The shape of V4**: there is no guarantee that the `options[].key/inputs` shape will be maintained as-is.
   While moving toward prefix matching + shape-driven handling, it is necessary to decide the fallback for different shapes
   (the current Socket fallback or Any with a warning).

## Appendix: Where the Evidence Lives

- Main-body server: `comfy_api/latest/_io.py:1237-1288,2029-2096,2102-2147`,
  `execution.py:165-171,296-298,960-1204`,
  `tests-unit/execution_test/dynamic_inputs_test.py:31,159-217`,
  `comfy_extras/nodes_glsl.py:66-69,712-779`,
  `comfy_extras/nodes_post_processing.py:455-522`,
  `comfy_extras/nodes_video.py:76-204`, `comfy_extras/nodes_replacements.py:44-56`
- Frontend: ComfyUI Frontend `src/core/graph/widgets/dynamicWidgets.ts`
  (`dynamicComboWidget`), bundled JS (minified observation)
- Within the repository: `crates/comfyc-schema/src/lib.rs:79-110,383-451,570-612`,
  `crates/comfyc-typeck/src/check.rs:2620-2652,2769-3022`,
  `crates/comfyc-graph/src/lower.rs:1571-1608`,
  `crates/comfyc-emit/src/lib.rs:233-271,354-484,1120-1138`,
  `crates/comfyc-lsp/src/features.rs:1197-1207,1266-1325`,
  `crates/comfyc-web/src/main.rs:983-1009,2308-2427`
- Fixture statistics are from scanning `docs/fixtures/object_info.json` (1114 classes).
  The top-level 258 count counts only directly under required/optional;
  note that the raw occurrence count including nested 10 and price_badge references differs in counting method among subagents
  (278-400 cases).

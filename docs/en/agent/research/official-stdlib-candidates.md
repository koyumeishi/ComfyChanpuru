# Research Memo: Candidates for the Official chanpuru Standard Library

> Status: research and consideration (2026-12-14). Afterwards, the namespace reorganization in §2.4
> (adopting `comfy.nodes`, and the bare reserved names `math`/`string`) and the expansion in §4.0 were
> decided and implemented. The remaining candidates are kept as unstarted proposals.
> Note that the `comfy.size` proposal in §4.1 was **rejected** (decided 2026-12-14): placing a domain helper such as
> size calculation in an official-looking position under `comfy.*` is itself inappropriate, and
> if needed, the premise is that users build it themselves on top of the language-standard `math` primitives.
> Related: [`design/06-stdlib.md`](../design/06-stdlib.md) (standard library policy),
> [`reference/language.md`](../../reference/language.md) (normative specification),
> [`priorart-comfyscript.md`](priorart-comfyscript.md) (ComfyScript research).

---

## 1. Purpose and Premises

What functions should we provide as an official library, in the sense of "functions that would be convenient in chanpuru"?
We base this on recurring patterns in commonly used ComfyUI workflows.
Centered on the example that was raised — "a function that outputs a pixel size from an image aspect ratio and a resolution" — we dig deeper, broaden to peripheral candidates, and prioritize them.

As premises, the following things are settled in the current implementation and specification.

| Item | Current state |
|---|---|
| Node re-export | Layer 1 of `use comfy.nodes as n` (`n.KSampler(...)`, etc.) is implemented (renamed from the old name `comfy.std` on 2026-12-14) |
| Runtime arithmetic | `use math;` (`add/sub/mul/div/mod/neg`, etc., expanded in §4.0) is implemented. Constants are folded, and at runtime lowered to `ComfyMathExpression` |
| Composite-function library | **Not yet available**. The `.chanpuru` distribution mechanism (module resolution, `pub`) is implemented (spec §11), but bundled official composite functions have not been started |
| Language staging | `if`/`for`/string concatenation are compile-time constants only (exception: recipe toggles of bool params). Node outputs and graph params are runtime values |
| Expansion | `fn` is inlined (with CSE and pruning). Subgraphs do not increase |
| Dependency policy | Decision in 06 §6: dependencies are limited to ComfyUI core nodes. If none, CCP0503 |

In other words, the question of this memo is twofold: "**which composite functions to bundle as official `.chanpuru` modules**" and
"**what to do about pure constant primitives missing from the language (`sqrt`, etc.)**".

---

## 2. Evidence

### 2.1 Fixtures within the repository (17 real workflows, 147 nodes)

Aggregating `docs/fixtures/workflows/`, the breakdown fell into 3 major families.

| Family | Count | Nodes | Remarks |
|---|---|---|---|
| Image post-processing blueprints (brightness, tone, blur, etc.) | 14 | 2-12 each | `GLSLShader` chains + `PrimitiveFloat` exposers at the core |
| LTX-2.3 image-to-video | 1 | 46 | `SamplerCustomAdvanced` x2, `ComfyMathExpression` x4, `PrimitiveInt` x4, etc. |
| default (AuraFlow txt2img) | 1 | 10 | `UNETLoader`+`CLIPLoader`+`VAELoader`+`ModelSamplingAuraFlow`+`KSampler` |

The most frequent nodes are `PrimitiveFloat` (39), `GLSLShader` (14), `CustomCombo` (7),
`ComfyMathExpression` (6), `PrimitiveInt` (5), `CurveEditor` (4), `CLIPTextEncode` (4).
However, this fixture group is **biased toward "official-blueprint-like" workflows** and is skewed as a distribution of
standard user workflows (SDXL txt2img+hires, inpaint, ControlNet, LoRA stacks, etc.).
In this memo, we cross-check the fixture measurements with general knowledge of standard workflows
(including the CLI samples `txt2img`/`img2img`/`recipe_toggle`) to produce candidates.

### 2.2 Breakdown of object_info (1114 classes)

Main breakdown by `python_module`:

- `nodes` (core foundation) 65, `comfy_extras.nodes_custom_sampler` 37,
  `nodes_dataset` 35, `nodes_images` 23, `nodes_audio` 21, ...(the rest `comfy_extras.*`)
- `comfy_api_nodes.*` (Kling 25, Tripo 25, Bria 24, ByteDance 22, Wan 20, BFL 20...) are
  the partner API node group. Making these dependency targets of official composite functions would leak API keys and
  provider constraints into the standard library, so we **exclude them** (an extension of the principle in 06 §6).

By category, `model/loaders` 38, `text` 29, `image` 22, `image/detection` 18,
`model/latent` 19, `image/transform` 15, `image/mask` 13, `video` 14, etc. are thick.
That is, "loaders", "text encoding", "latent manipulation", "image transformation", and "masks" are
the best-developed areas on the core side, and they naturally overlap as places to put composite functions.

### 2.3 The decisive existing node: `ResolutionSelector`

The requested example "derive a pixel size from an aspect ratio and a resolution" actually has an existing node in ComfyUI core.

```
ResolutionSelector(comfy_extras.nodes_resolution)
  aspect_ratio: COMBO = "1:1 (Square)"
    options: 1:1 (Square), 2:3 (Portrait Photo), 3:2 (Photo),
             3:4 (Portrait Standard), 4:3 (Standard),
             9:16 (Portrait Widescreen), 16:9 (Widescreen), 21:9 (Ultrawide)
  megapixels: FLOAT = 1.0
  multiple: INT = 8
  -> INT width, INT height
```

Its description also explicitly states "Calculate width and height from aspect ratio and megapixel target.
Useful for setting up Empty Latent Image dimensions."
This is evidence that "this calculation was repeatedly needed in GUI workflows", and at the same time
it suggests the design policy for the official library.

- For the **runtime-value path**, delegating to this node suffices (done in 1 node).
- For the **constant path**, we want to avoid going through `ResolutionSelector` and fold it at compile time.
  In the GUI too, "constant dimensions such as 512x512 and 832x1216" are the majority, and if folded,
  they connect directly to `EmptyLatentImage` with 0 nodes.

The constant-path formula rounds `width ~= sqrt(megapixels x 10^6 x aw/ah)` to a multiple of `multiple`,
but **current chanpuru constant arithmetic has no `sqrt`** (see §6). This is what
turns this candidate from a "convenient small function" into "a case involving consideration of language primitives".

Relatedly, core nodes are also lined up around size.

| Node | Purpose | Remarks |
|---|---|---|
| `ImageScaleToTotalPixels` | Resize an image to a total-pixel-count (megapixel) target | Rounds width with `resolution_steps` |
| `ResizeImagesByLongerEdge` / `...ShorterEdge` | Resize based on the longer/shorter edge | Also used in LTX workflows |
| `GetImageSize` / `GetLatentSize` | Extract dimensions at runtime | Returns `width,height,count`, etc. |
| `ImageScale` / `ImageScaleBy` / `LatentUpscale` / `LatentUpscaleBy` | Upscale/downscale by specified dimensions/scale factor | Subcontractors of composite functions |

---

### 2.4 The Reality of `comfy.std` and Namespace Reorganization (additional consideration)

When we confirmed the premises in code, `comfy.std` is not a "curated catalog of official nodes".

| Namespace | Reality |
|---|---|
| `comfy.std` | **A mirror of the server's `/object_info`**. `comfyc-schema::normalize_object_info` normalizes every entry in the map indiscriminately (it merely retains `python_module`), and the compiler accepts any class present in the schema as `n.<Class>(...)`. Therefore **custom node packs (e.g. `custom_nodes.impact_pack`) and partner API nodes can also be called directly from `comfy.std` if they are on the user's server**. The absence of custom nodes among the fixtures' 1114 classes is because the source server had no custom packs |
| `comfy.math` | Not a node but a **compiler builtin** (`MATH_BUILTINS` table). Semantics (floor-mod, etc.) are fixed on the language side, constants are folded, and at runtime it is lowered to `ComfyMathExpression`. In other words, in reality it is not "ComfyUI's thing" but a **language-specific standard library** |
| `comfy.*` reservation | `use comfy.foo` other than `comfy.std`/`comfy.math` is CCP0203. The `comfy.` prefix itself cannot be used as a user module name |

This asymmetry is the source of the naming confusion. As a direction for reorganization we proposed the following and **decided and implemented all of it on 2026-12-14**
(all are pre-release, so breaking changes are possible, following the project's existing policy).

1. **Do not place language-specific items unrelated to ComfyUI directly under `comfy.*`.** [Implemented]
   `math` was made the bare reserved name `use math;`, and `string` likewise `use string;`.
   Bare reserved names are forbidden as user module names (the same method as the conventional `comfy.*` reservation).
   By the rule when the alias is omitted (the last element becomes the alias), `use math;` can be written as `math.add(...)` directly.
2. **Keep `comfy.*` reserved exclusively for "things directly tied to ComfyUI".**
   The prefix is retained as the place for the node mirror and for ComfyUI-domain bundled helpers such as `comfy.size` (§4.1).
3. **Renaming `comfy.std`.** [Decided: adopted `comfy.nodes` and implemented]
   Given that its reality is "a mirror of all the server's nodes", `std` (with its implication of a curated standard library) is misleading, so
   we adopted `comfy.nodes`, which is honest about the reality. The old name is explicitly diagnosed with CCP0203.

```chanpuru
use comfy.nodes as n;      // node mirror (including custom. Old name comfy.std)
use math;                  // language standard (builtin). Old comfy.math
use string;                // language standard (§4.0). New
use comfy.size as size;    // [Rejected] Placement in an official-looking position is itself inappropriate (§4.1)
```

---

## 3. Classification Framework: The Proposed 3 Layers

Rather than lining up candidates uniformly, we split layers by **dependency and evaluation timing**.

### Layer L0: Pure Constants / Pure Computation (0 nodes)

Functions completed solely with compile-time constants. If called with constant arguments, the result is also folded to a constant,
and they can be used as-is in "constant-required contexts" such as `for` bounds, range expressions, and dimension validation.
Main contents: size calculations, preset tables, prompt-string assembly, constant list processing.

- Implementation form: pure `.chanpuru` `fn` (however, missing primitives such as `sqrt` need
  compiler builtins as described in §6).
- Value: in the GUI, the work of "placing a node and filling in values every time" ends in text with
  `let s = size.preset(aspect = "16:9", megapixels = 1.0);`.

### Layer L1: Core-Node Composition (inlined)

`pub fn`s that bundle node calls of `comfy.nodes`. After expansion, what is visible is an ordinary node group, and the
cost is 0 (as per the principle in 06 §3). The role is to fix "common subgraph shapes" as functions.

- Implementation form: bundled-module `.chanpuru` (`pub fn`). No new Rust code is needed in principle.
- Target nodes are limited to `nodes` / `comfy_extras.*` (the principle in §2.2).
- Important constraint: `fn` arguments do not become recipe holes. Unless the design passes graph params through as-is,
  an accident occurs in which "once library-ized, the generate-screen form does not appear".
  That is, L1 functions must be kept thin as **building blocks**, and parameters must be in a form passable
  from the caller's graph params (defaults may be held, but must be overridable).

### Layer L2: Packs (community / custom-node dependencies)

Impact Pack's FaceDetailer, KJNodes, controlnet_aux preprocessing, IPAdapter, etc. —
standard ComfyUI user workflows often unavoidably depend on custom packs.
These are not included in the official bundle, but are a separate layer to be distributed by a future package mechanism (06 §4 "Future: packages").
Being able to write them as `.chanpuru` modules is the same, so the design (function signatures) can follow the same style as L1.

```
L0  pure-constant functions        -- no nodes (folding)
L1  core-node composite pub fn     -- nodes / comfy_extras.* only
L2  packs                          -- custom-node dependencies (outside the official bundle)
```

---

## 4. Candidate Catalog (with Priorities)

Evaluation axes: (1) frequency in standard workflows (2) amount of boilerplate removable
(3) feasibility of constant folding (4) completable with core only (5) safety achievable by types.

### P0: Things to Bundle First

#### 4.0 Expansion of `math` / `string` (highest priority)

As per the reorganization in §2.4, solidify the language-specific standard library first. Both follow the current `math`
approach of "fold when constant, lower to core nodes at runtime".

**`math` expansion candidates** (current: 6 functions `add/sub/mul/div/mod/neg`, managed in the Rust `MATH_BUILTINS` table):

| Function | Constant fold | Runtime lowering target (candidate) | Remarks |
|---|---|---|---|
| `abs` / `min` / `max` / `clamp` | OK | `ComfyMathExpression` (expression-language support to be verified, #1) | Things 06 §6 said "do not add for now". There is demand common to size calculation and sampling |
| `sqrt` | OK | Same as above (to be verified #1) | Required for `comfy.size`'s constant path |
| `floor` / `ceil` / `round` | OK | Same as above | Foundation for `round_to_multiple`, etc. |
| `gcd` / `lcm` | OK | Likely none -> CCP0314 at runtime | Integer-only. Ratio reduction, etc. |
| `pow` | OK | Same as above | Low necessity, thrown in |

As adjacent candidates, there is runtime-izing comparison and logical operations that are currently "constant-only".
`ComfyMathExpression` has BOOLEAN outputs (if an expression like `a > b` can be written),
and `comfy_extras.nodes_logic` already has `ComfyAndNode`/`ComfyOrNode`/`ComfyNotNode`.
There is demand to connect runtime comparison results to widgets, but they cannot be used in `if` conditions (the staging principle is maintained), so
their priority is lowered below the pure numeric functions above. Also, the lowering target for numeric conversions `.to_int()`/`.to_float()` is currently
the result-slot selection of `ComfyMathExpression`, but there is also a dedicated node, `ComfyNumberConvert` (`comfy_extras.nodes_number_convert`),
so it is better to reconsider it together at expansion time.

**`string` new-module candidates** (current: runtime string concatenation `+` -> `StringConcatenate` only. f-strings are constants only):

`comfy_extras.nodes_string` has 15 string-operation nodes lined up, so lowering targets are not lacking.

| Function (proposed name) | Subcontractor node | Remarks |
|---|---|---|
| `join(list, delimiter)` | (constant fold only) | Runtime lists have unknown length, so out of scope. Constant lists are folded with `for` + concatenation |
| `format(f_string, values...)` family | `StringFormat` | Receptacle for runtime f-strings. However, there is a problem that truth-value notation differs from the Python side (`True`), and currently it is being passed over. Whether it is needed must be judged |
| `substring` / `length` / `trim` / `case` / `replace` | `StringSubstring` / `StringLength` / `StringTrim` / `CaseConverter` / `StringReplace` | A thin 1-to-1 wrapper suffices. `.len` is currently constant-only, but the runtime version can be taken with `StringLength` |
| `contains` / `compare` | `StringContains` / `StringCompare` | Returns BOOLEAN. The current language has no runtime comparison, so it has value as a string predicate |
| Regex family | `RegexMatch` / `RegexExtract` / `RegexReplace` | Powerful, but pattern-validation typing is involved, so later |
| `split` | (no core node) | Implementable by folding for constant strings only. Runtime version passed over |

For the implementation form, much can be covered by pure bundled `.chanpuru` wrappers (folding with constant arguments
works in module functions too). On the other hand, things like `format`, which require deciding language semantics (truth-value notation),
tend toward compiler-builtin judgments like `math`.
"Where to draw the line between builtins and bundled `.chanpuru`" is itself a design issue.

#### 4.1 `comfy.size` — Size Calculation (**Rejected**: decided 2026-12-14)

> This section is retained as a record of the consideration at research time. In conclusion, `comfy.size` is unnecessary and
> will not be implemented. Reason: size calculation (pixel size from aspect ratio and resolution) is
> generic numeric calculation, not an existing ComfyUI official feature, and placing it under `comfy.*` and
> presenting it as if it were an official library is inappropriate.
> If you want to use `ResolutionSelector`, call it directly via `comfy.nodes`, and
> build constant calculations yourself on top of the language-standard `math` (`sqrt`, etc., implemented in §4.0).

A deepened version of the requesting example. It has three entry points.

A deepened version of the requesting example. It has three entry points.

```chanpuru
use comfy.size as size;

// (a) constant preset: folding. Reuses ResolutionSelector's vocabulary for aspect
let s = size.from_aspect(aspect = "16:9", megapixels = 1.0, multiple = 8);
// s.width / s.height are compile-time constants -> directly to EmptyLatentImage

// (b) free ratio: pass aw:ah numerically. Fold if constant, to ResolutionSelector/formula if runtime
let t = size.from_ratio(aw = 3, ah = 4, megapixels = 1.5, multiple = 16);

// (c) rounding/fitting of existing dimensions: absorbs the SD-family latent "multiple of 8/16" constraint
let u = size.fit_within(max_w = 1024, max_h = 1024, aw = 16, ah = 9, multiple = 8);
let v = size.round_to_multiple(w = width, h = height, multiple = 8);
```

| Function | Input | Return value | When constant | At runtime (provisional) |
|---|---|---|---|---|
| `from_aspect(aspect, megapixels, multiple=8)` | `str, float, int` | `{width: int, height: int}` | Fold (requires `sqrt`) | Delegate to `ResolutionSelector` |
| `from_ratio(aw, ah, megapixels, multiple=8)` | `int,int,float,int` | Same as above | Fold (requires `sqrt`) | Formula-node sequence (depends on whether `sqrt` is accepted) or aspect-string conversion |
| `from_pixels(w, h, multiple)` / `round_to_multiple` | `int,int,int` | Same as above | Fold (integer arithmetic only) | OK with `ComfyMathExpression` |
| `fit_within(max_w, max_h, aw, ah, multiple)` | `int x4,int` | Same as above | Fold | Solvable if the ratio is constant |
| `preset/family` (§4.10) | `str` | Dimension record | Table lookup | — |

Design notes:

- A record (`{width, height}`) is natural as the return value. `ResolutionSelector`'s output names are also
  `width,height`, so they can be passed on as-is.
- The `aspect` vocabulary is canonicalized to `ResolutionSelector`'s choice strings, and type checking can also validate
  them as candidates (the enumerated-value error CCP0306 works when a string literal is passed).
- If you want a "runtime aspect" as a graph param, making aspect a `DynamicEnum` on the form side allows direct connection
  to `ResolutionSelector`. The numeric runtime version of `from_ratio` depends on whether
  `ComfyMathExpression` accepts `sqrt`, so make `from_aspect` the main candidate first (items to verify in §6).
- Rounding direction (truncation/nearest) and "whether the total pixel count fits at or below the target" need to be
  cross-checked against `ResolutionSelector`'s actual behavior (§7).

#### 4.2 Positioning of the `math` Expansion

Integrated into §4.0. Restating only the essentials: `sqrt` and rounding are required for `comfy.size`'s constant path, and
we propose the policy "**add as a constant-fold-only builtin**, and limit runtime lowering to cases where `ComfyMathExpression`'s expression language
supports it (fall back to CCP0314 if unsupported)".
This gives consistent semantics of "fast when constant, honestly fails at runtime".
Which functions the expression language supports cannot be known from object_info alone, so confirming the main body's `nodes_math.py` is a prerequisite (§7 #1).

#### 4.3 `comfy.loader` — Turning Loaders into Records

A workflow's head differs in shape by model family according to "what to load how"
(default's UNET+CLIP+VAE, SD1.5's `CheckpointLoaderSimple`, etc.).
Unifying with a record type (`{model, clip, vae}`) makes the downstream easier to write.

```chanpuru
pub fn from_checkpoint(ckpt_name: DynamicEnum)
    -> {model: MODEL, clip: CLIP, vae: VAE} { n.CheckpointLoaderSimple(...) }

pub fn flux(unet_name: DynamicEnum, clip_l: DynamicEnum, clip_t5: DynamicEnum, vae_name: DynamicEnum)
    -> {model: MODEL, clip: CLIP, vae: VAE} { /* UNETLoader + CLIPLoader(type="flux") + VAELoader */ }

pub fn auraflow(...) -> ...   // above + ModelSamplingAuraFlow(model, shift=3.0)
```

The value is "confining family-specific wiring mistakes (such as CLIP type mistakes) to the library side".
Types are made explicit with records, and callers access fields like `ckpt.model`
(the same style as existing multi-output records).

#### 4.4 `comfy.sample` / `comfy.text` — Basic Skeletons of Encoding and Sampling

The common skeleton of `examples/txt2img.chanpuru` and `default_workflow`.

```chanpuru
pub fn encode_pair(clip: CLIP, positive: str, negative: str)
    -> {positive: CONDITIONING, negative: CONDITIONING}

pub fn sample(model: MODEL, positive: CONDITIONING, negative: CONDITIONING,
              latent: LATENT, seed: seed,
              steps: int = 20, cfg: float = 7.0,
              sampler_name: str = "euler", scheduler: str = "normal",
              denoise: float = 1.0) -> LATENT   // thin wrapper over KSampler

pub fn decode(latent: LATENT, vae: VAE) -> IMAGE        // VAEDecode
pub fn decode_tiled(latent: LATENT, vae: VAE, tile_size: int = 512, overlap: int = 64) -> IMAGE
```

Alone they look like "mere aliases", but there are three values.

1. The place to put defaults becomes one location ("ordinary initial values" such as 20/euler/normal/1.0).
2. Composites like `encode_pair` eliminate the effort and connection mistakes of writing 2 nodes every time on the far side.
3. They become entry points that combine with family-specific presets (§4.10).

Note: `sample` has many arguments, so family presets should be held as a "defaults table", and
no "`txt2img` mega-function" should be created (the building-block principle of §3).

#### 4.5 `comfy.latent` — Empty Latents and Conversions

```chanpuru
pub fn empty(width: int, height: int, batch_size: int = 1) -> LATENT
    // Bases on EmptyLatentImage, switchable to EmptySD3/EmptyFlux2 with a family argument (constant branch)

pub fn from_image(image: IMAGE, vae: VAE) -> LATENT          // VAEEncode
pub fn from_image_tiled(image: IMAGE, vae: VAE, tile_size: int = 512, overlap: int = 64) -> LATENT
pub fn upscale_by(latent: LATENT, scale_by: float, method: str = "nearest-exact") -> LATENT
pub fn upscale_to(latent: LATENT, width: int, height: int, crop: str = "disabled") -> LATENT
pub fn repeat(latent: LATENT, amount: int) -> LATENT         // RepeatLatentBatch
pub fn concat(a: LATENT, b: LATENT) -> LATENT                // LatentBatch
```

06 §3.3 already lists `latent_to_image` / `image_to_latent`, etc. as "type-conversion helpers"
(connecting to the idea of generating fix candidates in the LSP), and this memo's `from_image`, etc. are
concretizations of that. Naming should be adjusted to match 06's table.

#### 4.6 hires fix (composite function of `comfy.sample`)

As in the sketch already present in 06 §3.2, the most standard of standards. Functionalize the form
"first pass -> latent upscale -> second pass (denoise lowered)".

```chanpuru
pub fn hires_fix(model: MODEL, positive: CONDITIONING, negative: CONDITIONING,
                 latent: LATENT, seed: seed,
                 steps: int = 20, cfg: float = 7.0, denoise: float = 0.55,
                 scale: float = 2.0) -> LATENT
```

`examples/recipe_toggle.chanpuru` already realizes this pattern at the graph level in the form "toggle a bool to insert/remove LatentUpscaleBy",
suggesting high interest.
Image-upscale + re-encode versions and model-upscale versions are P1 (§4.11), with the latent version as the main candidate.

#### 4.7 The img2img Round Trip (`comfy.sample`)

Functionalize the skeleton of `examples/img2img.chanpuru` (encode->sample(denoise)->decode).
The form "input image + vae + prompt + denoise -> image" can be reused for inpaint preparation and
redrawing after upscale.

#### 4.8 `comfy.image` — Basic Image Operations and Saving

```chanpuru
pub fn load(path: DynamicEnum) -> {image: IMAGE, mask: MASK}   // pass-through of LoadImage
pub fn scale_by(image: IMAGE, factor: float, method: str = "nearest-exact") -> IMAGE
pub fn scale_to(image: IMAGE, width: int, height: int, crop: str = "disabled") -> IMAGE
pub fn scale_to_pixels(image: IMAGE, megapixels: float, steps: int = 1) -> IMAGE  // ImageScaleToTotalPixels
pub fn size_of(image: IMAGE) -> {width: int, height: int, count: int}             // GetImageSize
pub fn save(image: IMAGE, prefix: str) -> IMAGE                                    // SaveImage
pub fn preview(image: IMAGE) -> IMAGE                                              // PreviewImage
```

`examples/helpers.chanpuru` and `examples/multi_file/image_ops.chanpuru` already
demonstrate turning `scale_by` into a `pub fn`, so official-izing it is a natural extension.

#### 4.9 `comfy.prompt` — String Presets (L0)

Since runtime string concatenation now lowers on the language side to `StringConcatenate`
(2026-12-14), `comfy.prompt`'s role is not "concatenation" but a "**table of canonical fragments**".

- Quality-tag suffixes/prefixes
  (`"high quality, detailed"`, etc. There is a demonstration example in `examples/shared_lib/prompt_ops.chanpuru`)
- Negative templates by model family (standard sentences for the SD family, empty text for Flux, etc.)
- Prompt-weighting syntax ((word:1.2), etc.) is kept thin because it is encoder-dependent

Held as a table of constant strings, callers can combine it with the language's `+`, as in `prompt + ", " + quality`, and if the arguments are constants, folding also works.

#### 4.10 `comfy.preset` — Model-Family Preset Tables (L0)

A group of constant functions returning "ordinary settings by family" as records.
In GUI workflows, the work of opening files and copying numbers ends up repeating.

```chanpuru
pub fn model(family: str) -> {steps: int, cfg: float, sampler_name: str,
                              scheduler: str, width: int, height: int}
    // branch on constants for "sd15" / "sdxl" / "flux" / "sd3" / "z-image-turbo", etc.
```

Example: SD1.5 ~= 512^2/20 steps/euler/cfg 7, SDXL ~= 1024-class/25/dpmpp_2m/karras/cfg 5-8,
Flux ~= 1024^2/20/euler/cfg 1 (+ shift), turbo family ~= low steps/cfg 1.
The numbers themselves are only a "starting point", but having the table in one place alone
speeds up writing new workflows. It also connects to `comfy.size`'s dimension table.

#### 4.11 `comfy.mask` / inpaint and outpaint Preparation

Fixing the procedure of inpaint-workflow boilerplate creates value.

```chanpuru
pub fn prepare_inpaint(positive: CONDITIONING, negative: CONDITIONING, vae: VAE,
                       image: IMAGE, mask: MASK)
    -> {positive: CONDITIONING, negative: CONDITIONING, latent: LATENT}
    // returns InpaintModelConditioning's 3 outputs as a record

pub fn grow(mask: MASK, expand: int, tapered: bool = true) -> MASK     // GrowMask
pub fn feather(mask: MASK, left: int, top: int, right: int, bottom: int) -> MASK  // FeatherMask
pub fn from_channel(image: IMAGE, channel: str) -> MASK                // ImageToMask (canonicalize channel name)
pub fn to_image(mask: MASK) -> IMAGE                                   // MaskToImage
pub fn outpaint_pad(image: IMAGE, pad: int, feathering: int = 40) -> {image: IMAGE, mask: MASK}
    // ImagePadForOutpaint as inpaint preprocessing
```

Parts overlapping with 06 §3.3's conversion helpers (`image_to_mask`/`mask_to_image`) should be moved there,
and this section is narrowed to "fixing the inpaint procedure".

#### 4.12 LoRA Stacks (constant-list expansion)

```chanpuru
// fold a constant list {name, strength} with for. Runtime lists have unknown length, so out of scope (CCP0314)
pub fn stack_loras(model: MODEL, clip: CLIP,
                   loras: list<{lora_name: str, strength_model: float, strength_clip: float}>)
    -> {model: MODEL, clip: CLIP}
```

In the GUI, chaining `LoraLoader`s bead-like is standard, and this is one of the scenes where chanpuru's strengths
(constant `for` expansion + records) are most effective. Beware of over-expansion by `@limit(unroll)`.

### P1: Runners-Up

| Candidate | Subcontractor node | Memo |
|---|---|---|
| Model-upscale upscale | `UpscaleModelLoader`+`ImageUpscaleWithModel` | Standard ESRGAN-family procedure. The 2x/4x distinction is on the model side |
| Image version of hires | `ImageScaleBy`+`VAEEncode`+2 passes | Pairs with the latent version. Document the VRAM/quality tradeoff |
| ControlNet application | `ControlNetLoader`+`ControlNetApplyAdvanced` (+`SetUnionControlNetType`) | Hide strength/start/end defaults (0-1). Preprocessing (canny extraction, etc.) is a custom pack (L2) |
| Conditioning conversion | `ConditioningConcat`/`ConditioningAverage`/`ConditioningZeroOut`/`ConditioningSetTimestepRange` | Thinly wrap conditioning with timestep ranges (frequent in anime-family workflows) |
| Image compositing/splitting | `ImageCompositeMasked`, `JoinImageWithAlpha`, `SplitImageChannels`, `ImageStitch` | Returning as a record `{r,g,b,a}`, etc. makes types effective |
| Crop/pad | `ImageCropV2` (crop_region), `PadImageNode`, `CenterCropImages` | Preparation for detailer-family work. Shape it to connect easily with L2's FaceDetailer |
| Single post-processing items | `ImageBlur`/`ImageSharpen` (MATCHTYPE), `AdjustBrightness`/`AdjustContrast` | Single-item versions of the fixtures' blueprint group. MATCHTYPE typing needs verification (§7) |
| Batch operations | `BatchImagesNode`, `RebatchImages`, `RebatchLatents` | Runtime lists cannot be handled, so single-node outputs are the basis for function arguments |
| Model adjustment | `FreeU`, `ModelSamplingAuraFlow` (also standalone) | Shared with `comfy.loader`'s auraflow version |

### P2 / L2 (pack candidates, outside the official bundle)

- **FaceDetailer / Adetailer** (Impact Pack): workflows with face restoration are de facto standard, but
  depend on a custom pack. When the package mechanism arrives, the strongest pack candidate.
- **KJNodes family**: resizing, prompt scheduling, batch utilities, etc.
  However, parts replaceable by core such as `ResolutionSelector` should be moved to L0/L1.
- **controlnet_aux preprocessing** (canny/depth/openpose/lineart, etc.): the half you want alongside ControlNet application.
- **Ultimate SD Upscale-family tiled upscaling**: high-resolution demand that tiled VAE (P0) cannot fully replace.
- **IPAdapter family**: image prompts. No core equivalent, so pack-oriented.
- **Entire video pipelines** (LTX's 46 nodes, etc.): highly model-specific, so
  rather than making them official composite functions, placing them as **example recipes** is appropriate (§5).

---

## 5. From Video (fixture LTX-2.3)

The LTX workflow (46 nodes) has the specific structure "2-pass `SamplerCustomAdvanced` + latent upsampler",
and functionalizing it mixes parts that should be decomposed into components with parts that should remain model-specific.

- Suited to componentization: dimension/duration calculations (`EmptyLTXVLatentVideo(width,height,length,batch)`,
  constant/runtime conversion of `length ~= seconds x fps`), thin wrappers over `CreateVideo`/`SaveVideo`,
  the entry point of `ResizeImagesByLongerEdge`.
- Not suited to componentization: model-specific wiring such as `LTXVImgToVideoInplace` and `LTXVConcatAVLatent`,
  audio-latent joining/splitting. Keep these as example recipes.
- Implication: `ComfyMathExpression` appears 4 times and `PrimitiveInt` 4 times, suggesting that in video-family work,
  "duration and dimension calculation" is repeatedly hand-written even in the GUI.
  `comfy.size`'s runtime path and `math` work here too (naive conversions like `length = seconds * fps` fold if constant,
  and are done with a formula node if a param).

As a conclusion, for video we propose a two-tier approach: make only the thin P1 wrappers (`comfy.video`: empty latent, `create/save`) official,
and grow pipelines as recipe examples.

---

## 6. Language-Side Items That Are Prerequisites

Although this concerns the official library, the following 2 points need language/compiler-side decisions first.
(As of 2026-12-14, **item 1 is adopted and implemented, and items 2 (a)(c) are also adopted and implemented**. (b)'s
bundled resolution becomes necessary when starting domain libraries such as `comfy.size`.)

1. **Whether to add constant primitives to `math`** (§4.0) [Adopted and implemented]
   Checking the main body's `nodes_math.py`, the expression language (simpleeval) accepts
   `abs`/`min`/`max`/`sqrt`/`floor`/`ceil`/`round`/`pow`/`log*`/`sin`/`cos`/`tan`, etc., so we provided them for both constant folding and runtime lowering.
   `gcd`/`lcm` are not in the expression language, so they are constant-only (CCP0314 at runtime).
2. **Namespace reorganization and bundled-module resolution** (§2.4)
   (a) Move language-specific items to bare reserved names (`math`, `string`) [Implemented].
   (b) Keep `comfy.*` exclusively for direct ComfyUI ties, and make it resolvable as a bundled `.chanpuru` search route
   (for `use comfy.size as size;`. About adding one bundled directory to `comfyc-project`'s resolution) [Not started].
   (c) Renaming `comfy.std` [Decided: adopted `comfy.nodes` and implemented].

---

## 7. Verification List (to clear before starting)

| # | Item | Method |
|---|---|---|
| 1 | Whether `ComfyMathExpression`'s expression language accepts functions such as `sqrt/abs/min/max/power` [Confirmed: all included in simpleeval's `MATH_FUNCTIONS`] | Source check of the main body's `comfy_extras/nodes_math.py` |
| 2 | `ResolutionSelector`'s rounding direction (truncation/nearest) and total pixels at multiple selections [Confirmed: `total = MP * 1024^2`, `round(ratio*scale/multiple)*multiple` (Python round)] | Source check of the main body's `nodes_resolution.py` |
| 3 | How `COMFY_MATCHTYPE_V3` outputs of `ImageBlur`/`ImageSharpen` can be typed in chanpuru `fn` signatures (both IMAGE->IMAGE and MASK->MASK) | Run type checking over a small verification graph |
| 4 | Whether selection among `EmptyLatentImage`/`EmptySD3LatentImage`/`EmptyFlux2LatentImage` can be done safely with constant branching on a family string | Prototype of `comfy.latent.empty` |
| 5 | Whether passing a bool graph param to an `fn` and branching with `if` inside the function is recognized as a recipe toggle | Check the scope of the exception in §5.2 (if unrecognized, design branching on the graph side) |
| 6 | Upper limit and error display for `for` expansion of constant lists + record elements such as LoRA stacks | Combined verification with `@limit(unroll)` |

---

## 8. Recommended Start Order

| Stage | Content | Remarks |
|---|---|---|
| Phase 0 | Clear verification items #1/#2. Design the `math` expansion and `string` new module (§4.0). Namespace reorganization (§2.4/§6-2: migration to bare reserved names, `comfy.nodes` rename) [Completed/decided] | Foundation for everything after. Language-side decisions come first |
| Phase 1 | Implement the `math`/`string` expansions [Completed (2026-12-14)]. Following that, `comfy.size`, `comfy.prompt`, `comfy.preset` (L0) [Not started] | Set together with the `comfy.*` bundled-resolution mechanism (§6-2) |
| Phase 1.5 | Basic forms of `comfy.loader`, `comfy.latent`, `comfy.sample` (encode/sample/decode/hires/img2img), `comfy.image`, `comfy.mask` (L1) | |
| Phase 2 | LoRA stacks, ControlNet, model upscaling, conditioning conversion, compositing/splitting, single post-processing items (§4.11 P1) | Reflect results of verification #3/#6 |
| Phase 3 | Thin wrappers of `comfy.video`, expansion of preset tables | Run alongside recipe examples such as LTX |
| Afterwards | Community distribution of L2 packs (Impact/KJ/controlnet_aux/IPAdapter) aligned with the package mechanism (06 §4) | Not included in the official bundle |

Proposed verification method: give each module a "minimal usage example `pub graph`", and
put it on the `cargo test` compile golden with the fixture `object_info.json` (1114 classes).
Following the style of the existing `crates/comfyc-cli/tests/templates.rs`, drift in the bundled library can be detected in CI.

---

## 9. Summary

- The "pixel size from aspect ratio and resolution" request is not a local small function, but a design problem of **`comfy.size`, which combines L0 (constant folding) and runtime delegation**, backed by the existence of the existing core node `ResolutionSelector`.
  The key `sqrt` was implemented in Phase 0 as `math.sqrt`
  (`ResolutionSelector`'s formula is `round(w_ratio * sqrt(MP * 1024^2 / (w_ratio*h_ratio)) / multiple) * multiple`).
  However, the `comfy.size` module itself was rejected (§4.1).
- The main candidate for the official library is not "100 convenient functions" but a group of thin building blocks returning the skeletons of standard workflows — **loaders, encoding, sampling, latents, hires, inpaint preparation, LoRA stacks** — as typed records.
- However, in the start order, the **language-standard `math`/`string` expansions** (§4.0) and the **namespace reorganization** (§2.4) come before ComfyUI-dependent composite functions. `math` is already implemented as a language-specific library as a compiler builtin, and `string` has `nodes_string`'s
  15 nodes as lowering targets lined up. We proposed and adopted/implemented aligning names to "direct ComfyUI ties are `comfy.*`,
  language-specific items are bare reserved names (`math`/`string`)".
- Custom-pack dependencies (Impact, etc.) and model-specific pipelines (entire video) are placed outside the official bundle,
  and the two-tier approach of receiving them with the package mechanism and recipe examples also aligns with the dependency policy in 06 §6.

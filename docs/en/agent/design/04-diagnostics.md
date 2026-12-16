# 04. Diagnostic Catalog

> **The normative source is the table in [`reference/language.md`](../../reference/language.md) §9. This document is rationale material and
> includes unissued codes (CCP0105, etc.) and old definitions (the CCP0317 widget type).**
>
> Status: Draft. To be put in 1:1 correspondence with LSP diagnostics / code actions.

---

## 1. Policy

- Codes are `CF` + 4 digits (`CCP0101`).
- 100s: syntax / 200s: name resolution / 300s: type / 400s: graph / 500s: schema / 600s: warnings.
- Every diagnostic must include "why it is not allowed" + "how to fix it". Attach a `Fix` where a fix candidate exists.
- Error messages are written **in English, with a Japanese translation alongside** (for UI language switching).

---

## 2. Syntax (1xx)

| Code | Meaning | Fix Candidate |
|---|---|---|
| CCP0101 | Unexpected token | Present the nearest similar token |
| CCP0102 | Missing closing bracket | Label the corresponding opening position |
| CCP0103 | Unterminated string literal | — |
| CCP0104 | Invalid numeric literal format | — |
| CCP0105 | Indentation inconsistency (in case of plan B) | Match the preceding block |
| CCP0106 | Positional argument (only named arguments allowed; but math library functions and built-in `fixed`/`increment` may use positional arguments) | Rewrite as `name = value` form |
| CCP0107 | Variable binding without `let` | Insert `let` (the formatter can also supply it) |

## 3. Name Resolution (2xx)

| Code | Meaning | Fix Candidate |
|---|---|---|
| CCP0201 | Undefined variable | Present a nearby name in scope |
| CCP0202 | Undefined node class | 3 fuzzy candidates from `/object_info` |
| CCP0203 | Undefined namespace (no `use`) | Insert `use pack.xxx as xxx` |
| CCP0204 | Module not found / module cannot be read in single-file mode (normative: spec §11. Distinct from the old proposal "unused variable") | Check `--lib-path` / placement |
| CCP0205 | Access from another module to a non-`pub` declaration (normative: spec §11) | Add `pub` to the declaration |
| CCP0206 | Duplicate definition of a name | Rename |
| CCP0207 | Unreachable code | Delete |
| CCP0208 | Recursive call within a graph | Encourage inlining |

## 4. Type (3xx)

| Code | Meaning | Fix Candidate |
|---|---|---|
| CCP0301 | Type mismatch (show expected / actual) | Suggest inserting a type conversion node |
| CCP0302 | Argument type mismatch | Same as above |
| CCP0303 | Missing required argument | Insert the argument (fill in from the default if present) |
| CCP0304 | Unknown argument name | Did-you-mean + delete |
| CCP0305 | Duplicate argument specification | Delete the later one |
| CCP0306 | Enum value not among the candidates | 3 nearest candidates |
| CCP0307 | Numeric value out of range | Clamp to the boundary value |
| CCP0308 | `int` was required as `float` (or vice versa) | Explicit conversion |
| CCP0309 | Assignment to an `any` (`*`) type | Suggest a suppression comment |
| CCP0310 | Return type differs from the declaration | — |
| CCP0311 | Use of the return value of a node with no output | — |
| CCP0312 | Field unspecified for a multi-output node | Present a list of output names |
| CCP0313 | Nonexistent field (output name) | Present the nearest output name |
| CCP0314 | Passed a `handle` where `const` is required | Require compile-time evaluation |
| CCP0315 | Socket type specified for `param` | Only primitive types allowed |
| CCP0316 | Constant evaluation failure (division by zero, integer overflow, non-finite floating-point result, non-finite literal including exponent notation) | Fix the expression |
| CCP0317 | Invalid combination / default of an explicit widget type (`widget.*`) (kind/inner-type mismatch, missing required type argument, non-color default, extension mismatch, argument to `get()`) | Fix to a type/value matching the kind |

## 5. Graph (4xx)

| Code | Meaning |
|---|---|
| CCP0401 | No output node (empty graph. Excluded when the return value is IMAGE/AUDIO, because it is auto-sunk) |
| CCP0402 | Unreachable node (cannot be reached from any output) |
| CCP0403 | Cycle detection (normally prevented by type checking) |
| CCP0404 | Expansion limit exceeded (`#limit(unroll)`) |
| CCP0405 | Unintended duplication of the same node (called multiple times with the same arguments) |

## 6. Schema (5xx)

| Code | Meaning |
|---|---|
| CCP0501 | Schema DB not found (prompt `comfyc nodes sync`) |
| CCP0502 | Schema and server fingerprint mismatch |
| CCP0503 | A node in use does not exist on the server (custom node deleted) |
| CCP0504 | Node is deprecated |
| CCP0505 | Value checking skipped due to a dynamic combo |
| CCP0506 | Server version too old (missing required features) |

## 7. Warnings (6xx)

| Code | Meaning |
|---|---|
| CCP0601 | Connection to a `*` (any) type — possible runtime error |
| CCP0602 | Using the output of an `OUTPUT_IS_LIST` node as a single value |
| CCP0603 | Connecting a single value to an `INPUT_IS_LIST` node (automatically wrapped) |
| CCP0604 | Node with lazy inputs — may remain unevaluated |
| CCP0605 | Node with `VALIDATE_INPUTS` — insufficient for static checking |
| CCP0606 | Passed a constant to a pure socket input (cannot be expressed in API format) |
| CCP0607 | Seed is fixed — explicit specification recommended for reproducibility |
| CCP0608 | Large image size / high step count (execution time warning) |
| CCP0609 | Unused output (no PreviewImage, etc.) |

---

## 8. Wording of Representative Diagnostics

### CCP0301 Type Mismatch

```
error[CCP0301]: type mismatch: expected `LATENT`, found `IMAGE`
  --> src/hires.chanpuru:14:24
   |
14 |     up = n.LatentUpscaleBy(samples = image, ...)
   |                                      ^^^^^ `image` is `IMAGE`
   |
   = help: `LATENT` is expected by `LatentUpscaleBy.samples`
   = help: insert `n.VAEEncode(pixels = image, vae = vae)` to convert IMAGE -> LATENT
```

### CCP0306 Enum Value

```
error[CCP0306]: `sampler_name` has no variant `eular`
  --> src/txt2img.chanpuru:12:20
   |
12 |         sampler_name = "eular",
   |                        ^^^^^^^ not a valid sampler
   |
   = help: did you mean `"euler"`?
   = note: valid values: euler, euler_ancestral, heun, dpm_2, dpm_2_ancestral, ...
```

### CCP0303 Missing Required Argument

```
error[CCP0303]: missing required argument `latent_image`
  --> src/txt2img.chanpuru:10:5
   |
10 |     latent = n.KSampler(
   |     ^^^^^^^^^^^^^^^^^^^^ `KSampler` requires `latent_image`
   |
   = help: add `latent_image = <LATENT>`
```

### CCP0402 Unreachable Node

```
warning[CCP0402]: node is not reachable from any output node
  --> src/txt2img.chanpuru:18:5
   |
18 |     n.CLIPTextEncode(text = "unused", clip = ckpt.clip)
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ this node will not be executed
   |
   = help: connect it to an output node, or remove it
```

### CCP0606 Constant Passed to a Socket Input

```
warning[CCP0606]: cannot pass a literal to the socket-only input `samples`
  --> src/x.chanpuru:9:18
   |
 9 |     n.SomeNode(samples = 512)
   |                 ^^^^^^^^^^^^ API format cannot express a literal on a pure socket input
   |
   = help: link a node that produces `LATENT` instead
```

---

## 9. Suppression (allow)

```rust
#[allow(any)]                 // suppress CCP0601
#[allow(unused)]              // CCP0204
#[allow(graph(unreachable))]  // CCP0402
```

- Scope is "the next 1 statement" or "the whole block".
- Suppressed diagnostics can be checked with `comfyc check --show-suppressed` (to prevent hidden errors).
- **CCP0301 (type mismatch) cannot be suppressed**. It is certain to fail at runtime.

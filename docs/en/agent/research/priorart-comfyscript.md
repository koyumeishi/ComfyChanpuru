# Research Memo: Details of ComfyScript (Prior Art)

> Source: github.com/Chaoses-Ib/ComfyScript `main`'s
> `docs/Runtime.md`, `docs/Transpiler.md`, `docs/Nodes/Compatibility.md`,
> `runtime/factory.py`, `runtime/nodes.py`, `runtime/real/{__init__,nodes}.py`,
> `transpile/__init__.py`, `transpile/passes/__init__.py`.
> Fetched: 2026-11-20.

---

## 1. Argument Handling

- `*args` **does not exist**. Each node class has one fully-named signature:
  ```python
  class KSampler:
      def __new__(cls, model, seed, steps, cfg, sampler_name, scheduler,
                  positive, negative, latent_image, denoise=1.0) -> tuple[...]: ...
  ```
- Order is exactly `/object_info`'s `required` -> `optional` -> `hidden`.
- At call time, `Node.__call__(*args, **kwds)` does
  `inputs = _positional_args_to_keyword(self.info, args) | kwds`, then merges
  `defaults` and discards `None`.
  -> **JSON is always named**. Positional arguments are syntactic sugar.
- Real mode forces `args_to_kwds=True`.
  Reason: "position from INPUT_TYPES may differ from what the position FUNCTION actually has"
  -> schema order is correct, and the Python implementation's argument order is not trusted.
- COMBO is not distinguished from others (it lines up in the same fixed order). Only the type becomes an enum.
- The transpiler's `ArgsFormat` has 3 kinds: `Pos` / `Pos2OrKwd` (default) / `Kwd`.
  This is a matter of formatting convenience, not semantics.

## 2. `.pyi` Generation

- `RuntimeFactory.type_stubs()` -> `runtime/nodes.pyi`. Only `__new__` signatures.
- A combo is **not a Literal but an enum**:
  it generates `class Sampler(StrEnum): euler = 'euler'`, and
  argument types are relaxed to **`Sampler | str`** (plain strings also pass).
- Numeric lists are `IntEnum` / `FloatEnum`.
- `get_global_enum` reuses known names (`Checkpoints`, `Loras`, `Samplers`, `Schedulers`, ...).
  If none, it **reuses an existing enum whose value set matches**; if there is none either, a per-node enum.
- A bool-enum is collapsed to `bool`: `[False, True]` or
  `{enable/disable, on/off, true/false, yes/no}` is judged by `is_bool_enum`, and
  `_map_input` writes `True` back to `'enable'`.
- `@overload` / `TypedDict` / `Protocol` / generics: **none**.
- Multiple outputs are `-> tuple[A, B]`, a single output is `-> A`, and 0 outputs have no annotation.
- The problem of a non-default parameter coming before default values is avoided by
  **widening to `X | None` in post-processing** (explained in the docstring).
- A combo exceeding `max_enum_values=2000` is **truncated + printed**.
- Node class names and output type names share **the same namespace**. Collisions get a `_` appended.

## 3. Execution Modes

There are 3 in the docs (names such as "wildcard" or "optimized/static" do not exist).

| Mode | Behavior | JSON output |
|---|---|---|
| **Virtual** (default) | When called, records `node_prompt` and returns a `NodeOutput` handle. Executes nothing. | **Yes** (`wf.api_format_json()`) |
| **Real** | Calls the actual `NODE_CLASS_MAPPINGS`. Tensors are returned. Standalone only. | Only via the shadow graph (`track_workflow`) |
| **Naked** | `load(naked=True)`. Plain ComfyUI classes. Compatibility mode. | No |

## 4. Execution Order and Deduplication

- **id is call order**: `assign_id` generates `f'{type}.{type_id}'` with a per-class counter.
  -> A JSON id depends on "how many nodes of that class were created before it".
- **Deduplication is Python object identity**: `_objid_id_map[builtins.id(obj)]`.
  Using the same `NodeOutput` twice yields 1 node.
  **Writing the identical call twice in text yields 2 nodes**.
  The source itself admits this with `TODO: Hash inputs recursively to utilize cache better?`.
- Outputs are post-order DFS from output nodes (memoized). Children first = topological.
- Multiple outputs are bundled with a fake node `{'class_type': 'ComfyScript'}` and `del`eted later.
- Content-addressed reuse exists only in real mode's `Workflow(cache={})`.
  It keys on `virtual_outputs[0].api_format_json()` (= serialization of the entire ancestor subgraph).
  Opt-in, with the warning "Workflow cache requires `track_workflow`".

## 5. Unsupported Items and Custom Nodes

- The official claim is "all builtins + almost all custom nodes (except UI-only JS nodes)".
- However:
  - **UI-only JS nodes** are invisible to all API-based clients.
    Special handling exists only for `Reroute`, `Reroute (rgthree)`, `PrimitiveNode`, and `Note` (`JS_NODES`).
  - **Dynamic `INPUT_TYPES`** are merely "snapshotted", and
    anything that changes per call / per session cannot be expressed.
  - **`IS_CHANGED` / `VALIDATE_INPUTS` / lazy (`LazyCell`)** do not exist in the codebase
    (only a `# TODO: LazyCell` comment).
  - **Mismatch between `INPUT_TYPES` and `FUNCTION`** is a real source of failures.
    Real mode inspects `FUNCTION`'s signature with `_get_valid_kwds` and
    emits `ComfyScript: {name}: Invalid kwds: {...}` (PR #85, FooocusLoader).
  - **Hard-coded tables** such as `MULTIPLEXER_NODES` / `SWITCH_NODES` **rot**
    (one `blend_mode` input has a comment saying it was "deleted").

## 6. Known Limitations, seed, and `Workflow()`

- **`Workflow()` is not reentrant**: `__enter__` installs a global output hook, and
  doubling it raises `RuntimeError('Output hook already set')`. `_instance` has "TODO: Thread-safe".
- Output nodes are captured by that global hook (`info['output_node']`).
  -> **Implicit rather than declarative**.
- Real mode cannot use ComfyUI's cache (responsible for avoiding it itself).
- GUI-only concepts (seed randomize, mute, bypass, group) do not exist in API format.
  -> The docs say to emulate them with variables / `if` / comments.
  Node mode is `0 Always / 1 On Event / 2 Never / 3 On Trigger / 4 Bypass`, but
  with `TODO: 1~3`, only bypass is implemented.
- **seed**: a plain `INT`. **`control_after_generate` is not modeled at all**.
  There is only an index-matching hack in `_get_widget_value_names` that "adds `control_after_generate` as a name
  immediately after an INT named `seed` / `noise_seed`".
  -> A generated script's seed is a fixed literal, with no randomization semantics.
- Numeric ranges/precision are **not checked at all**. The docs describe this as a "feature", but
  it is dangerous for a typed DSL.

---

## 7. Lessons for Our Design

### To Imitate

1. **Settle argument order in one place, and make JSON named-only.**
   ComfyScript's positional arguments are mere syntactic sugar over `_positional_args_to_keyword(info, args) | kwds`, and
   real mode forces `args_to_kwds=True` because schema order != implementation order.
   -> We use keyword arguments only from the start. Confine the ordering rule to one place (`comfyc-schema`).
2. **Accept bool-enums as `bool` + an explicit inverse mapping.**
   Detect `[False, True]` and `{enable/disable, on/off, true/false, yes/no}` with `is_bool_enum`,
   type them as `bool`, and write back to `'enable'` with `_map_input`.
   This is the most valuable schema distortion ubiquitous in the ecosystem, and
   a naive `Literal['enable','disable']` cannot express it.

### To Avoid

3. **Do not create "accidentally nominal" types.**
   `get_global_enum` **reuses any existing enum whose value set matches**, and
   further relaxes all StrEnum arguments to `Enum | str`.
   -> Node A's sampler and node B's sampler become "the same type because the value lists matched", and
   `| str` erases the only check.
   We use a **canonical-vocabulary registry** + per-input aliases, and
   force the `str` escape hatch to be explicit as a separate type, `Raw[T]`.
4. **Do not deduplicate nodes by object identity.**
   Because of `_objid_id_map[builtins.id(obj)]`, the same call written twice yields 2 nodes.
   Content addressing exists only as real mode's opt-in cache.
   -> We make the hash of `(class_type, resolved_inputs)` the **default** and enable CSE.
   (However, this must be made compatible with the path ids of §5.7 -> separate them as "ids are paths, CSE is a separate layer".)
5. **Do not express optionality and multiplicity through signature post-processing.**
   The post-processing that "widens a non-default parameter before a default to `X | None`",
   the absence of `@overload` for multiple outputs, and the wobble between `tuple[...]` and a bare type are
   all consequences of "targeting Python classes' `__new__`".
   -> **Make the IR (default/optional/lazy/IS_CHANGED flags on inputs, output slots) the source of truth**,
   and generate bindings as output. Otherwise `IS_CHANGED` / lazy /
   per-slot output types become permanently inexpressible (which is in fact the case).

---

## 8. Concrete Reflection in the Design

| Item | Reflected in |
|---|---|
| Keyword arguments only / ordering centralized in the schema layer | 01 §5.1 |
| bool-enum -> `bool` + inverse mapping | 01 §3.1, 06 §2 |
| Vocabulary registry (canonical vocab) + `Raw[T]` | Added to 01 §3.2 |
| ids are paths / CSE is a separate layer | 01 §5.7, 02 §5.3 |
| IR as the source of truth (schema -> binding generation) | 02 §4 |
| `control_after_generate` is on the manifest side | 01 §5.4, 03 §4 |
| `IS_CHANGED` / lazy explicitly declared "outside the scope of static checks" | 04 CCP0605 |

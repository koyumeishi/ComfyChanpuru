# ComfyChanpuru Language Specification (v2.0)

> This set of documents is **normative**. `docs/en/agent/design/` is material recording the design rationale,
> and where it contradicts this document, this document takes precedence.
>
> - [grammar.md](grammar.md) — Lexical rules and grammar (EBNF), precedence, statement termination rules
> - [language.md](language.md) — Types, semantics, scope, calling rules, attributes, parameters
> - [tutorial.md](../human/tutorial.md) — Introductory tutorial

## 1. Positioning

ComfyChanpuru is a **staged language** for building ComfyUI node graphs (typed dataflow DAGs) as
text.

- A program is a "pure builder that builds a graph" and is evaluated at compile time.
- What runs at image generation time is not the language code but the generated JSON graph.
- `if` / `for` / variable bindings / string interpolation / `fn` are all resolved at compile time.
- Values that are to change at runtime are declared as `graph` **parameters** and plugged into the graph.

Evaluation order is determined by dataflow dependencies (topological sort). The written order affects only _id assignment_.

## 2. Design principles

1. **The grammar is single, and the specification precedes the implementation rather than reconstructing it.** The accepted syntax is
   defined by the EBNF in [grammar.md](grammar.md). There are no exceptions, old names, or compatibility spellings.
2. **Types and presentation are separated.** A UI control kind is not a type.
   A parameter's type carries only the meaning of the value, and the display kind can be overridden with an `@ui(...)` hint.
3. **Naming rules are defined per name class in normalization tables** ([language.md](language.md) §2).
   Implicit capitalization is limited to normalization of socket type names.
4. **Positional arguments are allowed only for builtin functions.** Node calls, user functions, and methods are
   all named arguments (to prevent misconnection). [language.md](language.md) §6.
5. **Diagnostics are part of the specification.** The diagnostic code table in [language.md](language.md) §9 is authoritative, and
   codes that are never emitted are not left in the catalog.

## 3. Breaking changes in v2.0 (differences from v1)

There is no backward compatibility. The main changes from v1:

| Item | v1 | v2.0 |
|---|---|---|
| Statement termination | `;` optional (ignored) | `;` required (`let` statements, expression statements, `use`). Trailing expressions and `for`/`if` statements take no `;` (grammar §5) |
| Attributes | Two forms: `@attr(args)` and `#[attr]` | Single form: `@attr(args)` (grammar §3) |
| Boolean literals | Four forms such as `true`/`True` | Only `true` / `false` |
| `widget.*` types | Type constructors such as `widget.checkbox<bool>` + `.get()` | **Removed**. Types are plain types, separated into `@ui(kind)` hints, no `.get()` (language §7) |
| Color type | Could only be written inside `widget.color` | Primitive type `color` (language §3) |
| Logical type alias | `Raw[T]` (old name) and `Unchecked[T]` | Only `Unchecked[T]` |
| `DynamicEnum` | Spellings with type arguments such as `DynamicEnum<str>` accepted (ignored) | Bare `DynamicEnum` only |
| Type names | Dot-separated (`widget.checkbox`) accepted | Single identifier only |
| Refined types | Upper bound of `int<1..100>` remained 100 in type checking | Exclusive upper bound is respected (upper bound 99) (language §3.3) |
| Plain numeric -> refined type | Assignable unconditionally | Implicit assignment of non-constant values is not allowed (language §3.4) |
| Unknown type constructors | Silently became the `Unknown` type | Diagnosed with CCP0318 |
| Bare node calls | `KSampler(...)` accepted | Qualification as `alias.KSampler(...)` is required |

## 4. Implementation structure

A multi-file project is composed by `comfyc-project` loading dependency modules
(the user paths of `use`) and synthesizing them, before passing them to type checking (language §11).

```
Source (*.chanpuru)
  │ Lexical analysis (lexer)
  ▼
lossless CST (rowan) ── Lexical/syntax diagnostics (CCP01xx)
  │ AST lowering
  ▼
Type checking + constant evaluation (comfyc-typeck) ── Type/name/graph diagnostics (CCP02xx-CCP06xx)
  │ Graph lowering (inline expansion, CSE, pruning)
  ▼
Graph IR ──► prompt.json / workflow.json / recipe.json (comfyc-emit)
```

Terminology:

| Term | Meaning |
|---|---|
| Compile-time constant (const) | The value of an expression whose value is determined at compile time |
| Runtime value (runtime) | A reference to a graph parameter, or a link to a node output |
| Parameter (param) | An argument of a `graph` declaration. Becomes a hole in the recipe |
| Node call | A call to a schema class (`object_info`) |
| Output node | A node with `output_node` in the schema. Its call becomes the root of the graph |

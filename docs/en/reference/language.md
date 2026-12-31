# Types and Semantics

## 1. Kinds of Values

The result of evaluating an expression is one of the following.

| Kind | Content |
|---|---|
| Constant (const) | A value determined at compile time: integer, floating-point number, string, boolean, list of constants |
| Parameter reference | A reference to a `graph` argument (a hole replaced at runtime) |
| Node output (handle) | A link to a node output. Its type is a socket type (a record for multiple outputs) |
| seed value | A seed-only value: `random` / `fixed(n)` / `increment(n)` |
| Color parameter reference | A reference to a `color`-typed parameter (§7) |

Record values are also obtained as the result of a multi-output node, and can be
created with a record literal `{field: expr, ...}` (its main use is multiple
return values of an `fn`). They are used for field selection and passing
values. Tuple values can also be created with a tuple literal `(expr, expr, ...)`.
There are no record or tuple constants (record literals and tuple literals are
runtime values).

## 2. Names and Normalization

Case sensitivity is defined for each name class. This is the sole normalization table.

| Target | Rule |
|---|---|
| Keywords | Exact match (lowercase) |
| Primitive type names (`int` `float` `str` `bool` `seed` `color`) | **Exact match (lowercase)**. `Int` and `COLOR` are not primitives |
| Generic type constructors (`list` `Unchecked`) | Exact match (`List` is an unknown constructor, CCP0318) |
| `DynamicEnum` | Exact match. Takes no type arguments |
| User-declared enum type names / variant names | Exact match |
| Socket type names | Input is case-insensitive; canonical form is uppercase (`Image` ≡ `IMAGE`) |
| Variable names, argument names, declaration names, node names, aliases | Exact match |
| Record field names (when referenced) | Match case-insensitively (`ckpt.Clip` is `ckpt.clip`). The spelling on the declaration side is canonical |
| Attribute names | Exact match |

Socket-name normalization is performed **after** primitive determination, so
`color` (lowercase) is the color primitive and `COLOR` is a socket type,
distinguished by spelling. A socket name colliding with a reserved primitive
name is written in uppercase spelling (writing `Color` refers to socket `COLOR`).

An unknown type constructor, a wrong combination with a base (e.g. `Foo<int>`
other than `list` / `Unchecked`) is CCP0318. Omitting a type argument
(standalone `Unchecked`) is also CCP0318.

## 3. Types

### 3.1 Kinds of Types

| Type | Notation | Meaning |
|---|---|---|
| Integer | `int` | 64-bit signed integer |
| Floating-point number | `float` | 64-bit floating-point number |
| String | `str` | Unicode string |
| Boolean | `bool` | `true` / `false` |
| seed | `seed` | §5.4 |
| Color | `color` | Color value. Conversion to string is `.to_str(fmt = ...)`, conversion to integer is `.to_int(fmt = ...)` (§7.3) |
| Dynamic enum | `DynamicEnum` | Enum connection whose candidate set does not close at compile time (§3.5) |
| Named enum | `enum Style { Pop, Anime }` | User-declared enum type; values are `Style.Pop`, `Style.Anime` (§3.6) |
| Check abandonment | `Unchecked<T>` | Escape hatch abandoning value checks (range, enum) |
| List | `list<T>` | Constant list, or the value of a list widget / autogrow input |
| Socket type | `MODEL` `IMAGE` … | Schema type names (uppercase normalization) |
| Record type | `{model: MODEL, vae: VAE}` | A collection of named fields. The value expression is a record literal `{model: expr, vae: expr}` (duplicate field is CCP0206) |
| Tuple type | `(MODEL, CLIP)` | The expression is a tuple literal `(a, b)`. Access is `.0` / `[0]` (constant positions only). `(T)` is a parenthesized type, `(T,)` is a 1-element tuple |
| Wildcard | `any` (annotation), `*` (schema-derived) | Mutually assignable with any type, but warns on connection (CCP0601) |
| Unit type | (result of a node with no value) | Binding to a variable or use as an argument is CCP0311 |
| Unknown type | (for recovery) | The type of an already-diagnosed expression. Does not propagate checks |

Named enum vocabularies such as `SamplerName` are **types internal to the
schema** and cannot be written by the user in an annotation; for schema enum
connections the user writes `DynamicEnum`. Users can declare their own named
enum types with `enum` (§3.6).

### 3.2 Primitive Correspondence Table

Schema type names are mapped to language types as follows (uppercase spelling is input).

| Schema | Language type |
|---|---|
| `INT` | `int` (range is the widget's) |
| `FLOAT` | `float` (range is the widget's) |
| `STRING` | `str` (+ multiline flag) |
| `BOOLEAN` | `bool`. A two-valued combo (`enable`/`disable`, etc.) is absorbed into `bool` and the reverse mapping is retained |
| `SEED` | Treated as a socket with no dedicated type (separate from the `seed` type) |
| Other | Socket type (uppercase normalization). `COLOR` is a socket type, not the color primitive |

A combo input becomes an enum type with a candidate set. A dynamic combo with
empty candidates skips value checking.

`COMFY_DYNAMICCOMBO_V3` (`COMFY_DYNAMICCOMBO_` prefix) becomes an enum type of
choice keys (keys that are bool pairs such as `on`/`off` are not absorbed into
`bool`). Sub-inputs for each choice are written with dotted argument names
(`size_mode = "custom", size_mode.width = 512`). Sub-inputs are checked for
type, requiredness, and range in the same way as normal inputs, and nested
DYNAMICCOMBO / AUTOGROW / sockets can also be written recursively. When the key
is constant, if a required sub-input of the selected choice is missing it is
CCP0508, and specifying a sub-input of another choice is CCP0510. A sub-input
with a default value may be omitted (it is filled in with the default at emit
time), and if the key is not constant it becomes a CCP0509 warning. To
intentionally ignore a missing item and compile, specify `@allow(CCP0508)`
explicitly (§8).

`COMFY_DYNAMICGROUP_V3` is a repeated input from a row template, written with
dotted argument names of the form `<group>.<index>.<field>`
(`loras.0.lora_name = "a.safetensors", loras.0.strength = 0.8`).
The index is a row number (no leading zeros) and the field is limited to those
of the template. The row count is within the `min..=max` range, and handling of
required fields and defaults is the same as DYNAMICCOMBO (a missing required
field without a default and an out-of-range row count are CCP0511; specification
by a single value is also CCP0511).

A `COMFY_MATCHTYPE_V3` input accepts any type in the template's allowed-type
list, and the type of the linked output follows the type of the connected input
(`any` when unconnected).

Note: Writing an uppercase-spelled primitive name (`INT`, etc.) in a type
annotation is treated as a socket type, and is a distinct type from the
schema-derived primitive type (per the normalization table in §2). Write it in
lowercase in annotations.

### 3.3 Value Ranges (formerly refined types)

Refined type notation (`int<1..=100>`, `str<len>=1>`) was abolished (issue
#60). A numeric range used to be written in the type, but in practice it was
only ever used to configure a `graph` parameter's input widget; it had no
practical use in `fn` / `let` / `const` annotations. Ranges now live with
the other widget configuration in `@ui(range = ...)` (§7.4): the slider's
bounds, the run-value validation, and the default-value check all use it.
Writing the old refined spelling is a syntax error (CCP0101). Widget
schema ranges are unaffected: constants passed to node widget inputs are
still checked against the schema range (§6.2).

### 3.4 Assignability

- Socket types are nominal, and there are no implicit conversions.
- `int` can be promoted to `float`. The reverse is not allowed (CCP0308).
- An enum type is assignable only when a constant string is among the
  candidates. `DynamicEnum` is treated as a string, and can be connected to
  both enum and string widgets, but cannot be connected to a numeric widget.
- `Unchecked<T>` behaves as the inner `T`, and only skips range and enum checks.
- Assignment to `color` is limited to **constant strings** parseable as a color
  (§7.3). Assignment from a `str` variable to `color` is not possible.
- `any` (`*`) is assignable in both directions, and emits a CCP0601 warning on connection.

### 3.5 DynamicEnum

A type for connecting to an enum widget via a `graph` / `fn` argument. The
candidate set does not close at compile time (because it depends on, e.g., a
server-side file listing). No value check is performed, but as a type it is
string-equivalent, and connection to a numeric input is a type error.

### 3.6 Named Enum Types (`enum`)

A file-scope declaration that gives a fixed set of string values a name
(issue #49):

```chanpuru
enum CharacterStyle {
    Pop,
    Realistic,
    Anime,
}

pub graph g(style: CharacterStyle = CharacterStyle.Pop) -> Image { ... }
```

- **Values are the variant names themselves** (strings). `CharacterStyle.Pop`
  is a constant `str` equivalent: it can be compared with `==` / `!=`, used in
  an `if` condition, interpolated in an f-string, passed to a string widget,
  and concatenated with `+`. (An enum whose variants match a COMBO widget's
  candidate vocabulary can be connected to that widget directly.)
- The declared type `CharacterStyle` is a distinct type whose candidate set
  closes at compile time. Assigning a plain `str` variable to it is a type
  error; a constant string outside the candidates is CCP0306 (the valid
  variants are listed); a missing variant in `Enum.Variant` is CCP0306.
- **`graph` parameters of an enum type become selectors.** The variants are
  emitted as the select options in the generate form (`kind: "enum"`,
  `options: [...]`). The default value must be one of the variants; a run
  value outside the variants is rejected (CCP0302, with the parameter name).
- Declarations may appear anywhere in the file (forward references are
  allowed). Duplicate variant names and duplicate type names (against `const`
  / `fn` / `graph` / `use` alias) are CCP0206. An empty body is a syntax error
  (CCP0101).
- Enum type names are resolved in the type namespace (`TypeName` in grammar
  §2). Because dotted type names are abolished, **an enum type can only be
  named from the file that declares it** (a `lib.Style` type annotation cannot
  be written). Variant values can be referenced from other modules: declare
  the enum `pub enum` and write `lib.Style.Pop` (merge rewrites it to the
  module's enum). Referring to a non-`pub` enum from another module is
  CCP0205; a missing enum is CCP0202.
- An enum type is a valid `graph` parameter type (§7.1); `@ui(select)` and
  `@ui(radio)` accept it. `Unchecked<Enum>` skips the value check like any
  other type.

## 4. Scope and Binding

The language uses **lexical scope**. Every block (`graph` / `fn` body, the
branches of an `if` statement or `if` expression, `for` body) is a scope, and
a name bound in a block is not visible outside that block.

- Binding is only `let name [: type] = expr;`. Only a binding declared with
  `let mut name [: type] = expr;` may be the target of an assignment statement
  `name = expr;` (below). If the assignment target is undefined or is not a
  `let mut`, it is CCP0107.
- The type annotation of a `let` is optional. If present, assignability with
  the right-hand side is checked (CCP0301), and the binding's type becomes the
  annotation side. If absent, it is inferred from the right-hand side.
- The right-hand side is evaluated before the binding, so the same name can be
  referenced (`let x = x + 1;` refers to the old `x`).
- `let` always binds in the target block. Even if an outer binding with the
  same name exists, it is merely **shadowed**, never updated. Rebinding in the
  same block (of the form
  `let latent = ...; let latent = KSampler(..., latent_image = latent);`)
  replaces the binding in the same block. Rebinding that changes the type is
  also possible.
- To bring a value dependent on a condition outside a branch, use an `if`
  expression (§5.2). A name bound in the branch of a standalone `if` statement
  does not leak outside the branch, and does not update an outer binding either
  (it has no implicit side effects).
- The `for` body is a **new scope on each iteration**. A name bound in the body
  is visible neither in the next iteration nor after the loop. The loop
  variable is bound at the head of the body scope.
- **Accumulation (mutable binding)**: accumulation across iterations is written
  with `let mut` and assignment statements (in the Rust style). An assignment
  updates the nearest visible `let mut` binding (it may also be written from an
  `if` / `for` branch). The binding's type is fixed at declaration, and the
  assigned value is checked for assignability (CCP0301). Assignment to a
  parameter, a `const`, or an ordinary `let` is CCP0107.

  ```chanpuru
  let mut last = img.image;
  for factor in [1.5, 2.0] {
      last = scale_by(img = last, factor = factor);
      n.SaveImage(images = last, filename_prefix = f"scaled_{factor}");
  }
  ```

  List accumulation is written with concatenation `+` (`acc = acc + [elem];`.
  Constant lists are folded, and a list containing handles becomes a joined
  value. Element types must be unifiable).
- The block of a `graph` / `fn` body is the declaration scope. Parameters are
  bound at the head of the declaration scope (they can be shadowed by a `let`
  in the body).
- Declaration names can be forward-referenced throughout the file. Duplicate
  declarations and parameters are CCP0206. Declarations in other files can be
  referenced only via the modules (`use`) of §11, and cannot be pulled in by a
  bare name.
- A default-value expression can reference parameters preceding it and
  declared names (parameters are bound in order, so later parameters cannot
  be referenced).

### 4.1 `const` (File-Scope Immutable Constants)

There are no mutable global variables. Values shared within a file are
expressed with immutable `const`:

```chanpuru
pub const CKPT = "v1-5-pruned-emaonly.safetensors";
const STEPS: int = 28;
```

- Declared with `const name [: type] = expr;`, and can be referenced from all
  declarations in the same file. Because they are evaluated in declaration
  order, only a **`const` declared before it** can be referenced. Across
  modules, constants of dependency modules are evaluated before the importing
  module's constants, so `pub const` can also be used in other `const`
  initializers via a qualified reference.
- The initializer expression must be a compile-time constant (CCP0314).
  Operations on constants and pure return values of an `fn` called with constant
  arguments can also be used. Node outputs and `param` cannot be used.
- The type annotation is optional (assignability is checked with CCP0301). If
  there is no annotation, it is inferred from the initializer expression.
- A local `let` or parameter with the same name takes precedence (shadowing).
  Duplication of a `const` name with a declaration name, a `use` alias, or
  another `const` is CCP0206.
- `pub const` can be used from other modules by qualified reference
  `mod.NAME` (§11.3). A qualified reference to a non-`pub` `const` is CCP0205.
  A reference to a constant that does not exist in the module is CCP0202.
- A `const` is invariant across recompilation with runtime input values, and
  eliminates the need to plumb it through parameters for each declaration.

Long default values (e.g. prompts) can be kept in a file-scope `const` and
referenced from graph parameter defaults; the parameter may have the same name
as the constant (the default expression sees the constant before the parameter
is bound):

```chanpuru
const prompt: str = r#"
masterpiece, best quality, very long text ...
"#;

pub graph txt2img(prompt: str = prompt, seed: seed = random) -> Image { ... }
```

Constants exported with `pub const` can be imported as `int` / `str` / `float`
values and used in defaults or in other `const` initializers:

```chanpuru
// my_libs/prompts.chanpuru
pub const BASE_PROMPT: str = "masterpiece, best quality";
pub const BASE_SEED: int = 42;
```

```chanpuru
use my_libs.prompts as p;

const FULL_PROMPT: str = p.BASE_PROMPT + ", sharp focus";

pub graph txt2img(prompt: str = p.BASE_PROMPT, seed: int = p.BASE_SEED) -> Image { ... }
```

#### `include_str("...")` (Embedding a Text File)

`include_str("<relative path>")` embeds the UTF-8 text of another file as a
`str` constant (issue #62). The path is resolved relative to the directory of
the `.chanpuru` file containing the call (not the entry file and not the
working directory), and is read at load time by the project loader, so the
embedded text behaves exactly like a string literal everywhere (a `const`
initializer, a parameter default, a node argument, ...).

```chanpuru
const BASE_PROMPT: str = include_str("prompts/base.txt");
```

- The path must be a single string literal naming a relative path. Absolute
  paths, and paths that escape the containing file's directory (such as
  `../secret.txt`), are rejected. The file must be UTF-8 text of at most
  1 MiB. Any failure (missing file, invalid form, oversize, non-UTF-8) is
  CCP0204.
- `include_str` is a built-in name and cannot be redefined. In single-file
  analysis (no project files on disk, e.g. the browser WASM editor without a
  project directory) it cannot be resolved and is diagnosed as CCP0204;
  open the file as part of a project to use it.
- `--workflow` source bundling includes only `.chanpuru` module files, so an
  included text file is not restored by `comfyc extract`; keep it next to the
  `.chanpuru` file. (The compiled workflow itself contains the embedded
  string values, so it remains runnable as-is.)

## 5. Constant Evaluation

### 5.1 Principles

An expression whose value is determined at compile time is called a
**constant**. Constness is derived from the expression and environment.
- Literals, constants bound with `let`, loop variables (iteration values), and
  default-value expressions are constants.
- Binary and unary operations on constants, constant-string concatenation,
  constant lists, and pure return values of an `fn` called with constant
  arguments are folded to constants.
- Parameter references, node outputs, and field selection are not constants.
  However, a parameter reference with a declared default may be used in a
  constant-required context, where it is evaluated at that default (at the input
  value at run time) (§5.2).
- Placing a non-constant expression in a constant-required context is CCP0314.

Constant arithmetic: for `int` operands, `/` is truncation toward zero and `%`
is a remainder whose sign follows the divisor. If either side is `float`, it is
promoted to floating point. Division by zero, integer overflow, and non-finite
floating-point numbers are CCP0316.

### 5.2 Constant-Required Contexts

The iteration target of a `for` loop (which must be a constant list), both
sides of a range expression, the condition of an `if`, f-string interpolation,
string concatenation `+`, comparison and logical operations, and type range bounds.

#### Parameter References in Constant-Required Contexts

A graph param with a default value (all types) may be written in a
constant-required context as an exception to the constant requirement (e.g.
an `if` condition, a `for` iteration count or range, constant arithmetic,
f-string interpolation, `.len`, indexing). Check and the editor evaluate it at
the declared default, so compilation deterministically produces exactly one
graph; at run time the defaults are replaced by the input `values` and the
source is recompiled on every run, so the structure (taken branch, iteration
count, generated strings, ...) follows the input values. The old bool-toggle
`variants` pre-enumeration (including its combination-count limit) is retired.
For details, see [`agent/design/13-compile-per-run.md`](../agent/design/13-compile-per-run.md) and
[`agent/design/03-json-format.md`](../agent/design/03-json-format.md) §4.

- Writable forms: `if flag`, `if !flag`, combinations of `a && b` / `||` / `==`
  / `!=`, comparisons such as `if count > 2`, and a `let` alias copying the
  param itself. Binding a compound expression to a `let` remains disallowed
  as a runtime operation (CCP0314). Using an `fn` call or a node output as a
  condition also remains disallowed as before.
- Using a param without a default value in a constant-required context is
  CCP0314 (it prompts you to add a default value).
- Branches are lexical scopes, and bindings inside a branch do not leak
  outside the branch (nor update an outer binding). To bring out a value
  dependent on the condition, use an `if` expression (below). Referencing a
  variable created only inside a branch after the branch is an error, because
  depending on the input values that branch may not be taken and the binding
  may not exist.

#### `if` Expression

`if` can also be used as an expression. `else` is required (`else if` chains
are allowed), each branch is a block, and the trailing expression becomes the
value:

```chanpuru
let latent = if hires {
    n.LatentUpscaleBy(samples = latent, upscale_method = "nearest-exact", scale_by = 1.5)
} else {
    latent
};
```

- The condition rules are the same as for an `if` statement (a compile-time
  constant, or a parameter reference as above). With a parameter condition,
  which branch is taken depends on the input values, so the types of both
  branches must be unifiable.
- With a constant condition, the type and constness are determined from the
  taken branch (the untaken branch is also checked for diagnostics).
- If a branch has no trailing expression, it becomes the unit type. Binding it
  with `let` is CCP0311, and combining it with a branch of mismatched type is CCP0301.
- An `if` expression may be placed where a value is wanted (binding, argument,
  trailing expression, etc.). A branch whose purpose is only a side effect is
  written as an `if` statement as before, and its value is discarded.

### 5.3 Runtime Arithmetic

`+ - * / %` and unary `-` on numeric primitives may include runtime operands.
In that case they are lowered to a `ComfyMathExpression` node (if there are
only constants, they are folded). The built-in functions of `use math;` lower
in the same way. The semantics (truncating division, floor-mod) match constant
folding. The provided functions are as follows (arguments may be named or
positional. There are value-returning functions whose result type is determined
from the operands, and functions that always return float / always return int):

| Function | Arguments | Result | Notes |
|---|---|---|---|
| `add` / `sub` / `mul` / `div` / `mod` | `a`, `b` | int/float | Same semantics as the operators |
| `neg` / `abs` | `a` | Same type as input | |
| `min` / `max` | `a`, `b` | float if either is float | |
| `clamp` | `a`(value), `b`(lower bound), `c`(upper bound) | float if either is float | `min(max(a, b), c)` |
| `sqrt` / `pow` / `log` / `log2` / `log10` / `sin` / `cos` / `tan` | `a`(`pow` takes `a`, `b`) | Always float | CCP0316 if a constant is outside the domain |
| `floor` / `ceil` / `round` | `a` | Always int | `round` is ties-to-even (same as Python) |
| `gcd` / `lcm` | `a`, `b` (int only) | int | **Constant only**. A runtime operand is CCP0314 |

String `+` may also take runtime operands, and is lowered to a
`StringConcatenate` node (CCP0503 if not in the schema). However, f-string
interpolation (§5.5) remains constant-only; to create a runtime string, use
`+` concatenation or the built-in functions of `use string;`. Comparison and
logical operations remain constant-only (runtime lowering is not performed).

The built-in functions of `string` fold when their operands are constant, and
when they include runtime operands they are lowered to the corresponding
`comfy_extras.nodes_string` node (CCP0503 if not in the schema). The semantics
match the Python implementation of the lowered-to node (`substring` is a
Python slice, `length` is a code-point count, and the `mode` of
`trim`/`convert_case` is against the node's vocabulary).

| Function | Arguments (`str`/`int`/`bool` are types) | Result | Notes |
|---|---|---|---|
| `concat` | `string_a: str`, `string_b: str`, `delimiter: str = ""` | str | Same as `+` |
| `format` | `f_string: str`, `values: list<str>` (literal required) | str | Placeholders are `{a}` to `{z}`. With a format specifier, it lowers to a node. No runtime conversion of booleans or numbers (**strings only**) |
| `substring` | `string: str`, `start: int`, `end: int` | str | Python slice (negative indices allowed) |
| `length` | `string: str` | int | Code-point count |
| `trim` | `string: str`, `mode: str = "Both"` | str | `mode` is `Both`/`Left`/`Right` |
| `convert_case` | `string: str`, `mode: str = "lowercase"` | str | `mode` is `UPPERCASE`/`lowercase`/`Capitalize`/`Title Case`. `Title Case` is not folded even when constant, and lowers to a node |
| `replace` | `string: str`, `find: str`, `replacement: str` | str | |
| `contains` | `string: str`, `substring: str`, `case_sensitive: bool = true` | bool | |
| `compare` | `string_a: str`, `string_b: str`, `mode: str = "Equal"`, `case_sensitive: bool = true` | bool | `mode` is `Equal`/`Starts With`/`Ends With` |
| `join` | `values: list<str>` (literal required), `delimiter: str = ", "` | str | Even if elements are runtime values, it lowers to a concatenation chain. A runtime list param is CCP0314 (its length is not determined at compile time) |
| `regex_match` | `string`, `regex_pattern`, `case_insensitive=true`, `multiline=false`, `dotall=false` | bool | Always lowers to a node (no constant folding). The pattern is a Python regular expression |
| `regex_extract` | `string`, `regex_pattern`, `mode="First Match"`, `case_insensitive=true`, `multiline=false`, `dotall=false`, `group_index=1` | str | As above. `mode` is `First Match`/`All Matches`/`First Group`/`All Groups` |
| `regex_replace` | `string`, `regex_pattern`, `replacement`, `case_insensitive=true`, `multiline=false`, `dotall=false`, `count=0` | str | As above |

A constant `mode` not in the vocabulary is CCP0306. A `values` of
`format`/`join` that is not a list literal is CCP0314.

### 5.4 seed

A value of type `seed` is one of `random`, `fixed(expr)`, or `increment(expr)`.
The argument of `fixed` / `increment` must be exactly one compile-time integer
(built-in functions, §6).

### 5.5 f-string

Only a constant expression may be written in an interpolation `{expr}`
(CCP0314). Literal braces are written as `\u{7b}` / `\u{7d}`. Because the
interpolated expression is re-parsed as a trailing expression, the grammar is
limited to the range of Expr. There are no format specifiers.

## 6. Calls

### 6.1 Named Arguments

- **Only built-in functions accept positional arguments**: the functions of
  `math` / `string`, `fixed`, and `increment`. Every other call (nodes, user
  `fn` / `graph`, methods) takes named arguments only, and a positional
  argument is CCP0106.
- A node call is only the qualified form `alias.ClassName(name = value, ...)`.
  Calling by bare class name is CCP0203. The alias is bound by a `use` declaration.
- Argument order has no meaning. Duplicate specification is CCP0305, an unknown
  input name is CCP0304, and a missing required input is CCP0303.
- An unspecified parameter of a user function is filled in with its default
  value, and if there is no default value it is CCP0303.

### 6.2 Passing Values to Node Inputs

| Input kind | Constant | Runtime value |
|---|---|---|
| Widget input (primitive / combo) | The value itself (range and enum are also checked) | Link |
| Socket input | A node to link is required (a constant is not given PrimitiveNode-like treatment, with a CCP0606 warning) | Link |
| Autogrow input | Constant list (length and elements are checked) | List literal (elements may be runtime values). A runtime `list<T>` parameter or other such "value" is CCP0314 (it cannot be expanded because its length is not determined at compile time) |

A flat `int` parameter can be connected to a widget input as-is (the range is
handled on the recipe parameter schema side).

### 6.3 Members

The names that may be written after `.` are determined by the receiver's type.

| Receiver | Member |
|---|---|
| Record (result of a multi-output node, record-typed value) | Field name (case-insensitive match). CCP0313 if it does not exist |
| `color` value | `.to_str(fmt = ...)` and `.to_int(fmt = ...)` (§7.3) |
| `int` / `float` | `.to_int()` / `.to_float()` / `.to_str()` (no arguments. `.to_str()` is compile-time constants only) |
| `seed` | `.to_int()` |
| `list` / `str` / tuple | `.len` (compile-time constant lengths only. A runtime value is CCP0314) |
| Other | No members (CCP0313) |

Numeric conversion is folded if constant. Runtime `int`↔`float` conversion and
seed→int are lowered as result-slot selection of a `ComfyMathExpression`
(float→int truncates toward zero). There is no core node for runtime
numeric→string conversion, so a non-constant `.to_str()` is CCP0314.

The subscript `base[expr]` can be used only on `list` / tuples. The subscript
must be a compile-time constant integer (a runtime subscript is CCP0314;
a negative subscript is also CCP0313 as out of range). Positional access
`.0` / `.1` on a record (including the result of a multi-output node) also
refers to fields in declaration order. An out-of-range position or subscript
is CCP0313.

Methods have no identity wrapper such as `.get()`. Because method names
(`to_str` / `to_int`) are resolved by the receiver's type, a same-named member
cannot be called as a namespace class.

## 7. Graph Parameters and UI

### 7.1 Parameter Types

`graph` parameters become holes in the recipe. The types that may be declared
are primitives, `color`, `seed`, `DynamicEnum`, user-declared enum types
(§3.6), `list<T>` (T is a parameter-capable type), and `Unchecked<T>`.
Socket types, records, and tuples are CCP0315. There is no such restriction
on `fn` parameters.

Consecutive comment lines immediately preceding a `graph` declaration (`//` /
`///`. Attribute lines may intervene) are taken in as the recipe's
`meta.description`. A comment interrupted by a blank line or another code line
does not become a description (for details, see design/03 §4).

### 7.2 Default Mapping

If there is no hint (`@ui`), the control kind is determined solely by the
declared type (no inference is performed):

| Declared type | Control |
|---|---|
| `bool` | checkbox |
| `color` | Color picker |
| `list<color>` | Color swatches (one swatch per element) |
| `str` | Text |
| `DynamicEnum` / enum | select |
| `int` / `float` / `seed` | Numeric field (a range from the destination widget may still turn it into a slider in the descriptor; declare `@ui(slider, range = ...)` to pin the bounds, §7.4) |
| `list<T>` | List editor (an editor appropriate to the element type) |

Rendering of the color control is handled by the bundled plugin `color-picker`
(`recipes/widgets/color-picker.js`). In an environment without the plugin, it
falls back to a hex text input (design 10 §11).

### 7.3 Color

`color` is a primitive type. A value is written as a color string literal, and
is accepted as a `color` type **only if the constant string can be parsed as a
color** (common to all assignment positions: parameter defaults, `let`
annotations, arguments, etc.). The only parseable forms are `#rgb` /
`#rrggbb` / `#rrggbbaa`, `0xrrggbb` / `0xrrggbbaa`, and `rgb(r, g, b)` /
`rgba(r, g, b, a)` (with component validation); color names (`red`, etc.) are
not accepted. A constant that cannot be parsed is CCP0317 at all assignment
positions.

Conversion from `color` to string is only `.to_str(fmt = ...)` (there is no
implicit conversion). `fmt` is a constant string, one of `hex` (default) /
`hex_alpha` / `0x` / `0x_alpha` / `rgb` / `rgba` / `hsv` / `hsva`. Using
different formats for the same parameter is CCP0317.

To output as an integer, use `.to_int(fmt = ...)`. The return value is `int`,
and the format is one of `rgb24` (default, `0xRRGGBB`) / `rgba32`
(`0xRRGGBBAA`) / `argb32` (`0xAARRGGBB`). Mixing string formats and integer
formats for the same parameter is also a format conflict and becomes CCP0317
(because a recipe records only one format).

### 7.4 `@ui(...)` Hints

Writing `@ui(kind [, name = value])` immediately before a parameter overrides
the control kind. A hint is presentation information, not a type, and the
value's type remains the declared type.

| Kind | Required declared type | Meaning of the omitted form |
|---|---|---|
| `@ui(checkbox)` | `bool` | Same as the default in §7.2 |
| `@ui(toggle)` | `bool` | Checkbox alternative with switch display (on/off encoding is the same as checkbox) |
| `@ui(slider)` | `int` / `float` | Slider. Requires `range = min..=max` (CCP0317 without it) |
| `@ui(number)` | `int` / `float` | Numeric field (a `range = ...` may still bound the accepted values) |
| `@ui(text)` | `str` | Same as the default in §7.2 |
| `@ui(color)` | `color` | Same as the default in §7.2 |
| `@ui(color_chart)` | `list<color>` | Same as the default in §7.2 |
| `@ui(select)` | `DynamicEnum` | Same as the default in §7.2 |
| `@ui(file)` / `@ui(file, media = "image"\|"audio"\|"video"\|"file")` | `DynamicEnum` / `str` | File selection (the default media is `file`. Extensions are limited to the union of image, audio, and video extensions) |
| `@ui(file_list)` / `@ui(file_list, media = ...)` | `list<DynamicEnum>` / `list<str>` | List of files |
| `@ui(kind, step = positive literal)` | `int` / `float` | Explicit step for the number field / slider (issue #38). Overrides the widget's schema `step`; e.g. `@ui(slider, step = 8)` or `@ui(number, step = 0.1)` |
| `@ui(kind, range = min..max \| min..=max)` | `int` / `float` | Accepted value range for the parameter (issue #60; replaces the abolished refined types, §3.3). Bounds must be numeric literals (negative allowed); `..` is exclusive at the upper end (for `int` the effective maximum is one less). The slider bounds in the descriptor are the intersection of this range and the destination widget's schema range. A default outside the range is CCP0307, and a run value outside it is rejected with the parameter name |
| `@ui(textarea)` | `str` | Multiple-line text |
| `@ui(commentable_textarea)` | `str` | Multi-line text area with a breakpoint-like toggle gutter: click a line number to enable/disable that line; inactive lines are removed from the value at run time (issue #32) |
| `@ui(radio)` | `DynamicEnum` | Segmented radio-button group |
| `@ui(tags)` | `list<str>` / `list<DynamicEnum>` | Chip input (add/remove) |
| `@ui(custom, plugin = "<id>", ...)` | Any graph parameter type | User-defined widget (generate-side JS plugin) |

A kind/type mismatch, an unknown kind or argument, an invalid `media` value,
or a duplicate `@ui` is CCP0317. `@ui` can be attached only to `graph`
parameters (on an `fn` parameter it is CCP0317, and in a `let` statement it is
CCP0209). `@ui(step = ...)` accepts only a positive numeric literal and is valid
only for `int` / `float` parameters. `@ui(range = ...)` likewise accepts only a
range of numeric literals and is valid only for `int` / `float` parameters;
`@ui(slider)` requires it. A file default value must match the media's
extensions (CCP0317).

`@ui(custom, ...)` is a user-defined widget, and its design is in
[`agent/design/10-custom-widgets.md`](../agent/design/10-custom-widgets.md). Key points:

- `plugin` is required, and must be a string constant in id format
  (`[a-z0-9][a-z0-9_-]{0,63}`).
- Named arguments other than `plugin` are JSON-ified as `options` to the
  plugin. The only values that may be written are constant literals (strings,
  numbers, booleans, lists, records, negative numbers); a variable reference,
  an expression, or a duplicate name is CCP0317. `media` is also treated as a
  normal option name.
- There is no restriction by declared type (any type declarable as a graph
  parameter is allowed).
- The value is always a recipe-level value of the declared type, and the
  prompt / workflow form does not change. In an environment without the plugin,
  a fallback input that allows direct editing of the value is used.
- Only plugins that the user has deliberately installed into the plugin
  directory (`widgets/<id>.js`) are executed. A plugin is not embedded into
  a recipe artifact (issue #40 retired recipe.json).

```chanpuru
pub graph g(
    @ui(checkbox) outline: bool = true,
    tint: color = "#ffffff",
    @ui(file, media = "image") src: DynamicEnum = "photo.png",
    @ui(slider, range = 0.0..=1.0) level: float = 0.5,
) -> Image { ... }
```

## 8. Attribute Registry

| Attribute | Target | Arguments | Meaning |
|---|---|---|---|
| `@bypass(if = constant expr)` | Statement (node call statement) | `if` required | When constant-true, pass same-shaped inputs through unchanged (shape is checked by type checking) |
| `@mute(if = constant expr)` | Statement | `if` required | When constant-true, do not generate the node |
| `@no_cse` | Statement | None | Exclude from CSE merge targets |
| `@limit(unroll = integer)` | `for` statement | `unroll` (non-negative integer required. The upper bound is clamped to 256) | Expansion limit for that `for` |
| `@ui(...)` | `graph` parameter | §7.4 | UI hint |
| `@subgraph` | `graph` declaration | None | Build a non-Run-shaped graph as a ComfyUI subgraph workflow: expose the return value's node output(s) on the workflow boundary instead of requiring a sink call (issue #33) |
| `@allow(CCPxxxx, ...)` | Statement / declaration | Diagnostic codes as positional arguments | Suppress type-checking diagnostics (below) |

An attribute name not in the registry, and an attribute at a wrong target
position, are CCP0209. Argument validation is performed by type checking
(`@ui`) or lowering (`@bypass` / `@mute` / `@limit`), per attribute.

`@allow` suppresses type-checking diagnostics of the specified codes in the
following statement (including nested ones) or the entire declaration body.
Arguments are only a diagnostic code of the form `CCP` + 4 digits (an invalid
argument is CCP0209). Suppression is limited to type-checking-layer diagnostics
(lowering-layer diagnostics are excluded). Example: to compile despite a
missing required sub-input with no default value, attach `@allow(CCP0508)`
(the risk of failure at server execution time is the user's responsibility).

## 9. Diagnostic Codes

| Code | Meaning |
|---|---|
| CCP0101 | Unexpected token (old spellings, including the two former attribute forms, are also here) |
| CCP0102 | Missing closing bracket |
| CCP0103 | String literal not closed / invalid escape |
| CCP0104 | Malformed numeric literal (including `_` position and integer overflow) |
| CCP0106 | Argument form violation (positional argument to a non-built-in, named argument to a built-in, etc.) |
| CCP0107 | Assignment target undefined, or not a `let mut` binding |
| CCP0108 | Missing `;` (statement terminator) |
| CCP0109 | Expression nesting too deep (bracket / unary / operator-chain depth over 256; split with `let` bindings) |
| CCP0201 | Undefined variable |
| CCP0202 | Undefined node class / function |
| CCP0203 | Undefined namespace / unqualified node call |
| CCP0204 | Module not found / module cannot be read in single-file mode (§11) |
| CCP0205 | Access from another module to a non-`pub` declaration (§11) |
| CCP0206 | Duplicate name definition |
| CCP0208 | Recursive call of a declaration (direct / mutual) |
| CCP0209 | Unknown attribute / attribute argument |
| CCP0301 | Type mismatch (binding / return value) |
| CCP0302 | Argument type mismatch / parameter default type mismatch |
| CCP0303 | Missing required argument |
| CCP0304 | Unknown argument name |
| CCP0305 | Duplicate argument specification |
| CCP0306 | Enum value not among candidates |
| CCP0307 | Numeric value / length out of range |
| CCP0308 | `int` and `float` mismatch |
| CCP0310 | Return type mismatch / missing trailing expression |
| CCP0311 | Use of a unit value (result of a node with no output) |
| CCP0313 | Nonexistent field / method |
| CCP0314 | Expression must be constant |
| CCP0315 | Type cannot be declared as a `graph` parameter |
| CCP0316 | Constant evaluation failure (division by zero, overflow, non-finite, oversized `str`/`list` concatenation result) |
| CCP0317 | `@ui` hint inconsistent with type/default / color format conflict |
| CCP0318 | Unknown type constructor / wrong combination of base and type arguments |
| CCP0401 | `graph` with no output node |
| CCP0402 | Unreachable node (warning) |
| CCP0403 | Unused binding (warning. Names starting with `_` are suppressed) |
| CCP0404 | Compile-time expansion limit exceeded (`for` unroll limit, or the total expansion budget) |
| CCP0501 | Schema loading failure (CLI) |
| CCP0502 | Emit failure (generic code on the Web side) |
| CCP0503 | A node in use is not in the schema |
| CCP0504 | Deprecated node (warning) |
| CCP0505 | Value check skipped due to a dynamic combo (warning) |
| CCP0508 | Required sub-input of the selected DYNAMICCOMBO choice missing (suppressible with `@allow`) |
| CCP0509 | DYNAMICCOMBO key is non-constant, so sub-inputs cannot be checked (warning) |
| CCP0510 | DYNAMICCOMBO sub-input does not belong to the selected choice |
| CCP0511 | DYNAMICGROUP row count out of range / required field missing / single-value specification |
| CCP0601 | Connection to a `*` (any) type (warning) |
| CCP0606 | Constant to a socket input (warning) |

## 10. Graph Semantics

- `graph` is the entrypoint. Its parameters become holes in the recipe, and
  every reference in the body refers to the same hole (replaced at runtime).
- `fn` is a helper that is inline-expanded at compile time (`graph` can also
  be called from another declaration. In that case it is also inline-expanded).
- An `fn` returning multiple values annotates a record type and constructs it
  with a record literal
  (e.g. `fn load(f: DynamicEnum) -> {image: IMAGE, path: str} { {image: ..., path: f} }`).
  A node's multi-output record can also be returned as-is. However, a record
  type cannot be declared as a `graph` parameter (CCP0315).
- A call to an output node becomes a root of the graph. An output node inside
  an `fn` also counts as a root of the caller after inline expansion. A branch
  not taken under a constant condition, and an empty `for` body, are not counted.
- If a `graph` has no root at all, it is CCP0401. A trailing expression alone
  is not sufficient, unless the declaration is marked `@subgraph` (§8) and the
  trailing expression is a node output (or a list / tuple / record of them):
  such a graph is emitted as a UI-format `definitions.subgraphs` workflow whose
  boundary output carries the return value, so it can be inserted into another
  ComfyUI workflow as a subgraph or debugged as a function.
- A node id is deterministically created from the declaration name and lexical
  path (`txt2img/KSampler#1`, etc.).
- CSE: nodes whose resolved inputs are equal, including constants and link
  targets, are merged into one (enabled by default, disabled with `@no_cse`).
  Nodes containing parameters are not merged.
- `for` expands up to its limit (default 256, `@limit(unroll = N)`).

## 11. Modules and Shared Libraries (Multiple Files)

A mechanism for splitting declarations across multiple files for reuse. The
compilation unit is a single entry file, and all dependency modules are loaded
and type-checked and inline-expanded (files are never read at runtime).

### 11.1 Interpretation of `use`

Interpretation of a `use` path is as follows:

| Path | Meaning |
|---|---|
| `comfy.nodes` (`comfy.*`) | Built-in namespace. The contact point to all node classes in the server schema, including not only ComfyUI core nodes but also nodes of custom node packs (not a curated selection of official nodes). Other names under `comfy.*` are CCP0203 |
| `math` / `string` | Language-standard built-in namespaces (compiler built-in functions. §5.3). Not resolved from files |
| Other (`image_ops`, `lib.filters`, etc.) | User module (§11.2) |

- Everything under `comfy.*` and the bare reserved names `math` / `string` are
  reserved namespaces, and cannot be used as user module names (anything under
  a reserved name, such as `math.foo`, is also CCP0203).
- Calls to a module are qualified only: `ops.scale_by(img = ..., factor = 2.0)`.
  A bare name refers only to declarations in the same file. The argument rules
  (§6.1) are common to nodes and user functions, and positional arguments cannot
  be used.
- If the alias is omitted, the final element of the path becomes the alias
  (`use image_ops;` → `image_ops.…`).
- The built-in node namespace can also be used fully qualified without an alias:
  `comfy.nodes.LoadImage(image = "example.png")`. An alias (`use comfy.nodes as n;`)
  is just a shorter way to write the same calls (`n.LoadImage(...)`).

### 11.2 Module Resolution

A dot-separated path `a.b.c` is resolved to a `.chanpuru` file in the
following order (for each search root, `<root>/a/b/c.chanpuru` and
`<root>/a/b/c/mod.chanpuru` are matched):

1. Directory of the importing file (the file that wrote the `use`)
2. Directory of the entry file
3. Directories specified with `--lib-path <dir>` (in specification order),
   followed by the directories of the `$COMFYC_LIB_PATH` environment variable
   (OS path separator)

- If it cannot be resolved, CCP0204 (with a position indicating which `use` in
  which file).
- Even if the same file is pointed to by multiple spellings (e.g. `image_ops`
  as a sibling and `lib.image_ops` relative to the entry), it is loaded only
  once as the same module (identity is judged by normalized path).
- Even if there is a cycle in dependencies between modules, loading itself is
  possible, but a cycle of recursive declaration calls is CCP0208 as before.

### 11.3 Visibility (`pub`)

- Only declarations marked `pub` (`pub fn` / `pub graph`) can be called from
  another module. `pub const` can be used as a value by qualified reference
  (`lib.CKPT`) (§4.1).
- A call from within the same file does not depend on the presence of `pub`
  (bare call).
- Calling a non-`pub` declaration from another module is CCP0205. Calling or
  referencing a name that does not exist in the module is CCP0202 (with a list
  of available `pub` declarations / constants).
- Another module's `pub graph` can also be called. In that case it is
  inline-expanded as a helper (§10). Conversely, a library file can be compiled
  directly and its `pub graph` used as the entry (`--graph`, see below).

```chanpuru
// lib.chanpuru (library side)
fn clamp(x: float) -> float { x }          // this file only
pub fn scale_by(img: Image, factor: float) -> Image { ... }
```

```chanpuru
// app.chanpuru (entry side)
use lib as lib;
let a = lib.scale_by(img = img, factor = 2.0);   // ok (pub)
let b = lib.clamp(x = 1.0);                       // CCP0205 (private)
```

### 11.4 Distribution of Shared Libraries

- A library is distributed as-is as a group of `.chanpuru` files (there are no
  build artifacts). The consumer adds its directory to `--lib-path` (or
  `$COMFYC_LIB_PATH`), or copies it into the project and imports it as a
  relative module.
- If a library depends on another library, either distribute the dependency
  together, or the consumer must put both on the search path (transitive
  dependencies are loaded automatically).
- There is no re-export syntax. To present a dependency's `pub fn` as your own
  public API, write a wrapper `pub fn` (e.g.
  [examples/multi_file/pipeline.chanpuru](../../../examples/multi_file/pipeline.chanpuru)).

### 11.5 Relation to Compilation

- Type checking and diagnostics are displayed per file (a diagnostic's position
  is in the original file).
- A node id is generated based on the entry's graph name (a library declaration
  name never leaks).
- Entry selection: when omitted, the first `graph` declaration in the entry
  file. When `--graph <name>` is specified, a dependency module's `pub graph`
  can also be selected.
- `--workflow` source bundling also includes dependency modules
  (relative path + full text). `comfyc extract` writes the entry and modules
  back in their original layout ([03-json-format.md](../agent/design/03-json-format.md) §3.3).
- Use from IDE / Web:
  - **LSP**: Dependency modules are resolved using the document's real file
    path as the entry, and diagnostics are published to each file's URI.
    Search roots are the document's directory, the workspace root, and
    `$COMFYC_LIB_PATH`. Completion, hover, and definition jump remain
    single-file analysis (cross-module definition jump is unsupported).
  - **Web editor**: Only when a project directory is determined, the edit buffer
    is resolved as that directory's entry (the equivalent of
    `<dir>/<graph name>.chanpuru`). The directory can be specified at startup
    with `--project-dir` / `$COMFYC_PROJECT_DIR`, and at runtime with
    `POST /api/project` or the Editor's Project input (referencing a module
    without specifying it is CCP0204). Diagnostics are also returned for
    dependency files, with the file name. Additional search paths are
    `--lib-path` / `$COMFYC_LIB_PATH` / the `libPaths` of `POST /api/project`.
  - `comfyc fmt` operates per file (each module is formatted individually).

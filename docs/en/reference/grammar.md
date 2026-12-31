# Grammar (EBNF) and Lexical Rules

Syntactic authority lies with the lossless CST builder. The AST is a lowering of the CST, and
the EBNF in this document defines the accepted range (except for items diagnosed under the recovery rules in §6).

## 1. Lexical Rules

Whitespace (space / tab / CR / LF) and comments are **trivia** and are not significant tokens.
Newlines are not significant (statement boundaries are determined by the rules in §5). A BOM (U+FEFF) at the start of the file is trivia.

A comment runs from `//` to the end of the line. `///` (doc comments) are also treated as ordinary comments.

### 1.1 Keywords and Identifiers

An identifier is `[A-Za-z_][A-Za-z0-9_]*` (ASCII only).
The following spellings are keywords and are lexed as keywords in positions where they cannot be used as identifiers:

```
pub  use  as  graph  fn  let  mut  for  in  if  else  const  enum  true  false
```

However, in **positions where a name is allowed** (field names, argument names, attribute names, type names), keyword spellings can also be used as names
(for example, `if` in `@bypass(if = true)`). However, `true` / `false` cannot be used even in name positions.
Binding positions (declaration names, parameter names, `let` names, loop variables, `use` aliases) allow identifiers only.
In a `use` with `as` omitted, the last element of the path becomes the alias.

### 1.2 Literals

| Kind | Spelling | Notes |
|---|---|---|
| Integer | `Digit { Digit \| "_" Digit }`, or `0x` / `0X` + hex digits | Decimal or hexadecimal. `_` only between digits (`1_` is invalid, CCP0104) |
| Floating point | Integer part with at least one of a fractional part (`.` Digit…) or an exponent part (`e`/`E` [sign] Digit…) | `1.` is invalid (integer + `.`), `.5` is invalid (does not start with `.`). `1e3` is floating point |
| String | `"…"` | Cannot contain a literal newline (CCP0103). Escapes are in §1.3 |
| Raw string | `r` `#`* `"` … `"` `#`* | No escapes. Literal newlines allowed. The terminator is a quote followed by the same number of `#` as the opening |
| f-string | `f"` … `"` | Same lexical rules as ordinary strings. `{expr}` is interpolation (language §5.5) |
| Boolean | `true` \| `false` | Capitalized spellings are not lexed |

`f` and the quote must be adjacent (`f "..."` is an identifier and a string).
Numeric `_` is validated at the lexical layer, and violations become CCP0104.

### 1.3 String Escapes

The escapes available in ordinary strings and f-strings are as follows. An invalid escape is CCP0103.

```
\n  newline          \r  carriage return  \t  horizontal tab  \0  null
\\  backslash        \"  quote            \'  single quote    \u{HEX}  Unicode code point
```

Raw strings have neither escapes nor interpolation.

### 1.4 Symbols

```
( ) { } [ ] , : ; . .. ..= = == != < <= > >= -> + - * / % ! && || @
```

A lone `#` is not lexed in the form of an attribute (except inside raw strings).
A lone `|` and `|>` are not accepted as lexemes and are subject to diagnostics.

## 2. Grammar (EBNF)

```ebnf
File       := { Item }
Item       := UseDecl | Decl | ConstDecl | EnumDecl

UseDecl    := { Attr } "use" Path [ "as" Ident ] ";"
Path       := Ident { "." Ident }

ConstDecl  := { Attr } [ "pub" ] "const" Ident [ ":" Type ] "=" Expr ";"

EnumDecl   := { Attr } [ "pub" ] "enum" Ident "{" [ Ident { "," Ident } [ "," ] ] "}"
             (* named enum type (language §3.6). At least one variant is required;
                an empty body is a CCP0101 syntax error *)

Decl       := { Attr } [ "pub" ] ( "graph" | "fn" ) Ident Params [ "->" Type ] Block
Params     := "(" [ Param { "," Param } [ "," ] ] ")"
Param      := { Attr } Ident ":" Type [ "=" Expr ]

Attr       := "@" Ident [ "(" [ Arg { "," Arg } [ "," ] ] ")" ]
Arg        := [ Ident { "." Ident } "=" ] Expr
                                       (* whether named or positional is per the calling rules, language §6 *)
                                       (* keyword spellings are also allowed in name positions *)
                                       (* dotted names are reserved for DYNAMICCOMBO sub-inputs and
                                          DYNAMICGROUP row fields (language §3.2).
                                          Segments may be names or integers (row indices) *)

Block      := "{" { Stmt } [ Expr ] "}"        (* [Expr] only in declaration bodies and `if` expression branches (§6) *)
Stmt       := { Attr }
              ( "let" [ "mut" ] Ident [ ":" Type ] "=" Expr ";"
              | Ident "=" Expr ";"        (* assignment statement. `let mut` bindings only (language §4) *)
              | "for" Ident "in" Expr Block
              | "if" Expr Block [ "else" ( Block | IfStmt ) ]
              | Expr ";" )
IfStmt     := "if" Expr Block [ "else" ( Block | IfStmt ) ]
```

Type:

```ebnf
Type       := "(" [ Type { "," Type } [ "," ] ] ")"        (* tuple type. (T) is a parenthesized type, (T,) is a 1-element tuple *)
            | "{" [ FieldType { "," FieldType } [ "," ] ] "}"   (* record type *)
            | TypeName [ "<" TypeArg ">" ]
FieldType  := Ident ":" Type
TypeName   := Ident                                     (* single identifier. No dot-separated forms *)
TypeArg    := Type                                      (* generic type argument (list / Unchecked) *)
            | [ NumLit ] ( ".." | "..=" ) [ NumLit ]    (* range refinement (int / float) *)
            | "len" ( ">=" | "<=" ) NumLit              (* length refinement (str) *)
NumLit     := [ "-" ] ( IntLit | FloatLit )
```

Expressions:

```ebnf
Expr       := RangeExpr
RangeExpr  := BinExpr [ ( ".." | "..=" ) Expr ]        (* binds weakest *)
BinExpr    := Pratt binding (§4 table)
UnaryExpr  := ( "-" | "!" ) Expr(7) | PostfixExpr
PostfixExpr:= Primary { "." Name | "[" Expr "]" | "(" [ Arg { "," Arg } [ "," ] ] ")" }
Primary    := IntLit | FloatLit | StrLit | FStrLit | RawStrLit | BoolLit | Ident
            | "(" Expr ")"
            | "(" Expr "," [ Expr { "," Expr } [ "," ] ] ")"   (* tuple expression *)
            | "[" [ Expr { "," Expr } [ "," ] ] "]"
            | "{" [ Name ":" Expr { "," Name ":" Expr } [ "," ] ] "}"   (* record literal *)
            | IfExpr
IfExpr     := "if" Expr Block "else" ( Block | IfExpr )   (* `if` expression. `else` required *)
Name       := Ident | IntLit      (* keyword spellings are also allowed in field positions.
                                     Integers are positional access for tuples / records (`.0`) *)
```

Interpretation of `use` paths (`comfy.*` is the builtin namespace, everything else is a user module)
is defined by [language.md](language.md) §11. There is no `pub use` (re-export) syntax.

Syntax that does not exist: block expressions, lambdas,
assignment expressions (`a.b = 1`, `x = 1` bindings — see §5 and language §4),
open range expressions `..3`, the pipe operator `|>`, and multiple type arguments `Foo<A, B>`.
Indexing `a[0]` is constant indexing into a list / tuple only (runtime indexing is CCP0314, language §6.3).

## 3. Attributes

An attribute exists only in the single form `@name` or `@name(argument list)` (there is no `#[...]` form).
The registry in language §8 defines the meaning of attributes and their target positions.

## 4. Precedence

Binary operators are left-associative. Binding strengths are as follows (larger binds stronger).

| Binding strength | Operator | Notes |
|---|---|---|
| — | `..` `..=` (range) | Weakest. The right-hand side accepts all binary operations (`0..2 * 2` is `0..(2 * 2)`) |
| 1 | `\|\|` | |
| 2 | `&&` | |
| 3 | `==` `!=` | |
| 4 | `<` `<=` `>` `>=` | |
| 5 | `+` `-` | |
| 6 | `*` `/` `%` | |
| 7 | Unary `-` `!` | The operand is read at binding strength 7 (`-a * b` is `(-a) * b`) |
| 8 | `.` field / `()` call (postfix) | |

Parentheses are required when a range is used as an operand: `(0..3) * 2`.

## 5. Statement Termination Rules

A block is a sequence of statements and ends by the following rules:

- `let` statements and assignment statements end with `;`. (required)
- Expression statements end with `;`. (required)
- `for` statements and `if` statements end with the closing `}`. They take **no** `;`.
- `use` declarations and `const` declarations end with `;`. (required)
- A block's **trailing expression** (§6) takes no `;`. If a `;` is present, it is an expression statement and has no value.
- There are no empty statements. Consecutive `;`s or a `;` at the start of a statement are subject to CCP0108 diagnostics.

A missing `;` is diagnosed as CCP0108 (recovery: synchronize at the start position of the next statement).

## 6. Trailing Expressions

The blocks that may have a trailing expression are declaration body blocks (top-level `Block`s) and
the branch blocks of `if` expressions. Their last expression becomes a **trailing expression** only when it is immediately before the `}`,
not ending with `;`, and becomes the value of the block
(the declaration's value in a declaration body, the branch's value in an `if` expression branch).
`for` bodies and `if` statement branch blocks have no value, so even a final expression needs a `;` as an expression statement.

An expression with attributes does not become a trailing expression (attributes belong to statements).
A `for` statement is not an expression, so it cannot become a trailing expression. An `if` expression is an expression (Expr), so
it can also be written in trailing-expression position (when placed at the end of a declaration body, `else` is required).

## 7. Error Recovery

Grammar violations are diagnosed and recovered from as locally as possible:
a missing closing bracket is CCP0102, synchronization is performed mainly at `,` / `)` / `}`,
and a missing statement terminator (`;`) is synchronized at the start position of the next statement.
Even after recovery the tree is completed, and the original text is preserved in the CST (`text == source`).
Only input satisfying the EBNF in this document is accepted without diagnostics.

The formatter is an exception: against an AST obtained as a recovery form, it fills in CCP0108 (`;` missing)
and outputs the normal form. For other syntax errors, it does not format.

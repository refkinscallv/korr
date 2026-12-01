# From source to execution

[Internals index](README.md)

This page follows one program through Korr:

```korr
// no-check
fn total(prices)
    let sum = 0
    for p in prices
        sum += p
    return sum

print(total([3, 4, 5]))
```

```mermaid
flowchart LR
    T["main.krr<br/>text"] --> L["lexer<br/>tokens"] --> P["parser<br/>syntax tree"] --> R["resolver<br/>slots, checks"] --> C["compiler<br/>bytecode"] --> V["VM<br/>runs"]
    R -- "unknown name" --> E["error before anything runs"]
```

## 0. Starting up

`main.rs` starts a thread with a 512 MB stack and calls `cli::run`. For
`korr main.krr`, `cli::run_file` reads the file, `Interp::new` creates the runtime
(built-ins, modules, the register stack) and `Interp::run_main` compiles and runs
it. A bundled executable (made by `korr build`) takes another route at the very
start: `cli::bundle::read_bundle` finds the program appended to the executable and
runs that instead of reading arguments.

## 1. Lexer: text to tokens

`syntax/lexer.rs` reads the text character by character.

* **Indentation is syntax.** At the start of each line the lexer compares the
  indentation with a stack of open levels and emits `Indent` when it grows and
  one `Dedent` per closed level when it shrinks, plus `Newline` at the end of a
  statement. The parser then sees blocks like braces in other languages. Lines
  inside brackets `( [ {` do not end statements, so long calls can wrap.
* **Strings with `{...}`** become a `Template` token: a list of literal parts and
  token lists for the expressions inside the braces. `html"..."` sets a flag so
  the values are escaped later. `'single-quoted'` strings are raw (no escapes, no
  interpolation).
* Numbers allow `_` separators; comments (`//`, `/* */`) are dropped.

Errors here are `SyntaxError`s with the line and a hint, for example
`Unexpected ';'` with *"Korr does not use semicolons"*.

## 2. Parser: tokens to a syntax tree

`syntax/parser.rs` is a hand-written recursive-descent parser. Each statement
kind has a function (`fn`, `if`, `for`, `match`, `struct`, `impl`, `try`, ...).
Expressions use one function per precedence level, from loosest to tightest:

| Level | Operators |
|---|---|
| `expr` | `cond ? a : b` |
| `pipe` | `x \|> f(y)` (rewritten to `f(x, y)`) |
| `coalesce` | `a ?? b` |
| `or`, `and`, `not` | `or`, `and`, `not` |
| `comparison` | `== != < <= > >= in` |
| `range` | `a..b`, `a..=b` |
| `additive`, `multiplicative` | `+ -`, `* / %` |
| `unary` | `-x` |
| `power` | `a ** b` |
| `postfix` | calls, `.field`, `?.field`, `[index]`, method calls |
| `primary` | literals, names, lambdas, arrays, maps, comprehensions |

The result is the tree in `syntax/ast.rs`: `Stmt` and `Expr` nodes, each with a
line number for error messages.

## 3. Resolver: names to slots, mistakes to errors

`compiler/resolver.rs` walks the tree before anything runs. It keeps a stack of
function scopes, each with nested block scopes.

* Every variable gets a **slot number**, so the running program never looks a
  name up in a hash map.
* A name that does not exist is reported now, with a suggestion:
  `NameError: Undefined variable 'totl'` with the hint `did you mean 'total'?`.
* `const` reassignment, a name declared twice in one scope, `break` outside a
  loop and `return` outside a function are errors.
* `fn`, `struct` and `enum` declarations are **hoisted**: they can be used above
  the line that defines them.
* **Enums** are checked here: `Shape.Circl` (unknown variant, with a suggestion),
  `Shape.Circle(a, b)` in a pattern when the variant has one field, and a `match`
  on variant patterns that leaves a variant out without a `_` arm
  (`MatchError: This match does not handle Shape.Empty`).
* It records which variables are **captured** by inner functions; the compiler
  needs that to place them.

The output is the same tree with every name replaced by a resolved reference, and
a `ProgramInfo` with the number of global slots and the module's exports.

## 4. Compiler: tree to register bytecode

`compiler/mod.rs` turns each function into a `Proto` (`runtime/vm.rs`): a flat
list of instructions (`Op`), the line number of each, constants, and child
`Proto`s for nested functions.

Korr's VM is **register based**: an instruction names its operands directly
(`AddRR(dst, a, b)`) instead of pushing and popping a stack. Where a variable
lives is decided here:

| Variable | Lives in |
|---|---|
| local of a function | a register (slot number = register number) |
| local captured by an inner function | a shared cell (`Value::Boxed`), so both functions see changes |
| module-level variable used by functions | the module's global table |
| other module-level variable | a register, copied to the global table at the end so it can be exported |

The compiler emits **specialised instructions** for common patterns, because they
are much cheaper than the general ones:

| Source | Instructions |
|---|---|
| `sum += p` with integers | `AddRR` |
| `i < 10` in a condition | `JLtRI` (compare with a constant and jump) |
| `for i in 0..n` | `ForPrep` / `ForStep` with an integer counter |
| `for p in prices` | `IterInit` / `IterNext` |
| `total(xs)` where `total` is a known global | `CallGlobal` |
| `Point(x: 1, y: 2)` (named arguments, no spread) | `CallNamed`: values in consecutive registers |
| `s += t` | `AddRR(s, s, t)`; on strings it appends in place when `s` is the only owner |

An `enum` declaration becomes one `Enum` instruction that builds a map from
variant name to constructor (variants with fields) or instance (variants
without). Each variant is a struct type that remembers its enum (`variant_of`),
so `type()`, `is` checks and printing (`Shape.Circle(r: 2.0)`) know where it
belongs. A variant pattern compiles to `VariantPat` (is the value this variant
of this enum?) followed by one `FieldAt` per field, which reads the field by
position into a register for the nested patterns.

`try`/`catch` becomes `TryBegin`/`TryEnd` instructions that push and pop a
handler; a `finally` body is copied into every path that leaves the block
(normal end, `break`, `continue`, `return`).

There are 87 instructions; their definitions and comments are in the `Op` enum.
`korr disasm file.krr` prints the bytecode of every function in a file, with the
source line of each instruction:

```text
fn run(a)  registers: 4
     0  line 2    LoadInt(1, 0)
     1  line 3    IterInit(3, 0)
     2  line 3    IterNext(3, 2, false, 5)
     3  line 4    AddRR(1, 1, 2)
     4  line 4    Jump(2)
     5  line 5    Return(1)
```

## 5. The virtual machine

`runtime/vm.rs` runs the bytecode.

* All registers of all active calls live in **one `Vec<Value>`** (the register
  stack). A call pushes a `Frame` (the closure, the program counter, the base of
  its registers, where to put the result, active `try` handlers) instead of
  recursing on the Rust stack. Call depth is limited (`MAX_DEPTH = 2500`) and
  produces a `RecursionError`.
* The main loop, `Interp::run`, is split three ways:
  * **`fast_run`** runs register-only instructions (integer and float
    arithmetic, comparisons, jumps, loops, moves, array and map indexing, field
    reads) on a plain slice of registers. It never touches the interpreter
    state, so the Rust compiler can keep its variables in CPU registers. It
    returns at the first instruction it cannot handle.
  * the **hot arms** of `run` handle calls, returns and the rest of the frequent
    instructions, switching frames without leaving the loop;
  * **`slow_op`** handles everything rare (creating structs, imports, templates,
    errors).
* Every fast path falls back to the general implementation when its
  assumptions do not hold (a float where an int was expected, an overflow, an
  index out of range), and the general implementation produces the proper error.
  This is why fast paths can be aggressive without changing behaviour.

## 6. Errors

A runtime error is a Korr value (`Value::Error`) carried by `Flow::Throw`. When an
instruction fails, `handle_error` looks for a `try` handler in the current frame,
then pops frames one by one, adding `in f() called from line N` to the trace,
until a handler catches it or the program ends. `error.rs` prints it with the
source line and the hint.

## Adding an instruction

1. Add the variant to `Op` in `runtime/vm.rs`.
2. Emit it from `compiler/mod.rs`.
3. Execute it: in `fast_run` if it only needs registers, otherwise in `run` (hot)
   or `slow_op` (rare). A fast path must fall back to the general case.
4. Add a test to `tests/language_test.krr`, check the bytecode with
   `korr disasm`, and measure with `python3 bench/run.py` before and after.
   Watch the cases you did not touch too: adding code to `fast_run` can change
   how the Rust compiler lays out the whole loop (a 5 to 10% swing on unrelated
   cases was seen); rare paths belong in separate `#[inline(never)]` functions
   (see `set_field_fast`).

---

[Architecture](01-architecture.md) | [Internals index](README.md) | [Values and memory](03-values-and-memory.md)

# Korr documentation

**Simple to write. Safe to run. Ready to ship.**


| Guide | What you will learn |
|---|---|
| [1. Getting started](01-getting-started.md) | Install, first program, REPL, your first web project, reading errors |
| [2. Language guide](02-language-guide.md) | Every piece of syntax: variables, types, strings, collections, operators, loops, `match`, functions, structs, errors, modules, type annotations |
| [3. Standard library](03-standard-library.md) | Built-in functions, methods on str/array/map/numbers, and the `math`, `json`, `fs`, `os`, `time`, `encoding`, `crypto`, `html`, `http`, `db`, `log`, `re`, `path`, `csv` modules |
| [4. Full-stack web](04-web.md) | Routing, requests and responses, templates, forms, cookies, static files, testing, deployment |
| [5. CLI apps & the `korr` command](05-cli.md) | Command reference, writing tools, `korr test`, `korr build` |
| [6. Compiling the Korr binary](06-building.md) | Building from source, installing, cross-compiling, CI |
| [7. Node.js vs PHP vs Python vs Korr](07-comparison.md) | Feature-by-feature comparison, Korr's design choices, gaps and performance |
| [8. Extending Korr with Rust](08-extending-with-rust.md) | Writing native functions and modules |
| [9. Security model](09-security.md) | What Korr protects against and what is still your job |
| [10. Databases](10-database.md) | SQLite, PostgreSQL and MySQL/MariaDB: queries, parameters, transactions, type mapping |
| [11. Packages](11-packages.md) | `korr add`, `korr.json`, `korr.lock`, importing and publishing Git-based packages |

Editor support: the VS Code extension in [`editors/vscode`](../../editors/vscode/README.md)
adds syntax highlighting, the `.krr` file icon and snippets.

## Cheat sheet

```korr
// variables
let x = 1
const NAME = "Korr"

// strings
let greeting = "Hello {NAME}, 1 + 1 = {1 + 1}"

// collections
let xs = [1, 2, 3]
let user = { name: "Ana", tags: ["admin"] }
let squares = [n * n for n in xs if n > 1]

// control flow
for i, v in xs
    if v % 2 == 0
        print("{i}: even")
    else
        print("{i}: odd")

// functions
fn area(w: num, h: num = 1) -> num
    return w * h
let double = fn(n) => n * 2

// match
let size = match len(xs)
    0 => "empty"
    1..=3 => "small"
    _ => "large"

// structs
struct Point
    x: num
    y: num = 0
impl Point
    fn norm(self) => math.sqrt(self.x ** 2 + self.y ** 2)

// errors
try
    xs[10]
catch err
    print(err.kind)          // IndexError

// null safety
let city = user.address?.city ?? "unknown"
```

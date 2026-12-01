# Introduction

[Docs index](README.md)

Korr is a programming language for **web backends, server-rendered full-stack
websites and command-line tools**. You write `.krr` files with a small, readable
syntax; the `korr` program runs them, tests them and turns them into a single
executable you can copy to a server.

```korr
let app = http.app()

app.get("/", fn(req) => html"<h1>Hello, {req.query.name ?? "world"}!</h1>")
app.get("/api/time", fn(req) => { now: time.iso() })    // maps become JSON

if os.is_main()
    app.listen(8080)
```

This page explains what Korr is good at, what it is not (yet) good at, and how it
relates to Rust, the language it is written in. If you just want to start, go to
[Installation](02-installation.md) and [Getting started](03-getting-started.md).

## Who Korr is for

* **Web developers** who want an API or a website without choosing and wiring up a
  framework, an ORM, a template engine and a package manager first.
* **People writing tools and scripts** who want something friendlier than Bash and
  easier to ship than Python (one file, no runtime to install).
* **Learners**: the syntax is small, there is one obvious way to do most things,
  and error messages explain the problem and suggest a fix.

## What you can build

| You want to build | Korr gives you |
|---|---|
| A JSON API | router with `:params`, JSON in/out, cookies, secure default headers, request simulator for tests |
| A server-rendered website | `html"..."` templates that escape user input, forms, cookies, static files |
| A database-backed app | SQLite (built in), PostgreSQL and MySQL/MariaDB with one API, parameters and transactions |
| A command-line tool | arguments, input, files, environment, `.env`, safe process execution, exit codes |
| Something to ship | `korr build` makes one executable, no Korr or dependencies needed on the target machine |

Interactive browser code (React-style UIs) is not Korr's job today: Korr runs on
the server. Pair it with plain JavaScript or htmx in the browser, or see the
[roadmap](../../ROADMAP.md) for plans to run Korr in the browser.

## Design goals

1. **Simple to write**: indentation for blocks, string interpolation
   `"{name}"`, no semicolons, no build configuration.
2. **Safe to run**: mistakes become clear errors instead of wrong results:
   unknown names are reported *before* the program starts, `"1" + 1` is an error,
   integer overflow and out-of-range indexes raise errors, HTML is escaped, SQL
   values are parameters, `os.exec` never uses a shell.
3. **Ready to ship**: batteries included (web, databases, crypto, logging, regex,
   CSV, HTTP client) and a single executable at the end.
4. **Fast enough**: a bytecode virtual machine fast enough that the interpreter is
   rarely the bottleneck of a web app or tool.

## How Korr runs your program

```mermaid
flowchart LR
    A["main.krr"] --> B["lexer"] --> C["parser"] --> D["resolver"] --> E["compiler"] --> F["bytecode VM"] --> G["output"]
    D -- "unknown names, wrong scopes" --> X["error, reported before anything runs"]
```

* The **resolver** looks up every name at compile time, so a typo like `totl`
  stops the program with `did you mean 'total'?` before any code runs.
* The **compiler** turns the program into instructions for a register-based
  **virtual machine**. Common patterns (integer loops, `x += 1`, comparisons,
  calls to known functions) get specialised instructions.
* The **VM** and the whole standard library are written in **safe Rust**: there
  is no `unsafe` code, every memory access is checked, and a Korr program cannot
  crash the interpreter with a buffer overflow or use-after-free.
* Values live in reference-counted memory: they are freed as soon as the last
  reference disappears, so there are no garbage-collector pauses.

## Strengths

* **Productive from minute one**: one binary contains the language, the web
  server, database drivers, an HTTP client, a test runner, a bundler, a package
  manager and the editor support installer.
* **Secure defaults** in every API: escaped templates, parameterised SQL, no shell
  injection, verified HTTPS, linear-time regular expressions, PBKDF2 password
  hashing, constant-time comparison, request size limits, secure headers.
* **Helpful errors** with the line, the problem and a hint.
* **Fast for an interpreter**: tight loops and arithmetic run as fast as PHP 8.4
  and about 6x faster than CPython ([benchmarks](14-comparison.md#performance)).
* **Easy deployment**: `korr build` produces one executable; prebuilt Korr
  releases need nothing installed (no runtime, no system libraries).
* **Editor support** for VS Code, Cursor, VSCodium, Windsurf, Sublime Text, Vim
  and Neovim, with autocomplete and documentation for every built-in.

## Limitations today

Being honest about these helps you decide whether Korr fits your project. The
[roadmap](../../ROADMAP.md) lists the plans for each.

| Limitation | What it means for you |
|---|---|
| **No threads in programs** | The web server handles many requests at once with workers (`app.listen(8080, { workers: 4 })`), each with its own copy of the program, so data in variables is per worker. Programs themselves have no threads and no `async`/`await` yet; within one request everything runs in order. |
| **Dynamic typing** | Type annotations (`fn f(n: int)`) are checked when the code runs, not at compile time. Before the program runs, `korr check` catches syntax errors, unknown names and unhandled enum variants, but not type mistakes or wrong argument counts. |
| **Interpreter speed** | Over 23 benchmark cases Korr is 1.4x faster than CPython and about 1.6x slower than PHP 8.4; nothing comes close to Node.js's JIT on numeric code. Function calls and objects are the slowest part (2 to 3x behind PHP). See [Performance](14-comparison.md#performance). |
| **Reference cycles leak** | Memory is reference-counted without a cycle collector: data structures that point to themselves (a parent holding a child that holds the parent) are not freed until the program exits. Avoid long-lived cycles in servers. |
| **No HTTPS in the server** | Put Caddy or Nginx in front for HTTPS. WebSockets and Server-Sent Events are built in. |
| **Young ecosystem** | Packages are Git repositories (no central registry yet). There is a formatter (`korr fmt`) and a full VS Code extension, but no language server for other editors and no debugger yet. |
| **No browser runtime** | Korr renders HTML on the server; browser-side code is JavaScript. |

Good fits today: internal tools, admin panels, APIs and websites (with workers, a
laptop serves tens of thousands of small requests per second), prototypes,
automation scripts, CLI utilities and real-time features (WebSockets, Server-Sent
Events) with up to a few thousand open connections. Not a good fit yet: services
that keep tens of thousands of connections open at once (each WebSocket uses a
small thread), or CPU-heavy number crunching.

## Korr and Rust

Korr is **written in** Rust, but a Korr program is not a Rust program, so Rust's
promises do not all carry over:

| Rust's promise | In Korr today | Why |
|---|---|---|
| **Performance**: compiled to machine code, no runtime, no garbage collector | Korr has no garbage collector either, but your code runs on an interpreter, which is 10 to 100x slower than compiled Rust on tight loops. | Rust compiles ahead of time with full type information; Korr is dynamic and interpreted so that it starts instantly and stays simple. |
| **Reliability**: memory safety and thread safety proven at compile time | Memory safety: **yes**. Korr programs cannot corrupt memory, because the VM is safe Rust. Compile-time checks: names, scopes and exhaustive `match` on enums; types are checked at run time. Thread safety: Korr has no threads, so there are no data races, and no parallelism. | A type checker and a concurrency model are large language features that are not built yet. |
| **Productivity**: great docs, friendly compiler errors, Cargo, editor tooling, formatter | Friendly errors, docs, a built-in test runner, bundler, package manager, formatter (`korr fmt`) and a VS Code extension with go to definition, rename and errors as you type: **yes**. Language server for every editor, debugger and a central registry: **not yet**. | These are planned; see the roadmap. |

In short: Korr gives you Rust's **safety of the runtime** (no crashes, no memory
corruption, no undefined behaviour) with a much **simpler language**, and pays
for that simplicity with interpreter speed and fewer compile-time guarantees. The
roadmap closes the gap step by step: a concurrent server, optional static type
checking and a language server.

## Next

* [Installation](02-installation.md): every way to install Korr, and what it needs.
* [Getting started](03-getting-started.md): your first program and web project.

---

[Docs index](README.md) | Next: [Installation](02-installation.md)

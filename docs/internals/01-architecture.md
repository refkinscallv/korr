# Architecture

[Internals index](README.md)

Korr is a single Rust program, `korr`, with no runtime of its own to install. The
same binary is the compiler, the virtual machine, the standard library, the test
runner, the bundler, the package manager and the installer.

## Components

```mermaid
flowchart LR
    CLI["cli<br/>the korr command"] --> SYN["syntax<br/>lexer, parser, ast"]
    SYN --> COMP["compiler<br/>resolver, bytecode"]
    COMP --> RT["runtime<br/>vm, interp, value"]
    RT <--> STD["stdlib<br/>http, db, json, crypto, ..."]
    CLI --> TOOLS["tools<br/>pkg, setup"]
    CLI --> RT
```

| Folder | Responsibility |
|---|---|
| `src/main.rs` | Entry point. Starts the interpreter on a thread with a 512 MB stack, so deep but bounded recursion in Korr code never overflows the native stack. |
| `src/cli/` | The `korr` command: argument dispatch (`mod.rs`), the REPL (`repl.rs`), `korr test` (`test.rs`), `korr build` and bundled executables (`bundle.rs`), `korr new` (`project.rs`). |
| `src/syntax/` | Text to tokens (`lexer.rs`), tokens to a syntax tree (`parser.rs`), the tree types (`ast.rs`). |
| `src/compiler/` | Name resolution and compile-time checks (`resolver.rs`), syntax tree to register bytecode (`mod.rs`). |
| `src/runtime/` | The virtual machine (`vm.rs`), values (`value.rs`) and the services around them (`interp.rs`: calls from Rust, operators, fields, indexing, imports, error values). |
| `src/stdlib/` | Every built-in function and module. Each module is a Rust file that builds a map of native functions. |
| `src/tools/` | The package manager (`pkg.rs`) and `korr setup` (`setup.rs`). |
| `src/error.rs` | The error type shared by every stage, and how errors are printed. |

## Design rules

These rules explain most decisions in the code:

1. **Safe Rust only.** There is no `unsafe` in the language implementation. The
   one exception is the call to the Windows random number API in
   `stdlib/crypto.rs`. Memory safety of the interpreter is what makes Korr
   programs unable to crash it or corrupt memory.
2. **Errors early and clearly.** Whatever can be checked before running is
   checked before running (unknown names, `const` reassignment, `break` outside a
   loop). Runtime errors carry a kind, a line, the source line and a hint.
3. **Secure defaults in every API.** The easy way must be the safe way: HTML is
   escaped, SQL takes parameters, `os.exec` never uses a shell, regular
   expressions run in linear time, sessions are signed, forms need CSRF tokens.
4. **No dependencies in the core.** The language and most of the standard library
   have no third-party crates. Database drivers, the regex engine and the HTTPS
   client are optional Cargo features (`Cargo.toml`), so
   `cargo build --no-default-features` builds a dependency-free Korr.
5. **One file to ship.** Everything a program needs can live in one executable.
6. **Measure speed.** Performance work is driven by benchmarks (`bench/`), never
   at the cost of rules 1 and 3.

## The ecosystem around the binary

```mermaid
flowchart TB
    subgraph repo["Repository"]
        SRC["src/<br/>the korr binary"]
        DOCS["docs/<br/>user guide and internals"]
        ED["editors/<br/>VS Code, Sublime, Vim"]
        INST["install.sh, install.ps1"]
        BENCH["bench/"]
        TESTS["tests/, examples/"]
    end
    GEN["editors/tools/gen-editors.py"]
    DOCS -- "standard library tables" --> GEN --> ED
    ED -- "embedded at compile time" --> SRC
    SRC -- "CI builds on tag" --> REL["GitHub release<br/>binaries and installers"]
    INST -- "download" --> REL
    REL -- "korr setup" --> USER["user machine<br/>binary on PATH, editor support"]
    PKG["Git repositories<br/>Korr packages"] -- "korr add / install" --> USER
```

* **The user guide** (`docs/en/`) documents the language and the standard
  library. Its standard library tables are also the source of editor
  autocomplete: `gen-editors.py` turns them into `editors/vscode/api.json` and
  the Sublime Text files.
* **Editor support** (`editors/`) is embedded into the binary at compile time
  (`include_bytes!` in `tools/setup.rs`), which is why any `korr` can install it
  with `korr setup`.
* **Installers** download a release and run `korr setup`, or build from source.
* **Packages** are plain Git repositories; there is no central server.

## Where state lives at run time

* `Interp` (`runtime/interp.rs`) owns everything for one program: the register
  stack, the call frames, the built-ins, loaded modules, source texts for error
  messages, and the random number state.
* Each module has an `Env` with its global slots.
* An `Interp` and its values never leave the thread that created them (`Rc` is
  not `Send`). A program runs on one thread; a web server with workers runs one
  `Interp` per worker thread, each with its own copy of the program; see
  [The web server](05-web-server.md#workers).

---

[Internals index](README.md) | [From source to execution](02-pipeline.md)

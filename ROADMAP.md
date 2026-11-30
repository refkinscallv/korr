# Roadmap

Korr's goal: **one language and one executable for the backend, the frontend and
everything in between — with built-in features that are safe by default, complete
enough that you rarely need a package, and fast.**

This roadmap lists what is missing today, in the order we plan to build it. Each
phase makes Korr usable for a bigger class of projects. Items can move as we learn;
discussion and help are welcome in
[issues](https://github.com/refkinscallv/korr/issues) — see
[CONTRIBUTING.md](CONTRIBUTING.md).

Status: ✅ done · 🚧 in progress · 📋 planned

## Done (0.8)

* ✅ Register bytecode VM in safe Rust (loops on par with PHP 8.4)
* ✅ Web server, router, templates, cookies, static files, request simulator
* ✅ SQLite, PostgreSQL, MySQL/MariaDB; HTTP client with verified HTTPS
* ✅ Crypto (SHA-256, HMAC, PBKDF2, tokens), logging, regex, CSV, `.env`
* ✅ `korr build` single executables; installers for Linux, macOS, Windows
* ✅ Git-based package manager with a lock file
* ✅ Editor support with autocomplete (VS Code family, Sublime Text, Vim/Neovim)

## Phase 1 — Production-ready backend

The biggest limit today is that the server handles one request at a time.

* 📋 **Concurrent HTTP server**: a pool of worker threads, each with its own
  isolated VM (no shared mutable state, so no data races), sized to the CPU cores.
* 📋 **Database connection pool** (one connection per worker), TLS connections
  to PostgreSQL/MySQL.
* 📋 **WebSockets** and **Server-Sent Events**, streaming responses.
* 📋 **File uploads** (`multipart/form-data`) with size limits.
* 📋 **Sessions** in signed, encrypted cookies or the database; **CSRF**
  protection on by default for forms; **CORS** helper; **rate limiting**.
* 📋 **Validation** module: declare the shape of a request body once, get clear
  errors (`validate(req.json, { email: "email", age: "int 0..150" })`).
* 📋 **Migrations**: `korr migrate` with numbered SQL files and a history table.
* 📋 Response compression, `ETag`/caching headers, HTTP range requests.
* 📋 JWT and OAuth 2 / OpenID Connect login helpers.
* 📋 Email (SMTP with TLS), background jobs and a scheduler (cron syntax),
  an in-memory cache with expiry.
* 📋 HTTPS in the built-in server (automatic certificates) for small deployments
  without a proxy.

## Phase 2 — Frontend and full-stack

* 📋 **Components and layouts** for `html"..."` templates (slots, partials),
  so pages are built from reusable pieces.
* 📋 **Interactive pages without writing JavaScript**: htmx-style attributes and
  helpers for partial page updates, built on Phase 1's WebSockets/SSE for live
  updates.
* 📋 **Korr in the browser**: the VM compiled to WebAssembly, so the same Korr
  code (for example validation rules or formatting) runs on the server and in the
  browser.
* 📋 `korr dev`: development server with file watching and live reload.
* 📋 Asset handling: fingerprinted file names, cache headers, optional bundling
  and minification of CSS/JS.

## Phase 3 — A safer language

Moving closer to Rust's promise of catching bugs before the program runs:

* 📋 **Optional static type checking** (`korr check --types`): use the existing
  annotations (`fn f(n: int) -> str`) to report type errors at compile time,
  and infer types where annotations are missing.
* 📋 **Enums with data** (sum types) and exhaustive `match`.
* 📋 **Interfaces / traits** for structs.
* 📋 **Cycle collection**, so data structures that reference themselves are
  freed (today they live until the program exits).
* 📋 Structured concurrency for programs: `spawn` tasks and channels, with the
  same isolation rules as the concurrent server.

## Phase 4 — Tooling

* 📋 **`korr fmt`**: one official code style.
* 📋 **Language server (LSP)**: errors as you type, go to definition, rename,
  type information on hover — in every editor that speaks LSP.
* 📋 Debugger (breakpoints, stepping) and test coverage (`korr test --coverage`).
* 📋 `korr doc`: documentation pages from `//` comments.
* 📋 **Package registry** with `korr publish` and version ranges.
* 📋 Signed releases (Windows Authenticode, macOS notarisation) and packages for
  Homebrew, Scoop, winget, apt and Docker Hub.

## Phase 5 — Speed

Always in safe Rust; every change is measured with `bench/run.sh` and
`bench/suite.sh`.

* 📋 Cheaper function and method calls (today ~25–30 ns): inline caches for
  method and field lookups, callbacks (`map`, `filter`) that run inside the VM
  instead of re-entering it.
* 📋 Faster strings and maps (interned keys, fewer copies).
* 📋 Ahead-of-time compilation of hot functions to machine code (for example
  with Cranelift) for numeric code.

## Not planned

* Manual memory management or `unsafe` in Korr programs.
* Implicit type coercion (`"1" + 1`) — errors stay errors.
* A shell inside `os.exec`.

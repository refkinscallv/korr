# Changelog

All notable changes to Korr are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/) (before 1.0, minor versions may
contain breaking changes).

## [Unreleased]

## [0.9.0] "Agate" - 2026-11-30

The first release with a codename (rocks and minerals, A to Z).

### Added

- File uploads: `multipart/form-data` bodies fill `req.form` and `req.files`
  (safe file names, `save(path)`, `text()`); `app.request(..., { files })` in tests.
- Sessions: `app.sessions(secret, options)` gives `req.session`, stored in an
  HMAC-signed cookie (`HttpOnly`, `SameSite=Lax`, optional `Secure`).
- CSRF protection, on with sessions: form submissions must carry the token
  (`req.csrf_field`, `req.csrf_token`, or an `x-csrf-token` header).
- `validate(data, rules)`: type conversion, required/optional fields, `min`,
  `max`, `in`, `email`, `url`, `date`; returns only declared fields.
- `conn.migrate(dir)`: numbered SQL migrations, each in a transaction.
- `map.clear()`.
- `korr version` shows the codename.
- Developer documentation in `docs/internals/`: architecture, the compilation
  pipeline, values and memory, standard library, web server, databases, tooling,
  testing, releases.
- `scripts/check-docs.py` checks links and code blocks in the documentation.

### Changed

- Source tree reorganised by component: `src/syntax`, `src/compiler`,
  `src/runtime`, `src/stdlib`, `src/tools`, `src/cli`.
- Code formatted with rustfmt; CI checks formatting, Clippy (no warnings) and
  the documentation.

## [0.8.2] - 2026-11-30 (not released separately; included in 0.9.0)

### Added

- Static Linux builds (`korr-linux-*-musl`) that run on any distribution,
  including Alpine and releases older than glibc 2.34; `install.sh` picks them
  automatically.
- `install.sh` installs missing requirements after asking (Git; for source builds
  a C compiler and Rust through rustup) and always builds with the latest stable
  Rust (`rustup update stable`). New options: `--source`, `--static`, `--yes`,
  `--no-rust-update`. `install.ps1` offers to install Git with winget.
- Documentation reorganised: new Introduction (strengths, limitations, Korr and
  Rust), Installation and Deployment guides; navigation on every page;
  `ROADMAP.md`.

### Changed

- Windows builds link the C runtime statically: no Visual C++ Redistributable
  needed.

## [0.8.1] - 2026-11-30

### Added

- Package manager: `korr init`, `korr add github:user/repo@version`,
  `korr install`, `korr remove`, `korr list`. Packages are Git repositories
  installed into `korr_modules/`, pinned in `korr.lock` and imported with
  `import "name"`; `korr build` bundles them.

### Fixed

- Windows: paths from `__dir__` no longer use the `\\?\` form, so
  `"{__dir__}/public"`, static files and file APIs work.
- Release workflow: macOS builds run on `macos-latest`.

## [0.8.0] - 2026-11-30

### Added

- Register-based bytecode virtual machine in safe Rust: loops on par with PHP 8.4
  and about 6x faster than CPython; faster calls, floats, indexing, strings and
  struct methods.
- `korr setup`: installs `korr` on the PATH and adds editor support; release
  files named `korr-setup-*` run it on start.
- Installers: `install.sh` (Linux, macOS; source or prebuilt) and `install.ps1`
  (Windows), and GitHub release builds for Linux, macOS and Windows.
- VS Code extension 0.8.0: autocomplete with documentation for every built-in,
  parameter hints, hover docs, and completion of your own functions, structs and
  imports. Sublime Text and Vim/Neovim support.
- Workload benchmark suite (`bench/suite.sh`).

### Fixed

- Programs built with `korr build` find files next to the executable
  (`__dir__` is the executable's folder) wherever they are started from.

[Unreleased]: https://github.com/refkinscallv/korr/compare/v0.9.0...HEAD
[0.9.0]: https://github.com/refkinscallv/korr/releases/tag/v0.9.0
[0.8.1]: https://github.com/refkinscallv/korr/releases/tag/v0.8.1
[0.8.0]: https://github.com/refkinscallv/korr/releases/tag/v0.8.0

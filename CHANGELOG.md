# Changelog

All notable changes to Korr are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/) (before 1.0, minor versions may
contain breaking changes).

## [Unreleased]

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
  and about 6× faster than CPython; faster calls, floats, indexing, strings and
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

[Unreleased]: https://github.com/refkinscallv/korr/compare/v0.8.1...HEAD
[0.8.1]: https://github.com/refkinscallv/korr/releases/tag/v0.8.1
[0.8.0]: https://github.com/refkinscallv/korr/releases/tag/v0.8.1

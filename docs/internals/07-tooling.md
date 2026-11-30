# Tooling

[Internals index](README.md)

## `korr build`: single executables

`cli/bundle.rs`. Starting from the main file, `build` compiles every module the
program imports (relative imports and packages), so a broken module stops the
build. Then it copies a Korr runtime (this executable, or another platform's
binary given with `--runtime`) and appends a payload:

```text
[runtime executable][payload][payload length: u64][KORRBNDL]
payload = [file count: u32] then for each file: [key length][key][source length][source]
```

At start-up `read_bundle` checks the last 8 bytes for `KORRBNDL`; if present it
loads the payload and runs the main module instead of reading arguments. Imports
are looked up in the payload, not on disk. Package imports are stored as extra
entries `"\0pkg/<name>"` that map a package name to its module key. Inside a
bundle, `__dir__` is the executable's folder, so data files next to it are found.

## The package manager

`tools/pkg.rs`. Packages are Git repositories.

* `korr.json` lists dependencies as `name: "source@version"`, where the source is
  `github:user/repo`, an `https://` or a `file://` Git URL.
* `korr install` clones each one into `korr_modules/<name>` (Git runs directly,
  never through a shell, with `GIT_TERMINAL_PROMPT=0`), checks out the version,
  records the exact commit in `korr.lock`, and removes the `.git` folder.
  Dependencies of packages are installed into the same flat folder; one name
  from two different sources is an error.
* With a lock entry for the same source, the recorded commit is checked out, so
  installs are reproducible.
* `import "name"` looks for `korr_modules/name` from the importing file's folder
  upwards and loads the package's `main` file (from its `korr.json`, default
  `main.krr`).
* Names, sources and versions are validated (no `--` options can reach Git, no
  `..` in names).

## `korr setup`

`tools/setup.rs` copies the running executable into a folder on the PATH
(`/usr/local/bin` if writable, else `~/.local/bin`, or
`%LOCALAPPDATA%\Programs\Korr` on Windows), adds the folder to the PATH (shell
profiles on Unix, the user PATH through PowerShell on Windows) and writes the
editor files for every editor it finds. The editor files are compiled into the
binary with `include_bytes!`, so a downloaded `korr` needs nothing else. A
release file whose name contains `setup` runs this when started without
arguments, and waits for Enter on Windows so the window stays open.

## Installers

* `install.sh` (Linux, macOS): in a clone it builds from source after
  `rustup update stable`; otherwise it downloads the release for the system,
  choosing the static `-musl` build when glibc is older than 2.34 or missing.
  It offers to install missing requirements with the system's package manager,
  then runs `korr setup`.
* `install.ps1` (Windows): downloads the release, runs `korr setup`, offers Git
  through winget.

## Editor support

`editors/tools/gen-editors.py` reads the tables in
`docs/en/05-standard-library.md` and the VS Code grammar, and writes
`editors/vscode/api.json`, `editors/sublime/Korr.sublime-completions` and
`editors/sublime/Korr.tmLanguage`.

The VS Code extension (`editors/vscode/extension.js`, plain JavaScript without
dependencies) provides completion, hover and signature help. It reads `api.json`
for built-ins and scans the open file (and imported files and packages) with
regular expressions for functions, structs, fields, methods and variables. It is
not a full language server; the roadmap plans one.

---

[Databases](06-databases.md) | [Internals index](README.md) | [Testing and quality](08-testing-and-quality.md)

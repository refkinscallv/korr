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
binary with `include_bytes!`, so a downloaded `korr` needs nothing else.

For the VS Code family (VS Code, Insiders, VSCodium, Cursor, Windsurf) it does not
just copy files: editors keep a list of installed extensions and do not always
notice a folder that appears behind their back. `tools/vsix.rs` builds a `.vsix`
package in memory (a ZIP archive with `extension.vsixmanifest` and
`[Content_Types].xml`, written by a small stored-only ZIP writer with CRC-32) and
setup runs the editor's own `--install-extension`. The editor's command is looked
up on the `PATH` and in the default install folders (`%LOCALAPPDATA%\Programs`,
`Program Files` on Windows, `/Applications/*.app` on macOS), because on Windows it
is often not on the `PATH`. When no command can be run, setup falls back to
copying the folder. `korr setup --vsix file` writes the package for manual
installs. The `editor-install` CI job installs the extension into a real VS Code
on Windows, macOS and Linux and checks `code --list-extensions`. A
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

## `korr fmt`

`tools/fmt.rs` is a conservative formatter: it changes layout, never tokens.

* **Indentation** comes from the lexer's view of blocks: a line that ends with
  `:` opens a block, as does a lambda header inside brackets (`fn(x):` as an
  argument), which is tracked with a stack of frames that mirrors the lexer's
  block mode. Continuation lines inside brackets keep their relative indentation.
* **Spacing**: one space around assignment, comparison and arrow operators
  (`=`, `==`, `+=`, `=>`, `->`, `|>`, `??`), after commas, none before them.
  Arithmetic operators and ranges (`..`, `..=`) are left as written.
* Strings, raw strings, `html"..."` templates and comments are copied as is.
* At most two blank lines in a row, no trailing whitespace, one final newline.

After formatting, both versions are tokenised and compared (ignoring line
numbers). If they differ the file is left unchanged and the error is reported,
so a formatter bug can never change what a program does. `korr fmt --check`
exits with 1 when a file would change (CI uses it); `korr fmt -` reads standard
input and writes standard output (the VS Code extension uses it).

## `korr disasm`

`korr disasm file.krr` compiles a file without running it and prints every
function's bytecode: one line per instruction with its source line, then the
constants and names it refers to. It is meant for work on the compiler and VM
(see [the pipeline](02-pipeline.md)).

## `korr check --json`

`korr check` runs the lexer, parser and resolver without running the program.
With `--json` it prints a JSON array of `{kind, message, line, hint, file}`, which
the VS Code extension turns into underlined errors and *did you mean* quick fixes.

## Editor support

`editors/tools/gen-editors.py` reads the tables in
`docs/en/05-standard-library.md` and the VS Code grammar, and writes
`editors/vscode/api.json`, `editors/vscode/stubs/stdlib.krr`,
`editors/sublime/Korr.sublime-completions` and `editors/sublime/Korr.tmLanguage`.
Every signature in the docs is typed (`s.split(sep?: str, limit?: int) -> array`);
the generator parses each one into parameters (name, type, optional, default)
and a return type, and keeps every overload. `stubs/stdlib.krr` is a declaration
file with one typed line per built-in; *Go to Definition* on a built-in opens it
at that line.

The VS Code extension (`editors/vscode/extension.js`, plain JavaScript without
dependencies) provides completion, signature help, hover, definition,
references, document highlights, rename, document symbols, formatting (through
`korr fmt -`), diagnostics (through `korr check --json` on a temporary copy of the
unsaved text) and quick fixes. Built-ins come from `api.json`. The user's code is
read by a small tokenizer and scanner that finds functions with their typed
parameters, structs, fields, methods, enums, variants, variables and imports,
with their positions; a simple inference (`let p = Point(...)`, `let s = "..."`,
handler parameters) gives variables a type for member completion. It is not a
full language server; the roadmap plans one so that other editors get the same
features.

---

[Databases](06-databases.md) | [Internals index](README.md) | [Testing and quality](08-testing-and-quality.md)

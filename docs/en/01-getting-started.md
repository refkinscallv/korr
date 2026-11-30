# Getting started

[← Docs index](README.md)

## 1. Install

Korr is a single executable called `korr`.

**Linux / macOS** — one command, no Rust needed:

```bash
curl -fsSL https://raw.githubusercontent.com/refkinscallv/korr/main/install.sh | bash
```

**Windows** (PowerShell, no administrator rights needed):

```powershell
irm https://raw.githubusercontent.com/refkinscallv/korr/main/install.ps1 | iex
```

**Or download the installer** from the
[latest release](https://github.com/refkinscallv/korr/releases/latest) and run it:
`korr-setup-windows-x86_64.exe` (double-click), `korr-setup-macos-aarch64` /
`korr-setup-macos-x86_64` or `korr-setup-linux-x86_64` / `-aarch64`
(`chmod +x` it and run it from a terminal).

Every method does the same three steps: puts `korr` on your PATH, installs editor
support for the editors it finds (VS Code, VSCodium, Cursor, Windsurf, Sublime
Text, Vim, Neovim — syntax highlighting, file icon, autocomplete with docs), and
then `korr` is ready to use. Open a new terminal and restart your editor.

```bash
korr version          # korr 0.8.0
```

**From source** (needs Rust 1.85+, full guide: [Compiling the Korr binary](06-building.md)):

```bash
git clone https://github.com/refkinscallv/korr.git && cd korr
./install.sh          # builds, installs to /usr/local/bin, sets up your editors
```

Later: `korr setup --editors-only` reinstalls editor support, `korr setup --uninstall`
removes everything. Using Material Icon Theme or another icon theme? See
[editors/vscode/README.md](../../editors/vscode/README.md).

## 2. Your first program

Create `hello.krr`:

```korr
let name = "world"
print("Hello, {name}!")
```

Run it:

```bash
korr hello.krr
```

Every Korr file ends in `.krr`. Code runs from top to bottom; there is no `main`
function to write.

## 3. The five rules you need first

1. **Blocks are indented.** A line that starts a block (`if`, `for`, `fn`, ...) is
   followed by lines indented by 4 spaces. No braces, no colons, no `end`.
2. **One statement per line.** No semicolons.
3. **Declare before use.** `let x = 1` creates a variable, `x = 2` changes it.
   `const` values can never change. Using a name that does not exist is an error
   *before the program starts*.
4. **No silent conversions.** `"age: " + 5` is an error. Write `"age: {5}"`.
5. **Errors tell you what to do.** Read the `tip:` line.

```korr
let items = ["apple", "banana"]
for item in items
    if item.starts_with("a")
        print("{item} starts with a")
    else
        print(item)
```

## 4. The REPL

```text
$ korr repl
>>> let xs = [1, 2, 3]
>>> xs.map(fn(x) => x * 10)
[10, 20, 30]
>>> fn square(n)
...     return n * n
...
>>> square(12)
144
```

End a multi-line block with an empty line. Type `exit` to quit.

## 5. Inline code and checks

```bash
korr -e 'print(2 ** 10)'           # run a one-liner
korr check app.krr                 # syntax + name check without running
```

## 6. A full-stack project in 30 seconds

```bash
korr new myapp
cd myapp
korr main.krr        # open http://localhost:8080
korr test            # 5 passing tests
korr build main.krr  # ./main — one file, no Korr install needed to run it
```

The project contains:

| File | Purpose |
|---|---|
| `main.krr` | Routes, data model (`struct Todo`) and the server start |
| `views.krr` | HTML templates with automatic escaping |
| `app_test.krr` | Tests using `app.request()` — no network needed |
| `public/style.css` | Static files served at `/public/...` |

## 7. Reading an error

```text
error[NameError]: Undefined variable 'totl'
  --> shop.krr:12
   |
12 |     print(totl)
   |
   = in checkout() called from line 30
   = tip: did you mean 'total'?
```

* `NameError` is the error **kind** (you can catch errors by kind).
* `--> shop.krr:12` is the **location**, followed by the source line.
* `= in checkout() called from line 30` is the **call trace**.
* `= tip:` suggests a fix.

## Next steps

* [Language guide](02-language-guide.md) — every piece of syntax.
* [Standard library](03-standard-library.md) — built-in functions and modules.
* [Full-stack web](04-web.md) — routing, JSON, forms, templates, deployment.

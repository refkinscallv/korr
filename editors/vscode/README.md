# Korr for Visual Studio Code

Language support for [Korr](../../README.md) (`.krr` files). Works in VS Code,
VSCodium, Cursor and Windsurf.

* **Autocomplete with types and documentation** for every built-in function,
  module (`http`, `db`, `json`, `cli`, `term`, ...) and method (str, array, map,
  number, `app`, request, database connection, file). The panel shows the full
  signature with parameter types, optional parameters and defaults, and the
  return type, followed by a *Parameters* list and what the call returns:

  ```
  s.split(sep?: str, limit?: int) -> array
  ```

  Choosing an entry inserts the call with placeholders for the required parameters.
* **Your own code too:** functions show their typed parameters and return type
  (`fn area(w: float, h: float) -> float`) with the `//` comment above them as
  documentation; structs show their fields (`Todo(id: int, title: str, done?: bool)`),
  methods and static methods; enums list their variants; variables show their
  inferred type; `import "./lib.krr" as lib` makes `lib.` list its functions.
* **Smart member lists:** `math.` shows the math module, `p.` shows the fields and
  methods of `Point` when `let p = Point(...)`, `self.` works inside `impl`,
  `req.` shows the request fields inside a route handler, and `name.` shows str
  methods when `let name = "..."`.
* **Parameter hints** while you type arguments (`Ctrl+Shift+Space`) and **hover**
  on any name: built-ins, your functions, structs, enum variants, variables.
* **Right-click menu**, like other languages:
  * *Go to Definition* (`F12`) and *Peek Definition* (`Alt+F12`): your functions,
    structs, enums, fields, variables, imported files, and built-ins (they open a
    read-only declaration file, `stubs/stdlib.krr`, with typed signatures).
  * *Go to References*, *Find All References* (`Shift+F12`, `Shift+Alt+F12`).
  * *Rename Symbol* (`F2`) and *Change All Occurrences* (`Ctrl+F2`), across the
    open file.
  * *Format Document* (`Shift+Alt+F`), using `korr fmt`.
  * *Go to Symbol* (`Ctrl+Shift+O`) and the *Outline* view.
  * Highlighting of every use of the name under the cursor.
* **Errors as you type**: `korr check` runs in the background (when a file is
  opened or saved, and shortly after you stop typing) and underlines
  unknown names, unknown enum variants, unhandled enum variants and syntax
  errors, with *did you mean* quick fixes (`Ctrl+.`).
* **Syntax highlighting**: keywords, types, string interpolation `{...}`,
  `html"..."` templates (with HTML colouring), raw `'single-quoted'` strings,
  numbers, operators (`|>`, `??`, `?.`, `..=`), built-in modules.
* **File icon** for `.krr` files.
* **Editor behaviour**: `//` and `/* */` comments, bracket and quote
  auto-closing, automatic indentation after block headers, indentation-based
  folding.
* **Snippets**: `fn`, `fna`, `lam`, `if`, `ife`, `for`, `forr`, `while`,
  `match`, `struct`, `try`, `import`, `app`, `route`, `dbopen`, `test`.

Formatting and error checking need the `korr` command. The extension finds it on
the `PATH` or in the default install folder; otherwise set its path.

## Settings

| Setting | Default | Meaning |
|---|---|---|
| `korr.path` | `""` | Full path to the `korr` executable, if it is not on the `PATH` |
| `korr.diagnostics` | `true` | Run `korr check` in the background and show errors in the editor |

## Install

`korr setup` installs the extension for every VS Code family editor it finds
(VS Code, VS Code Insiders, VSCodium, Cursor, Windsurf). It builds a `.vsix`
package from the files inside the `korr` executable and installs it with the
editor's own command (`code --install-extension`), so the editor registers it
properly, also on Windows where the editor is often not on the `PATH`:

```bash
korr setup --editors-only
```

Then **reload the editor window** (`Ctrl+Shift+P`, *Developer: Reload Window*) or
restart it.

If no editor is detected (for example a portable install), write the package to a
file and install it yourself:

```bash
korr setup --vsix korr.vsix
code --install-extension korr.vsix
```

or in VS Code: *Extensions* view, `...` menu, *Install from VSIX...*.

To uninstall: `korr setup --uninstall`, or remove *Korr* in the Extensions view.

## How it works

`extension.js` is plain JavaScript with no dependencies, so the folder works as-is.
The built-in API (names, typed signatures, overloads and descriptions) is in
`api.json`, and the declarations that *Go to Definition* opens are in
`stubs/stdlib.krr`. Both are generated from the standard-library docs:

```bash
python3 editors/tools/gen-editors.py
```

Run it after changing `docs/en/05-standard-library.md` so autocomplete stays in sync
with the docs.

## Developing the extension

Open `editors/vscode` in VS Code and press `F5` to start an Extension Development
Host with the extension loaded from the folder. The extension has no npm
dependencies; `korr setup --vsix` packages it.

### File icon with other icon themes

The `.krr` icon appears automatically with the default *Seti* theme and with
themes that have no icon of their own for Korr. **Material Icon Theme** users can
point it at the Korr icon in `settings.json`:

```json
"material-icon-theme.files.associations": {
    "*.krr": "../../korr.korr-lang-0.10.0/icons/krr-file"
}
```

(The path is relative to Material Icon Theme's `dist` folder and has no `.svg`
extension.)

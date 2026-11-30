# Korr for Visual Studio Code

Language support for [Korr](../../README.md) (`.krr` files). Works in VS Code,
VSCodium, Cursor and Windsurf.

* **Autocomplete with documentation** for every built-in function (`print`,
  `error`, `range`, ...), module (`http`, `db`, `json`, `crypto`, ...) and method
  (str, array, map, number, `app`, database connection). Choosing one inserts the
  call with placeholders for the required parameters; the panel shows the
  signature and what it does.
* **Your own code too:** functions (with the `//` comment above them as their
  documentation), structs (fields, methods, static methods), variables, constants
  and imported modules (`import "./lib.krr" as lib`, then `lib.` lists its functions).
* **Smart member lists:** `math.` shows the math module, `p.` shows the fields and
  methods of `Point` when `let p = Point(...)`, `self.` works inside `impl`, and
  `name.` shows str methods when `let name = "..."`.
* **Parameter hints** while you type arguments (`Ctrl+Shift+Space`), and
  **hover** documentation on any built-in or function.
* **Syntax highlighting**: keywords, types, string interpolation `{...}`,
  `html"..."` templates (with HTML colouring), raw `'single-quoted'` strings,
  numbers, operators (`|>`, `??`, `?.`, `..=`), built-in modules.
* **File icon** for `.krr` files.
* **Editor behaviour**: `//` and `/* */` comments, bracket and quote
  auto-closing, automatic indentation after block headers, indentation-based
  folding.
* **Snippets**: `fn`, `fna`, `lam`, `if`, `ife`, `for`, `forr`, `while`,
  `match`, `struct`, `try`, `import`, `app`, `route`, `dbopen`, `test`.

## Install

From the repository root (also installs the `korr` binary):

```bash
./install.sh                 # or: ./install.sh --editors-only
```

Then **quit the editor completely and start it again**.

By hand (Linux / macOS):

```bash
mkdir -p ~/.vscode/extensions/korr.korr-lang-0.9.0
cp -r editors/vscode/. ~/.vscode/extensions/korr.korr-lang-0.9.0/
```

Windows (PowerShell):

```powershell
$dst = "$env:USERPROFILE\.vscode\extensions\korr.korr-lang-0.9.0"
New-Item -ItemType Directory -Force $dst
Copy-Item -Recurse -Force editors\vscode\* $dst
```

Remove older `korr.korr-lang-*` folders from the extensions directory when
updating by hand. To uninstall, delete the folder (or `./install.sh --uninstall`).

## How it works

`extension.js` is plain JavaScript with no dependencies, so the folder works as-is.
The built-in API (names, signatures and descriptions) is in
`api.json`, generated from the standard-library docs:

```bash
python3 editors/tools/gen-editors.py
```

Run it after changing `docs/en/05-standard-library.md` so autocomplete stays in sync
with the docs.

## Optional: build a .vsix package

```bash
cd editors/vscode
npx @vscode/vsce package --allow-missing-repository
code --install-extension korr-lang-0.9.0.vsix
```

### File icon with other icon themes

The `.krr` icon appears automatically with the default *Seti* theme and with
themes that have no icon of their own for Korr. **Material Icon Theme** users can
point it at the Korr icon in `settings.json`:

```json
"material-icon-theme.files.associations": {
    "*.krr": "../../korr.korr-lang-0.9.0/icons/krr-file"
}
```

(The path is relative to Material Icon Theme's `dist` folder and has no `.svg`
extension.)

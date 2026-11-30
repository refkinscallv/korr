# Korr for Sublime Text

Syntax highlighting, completions for every built-in function, module and method,
`Ctrl+/` comments and auto-indentation for `.krr` files.

Installed automatically by `./install.sh` from the repository root. To install by
hand, copy this folder to your Sublime Text `Packages` directory as `Korr`
(*Preferences > Browse Packages...*):

```bash
cp -r editors/sublime ~/.config/sublime-text/Packages/Korr          # Linux
cp -r editors/sublime ~/Library/Application\ Support/Sublime\ Text/Packages/Korr   # macOS
```

`Korr.tmLanguage` and `Korr.sublime-completions` are generated from the VS Code
grammar and the standard-library docs by `editors/tools/gen-editors.py`.

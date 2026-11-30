Korr {{VERSION}} "{{CODENAME}}". See [CHANGELOG.md](https://github.com/refkinscallv/korr/blob/main/CHANGELOG.md) for what changed.

## Install

**Linux / macOS** (no Rust needed):

```bash
curl -fsSL https://raw.githubusercontent.com/refkinscallv/korr/main/install.sh | bash
```

**Windows** (PowerShell, no administrator rights):

```powershell
irm https://raw.githubusercontent.com/refkinscallv/korr/main/install.ps1 | iex
```

**Or download an installer below and run it**: it puts `korr` on your PATH and
installs editor support (VS Code, VSCodium, Cursor, Windsurf, Sublime Text, Vim,
Neovim) for the editors it finds:

| System | Installer | Archive |
|---|---|---|
| Windows x64 | `korr-setup-windows-x86_64.exe` (double-click) | `korr-windows-x86_64.zip` |
| macOS Apple Silicon | `korr-setup-macos-aarch64` | `korr-macos-aarch64.tar.gz` |
| macOS Intel | `korr-setup-macos-x86_64` | `korr-macos-x86_64.tar.gz` |
| Linux x64 | `korr-setup-linux-x86_64` | `korr-linux-x86_64.tar.gz` |
| Linux ARM64 | `korr-setup-linux-aarch64` | `korr-linux-aarch64.tar.gz` |

On macOS and Linux: `chmod +x korr-setup-* && ./korr-setup-*`. A file downloaded
with a browser on macOS is quarantined: run
`xattr -d com.apple.quarantine korr-setup-macos-*` first (or use the `curl` command
above). The archives contain the plain `korr` binary; run `./korr setup` to install it.

Windows SmartScreen may warn because the binaries are not code-signed: choose
*More info > Run anyway*. Verify downloads with `SHA256SUMS.txt`.

After installing, open a new terminal:

```bash
korr version          # korr {{VERSION}}
korr new myapp && cd myapp && korr main.krr
```

# Compiling the Korr binary

[← Docs index](README.md)

Korr is written in Rust. The core language has **no third-party dependencies**;
the database drivers, regex engine and HTTPS client are optional
[feature flags](#feature-flags) that are on by default.

## 1. Prerequisites

| Requirement | Why |
|---|---|
| Rust **1.85 or newer** (stable) | The crate uses the Rust 2024 edition. |
| A C compiler and linker | Rust uses the system linker, and the default build compiles SQLite (C) and the TLS crypto library: `build-essential` (Debian/Ubuntu), Xcode Command Line Tools (macOS), or the MSVC Build Tools (Windows). |
| Internet access on the first build | Cargo downloads the dependencies from crates.io once (`cargo fetch` pre-downloads them for offline builds). |

Install Rust with rustup:

```bash
# Linux / macOS
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
rustc --version        # must be 1.85+

# Debian / Ubuntu linker
sudo apt install build-essential

# macOS linker
xcode-select --install
```

On Windows, download `rustup-init.exe` from <https://rustup.rs> and accept the
prompt to install the Visual Studio C++ Build Tools.

## 2. Build

```bash
cd korr
cargo build --release
```

The binary is `target/release/korr` (`target\release\korr.exe` on Windows): about
8 MB with every feature, about 1.4 MB with none. Check it:

```bash
./target/release/korr version          # korr 0.8.0
./target/release/korr -e 'print("ok")'
```

The release profile in `Cargo.toml` is already tuned:

```toml
[profile.release]
opt-level = 3        # maximum optimisation
lto = "fat"          # whole-program link-time optimisation
codegen-units = 1    # better optimisation, slower compile
strip = true         # remove symbols → smaller binary
```

A debug build (`cargo build`) compiles faster but runs Korr programs much more
slowly; use it only while working on the interpreter itself.

### Feature flags

| Feature | Adds | Extra build requirement |
|---|---|---|
| `sqlite` | `db.open("sqlite:...")` | C compiler (SQLite is compiled in — nothing to install at runtime) |
| `postgres` | `db.open("postgres://...")` | — |
| `mysql` | `db.open("mysql://...")` / `mariadb://` | — |
| `regex` | the `re` module | — |
| `http-client` | `http.get/post/fetch` with HTTPS (rustls) | C compiler (for the `ring` crypto library) |

All are enabled by default. Pick only what you need:

```bash
cargo build --release --no-default-features                       # pure Rust, zero dependencies
cargo build --release --no-default-features --features sqlite,regex
```

A module whose feature is disabled explains it at runtime, e.g.
`This Korr was built without SQLite support (feature 'sqlite')`.

## 3. Run the tests

```bash
cargo test --release              # Rust unit tests + integration tests
./target/release/korr test tests  # the Korr test suites
```

## 4. Install

Prebuilt releases (no Rust needed) — see [Getting started](01-getting-started.md#1-install):
`curl -fsSL https://raw.githubusercontent.com/refkinscallv/korr/main/install.sh | bash`
on Linux / macOS, `irm https://raw.githubusercontent.com/refkinscallv/korr/main/install.ps1 | iex`
on Windows.

From a clone, `install.sh` builds Korr, copies the binary to `/usr/local/bin`
(asking for sudo only for that step) and installs editor support for every editor
it finds — VS Code, VSCodium, Cursor, Windsurf, Sublime Text, Vim and Neovim:

```bash
./install.sh                     # build + /usr/local/bin + editors
./install.sh --prefix ~/.local   # install to ~/.local/bin (no sudo)
./install.sh --minimal           # build without the optional features
./install.sh --no-editors        # binary only
./install.sh --download          # use a prebuilt release instead of building
./install.sh --uninstall         # remove what it installed
```

Run it as your normal user, not with `sudo ./install.sh` (if you do, it switches
back to your user so the editor files land in your home folder). Restart your
editor afterwards.

The same steps are built into the binary itself, so any `korr` can install itself:

```bash
korr setup                       # copy to the PATH + editor support
korr setup --prefix ~/.local     # binary in ~/.local/bin
korr setup --editors-only        # editor support only
korr setup --uninstall           # remove both
```

A file named `korr-setup-*` (the release installers) runs `korr setup` when started
without arguments.

Manual alternatives:

```bash
# Option A: cargo puts it in ~/.cargo/bin (already on PATH after rustup)
cargo install --path .

# Option B: system-wide on Linux / macOS
sudo install -m 755 target/release/korr /usr/local/bin/korr

# Option C: Windows (PowerShell) — copy and add the folder to PATH
New-Item -ItemType Directory -Force "$env:USERPROFILE\bin"
Copy-Item target\release\korr.exe "$env:USERPROFILE\bin\"
[Environment]::SetEnvironmentVariable("Path", "$env:Path;$env:USERPROFILE\bin", "User")
```

### Running Korr after the build

```bash
korr app.krr arg1 arg2        # run a script (same as: korr run app.krr arg1 arg2)
korr -e 'print(1 + 2)'        # run a one-liner
korr repl                     # interactive shell (type exit or press Ctrl+D to quit)
korr check app.krr            # check syntax and names without running
korr test                     # run test_* functions in *_test.krr files
korr new myapp                # create a full-stack project
```

Without installing, use the path to the binary: `./target/release/korr app.krr`.

### Running a program you built with `korr build`

`korr build` turns a program into **one executable that does not need Korr
installed**:

```bash
korr build main.krr           # → ./main  (Windows: main.exe)
korr build main.krr -o myapp  # choose the name
./myapp                       # run it; arguments go to os.args()
```

All imported `.krr` modules are inside the executable. Other files — `public/`,
templates, `.env`, a SQLite database — are not: keep them next to the executable.
`__dir__` points at the executable's folder, so the program finds them wherever
it is started from. To deploy a web app, copy the executable and its `public/`
folder to the server and run it, for example with systemd:

```ini
# /etc/systemd/system/myapp.service
[Service]
ExecStart=/srv/myapp/myapp
Environment=PORT=8080
Restart=always
User=www-data

[Install]
WantedBy=multi-user.target
```

Put a reverse proxy (nginx, Caddy) in front for HTTPS.

## 5. Cross-compiling

Add the target, then build with `--target`:

| Target triple | Produces | Notes |
|---|---|---|
| `x86_64-unknown-linux-gnu` | Linux x86-64 | default on most Linux PCs |
| `x86_64-unknown-linux-musl` | **fully static** Linux binary | runs on any distro, ideal for servers/containers; needs `musl-tools` |
| `aarch64-unknown-linux-gnu` | Linux ARM64 (Raspberry Pi 4/5, Graviton) | needs `gcc-aarch64-linux-gnu`, or use `cross` |
| `x86_64-pc-windows-msvc` | Windows x86-64 | build on Windows |
| `x86_64-pc-windows-gnu` | Windows x86-64 from Linux | needs `mingw-w64` |
| `aarch64-apple-darwin` / `x86_64-apple-darwin` | macOS Apple Silicon / Intel | build on macOS |

**Static Linux binary (recommended for deployment):**

```bash
sudo apt install musl-tools
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
file target/x86_64-unknown-linux-musl/release/korr   # "statically linked"
```

**Windows from Linux:**

```bash
sudo apt install mingw-w64
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
# → target/x86_64-pc-windows-gnu/release/korr.exe
```

**Linux ARM64 from x86-64:**

```bash
sudo apt install gcc-aarch64-linux-gnu
rustup target add aarch64-unknown-linux-gnu
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
  cargo build --release --target aarch64-unknown-linux-gnu
```

Or skip the toolchain setup with [`cross`](https://github.com/cross-rs/cross)
(uses Docker): `cargo install cross && cross build --release --target aarch64-unknown-linux-gnu`.

**macOS universal binary** (on a Mac):

```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --release --target aarch64-apple-darwin
cargo build --release --target x86_64-apple-darwin
lipo -create -output korr \
  target/aarch64-apple-darwin/release/korr \
  target/x86_64-apple-darwin/release/korr
```

### Bundling apps for other platforms

`korr build` copies a Korr runtime and appends your program to it. By default it
uses the running `korr`; `--runtime` lets you pick a runtime built for another
platform:

```bash
korr build app.krr --runtime target/x86_64-pc-windows-gnu/release/korr.exe -o app.exe
korr build app.krr --runtime target/aarch64-unknown-linux-gnu/release/korr -o app-arm64
```

## 6. Optional tuning

| Goal | How |
|---|---|
| Fastest binary for *this* machine only | `RUSTFLAGS="-C target-cpu=native" cargo build --release` |
| Smallest binary | set `opt-level = "z"` and add `panic = "abort"` in `[profile.release]` (slower, and a crash inside the interpreter can no longer be reported as an exit code) |
| Faster compile while developing | `cargo build` (debug) or `cargo check` |

## 7. Release automation (GitHub Actions)

Two workflows ship with the repository:

* [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) — on every push to
  `main` and every pull request: `cargo test`, the Korr test suites and a minimal
  build, on Linux, macOS and Windows.
* [`.github/workflows/release.yml`](../../.github/workflows/release.yml) — on a tag
  `v*`: builds Linux (x86_64, ARM64), macOS (Apple Silicon, Intel) and Windows
  (x64), runs a smoke test, packages archives plus `korr-setup-*` installers,
  writes `SHA256SUMS.txt` and publishes the GitHub release with the notes from
  [`.github/release-notes.md`](../../.github/release-notes.md).

To publish a release, bump `version` in `Cargo.toml`, commit, then:

```bash
git tag v0.8.0
git push origin v0.8.0
```

## 8. Troubleshooting

| Problem | Fix |
|---|---|
| `feature edition2024 is required` | Rust is too old: `rustup update stable`. |
| `linker 'cc' not found` | Install `build-essential` (Linux) or Xcode CLT (macOS). |
| `failed to run custom build command for libsqlite3-sys` or `ring` | A C compiler is missing: install `build-essential` / Xcode CLT / MSVC Build Tools, or build without those features. |
| `linking with link.exe failed` (Windows) | Install "Desktop development with C++" from the Visual Studio Build Tools. |
| musl build fails with `musl-gcc not found` | `sudo apt install musl-tools`. |
| `error: could not find Cargo.toml` | Run commands from the repository root. |
| Programs run slowly | Make sure you built with `--release`. |

## 9. Source layout

| File | Responsibility |
|---|---|
| `src/main.rs` | CLI: run, repl, check, test, build, new |
| `src/lexer.rs` | text → tokens (indentation, strings, interpolation) |
| `src/parser.rs` | tokens → syntax tree |
| `src/ast.rs` | syntax tree types |
| `src/resolver.rs` | compile-time name resolution and checks |
| `src/compiler.rs` | syntax tree → register bytecode (specialised instructions for hot patterns) |
| `src/vm.rs` | the bytecode virtual machine (instructions, call frames, `try` handlers) |
| `src/interp.rs` | runtime services: errors, calls from Rust, operators, fields, imports |
| `src/value.rs` | runtime values |
| `src/error.rs` | error reporting |
| `src/stdlib/` | built-in functions and modules (`http`, `json`, `crypto`, `fs`, ...) |

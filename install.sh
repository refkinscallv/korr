#!/usr/bin/env bash
# Korr installer for Linux and macOS.
#
# Download a prebuilt release (nothing else needed):
#   curl -fsSL https://raw.githubusercontent.com/refkinscallv/korr/main/install.sh | bash
#   curl -fsSL https://raw.githubusercontent.com/refkinscallv/korr/main/install.sh | bash -s -- --prefix ~/.local
#
# From a clone of the repository (builds from source with the latest stable Rust):
#   ./install.sh
#
# It installs `korr` (default /usr/local/bin, sudo only for that copy), adds it to
# your PATH and installs editor support for the editors it finds (VS Code,
# VSCodium, Cursor, Windsurf, Sublime Text, Vim, Neovim). Missing requirements
# (Git, and for source builds a C compiler and Rust) are installed with your
# system's package manager after asking (or without asking, with --yes).
#
# Options:
#   --prefix DIR      install the binary to DIR/bin (e.g. ~/.local: no sudo)
#   --version vX.Y.Z  release to download (default: the latest)
#   --download        download a release even inside a clone
#   --source          build from source (clones the repository when needed)
#   --static          Linux: use the static (musl) build, which runs on any distro
#   --minimal         source build without optional features (databases, regex, HTTPS client)
#   --no-rust-update  source build: do not run `rustup update stable` first
#   --no-editors      binary only
#   --editors-only    editor support only
#   --yes             install missing requirements without asking
#   --uninstall       remove the binary and the editor support

set -euo pipefail

REPO="refkinscallv/korr"
PREFIX="/usr/local"
VERSION="latest"
MODE="" MINIMAL=0 EDITORS=1 BINARY=1 UNINSTALL=0 STATIC=0 YES=0 RUST_UPDATE=1

while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) PREFIX="${2:?--prefix needs a folder}"; shift ;;
        --prefix=*) PREFIX="${1#*=}" ;;
        --version) VERSION="${2:?--version needs a tag}"; shift ;;
        --version=*) VERSION="${1#*=}" ;;
        --download) MODE=download ;;
        --source) MODE=source ;;
        --static) STATIC=1 ;;
        --minimal) MINIMAL=1 ;;
        --no-rust-update) RUST_UPDATE=0 ;;
        --no-editors) EDITORS=0 ;;
        --editors-only) BINARY=0 ;;
        --yes|-y) YES=1 ;;
        --uninstall) UNINSTALL=1 ;;
        -h|--help) sed -n '2,32p' "${BASH_SOURCE[0]:-/dev/null}" 2>/dev/null | sed 's/^# \{0,1\}//' || true; exit 0 ;;
        *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
    esac
    shift
done
PREFIX="${PREFIX/#\~/$HOME}"
BIN_DIR="$PREFIX/bin"

die()  { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
say()  { printf '\033[1m%s\033[0m\n' "$*"; }
note() { printf '  %s\n' "$*"; }
have() { command -v "$1" >/dev/null 2>&1; }

# version_ge A B: true when version A >= B (plain bash; macOS sort has no -V)
version_ge() {
    local IFS=. i x y
    local -a a b
    read -r -a a <<< "$1"
    read -r -a b <<< "$2"
    for ((i = 0; i < ${#b[@]}; i++)); do
        x="${a[i]:-0}"; y="${b[i]:-0}"
        x="${x%%[!0-9]*}"; y="${y%%[!0-9]*}"
        ((10#${x:-0} > 10#${y:-0})) && return 0
        ((10#${x:-0} < 10#${y:-0})) && return 1
    done
    return 0
}

# Started with sudo: work as the real user (their toolchain and editor folders).
if [ "$(id -u)" -eq 0 ] && [ -n "${SUDO_USER:-}" ] && [ "$SUDO_USER" != root ] && [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
    echo "Running as $SUDO_USER (sudo is only used where it is needed)."
    exec sudo -H -u "$SUDO_USER" -- "$0" "$@"
fi

SUDO=""
[ "$(id -u)" -ne 0 ] && SUDO="sudo"

# ---------- asking and installing requirements ----------

# Yes/no question; works under `curl | bash` by reading the terminal.
confirm() {
    [ $YES -eq 1 ] && return 0
    if [ -r /dev/tty ] && [ -w /dev/tty ]; then
        printf '%s [Y/n] ' "$1" > /dev/tty
        local answer=""
        read -r answer < /dev/tty || answer=n
        case "$answer" in ''|y|Y|yes|YES) return 0 ;; *) return 1 ;; esac
    fi
    return 1   # no terminal and no --yes: do not change the system
}

package_manager() {
    if [ "$(uname -s)" = Darwin ]; then have brew && echo brew || echo none; return; fi
    for pm in apt-get dnf yum pacman zypper apk; do
        if have "$pm"; then echo "$pm"; return; fi
    done
    echo none
}

# Installs a requirement: what = git | cc
install_requirement() {
    local what=$1 pm pkgs=""
    pm="$(package_manager)"
    if [ "$(uname -s)" = Darwin ] && [ "$what" = cc ]; then
        note "A C compiler comes with Apple's Command Line Tools."
        confirm "Install the Command Line Tools now?" || return 1
        xcode-select --install 2>/dev/null || true
        die "finish the Command Line Tools installer that just opened, then run this script again"
    fi
    case "$pm:$what" in
        apt-get:git) pkgs="git" ;;      apt-get:cc) pkgs="build-essential" ;;
        dnf:git|yum:git) pkgs="git" ;;  dnf:cc|yum:cc) pkgs="gcc make" ;;
        pacman:git) pkgs="git" ;;       pacman:cc) pkgs="base-devel" ;;
        zypper:git) pkgs="git" ;;       zypper:cc) pkgs="gcc make" ;;
        apk:git) pkgs="git" ;;          apk:cc) pkgs="build-base" ;;
        brew:git) pkgs="git" ;;
        *) return 1 ;;
    esac
    confirm "Install $pkgs with $pm?" || return 1
    case "$pm" in
        apt-get) $SUDO apt-get update -qq && $SUDO apt-get install -y $pkgs ;;
        dnf|yum) $SUDO "$pm" install -y $pkgs ;;
        pacman) $SUDO pacman -S --needed --noconfirm $pkgs ;;
        zypper) $SUDO zypper --non-interactive install $pkgs ;;
        apk) $SUDO apk add --no-cache $pkgs ;;
        brew) brew install $pkgs ;;
    esac
}

require() {   # require <command> <requirement> <why>
    have "$1" && return 0
    say "Missing: $1 ($3)"
    install_requirement "$2" && have "$1" && return 0
    return 1
}

# Latest stable Rust through rustup: installs rustup when Rust is missing or
# too old, otherwise updates the stable toolchain.
ensure_rust() {
    [ -x "$HOME/.cargo/bin/cargo" ] && PATH="$HOME/.cargo/bin:$PATH"
    if have rustup; then
        if [ $RUST_UPDATE -eq 1 ]; then
            say "Updating Rust (rustup update stable)"
            rustup update stable --no-self-update || note "could not update Rust; using the installed toolchain"
        fi
        CARGO=(cargo +stable)
        return
    fi
    if have cargo; then
        # A distribution package, not managed by rustup: check the minimum version.
        local v
        v="$(rustc --version 2>/dev/null | awk '{print $2}')"
        if version_ge "$v" 1.85.0; then
            note "Using Rust $v from your system (install rustup to always build with the latest stable Rust)."
            CARGO=(cargo)
            return
        fi
        say "Your Rust ($v) is older than Korr needs (1.85+)."
    else
        say "Rust is not installed (needed to build from source)."
    fi
    have curl || die "curl is required to install Rust"
    confirm "Install the latest stable Rust with rustup (https://rustup.rs)?" \
        || die "install Rust from https://rustup.rs, or install a prebuilt release: ./install.sh --download"
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
    PATH="$HOME/.cargo/bin:$PATH"
    CARGO=(cargo +stable)
}

# ---------- mode ----------

ROOT=""
if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
    ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fi
IN_CLONE=0
[ -n "$ROOT" ] && [ -f "$ROOT/Cargo.toml" ] && [ -f "$ROOT/src/main.rs" ] && IN_CLONE=1
if [ -z "$MODE" ]; then
    if [ $IN_CLONE -eq 1 ]; then MODE=source; else MODE=download; fi
fi

# ---------- uninstall ----------

if [ $UNINSTALL -eq 1 ]; then
    KORR="$(command -v korr || true)"
    [ -x "$BIN_DIR/korr" ] && KORR="$BIN_DIR/korr"
    [ -n "$KORR" ] || die "korr is not installed (nothing on PATH or in $BIN_DIR)"
    [ $EDITORS -eq 1 ] && "$KORR" setup --uninstall --editors-only
    if [ $BINARY -eq 1 ]; then
        dir="$(dirname "$KORR")"
        if [ -w "$dir" ]; then rm -f -- "$KORR"; else sudo rm -f -- "$KORR"; fi
        echo "  + removed $KORR"
    fi
    exit 0
fi

TMP="$(mktemp -d)"
trap 'rm -r -- "$TMP"' EXIT

# ---------- source build ----------

build_from_source() {
    local src=$ROOT
    if [ $IN_CLONE -eq 0 ]; then
        require git git "to download the source" || die "Git is required: install it and run again"
        say "Cloning $REPO"
        local ref=()
        [ "$VERSION" != latest ] && ref=(--branch "$VERSION")
        git clone --quiet --depth 1 ${ref[@]+"${ref[@]}"} "https://github.com/$REPO.git" "$TMP/korr-src"
        src="$TMP/korr-src"
    fi
    require cc cc "a C compiler builds the bundled SQLite and the TLS library" \
        || die "install a C compiler (gcc or clang) and run again"
    ensure_rust
    say "Building korr from source"
    local features=()
    [ $MINIMAL -eq 1 ] && features=(--no-default-features)
    (cd "$src" && "${CARGO[@]}" build --release ${features[@]+"${features[@]}"})
    NEW="$src/target/release/korr"
}

# ---------- prebuilt download ----------

# Linux: the regular build needs glibc 2.34+; otherwise use the static build.
needs_static() {
    [ $STATIC -eq 1 ] && return 0
    [ "$(uname -s)" = Linux ] || return 1
    local v
    v="$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}')"
    [ -z "$v" ] && return 0                                   # musl (Alpine) or unknown libc
    ! version_ge "$v" 2.34
}

download() {   # download <asset> to $TMP/<asset>
    local asset=$1 url
    if [ "$VERSION" = latest ]; then
        url="https://github.com/$REPO/releases/latest/download/$asset"
    else
        url="https://github.com/$REPO/releases/download/$VERSION/$asset"
    fi
    say "Downloading $asset ($VERSION)"
    if have curl; then curl -fL --progress-bar -o "$TMP/$asset" "$url"
    elif have wget; then wget -q --show-progress -O "$TMP/$asset" "$url"
    else die "curl or wget is required"; fi
}

download_release() {
    local os arch suffix=""
    case "$(uname -s)" in
        Linux) os=linux ;;
        Darwin) os=macos ;;
        *) die "unsupported system $(uname -s); on Windows use install.ps1" ;;
    esac
    case "$(uname -m)" in
        x86_64|amd64) arch=x86_64 ;;
        aarch64|arm64) arch=aarch64 ;;
        *) die "no prebuilt korr for $(uname -m); build from source: --source" ;;
    esac
    if [ $os = linux ] && needs_static; then
        suffix="-musl"
        if [ $STATIC -eq 1 ]; then
            note "Using the static Linux build (--static)."
        else
            note "Using the static Linux build (no glibc 2.34+ found)."
        fi
    fi
    local asset="korr-$os-$arch$suffix.tar.gz"
    download "$asset" || die "download failed; check your connection or build from source: --source"
    mkdir -p "$TMP/pkg" && tar -xzf "$TMP/$asset" -C "$TMP/pkg"
    NEW="$TMP/pkg/korr"
    if ! "$NEW" version >/dev/null 2>&1; then
        [ $os = linux ] && [ -z "$suffix" ] || die "the downloaded korr does not run on this system; try: --source"
        note "The regular build does not run here; switching to the static build."
        asset="korr-$os-$arch-musl.tar.gz"
        download "$asset" || die "download failed"
        rm -rf "$TMP/pkg" && mkdir -p "$TMP/pkg" && tar -xzf "$TMP/$asset" -C "$TMP/pkg"
        "$NEW" version >/dev/null 2>&1 || die "korr does not run on this system; try: --source"
    fi
}

if [ "$MODE" = source ]; then build_from_source; else download_release; fi
[ -x "$NEW" ] || die "no korr binary at $NEW"
echo

# ---------- install ----------

if [ $BINARY -eq 0 ]; then
    "$NEW" setup --editors-only
else
    probe="$BIN_DIR"
    while [ ! -e "$probe" ]; do probe="$(dirname "$probe")"; done
    setup_args=()
    [ $EDITORS -eq 0 ] && setup_args+=(--no-editors)
    if [ -w "$probe" ]; then
        "$NEW" setup --prefix "$PREFIX" ${setup_args[@]+"${setup_args[@]}"}
    else
        # System folder: copy the binary with sudo, the rest as you.
        say "Installing the binary to $BIN_DIR (sudo)"
        have sudo || die "no permission to write $BIN_DIR; use --prefix ~/.local"
        sudo mkdir -p "$BIN_DIR"
        sudo install -m 755 "$NEW" "$BIN_DIR/korr"
        echo "  + $BIN_DIR/korr"
        [ $EDITORS -eq 1 ] && "$BIN_DIR/korr" setup --editors-only
    fi
fi

# Git is optional: only the package manager (korr add / korr install) needs it.
if ! have git; then
    echo
    say "Optional: Git is not installed (needed for packages: korr add, korr install)"
    install_requirement git || note "install Git later from https://git-scm.com to use packages"
fi

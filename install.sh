#!/usr/bin/env bash
# Korr installer for Linux and macOS.
#
# Download a release (no Rust needed):
#   curl -fsSL https://raw.githubusercontent.com/refkinscallv/korr/main/install.sh | bash
#   curl -fsSL https://raw.githubusercontent.com/refkinscallv/korr/main/install.sh | bash -s -- --prefix ~/.local
#
# From a clone of the repository (builds from source, needs Rust 1.85+):
#   ./install.sh
#
# Either way it installs `korr` (default /usr/local/bin, sudo only for that
# copy), adds it to your PATH and installs editor support for the editors it
# finds (VS Code, VSCodium, Cursor, Windsurf, Sublime Text, Vim, Neovim).
#
# Options:
#   --prefix DIR      install the binary to DIR/bin (e.g. ~/.local: no sudo)
#   --version vX.Y.Z  release to download (default: the latest)
#   --download        download a release even inside a clone
#   --minimal         source build without optional features (databases, regex, HTTPS client)
#   --no-editors      binary only
#   --editors-only    editor support only
#   --uninstall       remove the binary and the editor support

set -euo pipefail

REPO="refkinscallv/korr"
PREFIX="/usr/local"
VERSION="latest"
MODE="" MINIMAL=0 EDITORS=1 BINARY=1 UNINSTALL=0

while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) PREFIX="${2:?--prefix needs a folder}"; shift ;;
        --prefix=*) PREFIX="${1#*=}" ;;
        --version) VERSION="${2:?--version needs a tag}"; shift ;;
        --version=*) VERSION="${1#*=}" ;;
        --download) MODE=download ;;
        --minimal) MINIMAL=1 ;;
        --no-editors) EDITORS=0 ;;
        --editors-only) BINARY=0 ;;
        --uninstall) UNINSTALL=1 ;;
        -h|--help) sed -n '2,25p' "${BASH_SOURCE[0]:-/dev/null}" 2>/dev/null | sed 's/^# \{0,1\}//' || true; exit 0 ;;
        *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
    esac
    shift
done
PREFIX="${PREFIX/#\~/$HOME}"
BIN_DIR="$PREFIX/bin"

die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
say() { printf '\033[1m%s\033[0m\n' "$*"; }

# Started with sudo: work as the real user (their toolchain and editor folders).
if [ "$(id -u)" -eq 0 ] && [ -n "${SUDO_USER:-}" ] && [ "$SUDO_USER" != root ] && [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
    echo "Running as $SUDO_USER (sudo is only used to copy the binary)."
    exec sudo -H -u "$SUDO_USER" -- "$0" "$@"
fi

# Inside a clone of the repository?
ROOT=""
if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
    ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fi
if [ -z "$MODE" ]; then
    if [ -n "$ROOT" ] && [ -f "$ROOT/Cargo.toml" ] && [ -f "$ROOT/src/main.rs" ]; then MODE=source; else MODE=download; fi
fi

# Run a command with sudo when the target folder is not writable.
as_needed() {
    local probe=$1; shift
    while [ ! -e "$probe" ]; do probe="$(dirname "$probe")"; done
    if [ -w "$probe" ]; then "$@"
    elif command -v sudo >/dev/null; then sudo "$@"
    else die "no permission to write $1 — use --prefix ~/.local"; fi
}

# ---------- uninstall ----------

if [ $UNINSTALL -eq 1 ]; then
    KORR="$(command -v korr || true)"
    [ -x "$BIN_DIR/korr" ] && KORR="$BIN_DIR/korr"
    [ -n "$KORR" ] || die "korr is not installed (nothing on PATH or in $BIN_DIR)"
    [ $EDITORS -eq 1 ] && "$KORR" setup --uninstall --editors-only
    if [ $BINARY -eq 1 ]; then
        as_needed "$(dirname "$KORR")" rm -f -- "$KORR"
        echo "  + removed $KORR"
    fi
    exit 0
fi

# ---------- get a korr binary ----------

TMP="$(mktemp -d)"
trap 'rm -r -- "$TMP"' EXIT

if [ "$MODE" = source ]; then
    say "Building korr from source"
    [ -x "$HOME/.cargo/bin/cargo" ] && PATH="$HOME/.cargo/bin:$PATH"
    command -v cargo >/dev/null 2>&1 || die "Rust is not installed. Either install it:
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  or install a prebuilt release instead:  ./install.sh --download"
    features=()
    [ $MINIMAL -eq 1 ] && features=(--no-default-features)
    (cd "$ROOT" && cargo build --release ${features[@]+"${features[@]}"})
    NEW="$ROOT/target/release/korr"
else
    case "$(uname -s)" in
        Linux) os=linux ;;
        Darwin) os=macos ;;
        *) die "unsupported system $(uname -s) — on Windows use install.ps1" ;;
    esac
    case "$(uname -m)" in
        x86_64|amd64) arch=x86_64 ;;
        aarch64|arm64) arch=aarch64 ;;
        *) die "no prebuilt korr for $(uname -m); build from source instead" ;;
    esac
    asset="korr-$os-$arch.tar.gz"
    if [ "$VERSION" = latest ]; then
        url="https://github.com/$REPO/releases/latest/download/$asset"
    else
        url="https://github.com/$REPO/releases/download/$VERSION/$asset"
    fi
    say "Downloading $asset ($VERSION)"
    if command -v curl >/dev/null; then curl -fL --progress-bar -o "$TMP/$asset" "$url" || die "download failed: $url"
    elif command -v wget >/dev/null; then wget -q --show-progress -O "$TMP/$asset" "$url" || die "download failed: $url"
    else die "curl or wget is required"; fi
    tar -xzf "$TMP/$asset" -C "$TMP"
    NEW="$TMP/korr"
fi
[ -x "$NEW" ] || die "no korr binary at $NEW"
echo

# ---------- install ----------

setup_args=()
[ $EDITORS -eq 0 ] && setup_args+=(--no-editors)

if [ $BINARY -eq 0 ]; then
    exec "$NEW" setup --editors-only
fi

probe="$BIN_DIR"
while [ ! -e "$probe" ]; do probe="$(dirname "$probe")"; done
if [ -w "$probe" ]; then
    "$NEW" setup --prefix "$PREFIX" ${setup_args[@]+"${setup_args[@]}"}
else
    # System folder: copy the binary with sudo, the rest as you.
    say "Installing the binary to $BIN_DIR (sudo)"
    command -v sudo >/dev/null || die "no permission to write $BIN_DIR — use --prefix ~/.local"
    sudo mkdir -p "$BIN_DIR"
    sudo install -m 755 "$NEW" "$BIN_DIR/korr"
    echo "  + $BIN_DIR/korr"
    if [ $EDITORS -eq 1 ]; then
        "$BIN_DIR/korr" setup --editors-only
    fi
fi

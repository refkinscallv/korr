#!/usr/bin/env bash
# Profile a Korr program without perf or root: bench/profile/profile.sh program.krr [args...]
#
# Builds korr with line tables into target/profiling (Cargo.toml is not changed),
# samples the program with gdb about 1000 times a second and prints the hottest
# functions and source lines. Needs gdb. The program should run for at least a
# second or two; loop it if it is shorter.
set -euo pipefail
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$DIR/../.." && pwd)"
[ $# -ge 1 ] || { echo "usage: $0 program.krr [args...]" >&2; exit 2; }
command -v gdb >/dev/null || { echo "gdb is required (sudo apt install gdb)" >&2; exit 1; }
(cd "$ROOT" && CARGO_TARGET_DIR="$ROOT/target/profiling" CARGO_PROFILE_RELEASE_STRIP=false \
    CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release --quiet)
OUT="$(mktemp)"
trap 'rm -f -- "$OUT"' EXIT
(cd "$ROOT" && KORR_ROOT="$ROOT" PROF_OUT="$OUT" gdb -q -batch -ex "set debuginfod enabled off" -x "$DIR/sampler.py" \
    --args "$ROOT/target/profiling/release/korr" "$@" >/dev/null 2>&1) || true
# show each hot line of Korr's sources next to its percentage
while IFS= read -r line; do
    if [[ "$line" =~ ^\ *([0-9.]+%)\ +(src/[^:]+):([0-9]+)$ ]] && [ -f "$ROOT/${BASH_REMATCH[2]}" ]; then
        code="$(sed -n "${BASH_REMATCH[3]}p" "$ROOT/${BASH_REMATCH[2]}" | sed 's/^ *//' | cut -c1-80)"
        printf '%7s  %-28s %s\n' "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}:${BASH_REMATCH[3]}" "$code"
    else
        echo "$line"
    fi
done < "$OUT"

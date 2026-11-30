#!/usr/bin/env bash
# Workload benchmark: everyday operations (calls, arrays, maps, strings,
# structs, floats, callbacks) in Korr, PHP, Node.js and Python.
#
# Usage (no sudo needed):
#   bench/suite.sh                        # one run per language
#   RUNS=3 bench/suite.sh                 # best of 3 runs per case
#   NODE_BIN=/path/to/node bench/suite.sh # pick a binary (also KORR, PHP_BIN, PYTHON_BIN)
#
# Each program runs a 50 ms CPU warm-up, then warms every case up once and
# times it itself, so interpreter start-up is excluded. Times are in milliseconds; lower is better.

set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(dirname "$DIR")"
RUNS="${RUNS:-1}"

KORR="${KORR:-$ROOT/target/release/korr}"
PHP_BIN="${PHP_BIN:-php}"
NODE_BIN="${NODE_BIN:-node}"
PYTHON_BIN="${PYTHON_BIN:-python3}"

if [ ! -x "$KORR" ]; then
    echo "Building korr (release)..." >&2
    (cd "$ROOT" && cargo build --release --quiet)
fi

LANGS=(
    "Korr|$KORR|$DIR/suite.krr"
    "PHP|$PHP_BIN|$DIR/suite.php"
    "Node.js|$NODE_BIN|$DIR/suite.js"
    "Python|$PYTHON_BIN|$DIR/suite.py"
)

TMP="$(mktemp -d)"
trap 'rm -r -- "$TMP"' EXIT

names=()
for entry in "${LANGS[@]}"; do
    IFS='|' read -r name bin script <<< "$entry"
    if ! command -v "$bin" >/dev/null 2>&1; then
        echo "skip $name: '$bin' not found in PATH" >&2
        continue
    fi
    names+=("$name")
    for ((r = 1; r <= RUNS; r++)); do
        "$bin" "$script" > "$TMP/$name.$r" || { echo "$name failed" >&2; exit 1; }
    done
done

# Best (lowest) time per case and language.
python3 - "$TMP" "$RUNS" "${names[@]}" <<'EOF'
import sys
tmp, runs, names = sys.argv[1], int(sys.argv[2]), sys.argv[3:]
cases, best = [], {}
for n in names:
    for r in range(1, runs + 1):
        for line in open(f"{tmp}/{n}.{r}"):
            parts = line.split()
            i = parts.index("ms")
            case, ms = " ".join(parts[:i - 1]), float(parts[i - 1])
            if case not in cases:
                cases.append(case)
            key = (case, n)
            best[key] = min(best.get(key, ms), ms)
print("| Case | " + " | ".join(names) + " |")
print("|---|" + "---:|" * len(names))
for c in cases:
    print(f"| {c} | " + " | ".join(f"{best[(c, n)]:.2f}" if (c, n) in best else "-" for n in names) + " |")
EOF

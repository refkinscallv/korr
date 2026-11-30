#!/usr/bin/env bash
# Loop benchmark: Korr vs PHP vs Node.js vs Python.
#
# Usage (no sudo needed):
#   bench/run.sh                          # 1M, 10M, 100M iterations, 1 run each
#   RUNS=3 bench/run.sh                   # best of 3 runs per cell
#   bench/run.sh 1000000 5000000          # custom sizes
#   NODE_BIN=/path/to/node bench/run.sh   # pick a specific binary
#                                         # (also KORR, PHP_BIN, PYTHON_BIN)
#
# Each program sums 0..n-1 in a function and reports its own time, so
# interpreter start-up is excluded. Every program first runs a 50 ms warm-up so
# the CPU has reached full clock speed when timing starts. Results are checked against n*(n-1)/2.

set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(dirname "$DIR")"
RUNS="${RUNS:-1}"
SIZES=("$@")
[ ${#SIZES[@]} -eq 0 ] && SIZES=(1000000 10000000 100000000)

if [ "${EUID:-$(id -u)}" -eq 0 ] && [ -n "${SUDO_USER:-}" ]; then
    echo "warning: running under sudo — PATH is reset, so tools installed in your" >&2
    echo "         home folder (node, php, python, ...) may be missing or different." >&2
    echo "         This benchmark does not need root: run it without sudo." >&2
    echo >&2
fi

KORR="${KORR:-$ROOT/target/release/korr}"
PHP_BIN="${PHP_BIN:-php}"
NODE_BIN="${NODE_BIN:-node}"
PYTHON_BIN="${PYTHON_BIN:-python3}"

if [ ! -x "$KORR" ]; then
    echo "Building korr (release)..." >&2
    (cd "$ROOT" && cargo build --release --quiet)
fi

# name | binary | script
LANGS=(
    "Korr|$KORR|$DIR/loop.krr"
    "PHP|$PHP_BIN|$DIR/loop.php"
    "Node.js|$NODE_BIN|$DIR/loop.js"
    "Python|$PYTHON_BIN|$DIR/loop.py"
)

version() {
    local name=$1 bin=$2
    case "$name" in
        Korr)    "$bin" version 2>/dev/null ;;
        PHP)     "$bin" -r '$s = function_exists("opcache_get_status") ? @opcache_get_status(false) : false;
                         $jit = is_array($s) && !empty($s["jit"]["on"]) ? "on" : "off";
                         $xd = extension_loaded("xdebug") ? ", Xdebug loaded — PHP will be much slower" : "";
                         echo "PHP ", PHP_VERSION, " (JIT ", $jit, $xd, ")\n";' 2>/dev/null ;;
        Node.js) echo "Node.js $("$bin" --version 2>/dev/null)" ;;
        Python)  "$bin" --version 2>/dev/null ;;
    esac
}

human() {
    local n=$1
    if   (( n % 1000000 == 0 )); then echo "$(( n / 1000000 ))M"
    elif (( n % 1000 == 0 ));    then echo "$(( n / 1000 ))K"
    else echo "$n"; fi
}

echo "Loop benchmark — sum of 0..n-1, best of $RUNS run(s), time in ms"
echo "CPU: $(grep -m1 'model name' /proc/cpuinfo 2>/dev/null | cut -d: -f2 | sed 's/^ //' || uname -m)"
echo

header="| Language |"
divider="|---|"
for n in "${SIZES[@]}"; do header+=" $(human "$n") |"; divider+="---:|"; done
rows=()

for entry in "${LANGS[@]}"; do
    IFS='|' read -r name bin script <<< "$entry"
    if ! path=$(command -v "$bin" 2>/dev/null); then
        echo "skip $name: '$bin' not found in PATH (set ${name^^}_BIN=/path/to/$bin)" | sed 's/NODE.JS_BIN/NODE_BIN/; s/KORR_BIN/KORR/' >&2
        continue
    fi
    echo "  $(version "$name" "$path")  [$path]" >&2
    row="| $name |"
    for n in "${SIZES[@]}"; do
        expected=$(( n * (n - 1) / 2 ))
        best=""
        for (( r = 0; r < RUNS; r++ )); do
            out=$("$path" "$script" "$n" 2>&1) || { best="error"; break; }
            result="${out%% *}"
            ms="${out##* }"
            if [ "$result" != "$expected" ]; then best="wrong ($result)"; break; fi
            if [ -z "$best" ] || awk "BEGIN{exit !($ms < $best)}"; then best="$ms"; fi
        done
        echo "    $(human "$n"): $best ms" >&2
        row+=" $best |"
    done
    rows+=("$row")
done

echo
echo "$header"
echo "$divider"
printf '%s\n' "${rows[@]}"

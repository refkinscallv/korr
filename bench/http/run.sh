#!/usr/bin/env bash
# HTTP server benchmark: requests per second with 1, 2, 4 and 8 workers.
#
#   bench/http/run.sh                 # 20000 requests, 32 concurrent clients
#   REQUESTS=50000 CLIENTS=64 bench/http/run.sh
#
# Builds the load generator (bench/http/loadgen.rs) with rustc, starts
# bench/http/app.krr with each worker count and measures it. The load generator
# runs on the same machine, so it takes CPU time from the server too.
set -euo pipefail
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$DIR/../.." && pwd)"
KORR="${KORR:-$ROOT/target/release/korr}"
REQUESTS="${REQUESTS:-20000}"
CLIENTS="${CLIENTS:-32}"
TMP="$(mktemp -d)"
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf -- "$TMP"' EXIT
[ -x "$KORR" ] || (cd "$ROOT" && cargo build --release --quiet)
rustc -O -o "$TMP/loadgen" "$DIR/loadgen.rs"
port=18300
for workers in 1 2 4 8; do
    port=$((port + 1))
    "$KORR" "$DIR/app.krr" "$workers" "$port" > /dev/null 2>&1 &
    pid=$!
    for _ in $(seq 50); do
        (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null && break
        sleep 0.1
    done
    sleep 0.5
    printf 'workers %-2s ' "$workers"
    "$TMP/loadgen" "127.0.0.1:$port" / "$REQUESTS" "$CLIENTS"
    kill "$pid"
    wait "$pid" 2>/dev/null || true
done

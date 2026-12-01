#!/usr/bin/env bash
# The checks every release must pass (docs/internals/09-releases.md):
#
#   1. bugs:      formatting, Clippy, unit and integration tests, Korr test suites
#   2. security:  the end-to-end security suite against a real server
#   3. docs:      links and examples in the docs, editor data in sync, changelog entry
#   4. speed:     the benchmark suite (bench/RESULTS.md) and the HTTP benchmark
#
#   scripts/release-check.sh 0.14.0        # all checks for version 0.14.0
#   SKIP_BENCH=1 scripts/release-check.sh 0.14.0
#
# Run it on a machine that is otherwise idle: benchmark runs that vary too much
# are reported, and must be repeated before their numbers are published.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
VERSION="${1:?usage: scripts/release-check.sh <version>}"
step() { printf '\n== %s\n' "$*"; }

step "1. bugs"
cargo fmt --check
cargo clippy --release --all-targets -- -D warnings
cargo build --release
cargo test --release
./target/release/korr test tests
./target/release/korr fmt --check .

step "2. security (end to end)"
cargo test --release --test security

step "3. docs"
python3 scripts/check-docs.py
python3 editors/tools/gen-editors.py > /dev/null
git diff --quiet -- editors/ || { echo "editor data is out of date: commit the regenerated files in editors/"; exit 1; }
grep -q "^## \[$VERSION\]" CHANGELOG.md || { echo "CHANGELOG.md has no section for $VERSION"; exit 1; }
grep -q "^version = \"$VERSION\"" Cargo.toml || { echo "Cargo.toml is not at version $VERSION"; exit 1; }
./target/release/korr version | grep -q "korr $VERSION " || { echo "korr version does not say $VERSION"; exit 1; }

step "4. speed"
if [ "${SKIP_BENCH:-}" = 1 ]; then
    echo "skipped (SKIP_BENCH=1): run it before publishing numbers"
else
    python3 bench/run.py --runs 5
    bench/http/run.sh
fi

step "all release checks passed for $VERSION"

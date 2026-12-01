# Testing and quality

[Internals index](README.md)

## Test layers

| Layer | Where | Run with |
|---|---|---|
| Korr test suites | `tests/*_test.krr`, `examples/**/*_test.krr` | `korr test tests`, `korr test examples` |
| CLI and bundling | `tests/cli.rs` (runs the real binary) | `cargo test --release` |
| Rust units | `#[cfg(test)]` blocks, e.g. `tools/pkg.rs`, `stdlib/multipart.rs`, `stdlib/session.rs` | `cargo test --release` |
| Documentation | every `korr` code block in the docs, every link | `python3 scripts/check-docs.py` |

Korr tests are functions named `test_*`; `assert` and `assert_eq` fail them. Web
code is tested with `app.request(...)`, which goes through the same code path as a
real request without opening a socket.

## Continuous integration

`.github/workflows/ci.yml` runs on every push to `main` and every pull request:

* format (`cargo fmt --check`) and lint (`cargo clippy -- -D warnings`);
* all tests on Linux, macOS and Windows;
* a build without optional features;
* the static musl build with its tests, and timings next to the glibc build;
* the documentation checks.

## End-to-end security checks

`tests/security.rs` starts real Korr servers and attacks them over sockets, the
way an attacker would: path traversal into static files, XSS, header injection,
oversized and malformed requests, SQL injection, forged session cookies and
missing CSRF tokens, cross-site WebSocket connections and malformed frames, CORS
from another site, rate limits, slow clients, and error pages that must not leak
details. It runs in CI on Linux, macOS and Windows and is one of the
[release gates](09-releases.md#release-gates). When a protection is added, or a
security bug is fixed, a check is added here first.

## Benchmarks

* `python3 bench/run.py`: the main suite. 23 workloads in six categories (core
  language, collections, strings, objects, classic algorithms, standard library)
  in Korr, PHP, Node.js and Python. The programs are in `bench/workloads/`; each
  case prints a checksum and the runner fails when the languages disagree, so a
  faster number can never come from doing less work. Each case runs in its own
  process, once to warm up and once timed, several times (median); the runner
  also measures start-up time and peak memory, and writes `bench/RESULTS.md` and
  `bench/results.json`. `--only name` runs a subset.
* `bench/run.sh`: a tight loop in Korr, PHP, Node.js and Python.
* `bench/suite.sh`: eight small everyday workloads (the older suite, kept because
  CI runs `bench/suite.krr` as a smoke test).

Changes to the compiler or VM should include numbers from `bench/run.py` (at
least for the affected cases) before and after. To find where time goes,
`bench/profile/profile.sh program.krr` samples a program with gdb (no `perf` or
root needed) and lists the hottest source lines; `korr disasm program.krr` shows
the bytecode. Compare builds by running both binaries alternately several times
and comparing medians: on a laptop, single runs vary by 5 to 50% with the CPU
clock.

## Style

* `rustfmt.toml` sets `max_width = 120`; CI rejects unformatted code.
* Clippy runs with `-D warnings`. `result_large_err` is allowed on purpose
  (Korr errors carry a full value; boxing every `Result` would add allocations).
* Comments explain why, not what. Module comments (`//!`) describe the design of
  each file.

---

[Tooling](07-tooling.md) | [Internals index](README.md) | [Releases and versioning](09-releases.md)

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

## Benchmarks

* `bench/run.sh`: a tight loop in Korr, PHP, Node.js and Python.
* `bench/suite.sh`: eight everyday workloads (calls, arrays, maps, strings,
  structs, floats, callbacks).

Both run a 50 ms CPU warm-up first, because laptops raise their clock speed over
the first tens of milliseconds and would otherwise favour slow-starting
interpreters. Changes to the compiler or VM should include numbers from both,
before and after.

## Style

* `rustfmt.toml` sets `max_width = 120`; CI rejects unformatted code.
* Clippy runs with `-D warnings`. `result_large_err` is allowed on purpose
  (Korr errors carry a full value; boxing every `Result` would add allocations).
* Comments explain why, not what. Module comments (`//!`) describe the design of
  each file.

---

[Tooling](07-tooling.md) | [Internals index](README.md) | [Releases and versioning](09-releases.md)

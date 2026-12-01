# Releases and versioning

[Internals index](README.md)

## Version numbers

Korr follows [Semantic Versioning](https://semver.org): `MAJOR.MINOR.PATCH`.

* Before 1.0, a **minor** release (0.9, 0.10, ...) may change or remove things;
  the changelog lists every breaking change with the way to update.
* A **patch** release (0.9.1) only fixes bugs and never breaks working programs.
* 1.0 will be released when the language and the standard library are stable
  and the server can handle concurrent requests. From then on, breaking changes
  only come with a new major version, after a deprecation period.
* The minimum supported Rust version is `rust-version` in `Cargo.toml`. Raising
  it is allowed in minor releases.

## Codenames

Every minor and major release gets a codename: a **rock or mineral**, in
alphabetical order. Korr is written in Rust, and rust is iron oxide; stones also
stand for what Korr aims to be: solid, durable and safe. Patch releases keep the
codename of their minor release.

| Version | Codename |
|---|---|
| 0.9 | Agate |
| 0.10 | Basalt |
| 0.11 | Corundum |
| 0.12 | Diamond |
| 0.13 | Emerald |
| 0.14 | Feldspar |
| next | Garnet, Hematite, Iolite, Jade, Kyanite, Lapis, Malachite, Nephrite, Obsidian, Pyrite, Quartz, Ruby, Sapphire, Topaz, ... |

Releases before 0.9 have no codename. The codename is defined in
`src/cli/mod.rs` (`CODENAME`) and shown by `korr version`.

## Release gates

Every release, minor or patch, passes four gates before it is tagged.
`scripts/release-check.sh <version>` runs them in this order and stops at the
first failure:

1. **Bugs.** Formatting, Clippy without warnings, all Rust unit and integration
   tests, the Korr test suites, `korr fmt --check`. New features get tests for
   their edge cases, and changes to the VM are compared with the previous release
   (`bench/run.py --only <case>` against both binaries).
2. **Security, end to end.** `tests/security.rs` starts real servers and attacks
   them over sockets: path traversal, XSS, header injection, oversized and
   malformed requests, SQL injection, forged sessions and CSRF, WebSocket
   hijacking and bad frames, CORS, rate limits, slow clients, error pages. Every
   new protection adds a check here, and so does every fixed security bug.
3. **Documentation.** User docs, internals, `CHANGELOG.md` and `ROADMAP.md`
   describe the release; links and code examples pass `scripts/check-docs.py`;
   the editor data (`editors/`) is regenerated from the docs and committed.
4. **Benchmarks.** `python3 bench/run.py --runs 5` (writes `bench/RESULTS.md`)
   and `bench/http/run.sh`, on an idle machine. The runner warns when the middle runs of
   a case (without the fastest and the slowest) differ by more than 25%; such a
   run is repeated, never published.

## Making a release

1. Make sure CI is green on `main`.
2. Move the *Unreleased* entries of `CHANGELOG.md` under the new version and date.
3. Bump `version` in `Cargo.toml` and `CODENAME` in `src/cli/mod.rs` for a minor
   release; bump `editors/vscode/package.json` when the extension changed.
4. Run `scripts/release-check.sh <version>` and commit what it updated
   (`bench/RESULTS.md`, editor data).
5. Commit, push, wait for CI, then tag: `git tag -a v0.14.0 -m "..." && git push origin v0.14.0`.

The tag starts `.github/workflows/release.yml`:

* builds Linux (x86_64, ARM64, plus static musl builds of both) and Windows (x64,
  with the C runtime linked statically) on their own runners, and both macOS
  binaries on one Apple Silicon runner (the Intel one is cross-compiled and tested
  under Rosetta);
* runs a smoke test of each binary;
* packages archives (`korr-<os>-<arch>.tar.gz` / `.zip`) and installers
  (`korr-setup-<os>-<arch>`);
* writes `SHA256SUMS.txt` and publishes the GitHub release with
  `.github/release-notes.md`;
* builds the Docker image `ghcr.io/refkinscallv/korr` (amd64 and arm64) from the
  static binaries and tags it with the version, the minor version and `latest`.

To rebuild a release (for example after a runner failure), start the workflow by
hand with the tag: *Actions > release > Run workflow*.

## Around the release

* `action.yml` at the root is the `setup-korr` GitHub Action
  (`uses: refkinscallv/korr@v0.14.0`); the `setup-action` CI job tests it on all
  three systems with released versions.
* `.github/workflows/docs.yml` publishes the documentation to
  https://refkinscallv.github.io/korr/ on every change to the Markdown files
  (`.github/pages/prepare.py` keeps the repository's layout, so relative links
  work, and points links to source files at GitHub).

---

[Testing and quality](08-testing-and-quality.md) | [Internals index](README.md)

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

## Making a release

1. Make sure CI is green on `main`.
2. Move the *Unreleased* entries of `CHANGELOG.md` under the new version and date.
3. Bump `version` in `Cargo.toml` and `CODENAME` in `src/cli/mod.rs` for a minor
   release; bump `editors/vscode/package.json` when the extension changed.
4. Commit, push, then tag: `git tag v0.9.0 && git push origin v0.9.0`.

The tag starts `.github/workflows/release.yml`:

* builds Linux (x86_64, ARM64, plus static musl builds of both), macOS (Apple
  Silicon, Intel) and Windows (x64, with the C runtime linked statically);
* runs a smoke test of each binary;
* packages archives (`korr-<os>-<arch>.tar.gz` / `.zip`) and installers
  (`korr-setup-<os>-<arch>`);
* writes `SHA256SUMS.txt` and publishes the GitHub release with
  `.github/release-notes.md`.

---

[Testing and quality](08-testing-and-quality.md) | [Internals index](README.md)

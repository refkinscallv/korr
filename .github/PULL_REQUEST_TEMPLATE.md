## What this changes

<!-- A short description. Link the issue: "Fixes #123". -->

## How it was tested

<!-- Commands you ran and what you checked. -->

## Checklist

- [ ] `cargo test --release` passes
- [ ] `korr test tests` and `korr test examples` pass
- [ ] Tests added or updated for the change
- [ ] Docs in `docs/en/` updated (and `python3 editors/tools/gen-editors.py` run if the standard-library tables changed)
- [ ] `CHANGELOG.md` updated under *Unreleased* for user-visible changes
- [ ] No `unsafe` code; no new dependency without discussion
- [ ] For compiler/VM changes: benchmark numbers before and after (`bench/run.sh`, `bench/suite.sh`)

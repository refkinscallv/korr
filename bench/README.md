# Benchmarks

| Command | What it measures |
|---|---|
| `python3 bench/run.py` | The main suite: 23 workloads in six categories in Korr, PHP, Node.js and Python, plus start-up time and peak memory. Writes [RESULTS.md](RESULTS.md) and `results.json`. |
| `bench/run.sh` | One tight integer loop at 1 M, 10 M and 100 M iterations. |
| `bench/suite.sh` | Eight small everyday workloads (the older suite; CI runs `suite.krr` as a smoke test). |

```bash
cargo build --release
python3 bench/run.py                  # 5 runs per case, about 5 minutes
python3 bench/run.py --runs 3 --only sort,json --no-write
KORR=... PHP_BIN=... NODE_BIN=... PYTHON_BIN=... python3 bench/run.py
```

Languages that are not installed are skipped. No root access is needed.

## Profiling

```bash
bench/profile/profile.sh program.krr [args...]
```

Builds Korr with line tables (into `target/profiling`), samples the program with
gdb about 1000 times a second and prints the hottest functions and source lines.
It needs gdb but not `perf` or root access, so it also works where the kernel
blocks `perf` (`perf_event_paranoid`) or inside containers. `korr disasm
program.krr` shows the bytecode the profiled lines execute.

## Rules

* The programs are in [workloads/](workloads/): `korr.krr`, `php.php`, `node.js`,
  `python.py`. Each implements the same cases and prints
  `category|case|ms|checksum`; `program <case>` runs one case.
* Every case returns a checksum, and the runner fails when the languages
  disagree, so a faster number can never come from doing less work. Random
  input comes from the same MINSTD generator (`x = x * 48271 % 2147483647`) in
  every language; floating-point results are rounded to 9 digits.
* Each case runs in its own process: once to warm up (and let Node.js compile
  it), then once timed with the language's own clock, so start-up is excluded.
  The runner repeats this and reports the median.
* Peak memory is the maximum resident set size of that process (`wait4`).
* PHP runs with `-n` (no `php.ini`), so Xdebug or other extensions cannot slow
  it down. Node.js and Python run with their defaults.
* Each program is written the way that language is usually written, not as a
  literal translation, and uses the standard library where one exists (sorting,
  JSON, regex, SHA-256).

## Adding a case

Add it to all four programs with the same name and checksum, add a line to
`CASES` in `run.py`, and run `python3 bench/run.py --only <name> --no-write` to
check that the checksums agree.

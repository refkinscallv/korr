#!/usr/bin/env python3
"""Korr benchmark runner: 23 workloads in six categories, against PHP, Node.js and Python.

Usage (no sudo needed):
    python3 bench/run.py                  # 5 runs, writes bench/RESULTS.md and bench/results.json
    python3 bench/run.py --runs 3         # fewer runs
    python3 bench/run.py --only sort,json # a subset (substring match on case names)
    python3 bench/run.py --no-write       # print only
    KORR=... PHP_BIN=... NODE_BIN=... PYTHON_BIN=... python3 bench/run.py

Method:
  * Every program in bench/workloads/ implements the same 23 cases and prints
    `category|case|ms|checksum`. The checksums must agree across languages, so
    a faster number can never come from doing less work.
  * Each case runs in its own process, once to warm up and once timed, so the
    JIT (Node.js) and caches are warm and interpreter start-up is excluded.
  * Each process is run --runs times; the table shows the median.
  * Peak memory is the maximum resident set size of that process.
  * Start-up time is a separate "hello world" process, median of 20 runs.
  * PHP runs with `-n` (no php.ini), so Xdebug and other extensions stay off.
"""

import argparse
import json
import math
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

DIR = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(DIR)
WORK = os.path.join(DIR, "workloads")

LANGS = [
    # name, binary, extra args, workload, hello-world source, file extension, version command
    ("Korr", os.environ.get("KORR", os.path.join(ROOT, "target", "release", "korr")), [],
     "korr.krr", 'print("hi")\n', ".krr", ["version"]),
    ("PHP", os.environ.get("PHP_BIN", "php"), ["-n"], "php.php", '<?php echo "hi\\n";\n', ".php", ["-n", "-v"]),
    ("Node.js", os.environ.get("NODE_BIN", "node"), [], "node.js", 'console.log("hi");\n', ".js", ["--version"]),
    ("Python", os.environ.get("PYTHON_BIN", "python3"), [], "python.py", 'print("hi")\n', ".py", ["--version"]),
]

CATEGORY_TITLES = {
    "core": "Core language",
    "collections": "Collections",
    "strings": "Strings",
    "objects": "Structs and objects",
    "algorithms": "Classic algorithms",
    "stdlib": "Standard library",
}


def run_measured(cmd):
    """Run a command with os.wait4 so its own peak RSS is known (KiB)."""
    start = time.perf_counter()
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        proc = subprocess.Popen(cmd, stdout=out, stderr=err)
        _, status, usage = os.wait4(proc.pid, 0)
        proc.returncode = os.waitstatus_to_exitcode(status)
        wall = (time.perf_counter() - start) * 1000
        out.seek(0)
        err.seek(0)
        text = out.read().decode()
        if proc.returncode != 0:
            raise RuntimeError(f"{' '.join(cmd)} failed:\n{err.read().decode(errors='replace')}")
    rss = usage.ru_maxrss
    if sys.platform == "darwin":  # bytes on macOS, KiB on Linux
        rss //= 1024
    return text, rss, wall


def version(binary, args):
    try:
        out = subprocess.run([binary, *args], capture_output=True, text=True, timeout=30)
        line = (out.stdout or out.stderr).strip().splitlines()[0]
        return line
    except Exception:
        return "unknown"


def cpu_name():
    try:
        with open("/proc/cpuinfo") as f:
            for line in f:
                if line.startswith("model name"):
                    return line.split(":", 1)[1].strip()
    except OSError:
        pass
    if sys.platform == "darwin":
        try:
            return subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"],
                                  capture_output=True, text=True).stdout.strip()
        except OSError:
            pass
    return platform.processor() or "unknown"


def geomean(xs):
    xs = [x for x in xs if x > 0]
    return math.exp(sum(math.log(x) for x in xs) / len(xs)) if xs else float("nan")


def fmt_ms(ms):
    if ms >= 100:
        return f"{ms:.0f}"
    if ms >= 10:
        return f"{ms:.1f}"
    return f"{ms:.2f}"


def fmt_ratio(r):
    return f"{r:.2f}x" if r < 10 else f"{r:.0f}x"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--only", default="")
    ap.add_argument("--no-write", action="store_true")
    opts = ap.parse_args()

    korr = LANGS[0][1]
    if not os.path.exists(korr):
        print("Building korr (release)...", file=sys.stderr)
        subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=ROOT, check=True)

    langs = []
    for name, binary, extra, script, hello, ext, vargs in LANGS:
        path = binary if os.path.sep in binary else shutil.which(binary)
        if not path or not os.path.exists(path):
            print(f"skip {name}: '{binary}' not found", file=sys.stderr)
            continue
        langs.append({"name": name, "cmd": [path, *extra], "script": os.path.join(WORK, script),
                      "hello": hello, "ext": ext, "version": version(path, vargs)})
    if not langs or langs[0]["name"] != "Korr":
        sys.exit("korr binary not found")

    cases = [(cat, case) for cat, case, _ in CASES]
    if opts.only:
        wanted = opts.only.split(",")
        cases = [c for c in cases if any(w in c[1] for w in wanted)]

    results = {lang["name"]: {} for lang in langs}
    total = len(cases) * len(langs) * opts.runs
    done = 0
    for cat, case in cases:
        for lang in langs:
            times, mems, sums = [], [], set()
            for _ in range(opts.runs):
                out, rss, _ = run_measured([*lang["cmd"], lang["script"], case])
                line = out.strip().splitlines()[-1]
                _, _, ms, checksum = line.split("|", 3)
                times.append(float(ms))
                mems.append(rss)
                sums.add(checksum)
                done += 1
                print(f"\r[{done}/{total}] {case:<20} {lang['name']:<8}", end="", file=sys.stderr, flush=True)
            results[lang["name"]][case] = {
                "category": cat,
                "median_ms": statistics.median(times),
                "min_ms": min(times),
                "max_ms": max(times),
                "peak_kib": max(mems),
                "runs_ms": times,
                "checksum": sums.pop() if len(sums) == 1 else "UNSTABLE",
            }
    print(file=sys.stderr)

    # A laptop that heats up or changes its clock gives numbers that cannot be
    # compared. Flag cases whose runs differ a lot; publish only stable runs.
    noisy = []
    for lang in langs:
        for _, case in cases:
            r = results[lang["name"]][case]
            # drop the fastest and the slowest run (one interrupted run is not
            # noise in the result), then compare the spread of the rest
            runs = sorted(r["runs_ms"])
            core = runs[1:-1] if len(runs) >= 5 else runs
            if len(core) >= 2 and r["median_ms"] > 1 and (core[-1] - core[0]) / r["median_ms"] > 0.25:
                noisy.append(f"{lang['name']} {case}")
    if noisy:
        print(f"warning: {len(noisy)} case(s) varied by more than 25% between their middle runs "
              f"({', '.join(noisy[:6])}{', ...' if len(noisy) > 6 else ''}); "
              "close other programs, let the machine cool down and run again before publishing",
              file=sys.stderr)

    # Start-up: a hello-world process, median of 20.
    startup = {}
    with tempfile.TemporaryDirectory() as tmp:
        for lang in langs:
            path = os.path.join(tmp, "hello" + lang["ext"])
            with open(path, "w") as f:
                f.write(lang["hello"])
            walls, mems = [], []
            for _ in range(20):
                _, rss, wall = run_measured([*lang["cmd"], path])
                walls.append(wall)
                mems.append(rss)
            startup[lang["name"]] = {"median_ms": statistics.median(walls), "peak_kib": max(mems)}

    # Checksums must agree.
    mismatches = []
    for _, case in cases:
        sums = {lang["name"]: results[lang["name"]][case]["checksum"] for lang in langs}
        if len(set(sums.values())) != 1:
            mismatches.append((case, sums))

    env = {
        "date": time.strftime("%Y-%m-%d"),
        "os": platform.platform(),
        "cpu": cpu_name(),
        "cores": os.cpu_count(),
        "runs": opts.runs,
        "versions": {lang["name"]: lang["version"] for lang in langs},
    }
    report = render(langs, cases, results, startup, env, mismatches)
    print(report)
    if mismatches:
        print("CHECKSUM MISMATCH: the programs are not equivalent", file=sys.stderr)
    if not opts.no_write:
        with open(os.path.join(DIR, "RESULTS.md"), "w") as f:
            f.write(report)
        with open(os.path.join(DIR, "results.json"), "w") as f:
            json.dump({"environment": env, "cases": results, "startup": startup}, f, indent=2)
            f.write("\n")
        print("wrote bench/RESULTS.md and bench/results.json", file=sys.stderr)
    sys.exit(1 if mismatches else 0)


def render(langs, cases, results, startup, env, mismatches):
    names = [lang["name"] for lang in langs]
    others = names[1:]
    out = []
    w = out.append
    w("# Benchmark results\n")
    w("Generated by `python3 bench/run.py`. Times are milliseconds (median of "
      f"{env['runs']} runs, lower is better). Each case runs in its own process, warmed up "
      "once before the timed run, so start-up time is not included. Every language "
      "computes the same checksum for every case.\n")
    w("## Environment\n")
    w("| | |\n|---|---|")
    w(f"| Date | {env['date']} |")
    w(f"| CPU | {env['cpu']} ({env['cores']} threads) |")
    w(f"| OS | {env['os']} |")
    for n in names:
        w(f"| {n} | {env['versions'][n]} |")
    w("")

    # Summary: geometric mean of (other / Korr) per category; above 1 means Korr is faster.
    w("## Summary\n")
    w("Geometric mean of the time ratio *language / Korr* per category. "
      "Above 1.00x means Korr is faster, below 1.00x means Korr is slower.\n")
    w("| Category | Cases | " + " | ".join(others) + " |")
    w("|---|---:|" + "---:|" * len(others))
    cats = []
    for cat, _ in cases:
        if cat not in cats:
            cats.append(cat)
    for cat in cats + ["all"]:
        in_cat = [c for k, c in cases if cat in ("all", k)]
        cells = []
        for n in others:
            ratios = [results[n][c]["median_ms"] / max(results["Korr"][c]["median_ms"], 1e-6) for c in in_cat]
            cells.append(fmt_ratio(geomean(ratios)))
        label = "**All cases**" if cat == "all" else CATEGORY_TITLES.get(cat, cat)
        w(f"| {label} | {len(in_cat)} | " + " | ".join(cells) + " |")
    w("")
    wins = {n: sum(1 for _, c in cases if results["Korr"][c]["median_ms"] <= results[n][c]["median_ms"])
            for n in others}
    w("Cases where Korr is as fast or faster: " +
      ", ".join(f"{wins[n]} of {len(cases)} against {n}" for n in others) + ".\n")

    for cat in cats:
        w(f"## {CATEGORY_TITLES.get(cat, cat)}\n")
        w("| Case | " + " | ".join(names) + " | Fastest |")
        w("|---|" + "---:|" * len(names) + "---|")
        for k, c in cases:
            if k != cat:
                continue
            times = {n: results[n][c]["median_ms"] for n in names}
            best = min(times, key=times.get)
            cells = []
            for n in names:
                cell = fmt_ms(times[n])
                cells.append(f"**{cell}**" if n == best else cell)
            w(f"| `{c}` | " + " | ".join(cells) + f" | {best} |")
        w("")

    w("## Start-up\n")
    w("A process that prints one line, median of 20 runs, including process creation.\n")
    w("| | " + " | ".join(names) + " |")
    w("|---|" + "---:|" * len(names))
    w("| Time (ms) | " + " | ".join(fmt_ms(startup[n]["median_ms"]) for n in names) + " |")
    w("| Peak memory (MiB) | " + " | ".join(f"{startup[n]['peak_kib'] / 1024:.1f}" for n in names) + " |")
    w("")

    w("## Peak memory per case\n")
    w("Maximum resident set size of the process that ran the case (MiB), "
      "including the runtime itself.\n")
    w("| Case | " + " | ".join(names) + " |")
    w("|---|" + "---:|" * len(names))
    for _, c in cases:
        w(f"| `{c}` | " + " | ".join(f"{results[n][c]['peak_kib'] / 1024:.1f}" for n in names) + " |")
    geo = [geomean([results[n][c]["peak_kib"] for _, c in cases]) / 1024 for n in names]
    w("| **Geometric mean** | " + " | ".join(f"**{g:.1f}**" for g in geo) + " |")
    w("")

    w("## Checksums\n")
    if mismatches:
        w("**Mismatches found:**\n")
        for case, sums in mismatches:
            w(f"* `{case}`: " + ", ".join(f"{n}={s}" for n, s in sums.items()))
    else:
        w("All languages agree on every case:\n")
        w("| Case | Checksum |\n|---|---|")
        for _, c in cases:
            w(f"| `{c}` | `{results['Korr'][c]['checksum']}` |")
    w("")
    w("## What the cases do\n")
    w("The programs are in `bench/workloads/` and are written the way each language is "
      "normally written (PHP `foreach` and `.=`, JavaScript `Map` and `for...of`, Python list "
      "appends, Korr pipelines), not as literal translations.\n")
    w("| Case | Work |\n|---|---|")
    for _, name, work in CASES:
        w(f"| `{name}` | {work} |")
    w("")
    return "\n".join(out)


CASES = [
    ("core", "loop_int", "sum of 0 .. 10,000,000 with an integer counter"),
    ("core", "loop_float", "2,000,000 float multiply-adds"),
    ("core", "fib_recursive", "naive recursive `fib(27)`: function call overhead"),
    ("core", "closures", "a counter closure called 1,000,000 times"),
    ("collections", "array_push", "append 1,000,000 integers"),
    ("collections", "array_index", "indexed loop over 1,000,000 elements"),
    ("collections", "array_iterate", "`for` over 1,000,000 elements"),
    ("collections", "array_sort", "sort 200,000 pseudo-random integers (MINSTD generator)"),
    ("collections", "map_filter_reduce", "map, filter and reduce over 300,000 elements"),
    ("collections", "map_string_keys", "200,000 inserts and lookups with string keys"),
    ("strings", "interpolate_join", "200,000 interpolated strings joined with `,`"),
    ("strings", "concat", "grow a string one character at a time, 1,000,000 times"),
    ("strings", "split_join", "split a 1 MB text on spaces and join it again, 5 times"),
    ("strings", "search_replace", "count and replace words in a 1 MB text, 20 times"),
    ("objects", "struct_method", "create 300,000 structs and call a method on each"),
    ("objects", "field_update", "2,000,000 field updates on one struct"),
    ("algorithms", "nbody", "n-body simulation, 5 bodies, 50,000 steps"),
    ("algorithms", "binary_trees", "build and walk 4 binary trees of depth 14 (allocation)"),
    ("algorithms", "sieve", "sieve of Eratosthenes up to 2,000,000"),
    ("algorithms", "spectral_norm", "spectral norm, n = 100"),
    ("stdlib", "json", "encode and decode 20,000 records"),
    ("stdlib", "regex", "find 13,000 e-mail addresses in a 1 MB text, 10 times"),
    ("stdlib", "sha256", "20 chained SHA-256 hashes of a 1 MB text"),
]


if __name__ == "__main__":
    main()

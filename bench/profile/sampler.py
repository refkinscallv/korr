# A sampling profiler for Korr built on gdb, for machines where `perf` is not
# available (kernel.perf_event_paranoid, containers) and without root access.
# Run it through bench/profile/profile.sh, which builds a binary with line tables.
#
# gdb starts the program, a shell loop sends it SIGUSR1 every millisecond, and on
# each stop the script records the innermost function and the nearest line in
# Korr's own sources. The report lists the hottest functions and lines.
import collections
import os
import subprocess

import gdb

ROOT = os.environ.get("KORR_ROOT", os.getcwd())

gdb.execute("set pagination off")
gdb.execute("set confirm off")
# `noprint` would imply `nostop`, so the signal is printed (into to_string below).
gdb.execute("handle SIGUSR1 stop print nopass")
gdb.execute("handle SIGPIPE nostop noprint pass")
gdb.execute("start", to_string=True)
pid = gdb.selected_inferior().pid
# A separate process: a Python thread would not run while gdb waits in `continue`.
ticker = subprocess.Popen(["sh", "-c", f"while kill -USR1 {pid} 2>/dev/null; do sleep 0.001; done"])

funcs = collections.Counter()
own = collections.Counter()
lines = collections.Counter()
samples = 0
while True:
    try:
        gdb.execute("continue", to_string=True)
    except gdb.error:
        break
    inf = gdb.selected_inferior()
    if not inf.is_valid() or inf.pid == 0:
        break
    # Korr runs programs on a worker thread; skip threads that are waiting.
    for th in inf.threads():
        try:
            th.switch()
            frame = gdb.newest_frame()
        except gdb.error:
            continue
        name = frame.name() or "?"
        if any(w in name for w in ("futex", "wait", "clone", "start_thread")):
            continue
        samples += 1
        funcs[name[-70:]] += 1
        depth = 0
        while frame is not None and depth < 12:
            sal = frame.find_sal()
            path = sal.symtab.filename if sal.symtab else ""
            if path.startswith("src/") or path.startswith(ROOT + "/src/"):
                rel = path[len(ROOT) + 1 :] if path.startswith(ROOT) else path
                lines[f"{rel}:{sal.line}"] += 1
                own[(frame.name() or "?")[-70:]] += 1
                break
            frame = frame.older()
            depth += 1
        break
ticker.kill()


def section(title, counter, n):
    out = [f"-- {title}"]
    for key, count in counter.most_common(n):
        out.append(f"{100 * count / max(samples, 1):5.1f}%  {key}")
    return out


report = [f"samples: {samples}"]
report += section("innermost function", funcs, 20)
report += section("nearest Korr function", own, 15)
report += section("nearest Korr source line", lines, 30)
with open(os.environ.get("PROF_OUT", "/dev/stdout"), "w") as fh:
    fh.write("\n".join(report) + "\n")

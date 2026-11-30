# Benchmark: sum 0..n-1. Usage: python3 loop.py <n>
import sys
import time


def run(n):
    total = 0
    for i in range(n):
        total += i
    return total


n = int(sys.argv[1]) if len(sys.argv) > 1 else 1_000_000
# Warm-up (same in every language): 50 ms of work so the CPU is at full speed.
warm = time.perf_counter()
while time.perf_counter() - warm < 0.05:
    run(100000)
start = time.perf_counter()
total = run(n)
print(f"{total} {(time.perf_counter() - start) * 1000:.2f}")

# Workload suite (see suite.krr).
import time
class Point:
    __slots__ = ("x", "y")
    def __init__(self, x, y): self.x = x; self.y = y
    def len2(self): return self.x * self.x + self.y * self.y
def fib(n): return n if n < 2 else fib(n - 1) + fib(n - 2)
def bench(name, f):
    f(); t = time.perf_counter(); r = f()
    print(f"{name:<14}{(time.perf_counter() - t) * 1000:9.2f} ms", r)
def array_index():
    a = list(range(1000000)); s = 0
    for i in range(len(a)): s += a[i]
    return s
def for_in():
    s = 0
    for v in list(range(1000000)): s += v
    return s
def map_keys():
    m = {}
    for i in range(200000): m[f"k{i}"] = i
    s = 0
    for i in range(200000): s += m[f"k{i}"]
    return s
def string_build():
    parts = []
    for i in range(200000): parts.append(f"item-{i}")
    return len(",".join(parts))
def struct_method():
    s = 0
    for i in range(300000):
        p = Point(i, i + 1); s += p.len2() % 7
    return s
def float_math():
    s = 0.0
    for i in range(1000000): s += i * 0.5
    return s
def map_filter():
    a = list(range(300000))
    return sum(filter(lambda v: v % 3 == 0, map(lambda v: v * 2, a)))
warm = time.perf_counter()  # 50 ms warm-up (same in every language)
while time.perf_counter() - warm < 0.05: fib(20)
bench("fib(27)", lambda: fib(27)); bench("array index", array_index); bench("for-in array", for_in)
bench("map str keys", map_keys); bench("string build", string_build); bench("struct+method", struct_method)
bench("float math", float_math); bench("map/filter", map_filter)

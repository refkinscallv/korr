# Python workloads for bench/run.py (same programs as korr.krr).
import hashlib, json, math, re, sys, time

class Point:
    __slots__ = ("x", "y")
    def __init__(self, x, y): self.x = x; self.y = y
    def len2(self): return self.x * self.x + self.y * self.y

class Body:
    __slots__ = ("x", "y", "z", "vx", "vy", "vz", "mass")
    def __init__(self, x, y, z, vx, vy, vz, mass):
        self.x, self.y, self.z, self.vx, self.vy, self.vz, self.mass = x, y, z, vx, vy, vz, mass

def fib(n): return n if n < 2 else fib(n - 1) + fib(n - 2)

def make_counter():
    n = 0
    def nxt():
        nonlocal n
        n += 1
        return n
    return nxt

def lcg_array(n):
    out, x = [], 42
    for _ in range(n):
        x = x * 48271 % 2147483647
        out.append(x)
    return out

def tree(d): return [None, None] if d == 0 else [tree(d - 1), tree(d - 1)]
def check(t): return 1 if t[0] is None else 1 + check(t[0]) + check(t[1])

def spectral_a(i, j): return 1.0 / ((i + j) * (i + j + 1) / 2 + i + 1)
def mul_av(v, n): return [sum(spectral_a(i, j) * v[j] for j in range(n)) for i in range(n)]
def mul_atv(v, n): return [sum(spectral_a(j, i) * v[j] for j in range(n)) for i in range(n)]

def energy(bodies):
    e, n = 0.0, len(bodies)
    for i in range(n):
        b = bodies[i]
        e += 0.5 * b.mass * (b.vx * b.vx + b.vy * b.vy + b.vz * b.vz)
        for j in range(i + 1, n):
            c = bodies[j]
            dx, dy, dz = b.x - c.x, b.y - c.y, b.z - c.z
            e -= b.mass * c.mass / math.sqrt(dx * dx + dy * dy + dz * dz)
    return e

def advance(bodies, dt):
    n = len(bodies)
    for i in range(n):
        b = bodies[i]
        for j in range(i + 1, n):
            c = bodies[j]
            dx, dy, dz = b.x - c.x, b.y - c.y, b.z - c.z
            d2 = dx * dx + dy * dy + dz * dz
            mag = dt / (d2 * math.sqrt(d2))
            b.vx -= dx * c.mass * mag; b.vy -= dy * c.mass * mag; b.vz -= dz * c.mass * mag
            c.vx += dx * b.mass * mag; c.vy += dy * b.mass * mag; c.vz += dz * b.mass * mag
    for b in bodies:
        b.x += dt * b.vx; b.y += dt * b.vy; b.z += dt * b.vz

def make_bodies():
    pi = 3.141592653589793; solar = 4.0 * pi * pi; year = 365.24
    bodies = [
        Body(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, solar),
        Body(4.84143144246472090e+00, -1.16032004402742839e+00, -1.03622044471123109e-01, 1.66007664274403694e-03 * year, 7.69901118419740425e-03 * year, -6.90460016972063023e-05 * year, 9.54791938424326609e-04 * solar),
        Body(8.34336671824457987e+00, 4.12479856412430479e+00, -4.03523417114321381e-01, -2.76742510726862411e-03 * year, 4.99852801234917238e-03 * year, 2.30417297573763929e-05 * year, 2.85885980666130812e-04 * solar),
        Body(1.28943695621391310e+01, -1.51111514016986312e+01, -2.23307578892655734e-01, 2.96460137564761618e-03 * year, 2.37847173959480950e-03 * year, -2.96589568540237556e-05 * year, 4.36624404335156298e-05 * solar),
        Body(1.53796971148509165e+01, -2.59193146099879641e+01, 1.79258772950371181e-01, 2.68067772490389322e-03 * year, 1.62824170038242295e-03 * year, -9.51592254519715870e-05 * year, 5.15138902046611451e-05 * solar),
    ]
    px = py = pz = 0.0
    for b in bodies:
        px += b.vx * b.mass; py += b.vy * b.mass; pz += b.vz * b.mass
    bodies[0].vx = -px / solar; bodies[0].vy = -py / solar; bodies[0].vz = -pz / solar
    return bodies

text = "the quick brown fox jumps over the lazy dog 12345, contact: ana@example.com; " * 13000

def loop_int():
    s = 0
    for i in range(10000000): s += i
    return s
def loop_float():
    s = 0.0
    for i in range(2000000): s += i * 0.5
    return s
def closures():
    nxt = make_counter(); last = 0
    for _ in range(1000000): last = nxt()
    return last
def array_push():
    a = []
    for i in range(1000000): a.append(i)
    return len(a)
def array_index():
    a = list(range(1000000)); s = 0
    for i in range(len(a)): s += a[i]
    return s
def array_iterate():
    s = 0
    for v in list(range(1000000)): s += v
    return s
def array_sort(): return sorted(lcg_array(200000))[100000]
def map_filter_reduce():
    a = list(range(300000))
    acc = 0
    for v in filter(lambda v: v % 3 == 0, map(lambda v: v * 2, a)): acc += v
    return acc
def map_string_keys():
    m = {}
    for i in range(200000): m[f"k{i}"] = i
    s = 0
    for i in range(200000): s += m[f"k{i}"]
    return s
def interpolate_join():
    parts = []
    for i in range(200000): parts.append(f"item-{i}")
    return len(",".join(parts))
def concat():
    s = ""
    for _ in range(1000000): s += "x"
    return len(s)
def split_join(): return sum(len("|".join(text.split(" "))) for _ in range(5))
def search_replace(): return sum(text.count("fox") + len(text.replace("lazy", "sleepy")) for _ in range(20))
def struct_method():
    s = 0
    for i in range(300000):
        p = Point(i, i + 1); s += p.len2() % 7
    return s
def field_update():
    p = Point(0, 0)
    for _ in range(1000000):
        p.x += 1; p.y += 2
    return p.x + p.y
def nbody():
    bodies = make_bodies()
    for _ in range(50000): advance(bodies, 0.01)
    return round(energy(bodies), 9)
def binary_trees(): return sum(check(tree(14)) for _ in range(4))
def sieve():
    n = 2000000; flags = [True] * (n + 1); count = 0
    for i in range(2, n + 1):
        if flags[i]:
            count += 1
            j = i * i
            while j <= n:
                flags[j] = False; j += i
    return count
def spectral_norm():
    n = 100; u = [1.0] * n; v = []
    for _ in range(10):
        v = mul_atv(mul_av(u, n), n); u = mul_atv(mul_av(v, n), n)
    vbv = sum(u[i] * v[i] for i in range(n)); vv = sum(x * x for x in v)
    return round(math.sqrt(vbv / vv), 9)
def json_case():
    rows = [{"id": i, "name": f"user {i}", "tags": ["a", "b"], "active": i % 2 == 0} for i in range(20000)]
    back = json.loads(json.dumps(rows))
    return len(back) + back[19999]["id"]
def regex_case(): return sum(len(re.findall(r"[a-z]+@[a-z]+\.[a-z]+", text)) for _ in range(10))
def sha256_case():
    h = ""
    for _ in range(20): h = hashlib.sha256((text + h).encode()).hexdigest()
    return h[:12]

cases = [
    ("core", "loop_int", loop_int), ("core", "loop_float", loop_float), ("core", "fib_recursive", lambda: fib(27)),
    ("core", "closures", closures), ("collections", "array_push", array_push), ("collections", "array_index", array_index),
    ("collections", "array_iterate", array_iterate), ("collections", "array_sort", array_sort),
    ("collections", "map_filter_reduce", map_filter_reduce), ("collections", "map_string_keys", map_string_keys),
    ("strings", "interpolate_join", interpolate_join), ("strings", "concat", concat), ("strings", "split_join", split_join),
    ("strings", "search_replace", search_replace), ("objects", "struct_method", struct_method), ("objects", "field_update", field_update),
    ("algorithms", "nbody", nbody), ("algorithms", "binary_trees", binary_trees), ("algorithms", "sieve", sieve),
    ("algorithms", "spectral_norm", spectral_norm), ("stdlib", "json", json_case), ("stdlib", "regex", regex_case), ("stdlib", "sha256", sha256_case),
]
only = sys.argv[1] if len(sys.argv) > 1 else None
for cat, name, f in cases:
    if only and name != only: continue
    f()
    t = time.perf_counter(); r = f()
    print(f"{cat}|{name}|{(time.perf_counter() - t) * 1000:.3f}|{r}", flush=True)

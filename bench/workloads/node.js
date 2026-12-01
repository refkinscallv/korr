// Node.js workloads for bench/run.py (same programs as korr.krr).
"use strict";
const crypto = require("crypto");
class Point { constructor(x, y) { this.x = x; this.y = y; } len2() { return this.x * this.x + this.y * this.y; } }
class Body { constructor(x, y, z, vx, vy, vz, mass) { Object.assign(this, { x, y, z, vx, vy, vz, mass }); } }
const fib = (n) => (n < 2 ? n : fib(n - 1) + fib(n - 2));
function makeCounter() { let n = 0; return () => ++n; }
function lcgArray(n) { const out = []; let x = 42; for (let i = 0; i < n; i++) { x = (x * 48271) % 2147483647; out.push(x); } return out; }
const tree = (d) => (d === 0 ? [null, null] : [tree(d - 1), tree(d - 1)]);
const check = (t) => (t[0] === null ? 1 : 1 + check(t[0]) + check(t[1]));
const A = (i, j) => 1.0 / (((i + j) * (i + j + 1)) / 2 + i + 1);
function mulAv(v, n) { const o = []; for (let i = 0; i < n; i++) { let s = 0; for (let j = 0; j < n; j++) s += A(i, j) * v[j]; o.push(s); } return o; }
function mulAtv(v, n) { const o = []; for (let i = 0; i < n; i++) { let s = 0; for (let j = 0; j < n; j++) s += A(j, i) * v[j]; o.push(s); } return o; }
function energy(bodies) {
  let e = 0; const n = bodies.length;
  for (let i = 0; i < n; i++) {
    const b = bodies[i];
    e += 0.5 * b.mass * (b.vx * b.vx + b.vy * b.vy + b.vz * b.vz);
    for (let j = i + 1; j < n; j++) { const c = bodies[j]; const dx = b.x - c.x, dy = b.y - c.y, dz = b.z - c.z; e -= (b.mass * c.mass) / Math.sqrt(dx * dx + dy * dy + dz * dz); }
  }
  return e;
}
function advance(bodies, dt) {
  const n = bodies.length;
  for (let i = 0; i < n; i++) {
    const b = bodies[i];
    for (let j = i + 1; j < n; j++) {
      const c = bodies[j]; const dx = b.x - c.x, dy = b.y - c.y, dz = b.z - c.z;
      const d2 = dx * dx + dy * dy + dz * dz; const mag = dt / (d2 * Math.sqrt(d2));
      b.vx -= dx * c.mass * mag; b.vy -= dy * c.mass * mag; b.vz -= dz * c.mass * mag;
      c.vx += dx * b.mass * mag; c.vy += dy * b.mass * mag; c.vz += dz * b.mass * mag;
    }
  }
  for (const b of bodies) { b.x += dt * b.vx; b.y += dt * b.vy; b.z += dt * b.vz; }
}
function makeBodies() {
  const pi = 3.141592653589793, solar = 4 * pi * pi, year = 365.24;
  const bodies = [
    new Body(0, 0, 0, 0, 0, 0, solar),
    new Body(4.8414314424647209, -1.16032004402742839, -1.03622044471123109e-1, 1.66007664274403694e-3 * year, 7.69901118419740425e-3 * year, -6.90460016972063023e-5 * year, 9.54791938424326609e-4 * solar),
    new Body(8.34336671824457987, 4.12479856412430479, -4.03523417114321381e-1, -2.76742510726862411e-3 * year, 4.99852801234917238e-3 * year, 2.30417297573763929e-5 * year, 2.85885980666130812e-4 * solar),
    new Body(1.2894369562139131e1, -1.51111514016986312e1, -2.23307578892655734e-1, 2.96460137564761618e-3 * year, 2.3784717395948095e-3 * year, -2.96589568540237556e-5 * year, 4.36624404335156298e-5 * solar),
    new Body(1.53796971148509165e1, -2.59193146099879641e1, 1.79258772950371181e-1, 2.68067772490389322e-3 * year, 1.62824170038242295e-3 * year, -9.5159225451971587e-5 * year, 5.15138902046611451e-5 * solar),
  ];
  let px = 0, py = 0, pz = 0;
  for (const b of bodies) { px += b.vx * b.mass; py += b.vy * b.mass; pz += b.vz * b.mass; }
  bodies[0].vx = -px / solar; bodies[0].vy = -py / solar; bodies[0].vz = -pz / solar;
  return bodies;
}
const text = "the quick brown fox jumps over the lazy dog 12345, contact: ana@example.com; ".repeat(13000);
const round9 = (x) => Math.round(x * 1e9) / 1e9;
const range = (n) => Array.from({ length: n }, (_, i) => i);
const cases = [
  ["core", "loop_int", () => { let s = 0; for (let i = 0; i < 10000000; i++) s += i; return s; }],
  ["core", "loop_float", () => { let s = 0.0; for (let i = 0; i < 2000000; i++) s += i * 0.5; return s.toFixed(1); }],
  ["core", "fib_recursive", () => fib(27)],
  ["core", "closures", () => { const next = makeCounter(); let last = 0; for (let i = 0; i < 1000000; i++) last = next(); return last; }],
  ["collections", "array_push", () => { const a = []; for (let i = 0; i < 1000000; i++) a.push(i); return a.length; }],
  ["collections", "array_index", () => { const a = range(1000000); let s = 0; for (let i = 0; i < a.length; i++) s += a[i]; return s; }],
  ["collections", "array_iterate", () => { let s = 0; for (const v of range(1000000)) s += v; return s; }],
  ["collections", "array_sort", () => lcgArray(200000).sort((a, b) => a - b)[100000]],
  ["collections", "map_filter_reduce", () => range(300000).map((v) => v * 2).filter((v) => v % 3 === 0).reduce((a, v) => a + v, 0)],
  ["collections", "map_string_keys", () => { const m = new Map(); for (let i = 0; i < 200000; i++) m.set(`k${i}`, i); let s = 0; for (let i = 0; i < 200000; i++) s += m.get(`k${i}`); return s; }],
  ["strings", "interpolate_join", () => { const p = []; for (let i = 0; i < 200000; i++) p.push(`item-${i}`); return p.join(",").length; }],
  ["strings", "concat", () => { let s = ""; for (let i = 0; i < 1000000; i++) s += "x"; return s.length; }],
  ["strings", "split_join", () => { let t = 0; for (let r = 0; r < 5; r++) t += text.split(" ").join("|").length; return t; }],
  ["strings", "search_replace", () => { let t = 0; for (let r = 0; r < 20; r++) t += (text.split("fox").length - 1) + text.replaceAll("lazy", "sleepy").length; return t; }],
  ["objects", "struct_method", () => { let s = 0; for (let i = 0; i < 300000; i++) { const p = new Point(i, i + 1); s += p.len2() % 7; } return s; }],
  ["objects", "field_update", () => { const p = new Point(0, 0); for (let i = 0; i < 1000000; i++) { p.x += 1; p.y += 2; } return p.x + p.y; }],
  ["algorithms", "nbody", () => { const b = makeBodies(); for (let i = 0; i < 50000; i++) advance(b, 0.01); return round9(energy(b)); }],
  ["algorithms", "binary_trees", () => { let t = 0; for (let i = 0; i < 4; i++) t += check(tree(14)); return t; }],
  ["algorithms", "sieve", () => { const n = 2000000; const f = new Array(n + 1).fill(true); let c = 0; for (let i = 2; i <= n; i++) { if (f[i]) { c++; for (let j = i * i; j <= n; j += i) f[j] = false; } } return c; }],
  ["algorithms", "spectral_norm", () => { const n = 100; let u = new Array(n).fill(1.0), v = []; for (let i = 0; i < 10; i++) { v = mulAtv(mulAv(u, n), n); u = mulAtv(mulAv(v, n), n); } let vbv = 0, vv = 0; for (let i = 0; i < n; i++) { vbv += u[i] * v[i]; vv += v[i] * v[i]; } return round9(Math.sqrt(vbv / vv)); }],
  ["stdlib", "json", () => { const rows = []; for (let i = 0; i < 20000; i++) rows.push({ id: i, name: `user ${i}`, tags: ["a", "b"], active: i % 2 === 0 }); const back = JSON.parse(JSON.stringify(rows)); return back.length + back[19999].id; }],
  ["stdlib", "regex", () => { let t = 0; for (let r = 0; r < 10; r++) t += (text.match(/[a-z]+@[a-z]+\.[a-z]+/g) || []).length; return t; }],
  ["stdlib", "sha256", () => { let h = ""; for (let i = 0; i < 20; i++) h = crypto.createHash("sha256").update(text + h).digest("hex"); return h.slice(0, 12); }],
];
const only = process.argv[2];
for (const [cat, name, f] of cases) {
  if (only && name !== only) continue;
  f();
  const t = performance.now(); const r = f();
  console.log(`${cat}|${name}|${(performance.now() - t).toFixed(3)}|${r}`);
}

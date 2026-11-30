// Workload suite (see suite.krr).
class Point { constructor(x, y) { this.x = x; this.y = y; } len2() { return this.x * this.x + this.y * this.y; } }
function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
function bench(name, f) { f(); const t = performance.now(); const r = f(); console.log(name.padEnd(14) + (performance.now() - t).toFixed(2).padStart(9) + " ms", r); }
const range = n => Array.from({ length: n }, (_, i) => i);
const warm = performance.now(); while (performance.now() - warm < 50) fib(20); // 50 ms warm-up (same in every language)
bench("fib(27)", () => fib(27));
bench("array index", () => { const a = range(1000000); let s = 0; for (let i = 0; i < a.length; i++) s += a[i]; return s; });
bench("for-in array", () => { let s = 0; for (const v of range(1000000)) s += v; return s; });
bench("map str keys", () => { const m = new Map(); for (let i = 0; i < 200000; i++) m.set(`k${i}`, i); let s = 0; for (let i = 0; i < 200000; i++) s += m.get(`k${i}`); return s; });
bench("string build", () => { const p = []; for (let i = 0; i < 200000; i++) p.push(`item-${i}`); return p.join(",").length; });
bench("struct+method", () => { let s = 0; for (let i = 0; i < 300000; i++) { const p = new Point(i, i + 1); s += p.len2() % 7; } return s; });
bench("float math", () => { let s = 0.0; for (let i = 0; i < 1000000; i++) s += i * 0.5; return s.toFixed(1); });
bench("map/filter", () => range(300000).map(v => v * 2).filter(v => v % 3 == 0).reduce((a, b) => a + b, 0));

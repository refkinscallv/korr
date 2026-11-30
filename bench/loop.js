// Benchmark: sum 0..n-1. Usage: node loop.js <n>
function run(n) {
  let total = 0;
  for (let i = 0; i < n; i++) {
    total += i;
  }
  return total;
}

const n = parseInt(process.argv[2] ?? "1000000", 10);
// Warm-up (same in every language): 50 ms of work so the CPU is at full speed.
const warm = performance.now();
while (performance.now() - warm < 50) run(100000);
const start = process.hrtime.bigint();
const total = run(n);
const ms = Number(process.hrtime.bigint() - start) / 1e6;
console.log(`${total} ${ms.toFixed(2)}`);

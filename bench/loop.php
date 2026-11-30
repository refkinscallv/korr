<?php
// Benchmark: sum 0..n-1. Usage: php loop.php <n>
function run(int $n): int {
    $total = 0;
    for ($i = 0; $i < $n; $i++) {
        $total += $i;
    }
    return $total;
}

$n = (int) ($argv[1] ?? 1000000);
// Warm-up (same in every language): 50 ms of work so the CPU is at full speed.
$warm = hrtime(true);
while (hrtime(true) - $warm < 50e6) run(100000);
$start = hrtime(true);
$total = run($n);
printf("%d %.2f\n", $total, (hrtime(true) - $start) / 1e6);

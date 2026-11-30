<?php
// Workload suite (see suite.krr).
class Point { public function __construct(public int $x, public int $y) {} public function len2() { return $this->x * $this->x + $this->y * $this->y; } }
function fib($n) { return $n < 2 ? $n : fib($n - 1) + fib($n - 2); }
function bench($name, $f) { $f(); $t = hrtime(true); $r = $f(); printf("%-14s%9.2f ms %s\n", $name, (hrtime(true) - $t) / 1e6, $r); }
$warm = hrtime(true); while (hrtime(true) - $warm < 50e6) fib(20); // 50 ms warm-up (same in every language)
bench("fib(27)", fn() => fib(27));
bench("array index", function () { $a = range(0, 999999); $s = 0; $n = count($a); for ($i = 0; $i < $n; $i++) $s += $a[$i]; return $s; });
bench("for-in array", function () { $s = 0; foreach (range(0, 999999) as $v) $s += $v; return $s; });
bench("map str keys", function () { $m = []; for ($i = 0; $i < 200000; $i++) $m["k$i"] = $i; $s = 0; for ($i = 0; $i < 200000; $i++) $s += $m["k$i"]; return $s; });
bench("string build", function () { $p = []; for ($i = 0; $i < 200000; $i++) $p[] = "item-$i"; return strlen(implode(",", $p)); });
bench("struct+method", function () { $s = 0; for ($i = 0; $i < 300000; $i++) { $p = new Point($i, $i + 1); $s += $p->len2() % 7; } return $s; });
bench("float math", function () { $s = 0.0; for ($i = 0; $i < 1000000; $i++) $s += $i * 0.5; return number_format($s, 1, '.', ''); });
bench("map/filter", function () { $a = range(0, 299999); return array_sum(array_filter(array_map(fn($v) => $v * 2, $a), fn($v) => $v % 3 == 0)); });

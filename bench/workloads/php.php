<?php
// PHP workloads for bench/run.py (same programs as korr.krr).
class Point { public function __construct(public int $x, public int $y) {} public function len2(): int { return $this->x * $this->x + $this->y * $this->y; } }
class Body { public function __construct(public float $x, public float $y, public float $z, public float $vx, public float $vy, public float $vz, public float $mass) {} }

function fib($n) { return $n < 2 ? $n : fib($n - 1) + fib($n - 2); }
function make_counter() { $n = 0; return function () use (&$n) { $n += 1; return $n; }; }
function lcg_array($n) { $out = []; $x = 42; for ($i = 0; $i < $n; $i++) { $x = $x * 48271 % 2147483647; $out[] = $x; } return $out; }
function tree($d) { return $d == 0 ? [null, null] : [tree($d - 1), tree($d - 1)]; }
function check($t) { return $t[0] === null ? 1 : 1 + check($t[0]) + check($t[1]); }
function spectral_a($i, $j) { return 1.0 / (($i + $j) * ($i + $j + 1) / 2 + $i + 1); }
function mul_av($v, $n) { $out = []; for ($i = 0; $i < $n; $i++) { $s = 0.0; for ($j = 0; $j < $n; $j++) $s += spectral_a($i, $j) * $v[$j]; $out[] = $s; } return $out; }
function mul_atv($v, $n) { $out = []; for ($i = 0; $i < $n; $i++) { $s = 0.0; for ($j = 0; $j < $n; $j++) $s += spectral_a($j, $i) * $v[$j]; $out[] = $s; } return $out; }
function energy($bodies) {
    $e = 0.0; $n = count($bodies);
    for ($i = 0; $i < $n; $i++) {
        $b = $bodies[$i];
        $e += 0.5 * $b->mass * ($b->vx * $b->vx + $b->vy * $b->vy + $b->vz * $b->vz);
        for ($j = $i + 1; $j < $n; $j++) {
            $c = $bodies[$j];
            $dx = $b->x - $c->x; $dy = $b->y - $c->y; $dz = $b->z - $c->z;
            $e -= $b->mass * $c->mass / sqrt($dx * $dx + $dy * $dy + $dz * $dz);
        }
    }
    return $e;
}
function advance($bodies, $dt) {
    $n = count($bodies);
    for ($i = 0; $i < $n; $i++) {
        $b = $bodies[$i];
        for ($j = $i + 1; $j < $n; $j++) {
            $c = $bodies[$j];
            $dx = $b->x - $c->x; $dy = $b->y - $c->y; $dz = $b->z - $c->z;
            $d2 = $dx * $dx + $dy * $dy + $dz * $dz;
            $mag = $dt / ($d2 * sqrt($d2));
            $b->vx -= $dx * $c->mass * $mag; $b->vy -= $dy * $c->mass * $mag; $b->vz -= $dz * $c->mass * $mag;
            $c->vx += $dx * $b->mass * $mag; $c->vy += $dy * $b->mass * $mag; $c->vz += $dz * $b->mass * $mag;
        }
    }
    foreach ($bodies as $b) { $b->x += $dt * $b->vx; $b->y += $dt * $b->vy; $b->z += $dt * $b->vz; }
}
function make_bodies() {
    $pi = 3.141592653589793; $solar = 4.0 * $pi * $pi; $year = 365.24;
    $bodies = [
        new Body(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, $solar),
        new Body(4.84143144246472090e+00, -1.16032004402742839e+00, -1.03622044471123109e-01, 1.66007664274403694e-03 * $year, 7.69901118419740425e-03 * $year, -6.90460016972063023e-05 * $year, 9.54791938424326609e-04 * $solar),
        new Body(8.34336671824457987e+00, 4.12479856412430479e+00, -4.03523417114321381e-01, -2.76742510726862411e-03 * $year, 4.99852801234917238e-03 * $year, 2.30417297573763929e-05 * $year, 2.85885980666130812e-04 * $solar),
        new Body(1.28943695621391310e+01, -1.51111514016986312e+01, -2.23307578892655734e-01, 2.96460137564761618e-03 * $year, 2.37847173959480950e-03 * $year, -2.96589568540237556e-05 * $year, 4.36624404335156298e-05 * $solar),
        new Body(1.53796971148509165e+01, -2.59193146099879641e+01, 1.79258772950371181e-01, 2.68067772490389322e-03 * $year, 1.62824170038242295e-03 * $year, -9.51592254519715870e-05 * $year, 5.15138902046611451e-05 * $solar),
    ];
    $px = $py = $pz = 0.0;
    foreach ($bodies as $b) { $px += $b->vx * $b->mass; $py += $b->vy * $b->mass; $pz += $b->vz * $b->mass; }
    $bodies[0]->vx = -$px / $solar; $bodies[0]->vy = -$py / $solar; $bodies[0]->vz = -$pz / $solar;
    return $bodies;
}
$text = str_repeat("the quick brown fox jumps over the lazy dog 12345, contact: ana@example.com; ", 13000);

$cases = [
    ["core", "loop_int", function () { $s = 0; for ($i = 0; $i < 10000000; $i++) $s += $i; return $s; }],
    ["core", "loop_float", function () { $s = 0.0; for ($i = 0; $i < 2000000; $i++) $s += $i * 0.5; return number_format($s, 1, '.', ''); }],
    ["core", "fib_recursive", fn() => fib(27)],
    ["core", "closures", function () { $next = make_counter(); $last = 0; for ($i = 0; $i < 1000000; $i++) $last = $next(); return $last; }],
    ["collections", "array_push", function () { $a = []; for ($i = 0; $i < 1000000; $i++) $a[] = $i; return count($a); }],
    ["collections", "array_index", function () { $a = range(0, 999999); $s = 0; $n = count($a); for ($i = 0; $i < $n; $i++) $s += $a[$i]; return $s; }],
    ["collections", "array_iterate", function () { $s = 0; foreach (range(0, 999999) as $v) $s += $v; return $s; }],
    ["collections", "array_sort", function () { $a = lcg_array(200000); sort($a); return $a[100000]; }],
    ["collections", "map_filter_reduce", function () { $a = range(0, 299999); return array_reduce(array_filter(array_map(fn($v) => $v * 2, $a), fn($v) => $v % 3 == 0), fn($acc, $v) => $acc + $v, 0); }],
    ["collections", "map_string_keys", function () { $m = []; for ($i = 0; $i < 200000; $i++) $m["k$i"] = $i; $s = 0; for ($i = 0; $i < 200000; $i++) $s += $m["k$i"]; return $s; }],
    ["strings", "interpolate_join", function () { $p = []; for ($i = 0; $i < 200000; $i++) $p[] = "item-$i"; return strlen(implode(",", $p)); }],
    ["strings", "concat", function () { $s = ""; for ($i = 0; $i < 1000000; $i++) $s .= "x"; return strlen($s); }],
    ["strings", "split_join", function () use ($text) { $t = 0; for ($r = 0; $r < 5; $r++) $t += strlen(implode("|", explode(" ", $text))); return $t; }],
    ["strings", "search_replace", function () use ($text) { $t = 0; for ($r = 0; $r < 20; $r++) $t += substr_count($text, "fox") + strlen(str_replace("lazy", "sleepy", $text)); return $t; }],
    ["objects", "struct_method", function () { $s = 0; for ($i = 0; $i < 300000; $i++) { $p = new Point($i, $i + 1); $s += $p->len2() % 7; } return $s; }],
    ["objects", "field_update", function () { $p = new Point(0, 0); for ($i = 0; $i < 1000000; $i++) { $p->x += 1; $p->y += 2; } return $p->x + $p->y; }],
    ["algorithms", "nbody", function () { $b = make_bodies(); for ($i = 0; $i < 50000; $i++) advance($b, 0.01); return round(energy($b), 9); }],
    ["algorithms", "binary_trees", function () { $t = 0; for ($i = 0; $i < 4; $i++) $t += check(tree(14)); return $t; }],
    ["algorithms", "sieve", function () { $n = 2000000; $f = array_fill(0, $n + 1, true); $c = 0; for ($i = 2; $i <= $n; $i++) { if ($f[$i]) { $c++; for ($j = $i * $i; $j <= $n; $j += $i) $f[$j] = false; } } return $c; }],
    ["algorithms", "spectral_norm", function () { $n = 100; $u = array_fill(0, $n, 1.0); $v = []; for ($i = 0; $i < 10; $i++) { $v = mul_atv(mul_av($u, $n), $n); $u = mul_atv(mul_av($v, $n), $n); } $vbv = 0.0; $vv = 0.0; for ($i = 0; $i < $n; $i++) { $vbv += $u[$i] * $v[$i]; $vv += $v[$i] * $v[$i]; } return round(sqrt($vbv / $vv), 9); }],
    ["stdlib", "json", function () { $rows = []; for ($i = 0; $i < 20000; $i++) $rows[] = ["id" => $i, "name" => "user $i", "tags" => ["a", "b"], "active" => $i % 2 == 0]; $back = json_decode(json_encode($rows), true); return count($back) + $back[19999]["id"]; }],
    ["stdlib", "regex", function () use ($text) { $t = 0; for ($r = 0; $r < 10; $r++) $t += preg_match_all('/[a-z]+@[a-z]+\.[a-z]+/', $text); return $t; }],
    ["stdlib", "sha256", function () use ($text) { $h = ""; for ($i = 0; $i < 20; $i++) $h = hash("sha256", $text . $h); return substr($h, 0, 12); }],
];
$only = $argv[1] ?? null;
foreach ($cases as [$cat, $name, $f]) {
    if ($only !== null && $name !== $only) continue;
    $f();
    $t = hrtime(true); $r = $f();
    printf("%s|%s|%.3f|%s\n", $cat, $name, (hrtime(true) - $t) / 1e6, $r);
}

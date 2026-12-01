# Values and memory

[Internals index](README.md)

## The `Value` type

Every Korr value is a `Value` (`runtime/value.rs`), a Rust enum of 16 bytes (a
tag and one 8-byte payload; a unit test keeps it that size):

| Variant | Korr type | Storage |
|---|---|---|
| `Null`, `Bool`, `Int(i64)`, `Float(f64)` | `null`, `bool`, `int`, `float` | inline, no allocation |
| `Range(Rc<(i64, i64)>)` | `range` | boxed, so that `Value` stays 16 bytes |
| `Str(Rc<String>)`, `Html(Rc<String>)` | `str`, trusted HTML | shared text, never changed while shared |
| `Array(Rc<RefCell<Vec<Value>>>)` | `array` | shared, mutable |
| `Map(Rc<RefCell<Map>>)` | `map` | shared, mutable, keeps insertion order |
| `Struct(Rc<StructDef>)`, `Instance(Rc<Instance>)` | a struct and its instances | fields in a `Vec`, methods in the definition |
| `Func(Rc<Closure>)`, `Native(Rc<Native>)`, `Bound(...)` | functions | a compiled `Proto` plus captured cells; a Rust closure; a method bound to its object |
| `Error(Rc<KError>)` | `error` | kind, message, line, trace |
| `Boxed`, `Iter`, `Missing` | (internal) | a captured variable's cell, the state of a `for` loop, a parameter that was not passed |

Arrays, maps and instances are **shared by reference**, like in Python or
JavaScript: `let b = a` makes `b` point to the same array. Strings are values:
sharing them is invisible to programs.

Every register, array element and map value is a `Value`, so its size matters:
going from 24 to 16 bytes made array-heavy code 8 to 17% faster (less memory to
move and to keep in the CPU caches). Only ranges needed more than 8 bytes of
payload, and they are rarely stored (`for i in 0..n` does not create one).

## Strings

A string is `Rc<String>`, not `Rc<str>`, for two reasons:

* **Appending in place.** `s += t` (and `s = s + t`) compiles to `AddRR(s, s, t)`.
  When the register holding `s` is the only owner of the string
  (`Rc::get_mut` succeeds), the VM appends to it directly: amortised O(1) per
  append, like CPython or PHP. With `Rc<str>` every append copied the whole
  string, so building a 200 KB string one character at a time took 1.3 s instead
  of 4 ms. When anything else holds the string (another variable, an array, a
  map, a closure), `get_mut` fails and a new string is built as before, so no
  other value can ever observe the change. `test_string_append_keeps_value_semantics`
  in `tests/language_test.krr` checks this.
* **No copy for built strings.** Templates, `join`, JSON and `repr` build a
  `String`; it becomes a value by moving it into the `Rc`.

The price is two allocations per string instead of one (the `Rc` box and the
text), which the faster allocator below more than pays for.

## The allocator

Korr allocates many small objects: strings, arrays, maps, instances, closures.
Release builds use [mimalloc](https://github.com/microsoft/mimalloc) as the global
allocator (the `fast-alloc` feature, on by default), which made string- and
collection-heavy programs 1.2 to 3x faster than the system allocator (JSON 2x,
`split`/`join` 3x). It is one line in `main.rs` and needs no `unsafe` code;
`cargo build --no-default-features` builds without it.

## Memory: reference counting

`Rc` counts references. A value is freed the moment its last reference
disappears, so there is no garbage collector and no pause. `RefCell` checks at
run time that a value is not changed while it is being read; Korr code cannot
trigger those panics because the interpreter never holds a borrow across a call
into Korr code.

The cost of reference counting is **cycles**: an array that contains itself, or a
parent and child that point to each other, keep their counts above zero and are
only freed when the program exits. This is a known limitation (see the
[roadmap](../../ROADMAP.md)). Long-running servers should avoid building cycles
per request.

## Maps

`Map` keeps keys in insertion order (`keys` and `vals` vectors plus a
`HashMap<Rc<str>, usize>` index).

* **Small maps (up to 8 keys)** have no index: a lookup compares the keys one by
  one, which is faster than hashing for so few keys and allocates nothing.
  Records, JSON objects and option maps are almost always this small.
* **Larger maps** build the index when the 9th key arrives. It uses Rust's
  default SipHash with a random key, which protects servers against
  hash-flooding attacks (input crafted so that every key lands in the same
  bucket). A small map cannot be attacked that way: its lookups cost at most 8
  comparisons.

`json.decode` shares object keys: in an array of objects the key `"id"` is
allocated once, not once per object (at most 256 distinct keys are shared, so
memory stays bounded). Method tables of structs, whose keys come from source
code, use a faster FNV hasher.

## Inline caches for struct fields

`p.x` compiles to `Field(dst, p, k)`, where `names[k]` is `"x"`. Finding the field
by name means comparing strings on every access. Instead, each `Proto` has a
`field_cache` with one entry per name: the struct id and field index seen last
time. When the next instance has the same struct id, the index is used directly.

Struct ids come from a global counter (`next_struct_id`) and are never reused.
Using the address of the `StructDef` would be wrong: after a struct definition is
freed, a new one can get the same address with different fields, and a stale
cache entry would then read the wrong field.

Maps have a similar cache (`Proto::map_hint`, `Map::get_hinted`) for `config.port`
and for module functions such as `math.sqrt(x)`: each `.name` site remembers the
position where the key was found. The hint is only used after checking that the
key at that position is still `name`; keys are unique, so the value there is then
the right one even if the map changed in between, and no hash is computed. A
built-in function found this way (and one called through a variable) is called
directly, without the general call path: `math.sqrt(x)` went from about 100 ns to
60 ns per call.

`p.x = v` (`SetField`) uses the same cache and still enforces the declared field
type: `quick_type_ok` accepts only values that clearly match (`int` for an `int`
field, numbers for a `float` field, ...); anything else goes to the full
instruction, which checks the type properly or reports the error. Together this
made field writes 2.5x faster and the n-body benchmark 1.6x faster.

## Registers and the store-forwarding lesson

The VM's registers are `Value`s in one `Vec`. Moving values between registers is
the most frequent thing the VM does, so how a move is written matters a lot.

A natural Rust version builds a temporary value and assigns it:

```rust
let v = regs[b].clone();   // or an Option<Value> from a lookup
regs[a] = v;
```

For small enums the Rust compiler often writes such a temporary to the stack one
field at a time (a 1-byte tag, then the 8-byte payload) and reads it back with
one 16-byte load. The CPU cannot forward a load that spans several smaller
pending stores, so it waits until they reach the cache: a *store-forwarding
stall* of 15 or more cycles. In the VM that happened several times per
instruction; a `for` loop over an array cost about 25 ns per element.

The fix is the `copy_in!` macro in `runtime/vm.rs`: it matches the source
register by reference and writes scalars (`Int`, `Float`, `Bool`, `Null`) straight
into the destination, cloning only heap values. The same loop now costs about
6 ns per element. The rule for VM code: **read registers by reference, never
through temporary `Value`s or tuples of them.** Other examples of the same idea:
`pop_regs` (drops only heap values when a call returns) and the `arith_rr!` /
`cmp_rr!` macros in `fast_run`.

The diagnosis used `objdump` on an unstripped build
(`CARGO_PROFILE_RELEASE_STRIP=false`), because `perf` was not available; the
assembly shows the byte stores followed by wide loads.

## Calls

A Korr call (`call_fn!` in `run`) copies the arguments into fresh registers at the
top of the stack, pushes a `Frame` and continues in the same loop. A return copies
the result into the caller's register and pops the registers. Method calls on
struct instances (`p.len2()`) do the same in the main loop. Calls with named
arguments (`Point(x: 1, y: 2)`, `CallNamed`) pass positional and named values in
consecutive registers; constructing a struct that way fills its fields directly.
`try` handlers live on one stack in the interpreter, each tagged with its frame,
so a frame is 40 bytes with no vector of its own.

Calls from Rust (callbacks in `map`, `filter`, `sort`, HTTP handlers) use
`Interp::call_fast`, which pushes a frame and runs the loop until that frame
returns.

A call costs about 20 ns today (CPython about 13, PHP about 5). Profiling shows
the cost spread over dispatch in two functions (`fast_run` leaves for every call
and return) rather than in one place; reference counting of the closure is about
2 ns of it. The [roadmap](../../ROADMAP.md) plans calls handled entirely inside the
inner loop.

---

[From source to execution](02-pipeline.md) | [Internals index](README.md) | [The standard library](04-standard-library.md)

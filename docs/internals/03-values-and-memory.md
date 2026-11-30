# Values and memory

[Internals index](README.md)

## The `Value` type

Every Korr value is a `Value` (`runtime/value.rs`), a Rust enum of 24 bytes:

| Variant | Korr type | Storage |
|---|---|---|
| `Null`, `Bool`, `Int(i64)`, `Float(f64)` | `null`, `bool`, `int`, `float` | inline, no allocation |
| `Range(i64, i64)` | `range` | inline |
| `Str(Rc<str>)`, `Html(Rc<str>)` | `str`, trusted HTML | shared, immutable text |
| `Array(Rc<RefCell<Vec<Value>>>)` | `array` | shared, mutable |
| `Map(Rc<RefCell<Map>>)` | `map` | shared, mutable, keeps insertion order |
| `Struct(Rc<StructDef>)`, `Instance(Rc<Instance>)` | a struct and its instances | fields in a `Vec`, methods in the definition |
| `Func(Rc<Closure>)`, `Native(Rc<Native>)`, `Bound(...)` | functions | a compiled `Proto` plus captured cells; a Rust closure; a method bound to its object |
| `Error(Rc<KError>)` | `error` | kind, message, line, trace |
| `Boxed`, `Iter`, `Missing` | (internal) | a captured variable's cell, the state of a `for` loop, a parameter that was not passed |

Arrays, maps and instances are **shared by reference**, like in Python or
JavaScript: `let b = a` makes `b` point to the same array. Strings are immutable,
so sharing them is invisible.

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
`HashMap<Rc<str>, usize>` index). The index uses Rust's default SipHash with a
random key, which protects servers against hash-flooding attacks (input crafted
so that every key lands in the same bucket). Method tables of structs, whose keys
come from source code, use a faster FNV hasher instead.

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
the result into the caller's register and pops the registers. Calls from Rust
(callbacks in `map`, `filter`, `sort`, HTTP handlers) use `Interp::call_fast`,
which pushes a frame and runs the loop until that frame returns.

A call costs about 25 to 30 ns today. The [roadmap](../../ROADMAP.md) lists inline
caches and running callbacks inside the VM as the next steps.

---

[From source to execution](02-pipeline.md) | [Internals index](README.md) | [The standard library](04-standard-library.md)

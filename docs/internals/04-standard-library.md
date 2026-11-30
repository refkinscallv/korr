# The standard library

[Internals index](README.md)

Every built-in is an ordinary value. A native function is a Rust closure wrapped
in `Value::native(name, closure)`; a module is a map of such values built with
`make_module`.

## Where things are

| File | Contents |
|---|---|
| `stdlib/mod.rs` | global functions (`print`, `len`, `range`, `validate`, ...), the list of modules, argument helpers |
| `stdlib/methods.rs` | methods on strings, arrays, maps, numbers and ranges (`"a".upper()`, `xs.map(f)`) |
| `stdlib/sys.rs` | `math`, `fs`, `os`, `time`, `encoding` |
| `stdlib/http.rs` | the web server and router; `multipart.rs` (uploads), `session.rs` (sessions, CSRF) |
| `stdlib/fetch.rs` | the HTTP client (feature `http-client`) |
| `stdlib/db.rs` | SQLite, PostgreSQL, MySQL (features `sqlite`, `postgres`, `mysql`) |
| `stdlib/json.rs`, `crypto.rs`, `log.rs`, `re.rs`, `misc.rs` (`path`, `csv`), `validate.rs` | the other modules |

`stdlib::builtins()` returns the list of global names and values. The resolver
gets the same list, so a misspelled built-in is reported before the program runs.

## Anatomy of a native function

```rust
("hypot", Value::native("math.hypot", |_it, args| {
    arity("math.hypot", &args, 2, 2)?;                 // exact argument count
    let x = num_arg("math.hypot", &args, 0)?;          // typed argument helpers
    let y = num_arg("math.hypot", &args, 1)?;
    Ok(Value::Float(x.hypot(y)))
})),
```

* The closure receives the interpreter (`it`) and the arguments as a `Vec<Value>`.
* Helpers in `stdlib/mod.rs` check arguments and produce consistent errors:
  `arity`, `str_arg`, `int_arg`, `num_arg`, `fn_arg`, `opt_str`, `opt_int`.
* Errors are `Err(rt("Kind", message))`, `rt_hint(kind, message, hint)` or
  `type_error(message)`. They become normal Korr errors that `try` can catch.
* To call Korr code back (a callback), use `it.call1(&f, value)` or
  `it.call2(&f, a, b)`; they avoid allocating an argument vector.
* Return Korr values: `Value::str`, `Value::string`, `Value::array`,
  `Value::map`, `Value::Int`, ...

## Adding a built-in

1. Write the native function in the right module file, or a new file registered
   in `stdlib/mod.rs`.
2. Add tests to `tests/stdlib_test.krr` or `tests/modules_test.krr`.
3. Document it in the tables of `docs/en/05-standard-library.md`, then run
   `python3 editors/tools/gen-editors.py` so editors autocomplete it.
4. Follow the security rules: validate input sizes, never pass user input to a
   shell, make the safe behaviour the default.

The user-facing version of this guide is
[Extending Korr with Rust](../en/13-extending-with-rust.md).

## Optional features

Features in `Cargo.toml` keep large dependencies optional: `sqlite`, `postgres`,
`mysql`, `regex`, `http-client`. Code that needs one is behind
`#[cfg(feature = "...")]`; when a feature is off, the related functions report a
clear error or are absent from `db.drivers`. CI builds with
`--no-default-features` to make sure the core stays dependency-free.

---

[Values and memory](03-values-and-memory.md) | [Internals index](README.md) | [The web server](05-web-server.md)

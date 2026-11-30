# Databases

[Internals index](README.md)

`stdlib/db.rs` gives SQLite, PostgreSQL and MySQL/MariaDB one API.

## Connections

`db.open(url)` picks the driver from the URL and returns a map of native functions
(`exec`, `query`, `one`, `value`, `transaction`, `migrate`, `close`) that share one
connection. Inside, `Conn` is an enum with one variant per driver, each behind its
Cargo feature:

| Driver | Crate | Notes |
|---|---|---|
| SQLite | `rusqlite` with the `bundled` feature | SQLite's C source is compiled into Korr; `busy_timeout` 5 s and `PRAGMA foreign_keys = ON` on open |
| PostgreSQL | `postgres` | pure Rust; no TLS to the server yet |
| MySQL / MariaDB | `mysql` with `minimal-rust` | pure Rust |

## Parameters and placeholders

User values never become part of the SQL text. `prepare_sql` rewrites the
placeholders for the target driver while leaving quoted strings, quoted
identifiers and comments untouched:

* an array of parameters uses `?` (rewritten to `$1, $2, ...` for PostgreSQL);
* a map uses `:name` (rewritten to `?` or `$n` and ordered accordingly).

Values travel as `DbVal` (`Null`, `Bool`, `Int`, `Float`, `Text`, `Json`); maps and
arrays are stored as JSON text. Results come back as maps from column name to
value, converted per driver type.

`exec` without parameters runs the text as a batch, so one call can contain
several statements (used by migrations).

## Transactions

`conn.transaction(fn(tx) ...)` runs `BEGIN` (`START TRANSACTION` on MySQL), calls
the function, and runs `COMMIT`, or `ROLLBACK` if the function throws, then
rethrows the error.

## Migrations

`conn.migrate(dir)`:

1. lists the `*.sql` files in `dir`, sorted by name;
2. creates `korr_migrations (name, applied_at)` if needed and reads the applied
   names;
3. for each new file: `BEGIN`, run the file, insert its row, `COMMIT`. On an error:
   `ROLLBACK` and a `DatabaseError` naming the file.

MySQL commits schema statements implicitly, so its rollback cannot undo a
half-run file; the user guide says so.

---

[The web server](05-web-server.md) | [Internals index](README.md) | [Tooling](07-tooling.md)

# Standard library

[Docs index](README.md)

Everything here is built in; no imports needed.

**Contents:** [Global functions](#global-functions) |
[str methods](#str-methods) | [array methods](#array-methods) |
[map methods](#map-methods) | [number methods](#number-methods) |
[range methods](#range-methods) | [math](#math) | [json](#json) | [fs](#fs) |
[os](#os) | [time](#time) | [encoding](#encoding) | [crypto](#crypto) |
[html](#html) | [http](#http) | [http client](#http-client) | [db](#db) |
[log](#log) | [re](#re) | [path](#path) | [csv](#csv)

## Global functions

| Function | Description |
|---|---|
| `print(...values)` | Prints values separated by spaces, then a newline. |
| `input(prompt?)` | Reads one line from stdin (without the newline). Returns `null` at end of input. |
| `len(x)` | Length of a str (characters), array, map, range or struct instance. |
| `type(x)` | Type name: `"int"`, `"str"`, `"User"`, ... |
| `str(x)` | Text form of any value. |
| `int(x, default?)` | Converts str/float/bool to int. Raises `ValueError`, or returns `default` if given. |
| `float(x, default?)` | Converts to float, same rules as `int`. |
| `bool(x)` | Truthiness of `x`. |
| `range(end)` / `range(start, end, step?)` | Array of ints (Python-style, `step` may be negative). |
| `error(message, kind?)` | Creates an error value to `throw`. |
| `assert(cond, message?)` | Raises `AssertionError` if `cond` is falsy. |
| `assert_eq(a, b, message?)` | Raises `AssertionError` showing both values if `a != b`. |
| `validate(data, rules)` | Checks and converts input (`req.form`, `req.json`, ...) against rules such as `"int min:0 max:150"`; returns `{ ok, errors, data }`. See [Validation](06-web.md#validation). |
| `clock()` | Milliseconds since the program started (float). |

## str methods

| Method | Result |
|---|---|
| `s.len()` | number of characters |
| `s.upper()` / `s.lower()` / `s.capitalize()` | case changes |
| `s.trim()` / `s.trim_start()` / `s.trim_end()` | remove whitespace |
| `s.split(sep?, limit?)` | array of parts; no `sep` splits on whitespace; `""` splits into characters |
| `s.lines()` | array of lines |
| `s.chars()` | array of characters |
| `s.contains(sub)` / `s.starts_with(p)` / `s.ends_with(p)` | bool |
| `s.index_of(sub)` | character index or `-1` |
| `s.count(sub)` | non-overlapping occurrences |
| `s.replace(from, to)` | replaces every occurrence |
| `s.repeat(n)` / `s.reverse()` | new string |
| `s.pad_start(width, fill?)` / `s.pad_end(width, fill?)` | padded string |
| `s.slice(start, end?)` | substring by character index (same as `s[start..end]`) |
| `s.is_empty()` | bool |

## array methods

**Read / transform** (return new values, never change the array):

| Method | Result |
|---|---|
| `a.len()` / `a.is_empty()` | size checks |
| `a.get(i, default?)` | item at `i` or `default`/`null` (no error) |
| `a.first()` / `a.last()` | first / last item or `null` |
| `a.contains(v)` / `a.index_of(v)` | membership / index or `-1` |
| `a.map(fn)` / `a.filter(fn)` / `a.each(fn)` | callbacks receive `(item)` or `(item, index)` |
| `a.reduce(fn(acc, item), initial?)` | folded value |
| `a.find(fn)` / `a.find_index(fn)` | first match / its index (`null` / `-1`) |
| `a.any(fn)` / `a.all(fn)` / `a.count(fn?)` | bool / bool / int |
| `a.sum()` / `a.min()` / `a.max()` | numbers (min/max also compare strings) |
| `a.sort(key_fn?)` | sorted copy; `key_fn` picks the sort key: `users.sort(fn(u) => u.age)` |
| `a.reverse()` / `a.unique()` / `a.flatten()` | new arrays |
| `a.slice(start, end?)` / `a.take(n)` / `a.skip(n)` | sub-arrays |
| `a.chunk(n)` / `a.zip(other)` | `[[...], ...]` |
| `a.group_by(fn)` | map from key to array of items |
| `a.concat(other, ...)` / `a.join(sep?)` / `a.copy()` | combined array / string / shallow copy |

**Mutate** (change the array in place):

| Method | Effect |
|---|---|
| `a.push(...items)` | append |
| `a.pop()` / `a.shift()` | remove and return the last / first item (`null` if empty) |
| `a.unshift(...items)` | insert at the front |
| `a.insert(index, item)` | insert at a position |
| `a.remove_at(index)` | remove and return the item at `index` |
| `a.remove(value)` | remove the first equal item; returns `true` if found |
| `a.clear()` | remove everything |

## map methods

| Method | Result |
|---|---|
| `m.len()` / `m.is_empty()` | size checks |
| `m.keys()` / `m.values()` / `m.entries()` | arrays (insertion order); entries are `[key, value]` |
| `m.has(key)` | bool (same as `key in m`) |
| `m.get(key, default?)` | value or default/`null` |
| `m.set(key, value)` | same as `m[key] = value` |
| `m.remove(key)` | removes and returns the value (or `null`) |
| `m.merge(other, ...)` | new map with later maps winning |
| `m.filter(fn(key, value))` / `m.each(fn(key, value))` | new map / iteration |
| `m.copy()` | shallow copy |
| `m.clear()` | remove every key |

If a map contains a function under a key, `m.key(...)` calls that function first
(this is how modules and `http.app()` objects work).

## number methods

| Method | Example |
|---|---|
| `n.abs()` | `(-3).abs() == 3` |
| `n.round(digits?)` | `3.14159.round(2) == 3.14`; without digits returns an int |
| `n.floor()` / `n.ceil()` | ints |
| `n.fixed(digits = 2)` | string with exactly `digits` decimals: `2.5.fixed(2) == "2.50"` |
| `n.clamp(lo, hi)` | value limited to the range |

## range methods

`r.len()`, `r.contains(n)`, `r.to_array()`, and every array method
(`(1..5).map(...)`, `(0..10).filter(...)`, ...).

## math

| Name | Description |
|---|---|
| `math.pi`, `math.e`, `math.inf` | constants |
| `math.abs(x)`, `math.floor(x)`, `math.ceil(x)`, `math.round(x, digits?)` | rounding |
| `math.div(a, b)` | floor division of ints (`math.div(-7, 2) == -4`) |
| `math.sqrt`, `math.pow`, `math.exp`, `math.log(x, base?)`, `math.log10`, `math.log2` | powers and logs |
| `math.sin`, `math.cos`, `math.tan`, `math.atan2(y, x)` | trigonometry (radians) |
| `math.min(...)`, `math.max(...)` | of arguments or of one array |
| `math.random()` | float in `[0, 1)` (not for secrets; use `crypto`) |
| `math.random_int(lo, hi)` | int in `[lo, hi]` |

## json

| Function | Description |
|---|---|
| `json.encode(value, pretty = false)` | JSON text. Maps, arrays, struct instances, strings, numbers, bools and `null` are supported. `<`, `>` and `&` are escaped so the output is safe inside `<script>`. |
| `json.decode(text)` | Korr values. Raises `JSONError` with the position on invalid input. Nesting is limited to 256 levels. |

```korr
let text = json.encode({ name: "Korr", tags: ["web", "cli"] }, true)
let back = json.decode(text)
print(back.tags[0])
```

## fs

Paths are relative to the current working directory (use `__dir__` for paths
relative to the source file).

| Function | Description |
|---|---|
| `fs.read(path)` | whole file as a string |
| `fs.write(path, text)` / `fs.append(path, text)` | write / append (creates the file) |
| `fs.exists(path)` / `fs.is_file(path)` / `fs.is_dir(path)` | checks |
| `fs.list(dir)` | sorted array of entry names |
| `fs.mkdir(path)` | creates the directory and its parents |
| `fs.remove(path)` | removes a file or an empty directory |
| `fs.copy(from, to)` / `fs.rename(from, to)` | copy / move |
| `fs.size(path)` | size in bytes |

Failures raise `IOError` with the path and the OS reason.

## os

| Name | Description |
|---|---|
| `os.args()` | command-line arguments after the script name |
| `os.env(name, default?)` | environment variable or default/`null` |
| `os.cwd()` | current directory |
| `os.platform` | `"linux"`, `"macos"`, `"windows"`, ... |
| `os.is_main()` | `true` when the current file is the program entry point |
| `os.exit(code = 0)` | stop the program with an exit code |
| `os.load_env(path = ".env")` | reads `KEY=VALUE` lines (comments, `export`, `"..."` and `'...'` quoting) and returns them as a map; `os.env()` then sees them. Real environment variables always win. |
| `os.exec(program, args = [])` | runs a program **without a shell** and returns `{ code, ok, stdout, stderr }` |

`os.exec("git", ["log", user_input])` is safe: arguments are passed directly to the
program, so text like `; rm -rf /` is never interpreted by a shell.

## time

| Function | Description |
|---|---|
| `time.now()` | Unix time in milliseconds (int) |
| `time.unix()` | Unix time in seconds (int) |
| `time.sleep(ms)` | pause |
| `time.date(ms?)` | `{ year, month, day, hour, minute, second, weekday }` in UTC (weekday 0 = Sunday) |
| `time.iso(ms?)` | ISO-8601 UTC string, e.g. `"2026-11-28T12:00:00Z"` |
| `time.format(fmt, ms?, utc_offset_minutes = 0)` | strftime-style text: `time.format("%d %B %Y %H:%M", t, 420)` gives `"28 November 2026 14:30"` |
| `time.parse(text)` | milliseconds from ISO-8601: `"2026-11-28"`, `"2026-11-28 14:30:00"`, `"2026-11-28T14:30:00.250+07:00"` (no offset = UTC); `ValueError` if invalid |

Format codes: `%Y` year, `%y` 2-digit year, `%m` month, `%d` day, `%e` day without
padding, `%H` hour (24h), `%I` hour (12h), `%p` AM/PM, `%M` minute, `%S` second,
`%L` milliseconds, `%j` day of year, `%a`/`%A` weekday, `%b`/`%B` month name,
`%z` `+0700`, `%:z` `+07:00`, `%Z` `UTC` or offset, `%s` Unix seconds, `%%` `%`.
Time zones are fixed offsets in minutes (WIB = 420, WITA = 480, WIT = 540).

## encoding

`encoding.base64_encode(s)`, `encoding.base64_decode(s)`,
`encoding.url_encode(s)`, `encoding.url_decode(s)` (`+` becomes a space),
`encoding.hex_encode(s)`.

## crypto

All implemented in Korr's own Rust code (no external crypto library); secure
randomness comes from the operating system.

| Function | Description |
|---|---|
| `crypto.sha256(text)` | hex digest |
| `crypto.hmac_sha256(key, message)` | hex HMAC (for signing tokens/cookies) |
| `crypto.token(bytes = 32)` | random hex string (session IDs, CSRF tokens, API keys) |
| `crypto.uuid()` | random UUID v4 |
| `crypto.equal(a, b)` | constant-time string comparison (use it for secrets) |
| `crypto.hash_password(password, iterations = 600000)` | PBKDF2-HMAC-SHA256 with a random salt, returns `"pbkdf2_sha256$iterations$salt$hash"` |
| `crypto.verify_password(password, stored)` | `true` if the password matches the stored hash |

```korr
let stored = crypto.hash_password("correct horse battery staple")
print(crypto.verify_password("correct horse battery staple", stored))   // true
```

## html

| Function | Description |
|---|---|
| `html.escape(text)` | escapes `& < > " '` |
| `html.raw(text)` | marks text as trusted HTML so `html"..."` templates do not escape it |

## http

`http.app()` creates a web application. See [Full-stack web](06-web.md) for a guide.

| Function | Description |
|---|---|
| `http.app()` | new app with routing methods (below) |
| `http.json(data, status = 200, headers?)` | JSON response |
| `http.html(body, status = 200, headers?)` | HTML response |
| `http.text(body, status = 200, headers?)` | plain-text response |
| `http.redirect(url, status = 302)` | redirect |
| `http.response(body, status = 200, headers?)` | custom response |
| `http.cookie(name, value, options?)` | `Set-Cookie` value; options `path`, `max_age`, `http_only` (default `true`), `secure`, `same_site` (default `"Lax"`) |

App methods:

| Method | Description |
|---|---|
| `app.get/post/put/patch/delete/any(path, handler)` | add a route; `:name` captures a segment, `*` captures the rest |
| `app.static(prefix, dir)` | serve files from `dir` under `prefix` |
| `app.before(fn(req))` | runs before routing; return a response to stop, or `null` to continue |
| `app.not_found(fn(req))` | custom 404 |
| `app.limit(bytes)` | maximum request body (default 10 MB) |
| `app.logging(bool)` | access log on/off (errors are always logged) |
| `app.sessions(secret, options?)` | cookie sessions (`req.session`) and CSRF protection; options `cookie`, `max_age` (seconds, default 7 days), `secure`, `csrf` (default `true`). See [Sessions](06-web.md#sessions-and-csrf-protection). |
| `app.request(method, path, options?)` | simulate a request (for tests); options: `headers`, `json`, `form`, `body`, `files` |
| `app.listen(port, host = "127.0.0.1")` | start serving (blocks) |

Uploaded files (`req.files.<field>`, see [File uploads](06-web.md#file-uploads)):

| Field | Description |
|---|---|
| `f.filename` | safe file name: last path part, only letters, digits, `.`, `-`, `_` |
| `f.original_filename` | the name the browser sent (do not use it in paths) |
| `f.content_type` | type the browser sent, e.g. `"image/png"` (not verified) |
| `f.size` | size in bytes |
| `f.save(path)` | write the file (creates missing folders); returns the size |
| `f.text()` | the content as text (UTF-8) |

## http client

Call other APIs and websites (HTTPS certificates are always verified):

| Function | Description |
|---|---|
| `http.get(url, options?)` | `GET` request |
| `http.post(url, options?)`, `http.put`, `http.patch`, `http.delete` | other methods |
| `http.fetch(method, url, options?)` | any method |

Options: `headers` (map), `query` (map, appended to the URL), `json` (sends JSON),
`form` (sends a URL-encoded form), `body` (raw text), `timeout` (ms, default
30000).

The result is `{ status, ok, headers, body, json }`: `ok` is `true` for 2xx,
`json` is the decoded body when the response is JSON (else `null`). A status such as
404 or 500 is **not** an error (check `ok`); network failures, timeouts and invalid
certificates raise `HTTPError`. Responses are limited to 50 MB.

```korr
// no-check
let res = http.get("https://api.example.com/users", { query: { page: 2 }, headers: { authorization: "Bearer {token}" } })
if res.ok
    print(res.json)
let created = http.post("https://api.example.com/users", { json: { name: "Ana" } })
print(created.status)
```

## db

SQLite, PostgreSQL and MySQL/MariaDB with one API; see the
[database guide](07-databases.md).

| Function | Description |
|---|---|
| `db.open(url)` | a connection: `sqlite:app.db`, `sqlite::memory:`, `postgres://...`, `mysql://...` |
| `db.drivers` | drivers compiled into this Korr |
| `conn.exec(sql, params?)` | `{ affected, last_id }` |
| `conn.query(sql, params?)` / `conn.one(...)` / `conn.value(...)` | rows / first row / first value |
| `conn.transaction(fn(tx))` | commit on success, rollback on error |
| `conn.migrate(dir)` | apply the `*.sql` files in `dir` that have not run yet, in name order; returns the names applied. See [Migrations](07-databases.md#migrations). |
| `conn.close()` | close |

## log

Levelled, structured logging to stderr (default), stdout or a file.

| Function | Description |
|---|---|
| `log.debug(msg, fields?)`, `log.info`, `log.warn`, `log.error` | write a line if the level is enabled |
| `log.level(name?)` | get or set the minimum level: `debug`, `info` (default), `warn`, `error`, `off` |
| `log.format("text" \| "json")` | output format |
| `log.output(target)` | `"stderr"`, `"stdout"` or a file path (appended, folders created) |

Defaults can be set with the environment variables `KORR_LOG_LEVEL` and
`KORR_LOG_FORMAT`.

```korr
log.info("server started", { port: 8080, mode: "dev" })
// 2026-11-28T14:24:46.638Z INFO  server started port=8080 mode=dev
log.format("json")
log.warn("disk low", { free_mb: 120 })
// {"time":"2026-11-28T14:24:46.638Z","level":"warn","msg":"disk low","free_mb":120}
```

## re

Regular expressions with guaranteed linear-time matching (a hostile pattern or
input cannot freeze your server). Write patterns in raw `'single-quoted'` strings so
backslashes and `{n}` need no escaping. Syntax: Rust `regex` (Perl-like: `\d`, `\w`,
`\s`, `[a-z]`, `+`, `*`, `?`, `{2,4}`, `(...)`, `(?<name>...)`, `(?i)` for
case-insensitive).

| Function | Result |
|---|---|
| `re.test(pattern, text)` | `bool` |
| `re.find(pattern, text)` | first match text or `null` |
| `re.find_all(pattern, text)` | array of match texts |
| `re.match(pattern, text)` | `{ text, start, end, groups, named }` or `null` |
| `re.match_all(pattern, text)` | array of matches |
| `re.replace(pattern, text, replacement)` | replacement is a string (`$1`, `${name}`) or `fn(match) => str` |
| `re.split(pattern, text)` | array of parts |
| `re.escape(text)` | pattern that matches `text` literally |

```korr
print(re.test('^\d{4}-\d{2}-\d{2}$', "2026-11-28"))           // true
let m = re.match('(?<user>[\w.]+)@(?<host>[\w.]+)', "mail ana@korr.dev")
print(m.named.user, m.named.host)                             // ana korr.dev
print(re.replace('\s+', "  too   many   spaces ", " ").trim())   // too many spaces
```

## path

| Function | Example |
|---|---|
| `path.join(...parts)` | `path.join("a", "b/../c", "d.txt")` gives `"a/c/d.txt"` |
| `path.normalize(p)` | removes `.` and `..` |
| `path.abs(p)` | absolute, normalised path |
| `path.is_abs(p)` | `bool` |
| `path.basename(p)` / `path.dirname(p)` | `"file.txt"` / `"a/b"` |
| `path.ext(p)` / `path.stem(p)` | `".txt"` / `"file"` |
| `path.sep` | `"/"` (or `"\\"` on Windows) |

## csv

| Function | Description |
|---|---|
| `csv.parse(text, options?)` | array of arrays; with `{ header: true }` an array of maps. Handles quoted fields, `""` escapes and newlines inside quotes. |
| `csv.encode(rows, options?)` | text from arrays or maps (maps write a header row) |

Option `sep` changes the separator (`{ sep: ";" }`).

```korr
let rows = csv.parse("name,city\nAna,Bandung\n", { header: true })
print(rows[0].city)                         // Bandung
print(csv.encode([{ name: "Budi", city: "Jakarta, ID" }]))
```

---

Previous: [Language guide](04-language-guide.md) | [Docs index](README.md) | Next: [Full-stack web with Korr](06-web.md)

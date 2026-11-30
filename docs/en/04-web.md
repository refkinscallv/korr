# Full-stack web with Korr

[← Docs index](README.md)

Korr ships an HTTP/1.1 server, router, templates, JSON, cookies and a request
simulator. No framework, no packages.

## Hello web

```korr
let app = http.app()
app.get("/", fn(req) => "<h1>Hello from Korr</h1>")
app.listen(8080)
```

```bash
korr server.krr
# Korr server listening on http://127.0.0.1:8080  (press Ctrl+C to stop)
```

`app.listen(port)` binds to `127.0.0.1` (only your machine). Use
`app.listen(port, "0.0.0.0")` to accept connections from the network.

## Routes

```korr
let app = http.app()
app.get("/users/:id", fn(req) => { id: req.params.id })        // /users/42
app.get("/files/*", fn(req) => req.params["*"])                // /files/a/b.txt → "a/b.txt"
app.post("/users", create_user)
app.put("/users/:id", update_user)
app.delete("/users/:id", fn(req) => null)                      // 204 No Content
app.any("/health", fn(req) => "ok")                            // every method

fn create_user(req) => http.json({ created: true }, 201)
fn update_user(req) => { updated: req.params.id }
```

* Routes are matched in the order they are added.
* A path that exists with a different method answers `405 Method Not Allowed`.
* `HEAD` requests are answered by `GET` routes without a body.

## The request

A handler receives one argument, `req`, a map with:

| Field | Example |
|---|---|
| `req.method` | `"GET"` |
| `req.path` | `"/users/42"` (URL-decoded) |
| `req.params` | `{ id: "42" }` from `:id` / `*` |
| `req.query` | `{ page: "2" }` from `?page=2` |
| `req.headers` | lower-case names: `req.headers["user-agent"]` |
| `req.cookies` | `{ sid: "..." }` |
| `req.body` | raw body text |
| `req.json` | parsed body when `Content-Type: application/json` (else `null`) |
| `req.form` | fields of an HTML form post (`application/x-www-form-urlencoded`) |
| `req.ip` | client address |

Path and query values are always strings — convert explicitly:
`int(req.query.page, 1)`.

## Responses

What a handler returns decides the response:

| Return value | Response |
|---|---|
| a `str` or `html` | `200`, `text/html` |
| a map, array or struct instance | `200`, JSON |
| `null` | `204 No Content` |
| `http.json(data, status)` | JSON with a status |
| `http.html(body, status)` / `http.text(body, status)` | HTML / plain text |
| `http.redirect(url)` | `302` redirect |
| `http.response(body, status, headers)` | anything custom |

```korr
fn show(req)
    let user = find_user(int(req.params.id, 0))
    if user == null
        return http.json({ error: "user not found" }, 404)
    return user

fn find_user(id) => id == 1 ? { id: 1, name: "Ana" } : null
```

Headers: pass a map as the last argument —
`http.text("hi", 200, { "cache-control": "no-store" })`. A header value that is an
array sends the header several times (useful for multiple `set-cookie`).

## Templates

`html"..."` strings escape every interpolated value, so user input can never
inject markup or scripts. Triple quotes make full pages readable:

```korr
fn layout(title, body)
    return html"""
        <!doctype html>
        <html>
        <head><meta charset="utf-8"><title>{title}</title></head>
        <body>{body}</body>
        </html>
        """

fn product_list(products)
    let rows = [html"<li>{p.name} — Rp{p.price}</li>" for p in products]
    return layout("Products", html"<ul>{rows}</ul>")
```

* An `html` value inserted into another `html` template is **not** escaped again,
  and arrays of `html` values are joined — so components compose naturally.
* `html.raw(trusted)` inserts HTML you fully control (never user input).
* Put templates in their own module (`views.krr`) and import them.

## Forms, JSON APIs and validation

```korr
fn signup(req)
    let data = req.json ?? req.form          // accept JSON or a form post
    let email = str(data.email ?? "").trim().lower()
    let password = str(data.password ?? "")
    let errors = []
    if not email.contains("@")
        errors.push("email is invalid")
    if len(password) < 8
        errors.push("password must have at least 8 characters")
    if len(errors) > 0
        return http.json({ errors }, 422)
    let hash = crypto.hash_password(password)
    // save { email, hash } ...
    return http.json({ ok: true }, 201)
```

## Cookies and sessions

```korr
let sessions = {}

fn login(req)
    let sid = crypto.token()
    sessions[sid] = { user: "ana" }
    let cookie = http.cookie("sid", sid, { max_age: 86400, secure: true })
    return http.redirect("/dashboard") |> with_header("set-cookie", cookie)

fn with_header(res, name, value)
    res.headers[name] = value
    return res

fn current_user(req) => sessions[req.cookies.sid ?? ""]?.user
```

`http.cookie` defaults to `HttpOnly` and `SameSite=Lax`; add `secure: true` when
serving over HTTPS.

## Middleware with `before`

```korr
let app = http.app()
app.before(fn(req) => req.path.starts_with("/admin") and req.cookies.role != "admin" ? http.text("forbidden", 403) : null)
```

Every `before` hook runs in order; returning anything other than `null` ends the
request with that response.

## Static files

```korr
let app = http.app()
app.static("/public", "{__dir__}/public")    // /public/style.css → ./public/style.css
```

Static serving refuses `..`, encoded traversal, backslashes and hidden files such
as `.env`, and resolves symlinks to make sure the file is inside the folder.
Directories serve their `index.html`.

## Errors in handlers

If a handler throws, the client receives a generic `500 Internal Server Error`
page and the full error (kind, message, line, call trace) is printed on the
server's stderr. Set `KORR_DEBUG=1` to include the message in the response while
developing.

## Testing without a network

`app.request(method, path, options?)` runs the whole pipeline (hooks, routing,
static files, error handling) and returns `{ status, headers, body }`:

```korr
// no-check
import "./main.krr" as main

fn test_signup_requires_email()
    let res = main.create_app().request("POST", "/signup", { json: { email: "x", password: "12345678" } })
    assert_eq(res.status, 422)
```

Run `korr test`. See [CLI](05-cli.md#korr-test).

## Databases and calling other APIs

Store data with the built-in [`db` module](10-database.md) (SQLite, PostgreSQL,
MySQL/MariaDB) and call external services with the
[HTTP client](03-standard-library.md#http-client):

```korr
// no-check
const conn = db.open(os.env("DATABASE_URL", "sqlite:app.db"))
app.get("/weather/:city", fn(req)
    let res = http.get("https://api.example.com/weather", { query: { city: req.params.city } })
    if not res.ok
        return http.json({ error: "weather service unavailable" }, 502)
    conn.exec("INSERT INTO lookups (city) VALUES (?)", [req.params.city])
    return res.json
)
```

## Project layout

`korr new myapp` creates:

```text
myapp/
├── main.krr        # create_app() + routes; starts the server when run directly
├── views.krr       # html templates
├── app_test.krr    # tests with app.request()
└── public/
    └── style.css
```

The `if os.is_main()` guard at the bottom of `main.krr` lets tests import the app
without starting the server.

## Deployment

```bash
korr build main.krr -o myapp        # single executable (includes all imports)
scp myapp public/ server:/srv/myapp/
PORT=8080 ./myapp
```

Production checklist:

* Run behind a reverse proxy (Caddy, Nginx) for **HTTPS**, compression and
  concurrency. The built-in server handles **one request at a time** with 15-second
  socket timeouts, which is fine for small sites, internal tools and development.
* Listen on `127.0.0.1` and let the proxy face the internet.
* Ship the `public/` folder next to the executable (static files are not bundled).
* Store secrets in environment variables (`os.env("SECRET_KEY")`).
* Use `secure: true` cookies once HTTPS is enabled.

Example Caddyfile:

```text
example.com {
    reverse_proxy 127.0.0.1:8080
}
```

Example systemd unit:

```ini
[Unit]
Description=My Korr app
After=network.target

[Service]
WorkingDirectory=/srv/myapp
ExecStart=/srv/myapp/myapp
Environment=PORT=8080
Restart=always
User=www-data

[Install]
WantedBy=multi-user.target
```

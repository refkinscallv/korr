# The web server

[Internals index](README.md)

`http.app()` (`stdlib/http.rs`) returns a map of native functions that share one
`AppState`: routes, `before` hooks, static folders, the 404 handler, the body
limit, logging and the session settings.

## Request lifecycle

```mermaid
sequenceDiagram
    participant C as Client
    participant S as serve()
    participant H as handle()
    participant R as route()
    participant K as Korr handler
    C->>S: TCP connection
    S->>S: read_request (limits, timeouts)
    S->>H: RawReq
    H->>H: build_request (query, headers, cookies, form, files, json)
    H->>H: sessions: load cookie, check CSRF token
    H->>R: req
    R->>K: before hooks, then the matching route
    K-->>R: value
    R-->>H: to_resp(value)
    H->>H: sessions: save cookie if changed
    H-->>S: Resp
    S-->>C: status, security headers, body
```

1. **`serve`** accepts connections in a loop on one thread and sets 15-second
   read and write timeouts.
2. **`read_request`** reads at most 64 KB of headers (100 headers at most) and
   rejects a body larger than `app.limit` (10 MB by default) with `413` before
   reading it.
3. **`build_request`** builds the `req` map: path (URL-decoded), `query`,
   lower-case `headers`, `cookies`, and the body as `form`, `files`
   (`multipart.rs`) or `json`. A malformed multipart body is answered with `400`.
4. **`handle`** loads the session when `app.sessions` is on (`session.rs`), adds
   `req.session`, `req.csrf_token` and `req.csrf_field`, and rejects a POST, PUT,
   PATCH or DELETE that is not JSON and lacks the right token with `403`.
5. **`route`** runs the `before` hooks (a non-null result ends the request), the
   first route whose method and pattern match (`405` if only the method is wrong),
   then static folders for GET and HEAD, then the 404 handler.
6. **`to_resp`** turns the handler's value into a response: a string or `html`
   value is HTML, a map, array or struct instance is JSON, `null` is `204`, and a
   map made by `http.json`, `http.html`, `http.redirect` or `http.response` is
   used as is.
7. After the route, `handle` writes a new session cookie if the session changed.
8. Every response gets `X-Content-Type-Options: nosniff`,
   `X-Frame-Options: SAMEORIGIN` and
   `Referrer-Policy: strict-origin-when-cross-origin`.

`app.request(method, path, options)` builds a `RawReq` in memory and calls
`handle` directly, so tests go through exactly the same code as real requests.

## Errors

If a handler throws, the error and its source line are printed to stderr and the
client gets a plain `500` page with no details. With `KORR_DEBUG=1` the response
contains the error message (for development only).

## Static files

`serve_static` refuses paths with `..`, backslashes, NUL bytes or hidden files
(except `.well-known`), resolves the final path and checks it is still inside the
static folder, so symbolic links cannot escape it either.

## Sessions and CSRF

The session is a JSON payload `{ d: data, c: csrf token, e: expiry }`, encoded as
base64url and signed with HMAC-SHA256 using the app's secret. A cookie with a
wrong signature or a past expiry is ignored. The cookie is only sent again when
the data or the token changed. Details and the threat model are in the comments
at the top of `stdlib/session.rs`.

## One request at a time

The server runs Korr handlers on the interpreter's single thread, so requests are
served one after another. The `Interp` is not shareable between threads (it uses
`Rc`), which is also what keeps Korr free of data races. The planned concurrent
server ([roadmap](../../ROADMAP.md)) runs several worker threads, each with its own
`Interp`, and hands each accepted connection to a free worker.

---

[The standard library](04-standard-library.md) | [Internals index](README.md) | [Databases](06-databases.md)

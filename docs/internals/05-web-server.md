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

## Workers

`app.listen(port, { workers: n })` (or `KORR_WORKERS`) serves `n` requests at
once. The code is in `runtime/workers.rs` and `serve` in `stdlib/http.rs`.

Korr values use `Rc` and `RefCell`, which are not thread-safe; the Rust compiler
refuses to move them to another thread (they are not `Send`). So workers share
nothing:

1. The main thread runs the program as usual. Its `app.listen` binds the socket.
2. For each extra worker it starts a thread (`workers::spawn`) and gives it two
   things, both plain data: a `ProgramSpec` (the program's source, file name,
   arguments and, for `korr build` executables, the bundled files) and a clone of
   the listening socket (`TcpListener::try_clone`). The spec is recorded by the
   CLI when the program starts (`Interp::program`).
3. The worker creates its own `Interp` and runs the whole program again. When it
   reaches `app.listen`, `workers::take_listener` hands it the shared socket
   (kept in a `thread_local`), so it does not bind the port again and does not
   print the banner.
4. Every worker then runs the same accept loop. The operating system gives each
   new connection to one of the threads waiting in `accept`.

Because the main thread reaches `listen` before the other workers exist, setup
code before it (migrations, for example) has finished before any worker runs it
again. A worker that fails while starting prints its error and ends; the others
keep serving. Each worker opens its own database connections (the program runs
again), so there is no pool and no locking in Korr; SQLite serialises writes
itself (with a 5 second busy timeout).

The only shared mutable state is inside the operating system (the socket) and
the standard library's `stdout`, which `println!` locks per line. Data races are
impossible by construction, not by care: if a Korr value were ever passed to
another thread, the program would not compile.

`bench/http/run.sh` measures requests per second for 1, 2, 4 and 8 workers with a
small load generator written in Rust (`bench/http/loadgen.rs`).

## The event loop

Each worker runs `event_loop` (`stdlib/http/mod.rs`): one channel of `Event`s and
one thread running Korr code. Other threads only move bytes:

| Thread | Does | Sends |
|---|---|---|
| reader threads (4 per worker, at most 64) | `accept`, read the request (15 s timeout, size limits) | the socket and the parsed request to the dispatcher |
| the dispatcher (one per server) | keeps a queue of requests and a list of idle workers | `Event::Request` to an idle worker |
| one per WebSocket connection | read frames, answer pings and close frames | `Event::WsText`, `Event::WsClosed` to its worker |
| any worker running `http.publish` | | `Event::Publish` to every worker (the `BUS`) |

The dispatcher (`realtime::start_dispatcher`) gives a worker one request at a
time and the next one only when the worker reports that it is idle again, so a
request never waits behind a slow one while another worker is free. Requests that
find every worker busy wait in the dispatcher's queue, in arrival order; past
1,024 waiting requests the dispatcher answers `503` itself instead of letting
memory grow. An earlier design without a dispatcher let each worker's readers
accept requests for it alone, and four slow requests could queue on one worker
while three others were idle; `server_workers_handle_requests_at_the_same_time`
in `tests/cli.rs` caught it.

The worker takes one event at a time: runs the route (or opens a WebSocket, or
keeps an SSE stream), calls `message` and `close` handlers, and delivers published
messages to its own subscribers. Every 15 seconds it pings its WebSocket
connections and writes a comment to its SSE streams; a stream whose write fails is
dropped, and a WebSocket whose client stops answering pings hits the reader's
60-second timeout and closes.

What crosses threads is only `std` data: `TcpStream`s, the parsed request
(`String`s and bytes), message text in `Arc<str>`. The write side of a WebSocket
is an `Arc<Mutex<TcpStream>>`, shared by the worker (messages) and the
connection's reader (pongs, close replies) so frames never interleave. The `ws`
value handed to Korr code holds a `Weak` reference to the worker's connection
table, so keeping it in a variable after the connection closed keeps nothing else
alive.

## WebSockets and SSE

`stdlib/http/realtime.rs` implements the protocol parts (RFC 6455) with unit tests:
the handshake (`Sec-WebSocket-Accept` is SHA-1, which `stdlib/crypto.rs`
implements for this purpose only), frame encoding and decoding, and the SSE
format. The rules are strict: client frames must be masked, extensions and binary
messages are refused, text must be valid UTF-8, control frames must be short and
unfragmented, and messages have a size limit (`max_message`, 1 MB by default).
Each violation closes the connection with the code RFC 6455 assigns.

Before a connection is accepted the server checks the `Origin` header against
`Host` (cross-site WebSocket hijacking), loads the session read-only and runs the
`before` hooks, so the protections of normal routes apply. An SSE route is an
ordinary route whose handler returns `http.sse(topics)`; instead of writing a
response with a length, the worker writes the headers and keeps the socket in
its list of streams.

The integration tests in `tests/cli.rs` start a real server and talk to it with a
minimal client written in the test (handshake, masked frames, an SSE stream).

---

[The standard library](04-standard-library.md) | [Internals index](README.md) | [Databases](06-databases.md)

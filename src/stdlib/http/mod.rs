//! Built-in HTTP/1.1 server and router.
//!
//! ```korr
//! let app = http.app()
//! app.get("/", fn(req) => "<h1>Hello</h1>")
//! app.get("/users/:id", fn(req) => { id: req.params.id })
//! app.listen(8080)
//! ```
//!
//! Secure defaults: request size limits, socket timeouts, safe static file
//! serving (no path traversal), security headers on every response, and
//! internal error details are logged but never sent to the client.
//! File uploads are parsed in `multipart.rs`, cookie sessions and CSRF checks
//! live in `session.rs`.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::json::{decode as json_decode, encode_value};
use super::sys::{http_date, url_decode};
use super::{arity, fn_arg, int_arg, make_module, opt_int, opt_str, str_arg};
use super::{multipart, session};
use crate::runtime::interp::{Flow, Interp, R, korr_error_from_value, rt, rt_hint, type_error};
use crate::runtime::value::{Map, Value};
use crate::runtime::workers;

mod realtime;
use realtime::Event;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_HEADERS: usize = 100;
const DEFAULT_MAX_BODY: usize = 10 * 1024 * 1024;
const RESPONSE_MARK: &str = "__korr_response";
const SSE_MARK: &str = "__korr_sse";

enum Seg {
    Lit(String),
    Param(String),
    Wild,
}

struct Route {
    method: String,
    segs: Vec<Seg>,
    handler: Value,
}

/// `app.ws(path, handlers)`.
struct WsRoute {
    segs: Vec<Seg>,
    /// map with `open`, `message`, `close` functions
    handlers: Value,
    /// extra page origins allowed to connect (besides the server's own)
    origins: Vec<String>,
    max_message: usize,
}

/// `app.cors(options)`.
#[derive(Clone)]
struct Cors {
    /// allowed page origins; `*` allows any (only without credentials)
    origins: Vec<String>,
    methods: String,
    headers: String,
    credentials: bool,
    max_age: i64,
    expose: String,
}

/// `app.rate_limit(options)`: a token bucket per client address, shared by all
/// workers (it lives in the dispatcher).
#[derive(Clone)]
struct RateLimit {
    requests: f64,
    per: f64,
    paths: Vec<String>,
}

struct AppState {
    routes: Vec<Route>,
    ws_routes: Vec<WsRoute>,
    cors: Option<Cors>,
    rate: Option<RateLimit>,
    trust_proxy: bool,
    before: Vec<Value>,
    not_found: Option<Value>,
    statics: Vec<(String, PathBuf)>,
    max_body: usize,
    log: bool,
    sessions: Option<session::Config>,
}

struct RawReq {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    peer: String,
}

pub struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// Topics of a Server-Sent Events stream (`http.sse(...)`): the connection
    /// stays open and receives `http.publish` messages for these topics.
    sse: Option<Vec<String>>,
}

// ---------- response helpers ----------

fn make_response(status: i64, content_type: &str, body: Value, extra: Option<&Value>) -> R<Value> {
    if !(100..=599).contains(&status) {
        return Err(rt("ValueError", format!("Invalid HTTP status code {}", status)));
    }
    let mut headers = Map::new();
    headers.set("content-type", Value::str(content_type));
    match extra {
        None | Some(Value::Null) => {}
        Some(Value::Map(m)) => {
            for (k, v) in m.borrow().iter() {
                headers.insert(Rc::from(k.to_lowercase().as_str()), v.clone());
            }
        }
        Some(v) => return Err(type_error(format!("Response headers must be a map, got {}", v.type_name()))),
    }
    let mut m = Map::new();
    m.set(RESPONSE_MARK, Value::Bool(true));
    m.set("status", Value::Int(status));
    m.set("headers", Value::map(headers));
    m.set("body", body);
    Ok(Value::map(m))
}

pub fn module() -> Value {
    #[allow(unused_mut)]
    let mut items = vec![
        (
            "app",
            Value::native("http.app", |_, args| {
                arity("http.app", &args, 0, 0)?;
                Ok(make_app())
            }),
        ),
        (
            "sse",
            Value::native("http.sse", |_, args| {
                arity("http.sse", &args, 1, 1)?;
                let topics: Vec<Value> = match &args[0] {
                    Value::Str(_) => vec![args[0].clone()],
                    Value::Array(a) => a.borrow().clone(),
                    other => {
                        return Err(type_error(format!(
                            "http.sse needs a topic or an array of topics, got {}",
                            other.type_name()
                        )));
                    }
                };
                let mut extra = Map::new();
                extra.set("cache-control", Value::str("no-cache"));
                extra.set("x-accel-buffering", Value::str("no"));
                let resp = make_response(200, "text/event-stream", Value::Null, Some(&Value::map(extra)))?;
                if let Value::Map(m) = &resp {
                    m.borrow_mut().set(SSE_MARK, Value::array(topics));
                }
                Ok(resp)
            }),
        ),
        (
            "publish",
            Value::native("http.publish", |_, args| {
                arity("http.publish", &args, 2, 3)?;
                let topic = str_arg("http.publish", &args, 0)?;
                let message = match &args[1] {
                    v @ (Value::Map(_) | Value::Array(_) | Value::Instance(_)) => encode_value(v)?,
                    v => v.to_display(),
                };
                let event = opt_str("http.publish", &args, 2)?;
                realtime::publish(&topic, &message, event.as_deref().map(|s| s.as_str()));
                Ok(Value::Null)
            }),
        ),
        (
            "worker_id",
            Value::native("http.worker_id", |_, args| {
                arity("http.worker_id", &args, 0, 0)?;
                Ok(Value::Int(workers::worker_id() as i64))
            }),
        ),
        (
            "json",
            Value::native("http.json", |_, args| {
                arity("http.json", &args, 1, 3)?;
                let body = encode_value(&args[0])?;
                make_response(
                    opt_int("http.json", &args, 1, 200)?,
                    "application/json; charset=utf-8",
                    Value::string(body),
                    args.get(2),
                )
            }),
        ),
        (
            "html",
            Value::native("http.html", |_, args| {
                arity("http.html", &args, 1, 3)?;
                make_response(
                    opt_int("http.html", &args, 1, 200)?,
                    "text/html; charset=utf-8",
                    args[0].clone(),
                    args.get(2),
                )
            }),
        ),
        (
            "text",
            Value::native("http.text", |_, args| {
                arity("http.text", &args, 1, 3)?;
                make_response(
                    opt_int("http.text", &args, 1, 200)?,
                    "text/plain; charset=utf-8",
                    Value::string(args[0].to_display()),
                    args.get(2),
                )
            }),
        ),
        (
            "redirect",
            Value::native("http.redirect", |_, args| {
                arity("http.redirect", &args, 1, 2)?;
                let url = str_arg("http.redirect", &args, 0)?;
                let mut h = Map::new();
                h.set("location", Value::string(url.to_string()));
                make_response(
                    opt_int("http.redirect", &args, 1, 302)?,
                    "text/plain; charset=utf-8",
                    Value::str(""),
                    Some(&Value::map(h)),
                )
            }),
        ),
        (
            "response",
            Value::native("http.response", |_, args| {
                arity("http.response", &args, 1, 3)?;
                make_response(
                    opt_int("http.response", &args, 1, 200)?,
                    "text/plain; charset=utf-8",
                    args[0].clone(),
                    args.get(2),
                )
            }),
        ),
        (
            "cookie",
            Value::native("http.cookie", |_, args| {
                // Builds a Set-Cookie header value with secure defaults.
                arity("http.cookie", &args, 2, 3)?;
                let name = str_arg("http.cookie", &args, 0)?;
                let value = str_arg("http.cookie", &args, 1)?;
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
                    return Err(rt("ValueError", "Invalid cookie name"));
                }
                let mut out = format!("{}={}", name, super::sys::url_encode(&value));
                let opts = match args.get(2) {
                    Some(Value::Map(m)) => m.borrow().clone(),
                    _ => Map::new(),
                };
                out.push_str(&format!(
                    "; Path={}",
                    opts.get("path").map(|v| v.to_display()).unwrap_or_else(|| "/".into())
                ));
                if let Some(v) = opts.get("max_age") {
                    out.push_str(&format!("; Max-Age={}", super::to_int(v)?));
                }
                if opts.get("http_only").map(|v| v.truthy()).unwrap_or(true) {
                    out.push_str("; HttpOnly");
                }
                if opts.get("secure").map(|v| v.truthy()).unwrap_or(false) {
                    out.push_str("; Secure");
                }
                let same_site = opts.get("same_site").map(|v| v.to_display()).unwrap_or_else(|| "Lax".into());
                out.push_str(&format!("; SameSite={}", same_site));
                if out.contains(['\r', '\n']) {
                    return Err(rt("ValueError", "Cookie contains invalid characters"));
                }
                Ok(Value::string(out))
            }),
        ),
    ];
    #[cfg(feature = "http-client")]
    items.extend(super::fetch::natives());
    make_module(items)
}

fn parse_pattern(p: &str) -> Vec<Seg> {
    p.split('/')
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s == "*" {
                Seg::Wild
            } else if let Some(name) = s.strip_prefix(':') {
                Seg::Param(name.to_string())
            } else {
                Seg::Lit(s.to_string())
            }
        })
        .collect()
}

fn match_route(segs: &[Seg], path: &str) -> Option<Map> {
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let mut params = Map::new();
    for (i, seg) in segs.iter().enumerate() {
        match seg {
            Seg::Wild => {
                params.set("*", Value::string(parts.get(i..).map(|p| p.join("/")).unwrap_or_default()));
                return Some(params);
            }
            Seg::Lit(l) => {
                if parts.get(i) != Some(&l.as_str()) {
                    return None;
                }
            }
            Seg::Param(name) => {
                let v = parts.get(i)?;
                params.set(name, Value::str(v));
            }
        }
    }
    if parts.len() == segs.len() { Some(params) } else { None }
}

fn make_app() -> Value {
    let state = Rc::new(RefCell::new(AppState {
        routes: Vec::new(),
        ws_routes: Vec::new(),
        cors: None,
        rate: None,
        trust_proxy: false,
        before: Vec::new(),
        not_found: None,
        statics: Vec::new(),
        max_body: DEFAULT_MAX_BODY,
        log: true,
        sessions: None,
    }));
    let mut m = Map::new();
    for method in ["get", "post", "put", "patch", "delete", "any"] {
        let st = state.clone();
        let name = format!("app.{}", method);
        m.set(
            method,
            Value::native(&name.clone(), move |_, args| {
                arity(&name, &args, 2, 2)?;
                let path = str_arg(&name, &args, 0)?;
                if !path.starts_with('/') {
                    return Err(rt_hint(
                        "ValueError",
                        format!("Route path '{}' must start with '/'", path),
                        "app.get(\"/users/:id\", handler)",
                    ));
                }
                let handler = fn_arg(&name, &args, 1)?;
                st.borrow_mut().routes.push(Route {
                    method: method.to_uppercase(),
                    segs: parse_pattern(&path),
                    handler,
                });
                Ok(Value::Null)
            }),
        );
    }
    let st = state.clone();
    m.set(
        "ws",
        Value::native("app.ws", move |_, args| {
            arity("app.ws", &args, 2, 2)?;
            let path = str_arg("app.ws", &args, 0)?;
            if !path.starts_with('/') {
                return Err(rt_hint(
                    "ValueError",
                    format!("Route path '{}' must start with '/'", path),
                    "app.ws(\"/chat\", { message: fn(ws, text) => ... })",
                ));
            }
            let Some(Value::Map(h)) = args.get(1) else {
                return Err(rt_hint(
                    "TypeError",
                    "app.ws needs a map of handlers",
                    "app.ws(\"/chat\", { open: fn(ws) => ..., message: fn(ws, text) => ..., close: fn(ws) => ... })",
                ));
            };
            let (mut origins, mut max_message) = (Vec::new(), 1024 * 1024);
            for (k, v) in h.borrow().iter() {
                match (&**k, v) {
                    ("open" | "message" | "close", f) if f.is_callable() => {}
                    ("origins", Value::Array(a)) => {
                        origins = a.borrow().iter().map(|o| o.to_display()).collect();
                    }
                    ("max_message", Value::Int(n)) if *n > 0 => max_message = *n as usize,
                    (key, _) => {
                        return Err(rt_hint(
                            "ValueError",
                            format!("app.ws: invalid handler or option '{}'", key),
                            "use open, message and close (functions), origins (array), max_message (bytes)",
                        ));
                    }
                }
            }
            st.borrow_mut().ws_routes.push(WsRoute {
                segs: parse_pattern(&path),
                handlers: args[1].clone(),
                origins,
                max_message,
            });
            Ok(Value::Null)
        }),
    );
    let st = state.clone();
    m.set(
        "static",
        Value::native("app.static", move |_, args| {
            arity("app.static", &args, 2, 2)?;
            let prefix = str_arg("app.static", &args, 0)?;
            let dir = str_arg("app.static", &args, 1)?;
            let root = PathBuf::from(&*dir)
                .canonicalize()
                .map_err(|_| rt("IOError", format!("Static directory '{}' does not exist", dir)))?;
            let prefix = format!("/{}", prefix.trim_matches('/'));
            st.borrow_mut().statics.push((prefix, root));
            Ok(Value::Null)
        }),
    );
    let st = state.clone();
    m.set(
        "before",
        Value::native("app.before", move |_, args| {
            arity("app.before", &args, 1, 1)?;
            st.borrow_mut().before.push(fn_arg("app.before", &args, 0)?);
            Ok(Value::Null)
        }),
    );
    let st = state.clone();
    m.set(
        "not_found",
        Value::native("app.not_found", move |_, args| {
            arity("app.not_found", &args, 1, 1)?;
            st.borrow_mut().not_found = Some(fn_arg("app.not_found", &args, 0)?);
            Ok(Value::Null)
        }),
    );
    let st = state.clone();
    m.set(
        "trust_proxy",
        Value::native("app.trust_proxy", move |_, args| {
            arity("app.trust_proxy", &args, 1, 1)?;
            st.borrow_mut().trust_proxy = args[0].truthy();
            Ok(Value::Null)
        }),
    );
    let st = state.clone();
    m.set(
        "rate_limit",
        Value::native("app.rate_limit", move |_, args| {
            arity("app.rate_limit", &args, 1, 1)?;
            let Some(Value::Map(o)) = args.first() else {
                return Err(type_error("app.rate_limit needs a map: { requests: 100, per: 60 }"));
            };
            let o = o.borrow();
            let (mut requests, mut per, mut paths) = (0i64, 60i64, Vec::new());
            for (k, v) in o.iter() {
                match (&**k, v) {
                    ("requests", Value::Int(n)) if *n > 0 => requests = *n,
                    ("per", Value::Int(n)) if *n > 0 => per = *n,
                    ("paths", Value::Array(a)) => paths = a.borrow().iter().map(|p| p.to_display()).collect(),
                    (key, _) => {
                        return Err(rt_hint(
                            "ValueError",
                            format!("app.rate_limit: invalid option '{}'", key),
                            "{ requests: 100, per: 60, paths: [\"/api\"] } (per is in seconds)",
                        ));
                    }
                }
            }
            if requests == 0 {
                return Err(rt_hint("ValueError", "app.rate_limit needs requests", "{ requests: 100, per: 60 }"));
            }
            st.borrow_mut().rate = Some(RateLimit { requests: requests as f64, per: per as f64, paths });
            Ok(Value::Null)
        }),
    );
    let st = state.clone();
    m.set(
        "cors",
        Value::native("app.cors", move |_, args| {
            arity("app.cors", &args, 1, 1)?;
            let Some(Value::Map(o)) = args.first() else {
                return Err(type_error("app.cors needs a map: { origins: [\"https://app.example.com\"] }"));
            };
            let list = |v: &Value| -> Vec<String> {
                match v {
                    Value::Array(a) => a.borrow().iter().map(|x| x.to_display()).collect(),
                    other => vec![other.to_display()],
                }
            };
            let mut cors = Cors {
                origins: Vec::new(),
                methods: "GET, POST, PUT, PATCH, DELETE".into(),
                headers: "content-type, authorization, x-csrf-token".into(),
                credentials: false,
                max_age: 600,
                expose: String::new(),
            };
            for (k, v) in o.borrow().iter() {
                match (&**k, v) {
                    ("origins", v) => cors.origins = list(v),
                    ("methods", v) => cors.methods = list(v).join(", ").to_uppercase(),
                    ("headers", v) => cors.headers = list(v).join(", "),
                    ("expose", v) => cors.expose = list(v).join(", "),
                    ("credentials", v) => cors.credentials = v.truthy(),
                    ("max_age", Value::Int(n)) if *n >= 0 => cors.max_age = *n,
                    (key, _) => {
                        return Err(rt_hint(
                            "ValueError",
                            format!("app.cors: invalid option '{}'", key),
                            "options: origins, methods, headers, expose, credentials, max_age",
                        ));
                    }
                }
            }
            if cors.origins.is_empty() {
                return Err(rt_hint(
                    "ValueError",
                    "app.cors needs origins",
                    "{ origins: [\"https://app.example.com\"] } (or [\"*\"] for any site, without credentials)",
                ));
            }
            if cors.credentials && cors.origins.iter().any(|o| o == "*") {
                return Err(rt_hint(
                    "ValueError",
                    "app.cors: credentials cannot be used with origins \"*\"",
                    "list the sites that may send cookies: origins: [\"https://app.example.com\"]",
                ));
            }
            for o in &cors.origins {
                if o != "*" && !(o.starts_with("http://") || o.starts_with("https://")) {
                    return Err(rt_hint(
                        "ValueError",
                        format!("app.cors: '{}' is not an origin", o),
                        "an origin is scheme + host (+ port), e.g. \"https://app.example.com\"",
                    ));
                }
            }
            st.borrow_mut().cors = Some(cors);
            Ok(Value::Null)
        }),
    );
    let st = state.clone();
    m.set(
        "limit",
        Value::native("app.limit", move |_, args| {
            let n = int_arg("app.limit", &args, 0)?;
            if n < 0 {
                return Err(rt("ValueError", "app.limit() needs a non-negative byte count"));
            }
            st.borrow_mut().max_body = n as usize;
            Ok(Value::Null)
        }),
    );
    let st = state.clone();
    m.set(
        "sessions",
        Value::native("app.sessions", move |_, args| {
            arity("app.sessions", &args, 1, 2)?;
            st.borrow_mut().sessions = Some(session::configure(&args)?);
            Ok(Value::Null)
        }),
    );
    let st = state.clone();
    m.set(
        "logging",
        Value::native("app.logging", move |_, args| {
            st.borrow_mut().log = args.first().is_some_and(|v| v.truthy());
            Ok(Value::Null)
        }),
    );
    let st = state.clone();
    m.set(
        "request",
        Value::native("app.request", move |it, args| {
            // Simulates a request without opening a socket, ideal for tests.
            arity("app.request", &args, 2, 3)?;
            let method = str_arg("app.request", &args, 0)?.to_uppercase();
            let target = str_arg("app.request", &args, 1)?;
            let mut headers = Vec::new();
            let mut body = Vec::new();
            if let Some(Value::Map(opts)) = args.get(2) {
                let opts = opts.borrow();
                if let Some(Value::Map(h)) = opts.get("headers") {
                    for (k, v) in h.borrow().iter() {
                        headers.push((k.to_lowercase(), v.to_display()));
                    }
                }
                if let Some(Value::Map(files)) = opts.get("files") {
                    // multipart body: { files: { field: { filename, content_type, content } }, form: {...} }
                    let fields: Vec<(String, String)> = match opts.get("form") {
                        Some(Value::Map(f)) => {
                            f.borrow().iter().map(|(k, v)| (k.to_string(), v.to_display())).collect()
                        }
                        _ => Vec::new(),
                    };
                    let mut parts = Vec::new();
                    for (field, spec) in files.borrow().iter() {
                        let Value::Map(spec) = spec else {
                            return Err(type_error("app.request files: each file is a map { filename, content }"));
                        };
                        let spec = spec.borrow();
                        let get = |k: &str| spec.get(k).map(|v| v.to_display());
                        parts.push((
                            field.to_string(),
                            get("filename").unwrap_or_else(|| "upload.bin".into()),
                            get("content_type").unwrap_or_else(|| "application/octet-stream".into()),
                            get("content").unwrap_or_default().into_bytes(),
                        ));
                    }
                    let (ct, b) = multipart::encode(&fields, &parts);
                    body = b;
                    headers.push(("content-type".into(), ct));
                } else if let Some(j) = opts.get("json") {
                    body = encode_value(j)?.into_bytes();
                    headers.push(("content-type".into(), "application/json".into()));
                } else if let Some(Value::Map(form)) = opts.get("form") {
                    let enc: Vec<String> = form
                        .borrow()
                        .iter()
                        .map(|(k, v)| {
                            format!("{}={}", super::sys::url_encode(k), super::sys::url_encode(&v.to_display()))
                        })
                        .collect();
                    body = enc.join("&").into_bytes();
                    headers.push(("content-type".into(), "application/x-www-form-urlencoded".into()));
                } else if let Some(b) = opts.get("body") {
                    body = b.to_display().into_bytes();
                }
            }
            let raw =
                RawReq { method: method.clone(), target: target.to_string(), headers, body, peer: "127.0.0.1".into() };
            let resp = handle(it, &st, raw);
            let mut out = Map::new();
            out.set("status", Value::Int(resp.status as i64));
            let mut h = Map::new();
            for (k, v) in &resp.headers {
                h.set(k, Value::str(v));
            }
            out.set("headers", Value::map(h));
            out.set("body", Value::string(String::from_utf8_lossy(&resp.body).to_string()));
            Ok(Value::map(out))
        }),
    );
    let st = state;
    m.set(
        "listen",
        Value::native("app.listen", move |it, args| {
            arity("app.listen", &args, 1, 2)?;
            let port = int_arg("app.listen", &args, 0)?;
            if !(0..=65535).contains(&port) {
                return Err(rt("ValueError", format!("Invalid port {}", port)));
            }
            // app.listen(port), app.listen(port, "0.0.0.0") or
            // app.listen(port, { host: "0.0.0.0", workers: 4 })
            let (host, workers) = match args.get(1) {
                Some(Value::Map(opts)) => {
                    let opts = opts.borrow();
                    for key in opts.keys() {
                        if !matches!(&**key, "host" | "workers") {
                            let hint = match crate::error::suggest(key, ["host", "workers"].into_iter()) {
                                Some(s) => format!("did you mean '{}'? The options are host and workers", s),
                                None => "the options are host and workers".to_string(),
                            };
                            return Err(rt_hint("ValueError", format!("app.listen has no option '{}'", key), hint));
                        }
                    }
                    let host = match opts.get("host") {
                        None | Some(Value::Null) => "127.0.0.1".to_string(),
                        Some(Value::Str(s)) => s.to_string(),
                        Some(other) => {
                            return Err(type_error(format!("app.listen: host must be str, got {}", other.type_name())));
                        }
                    };
                    (host, worker_count(opts.get("workers"))?)
                }
                _ => {
                    let host = opt_str("app.listen", &args, 1)?.map(|s| s.to_string());
                    (host.unwrap_or_else(|| "127.0.0.1".into()), worker_count(None)?)
                }
            };
            serve(it, &st, &host, port as u16, workers)
        }),
    );
    Value::map(m)
}

// ---------- server ----------

/// The number of workers: the `workers` option, else the `KORR_WORKERS`
/// environment variable, else 1. Each is a number or "auto" (one per CPU thread).
fn worker_count(option: Option<&Value>) -> R<usize> {
    let bad = |shown: String| {
        rt_hint(
            "ValueError",
            format!("Invalid number of workers: {}", shown),
            format!("use a number from 1 to {} or \"auto\"", workers::MAX_WORKERS),
        )
    };
    let n = match option {
        None | Some(Value::Null) => match std::env::var("KORR_WORKERS") {
            Ok(v) if v.trim() == "auto" => workers::auto_workers(),
            Ok(v) => v.trim().parse::<usize>().map_err(|_| bad(format!("KORR_WORKERS={}", v)))?,
            Err(_) => 1,
        },
        Some(Value::Int(n)) => usize::try_from(*n).map_err(|_| bad(n.to_string()))?,
        Some(Value::Str(s)) if s.as_str() == "auto" => workers::auto_workers(),
        Some(other) => return Err(bad(other.repr())),
    };
    if !(1..=workers::MAX_WORKERS).contains(&n) {
        return Err(bad(n.to_string()));
    }
    Ok(n)
}

fn serve(it: &mut Interp, state: &Rc<RefCell<AppState>>, host: &str, port: u16, workers: usize) -> R<Value> {
    // A worker thread (see runtime/workers.rs) serves the socket the main
    // thread opened; the host, port and worker count it asked for are the same.
    let listener = match workers::take_listener() {
        Some(l) => l,
        None => {
            let listener = TcpListener::bind((host, port)).map_err(|e| {
                rt_hint(
                    "IOError",
                    format!("Cannot listen on {}:{}: {}", host, port, e),
                    "is another program already using this port?",
                )
            })?;
            // Requests go from the reader threads to a dispatcher, which hands
            // each one to an idle worker (see realtime.rs).
            let key = listener.local_addr().map(|a| a.port()).unwrap_or(port);
            let limits = {
                let st = state.borrow();
                st.rate.clone().map(|r| realtime::Limiter::new(r, st.trust_proxy))
            };
            let dispatch = realtime::start_dispatcher(key, limits)
                .map_err(|e| rt("IOError", format!("cannot start the dispatcher: {}", e)))?;
            let max_body = state.borrow().max_body;
            for i in 0..(READERS * workers).min(64) {
                let listener = listener.try_clone().map_err(|e| rt("IOError", e.to_string()))?;
                let dispatch = dispatch.clone();
                let reader = move || {
                    for stream in listener.incoming() {
                        let Ok(mut stream) = stream else { continue };
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
                        let started = Instant::now();
                        let raw = read_request(&mut stream, max_body);
                        if dispatch.send(realtime::Dispatch::Request(stream, raw, started)).is_err() {
                            return;
                        }
                    }
                };
                std::thread::Builder::new()
                    .name(format!("korr-reader-{i}"))
                    .stack_size(256 * 1024)
                    .spawn(reader)
                    .map_err(|e| rt("IOError", format!("cannot start a reader thread: {}", e)))?;
            }
            let mut started = 1;
            if workers > 1 {
                match it.program.clone() {
                    Some(spec) => {
                        for id in 1..workers {
                            let shared = listener.try_clone().map_err(|e| rt("IOError", e.to_string()))?;
                            match workers::spawn(spec.clone(), id, shared) {
                                Ok(()) => started += 1,
                                Err(e) => eprintln!("korr: cannot start worker {}: {}", id, e),
                            }
                        }
                    }
                    None => eprintln!("korr: workers need a program file; serving with 1 worker"),
                }
            }
            let shown = if host == "0.0.0.0" { "localhost" } else { host };
            let with = if started > 1 { format!(" with {} workers", started) } else { String::new() };
            println!("Korr server listening on http://{}:{}{}  (press Ctrl+C to stop)", shown, port, with);
            let _ = std::io::stdout().flush();
            listener
        }
    };
    let key = listener.local_addr().map(|a| a.port()).unwrap_or(port);
    event_loop(it, state, key)
}

/// Reader threads per worker: they accept connections and read requests, so a
/// slow client keeps one of them busy, not a worker.
const READERS: usize = 4;
/// How often WebSocket connections are pinged and SSE streams get a comment.
const HEARTBEAT: Duration = Duration::from_secs(15);

/// A worker's open WebSocket connections and SSE streams.
#[derive(Default)]
struct Hub {
    ws: std::collections::HashMap<u64, WsConn>,
    sse: Vec<(TcpStream, Vec<String>)>,
}

struct WsConn {
    writer: realtime::Writer,
    topics: std::collections::HashSet<String>,
    /// the Korr `ws` value handed to the handlers
    value: Value,
    handlers: Value,
    label: String,
}

impl Hub {
    fn publish(&mut self, topic: &str, message: &str, event: Option<&str>) {
        for c in self.ws.values() {
            if c.topics.contains(topic) {
                let _ = realtime::send_frame(&c.writer, realtime::OP_TEXT, message.as_bytes());
            }
        }
        let text = realtime::sse_event(message, event);
        self.sse.retain_mut(|(stream, topics)| {
            !topics.iter().any(|t| t == topic) || stream.write_all(text.as_bytes()).and_then(|_| stream.flush()).is_ok()
        });
    }

    fn heartbeat(&mut self) {
        for c in self.ws.values() {
            let _ = realtime::send_frame(&c.writer, realtime::OP_PING, b"");
        }
        self.sse.retain_mut(|(stream, _)| stream.write_all(b": ping\n\n").and_then(|_| stream.flush()).is_ok());
    }
}

/// The worker's main loop: requests from the reader threads, WebSocket
/// messages, published messages and heartbeats, one at a time, on this thread.
fn event_loop(it: &mut Interp, state: &Rc<RefCell<AppState>>, key: u16) -> R<Value> {
    let (tx, rx) = std::sync::mpsc::channel::<Event>();
    realtime::join_bus(tx.clone());
    let me = workers::worker_id();
    let dispatch =
        realtime::dispatcher_for(key).ok_or_else(|| rt("IOError", "the server's dispatcher is not running"))?;
    if dispatch.send(realtime::Dispatch::Join(me, tx.clone())).is_err() {
        return Err(rt("IOError", "the server's dispatcher stopped"));
    }
    let hub = Rc::new(RefCell::new(Hub::default()));
    let mut next_beat = Instant::now() + HEARTBEAT;
    loop {
        let wait = next_beat.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(Event::Request { stream, raw, started }) => {
                on_request(it, state, &hub, &tx, stream, raw, started);
                // ready for the next request
                let _ = dispatch.send(realtime::Dispatch::Idle(me));
            }
            Ok(Event::WsText { conn, text }) => {
                let found = hub.borrow().ws.get(&conn).map(|c| (c.handlers.clone(), c.value.clone(), c.label.clone()));
                if let Some((handlers, ws, label)) = found {
                    if let Some(f) = handler_fn(&handlers, "message") {
                        if let Err(e) = it.call2(&f, ws, Value::string(text)) {
                            handler_error(it, e, &format!("WebSocket message on {}", label));
                        }
                    }
                }
            }
            Ok(Event::WsClosed { conn }) => {
                let gone = hub.borrow_mut().ws.remove(&conn);
                if let Some(c) = gone {
                    if let Some(f) = handler_fn(&c.handlers, "close") {
                        if let Err(e) = it.call1(&f, c.value.clone()) {
                            handler_error(it, e, &format!("WebSocket close on {}", c.label));
                        }
                    }
                }
            }
            Ok(Event::Publish { topic, message, event }) => {
                hub.borrow_mut().publish(&topic, &message, event.as_deref())
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if Instant::now() >= next_beat {
            hub.borrow_mut().heartbeat();
            next_beat = Instant::now() + HEARTBEAT;
        }
    }
    Ok(Value::Null)
}

fn handler_fn(handlers: &Value, name: &str) -> Option<Value> {
    match handlers {
        Value::Map(m) => m.borrow().get(name).filter(|v| v.is_callable()).cloned(),
        _ => None,
    }
}

fn log_line(state: &Rc<RefCell<AppState>>, method: &str, target: &str, status: u16, started: Instant) {
    if state.borrow().log {
        println!("{} {} {} {:.1}ms", method, target, status, started.elapsed().as_secs_f64() * 1000.0);
    }
}

fn on_request(
    it: &mut Interp,
    state: &Rc<RefCell<AppState>>,
    hub: &Rc<RefCell<Hub>>,
    tx: &std::sync::mpsc::Sender<Event>,
    mut stream: TcpStream,
    raw: Result<Option<RawReq>, (u16, &'static str)>,
    started: Instant,
) {
    let raw = match raw {
        Ok(Some(raw)) => raw,
        Ok(None) => return,
        Err((status, msg)) => {
            let _ = write_response(&mut stream, plain(status, msg), false);
            log_line(state, "-", "-", status, started);
            return;
        }
    };
    let (method, target) = (raw.method.clone(), raw.target.clone());
    if realtime::is_upgrade(&raw) {
        let path = url_decode(raw.target.split_once('?').map_or(raw.target.as_str(), |(p, _)| p), false);
        let found =
            state.borrow().ws_routes.iter().enumerate().find_map(|(i, r)| match_route(&r.segs, &path).map(|p| (i, p)));
        if let Some((index, params)) = found {
            let status = ws_open(it, state, hub, tx, stream, raw, index, params, path);
            log_line(state, &method, &target, status, started);
            return;
        }
    }
    let resp = handle(it, state, raw);
    let status = resp.status;
    if let Some(topics) = resp.sse.clone() {
        if status == 200 && method == "GET" && sse_head(&mut stream, &resp).is_ok() {
            hub.borrow_mut().sse.push((stream, topics));
        }
        log_line(state, &method, &target, status, started);
        return;
    }
    let _ = write_response(&mut stream, resp, method == "HEAD");
    log_line(state, &method, &target, status, started);
}

/// Starts an SSE stream: the headers, then a first comment so that proxies
/// pass the stream on at once. The body has no length and ends when the
/// connection closes.
fn sse_head(stream: &mut TcpStream, resp: &Resp) -> std::io::Result<()> {
    let mut out = String::from("HTTP/1.1 200 OK\r\nx-content-type-options: nosniff\r\n");
    for (k, v) in &resp.headers {
        if valid_header(k, v) && !k.eq_ignore_ascii_case("content-length") && !k.eq_ignore_ascii_case("connection") {
            out.push_str(&format!("{}: {}\r\n", k, v));
        }
    }
    out.push_str("connection: close\r\n\r\n: connected\n\n");
    let _ = stream.set_read_timeout(None);
    stream.write_all(out.as_bytes())?;
    stream.flush()
}

/// Upgrades a request to a WebSocket connection on route `index`. Returns the
/// HTTP status that was answered (101 when the connection is open).
#[allow(clippy::too_many_arguments)]
fn ws_open(
    it: &mut Interp,
    state: &Rc<RefCell<AppState>>,
    hub: &Rc<RefCell<Hub>>,
    tx: &std::sync::mpsc::Sender<Event>,
    mut stream: TcpStream,
    raw: RawReq,
    index: usize,
    params: Map,
    path: String,
) -> u16 {
    let refuse = |stream: &mut TcpStream, resp: Resp| {
        let status = resp.status;
        let _ = write_response(stream, resp, false);
        status
    };
    let (handlers, origins, max_message) = {
        let st = state.borrow();
        let r = &st.ws_routes[index];
        (r.handlers.clone(), r.origins.clone(), r.max_message)
    };
    if !realtime::origin_allowed(&raw, &origins) {
        return refuse(&mut stream, error_page(403, "Forbidden: this page may not open the WebSocket"));
    }
    let accept = match realtime::check_handshake(&raw) {
        Ok(a) => a,
        Err(why) => return refuse(&mut stream, plain(400, why)),
    };
    let mut raw = raw;
    raw.peer = client_ip(&raw, state.borrow().trust_proxy);
    let (req, _, _) = match build_request(&raw) {
        Ok(r) => r,
        Err(resp) => return refuse(&mut stream, resp),
    };
    if let Value::Map(m) = &req {
        m.borrow_mut().set("params", Value::map(params));
    }
    // The session is readable (for example to check the user), not writable:
    // there is no response to carry a changed cookie.
    let sessions = state.borrow().sessions.clone();
    if let Some(cfg) = sessions {
        let cookie = match &req {
            Value::Map(m) => match m.borrow().get("cookies") {
                Some(Value::Map(c)) => c.borrow().get(&cfg.cookie).map(|v| v.to_display()),
                _ => None,
            },
            _ => None,
        };
        if let Ok(loaded) = session::load(&cfg, cookie.as_deref()) {
            if let Value::Map(m) = &req {
                m.borrow_mut().set("session", loaded.data.clone());
            }
        }
    }
    // `before` hooks run too, so the same login checks protect WebSockets
    let label = format!("GET {}", path);
    let befores = state.borrow().before.clone();
    for b in befores {
        match it.call1(&b, req.clone()) {
            Ok(Value::Null) => {}
            Ok(v) => return refuse(&mut stream, to_resp(v, &label)),
            Err(e) => return refuse(&mut stream, handler_error(it, e, &label)),
        }
    }
    let Ok(write_half) = stream.try_clone() else { return 500 };
    let _ = write_half.set_write_timeout(Some(Duration::from_secs(10)));
    if (&write_half).write_all(realtime::handshake_response(&accept).as_bytes()).is_err() {
        return 499;
    }
    let id = realtime::next_conn_id();
    let writer: realtime::Writer = Arc::new(std::sync::Mutex::new(write_half));
    let ws = ws_value(hub, id, &path, req);
    hub.borrow_mut().ws.insert(
        id,
        WsConn {
            writer: writer.clone(),
            topics: std::collections::HashSet::new(),
            value: ws.clone(),
            handlers: handlers.clone(),
            label: label.clone(),
        },
    );
    realtime::spawn_ws_reader(id, stream, writer.clone(), tx.clone(), max_message);
    if let Some(f) = handler_fn(&handlers, "open") {
        if let Err(e) = it.call1(&f, ws) {
            handler_error(it, e, &format!("WebSocket open on {}", label));
            let _ = realtime::send_frame(&writer, realtime::OP_CLOSE, &realtime::close_payload(1011, "server error"));
        }
    }
    101
}

/// The `ws` value handed to WebSocket handlers. Its functions hold a weak
/// reference to the hub, so a connection kept in a variable after it closed
/// does not keep the hub alive (and sending on it does nothing).
fn ws_value(hub: &Rc<RefCell<Hub>>, id: u64, path: &str, req: Value) -> Value {
    let mut m = Map::new();
    m.set("id", Value::Int(id as i64));
    m.set("path", Value::str(path));
    m.set("request", req);
    m.set("data", Value::map(Map::new()));
    let weak = Rc::downgrade(hub);
    let h = weak.clone();
    m.set(
        "send",
        Value::native("ws.send", move |_, args| {
            arity("ws.send", &args, 1, 1)?;
            let text = match &args[0] {
                v @ (Value::Map(_) | Value::Array(_) | Value::Instance(_)) => encode_value(v)?,
                v => v.to_display(),
            };
            let writer = h.upgrade().and_then(|hub| hub.borrow().ws.get(&id).map(|c| c.writer.clone()));
            let sent = writer.is_some_and(|w| realtime::send_frame(&w, realtime::OP_TEXT, text.as_bytes()).is_ok());
            Ok(Value::Bool(sent))
        }),
    );
    let h = weak.clone();
    m.set(
        "close",
        Value::native("ws.close", move |_, args| {
            arity("ws.close", &args, 0, 2)?;
            let code = opt_int("ws.close", &args, 0, 1000)?;
            if !(1000..=4999).contains(&code) {
                return Err(rt("ValueError", format!("Invalid WebSocket close code {}", code)));
            }
            let reason = opt_str("ws.close", &args, 1)?.map(|s| s.to_string()).unwrap_or_default();
            let writer = h.upgrade().and_then(|hub| hub.borrow().ws.get(&id).map(|c| c.writer.clone()));
            if let Some(w) = writer {
                let _ = realtime::send_frame(&w, realtime::OP_CLOSE, &realtime::close_payload(code as u16, &reason));
            }
            Ok(Value::Null)
        }),
    );
    for (name, join) in [("subscribe", true), ("unsubscribe", false)] {
        let h = weak.clone();
        let full = format!("ws.{}", name);
        m.set(
            name,
            Value::native(&full.clone(), move |_, args| {
                arity(&full, &args, 1, 1)?;
                let topic = str_arg(&full, &args, 0)?.to_string();
                if let Some(hub) = h.upgrade() {
                    if let Some(c) = hub.borrow_mut().ws.get_mut(&id) {
                        if join {
                            c.topics.insert(topic);
                        } else {
                            c.topics.remove(&topic);
                        }
                    }
                }
                Ok(Value::Null)
            }),
        );
    }
    Value::map(m)
}

fn find_subslice(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

fn read_request(stream: &mut TcpStream, max_body: usize) -> Result<Option<RawReq>, (u16, &'static str)> {
    let peer = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        if let Some(p) = find_subslice(&buf, b"\r\n\r\n") {
            break p;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err((431, "Request Header Fields Too Large"));
        }
        match stream.read(&mut tmp) {
            Ok(0) => return if buf.is_empty() { Ok(None) } else { Err((400, "Bad Request")) },
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => return if buf.is_empty() { Ok(None) } else { Err((408, "Request Timeout")) },
        }
    };
    // the end of the headers may arrive in the same read as the excess
    if header_end > MAX_HEADER_BYTES {
        return Err((431, "Request Header Fields Too Large"));
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split(' ');
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    let version = parts.next().unwrap_or("");
    if method.is_empty()
        || !method.bytes().all(|b| b.is_ascii_uppercase())
        || !target.starts_with('/')
        || !version.starts_with("HTTP/1.")
    {
        return Err((400, "Bad Request"));
    }
    let mut headers = Vec::new();
    for line in lines {
        if headers.len() >= MAX_HEADERS {
            return Err((431, "Request Header Fields Too Large"));
        }
        let Some((k, v)) = line.split_once(':') else { return Err((400, "Bad Request")) };
        headers.push((k.trim().to_lowercase(), v.trim().to_string()));
    }
    if headers.iter().any(|(k, v)| k == "transfer-encoding" && !v.eq_ignore_ascii_case("identity")) {
        return Err((411, "Length Required"));
    }
    let len = match headers.iter().find(|(k, _)| k == "content-length") {
        Some((_, v)) => v.parse::<usize>().map_err(|_| (400, "Bad Request"))?,
        None => 0,
    };
    if len > max_body {
        return Err((413, "Payload Too Large"));
    }
    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < len {
        match stream.read(&mut tmp) {
            Ok(0) => return Err((400, "Bad Request")),
            Ok(n) => body.extend_from_slice(&tmp[..n]),
            Err(_) => return Err((408, "Request Timeout")),
        }
    }
    body.truncate(len);
    Ok(Some(RawReq { method, target, headers, body, peer }))
}

fn parse_query(q: &str) -> Map {
    let mut m = Map::new();
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        m.set(&url_decode(k, true), Value::string(url_decode(v, true)));
    }
    m
}

/// The request map handed to handlers, the decoded path and the content type;
/// an error response for a body that cannot be parsed.
fn build_request(raw: &RawReq) -> Result<(Value, String, String), Resp> {
    let (raw_path, query) = raw.target.split_once('?').unwrap_or((&raw.target, ""));
    let path = url_decode(raw_path, false);
    let mut req = Map::new();
    req.set("method", Value::str(&raw.method));
    req.set("path", Value::str(&path));
    req.set("query", Value::map(parse_query(query)));
    let mut headers = Map::new();
    let mut content_type = String::new();
    let mut content_type_raw = String::new();
    let mut cookies = Map::new();
    for (k, v) in &raw.headers {
        if k == "content-type" {
            content_type = v.to_lowercase();
            content_type_raw = v.clone();
        }
        if k == "cookie" {
            for c in v.split(';') {
                if let Some((ck, cv)) = c.trim().split_once('=') {
                    cookies.set(ck.trim(), Value::string(url_decode(cv.trim(), false)));
                }
            }
        }
        headers.set(k, Value::str(v));
    }
    req.set("headers", Value::map(headers));
    req.set("cookies", Value::map(cookies));
    let body = String::from_utf8_lossy(&raw.body).to_string();
    let (form, files) = if content_type.starts_with("application/x-www-form-urlencoded") {
        (parse_query(&body), Map::new())
    } else if let Some(b) = multipart::boundary(&content_type_raw) {
        multipart::parse(&raw.body, &b).map_err(|_| plain(400, "Malformed multipart/form-data body"))?
    } else {
        (Map::new(), Map::new())
    };
    req.set("form", Value::map(form));
    req.set("files", Value::map(files));
    let json = if content_type.starts_with("application/json") {
        json_decode(&body).unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    req.set("json", json);
    req.set("body", Value::string(body));
    req.set("params", Value::map(Map::new()));
    req.set("ip", Value::str(&raw.peer));
    Ok((Value::map(req), path, content_type))
}

fn plain(status: u16, msg: &str) -> Resp {
    Resp {
        status,
        headers: vec![("content-type".into(), "text/plain; charset=utf-8".into())],
        body: msg.as_bytes().to_vec(),
        sse: None,
    }
}

fn error_page(status: u16, title: &str) -> Resp {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{status} {title}</title></head>\
         <body style=\"font-family:system-ui;padding:3rem;color:#333\"><h1>{status}</h1><p>{title}</p></body></html>"
    );
    Resp {
        status,
        headers: vec![("content-type".into(), "text/html; charset=utf-8".into())],
        body: body.into_bytes(),
        sse: None,
    }
}

/// The client's address: the connection's peer, or behind a trusted reverse
/// proxy the last address in `X-Forwarded-For` (the one the proxy added;
/// earlier entries come from the client and can be forged).
fn client_ip(raw: &RawReq, trust_proxy: bool) -> String {
    if trust_proxy {
        let forwarded = raw.headers.iter().rev().find(|(k, _)| k == "x-forwarded-for");
        if let Some((_, v)) = forwarded {
            if let Some(last) = v.rsplit(',').map(str::trim).find(|s| !s.is_empty()) {
                if last.parse::<std::net::IpAddr>().is_ok() {
                    return last.to_string();
                }
            }
        }
    }
    raw.peer.clone()
}

fn handle(it: &mut Interp, state: &Rc<RefCell<AppState>>, mut raw: RawReq) -> Resp {
    let (cors, trust) = {
        let st = state.borrow();
        (st.cors.clone(), st.trust_proxy)
    };
    raw.peer = client_ip(&raw, trust);
    let origin = realtime::header(&raw, "origin").map(str::to_string);
    let (Some(cors), Some(origin)) = (cors, origin) else { return handle_inner(it, state, raw) };
    let allowed = cors.origins.iter().any(|o| o == "*" || o.eq_ignore_ascii_case(&origin));
    // a preflight: the browser asks before sending the real request
    if raw.method == "OPTIONS" && realtime::header(&raw, "access-control-request-method").is_some() {
        let mut resp = Resp { status: 204, headers: Vec::new(), body: Vec::new(), sse: None };
        if allowed {
            cors_headers(&cors, &origin, &mut resp);
            resp.headers.push(("access-control-allow-methods".into(), cors.methods.clone()));
            resp.headers.push(("access-control-allow-headers".into(), cors.headers.clone()));
            resp.headers.push(("access-control-max-age".into(), cors.max_age.to_string()));
        }
        return resp;
    }
    let mut resp = handle_inner(it, state, raw);
    if allowed {
        cors_headers(&cors, &origin, &mut resp);
    }
    resp
}

fn cors_headers(cors: &Cors, origin: &str, resp: &mut Resp) {
    let any = cors.origins.iter().any(|o| o == "*") && !cors.credentials;
    resp.headers.push(("access-control-allow-origin".into(), if any { "*".into() } else { origin.to_string() }));
    resp.headers.push(("vary".into(), "Origin".into()));
    if cors.credentials {
        resp.headers.push(("access-control-allow-credentials".into(), "true".into()));
    }
    if !cors.expose.is_empty() {
        resp.headers.push(("access-control-expose-headers".into(), cors.expose.clone()));
    }
}

fn handle_inner(it: &mut Interp, state: &Rc<RefCell<AppState>>, raw: RawReq) -> Resp {
    let (req, path, content_type) = match build_request(&raw) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let sessions = state.borrow().sessions.clone();
    let Some(cfg) = sessions else { return route(it, state, &raw, req, path) };

    // Sessions: load the cookie, check the CSRF token, run the request, save.
    let cookie = match &req {
        Value::Map(m) => match m.borrow().get("cookies") {
            Some(Value::Map(c)) => c.borrow().get(&cfg.cookie).map(|v| v.to_display()),
            _ => None,
        },
        _ => None,
    };
    let loaded = match session::load(&cfg, cookie.as_deref()) {
        Ok(l) => l,
        Err(e) => return handler_error(it, e, &format!("{} {}", raw.method, path)),
    };
    if let Value::Map(m) = &req {
        let mut m = m.borrow_mut();
        m.set("session", loaded.data.clone());
        if cfg.csrf {
            m.set("csrf_token", Value::string(loaded.csrf.clone()));
            m.set(
                "csrf_field",
                Value::Html(std::rc::Rc::from(format!(
                    "<input type=\"hidden\" name=\"_csrf\" value=\"{}\">",
                    loaded.csrf
                ))),
            );
        }
    }
    if cfg.csrf && session::needs_csrf(&raw.method, &content_type) {
        let sent = match &req {
            Value::Map(m) => {
                let m = m.borrow();
                let from_form = match m.get("form") {
                    Some(Value::Map(f)) => f.borrow().get("_csrf").map(|v| v.to_display()),
                    _ => None,
                };
                from_form.or_else(|| match m.get("headers") {
                    Some(Value::Map(h)) => h.borrow().get("x-csrf-token").map(|v| v.to_display()),
                    _ => None,
                })
            }
            _ => None,
        };
        if !session::token_matches(&loaded.csrf, sent.as_deref()) {
            return error_page(403, "Forbidden: invalid or missing CSRF token");
        }
    }
    let mut resp = route(it, state, &raw, req, path.clone());
    match session::save(&cfg, &loaded) {
        Ok(Some(set_cookie)) => resp.headers.push(("set-cookie".into(), set_cookie)),
        Ok(None) => {}
        Err(e) => return handler_error(it, e, &format!("{} {}", raw.method, path)),
    }
    resp
}

/// Runs `before` hooks, the matching route, static files or the 404 handler.
fn route(it: &mut Interp, state: &Rc<RefCell<AppState>>, raw: &RawReq, req: Value, path: String) -> Resp {
    let method = raw.method.as_str();
    let ctx = format!("{} {}", method, path);

    let befores = state.borrow().before.clone();
    for b in befores {
        match it.call1(&b, req.clone()) {
            Ok(Value::Null) => {}
            Ok(v) => return to_resp(v, &ctx),
            Err(e) => return handler_error(it, e, &ctx),
        }
    }

    let found = {
        let st = state.borrow();
        let mut found = None;
        let mut path_matched = false;
        for r in &st.routes {
            if let Some(params) = match_route(&r.segs, &path) {
                if r.method == method || r.method == "ANY" || (method == "HEAD" && r.method == "GET") {
                    found = Some((r.handler.clone(), params));
                    break;
                }
                path_matched = true;
            }
        }
        if found.is_none() && path_matched {
            return error_page(405, "Method Not Allowed");
        }
        found
    };
    if let Some((handler, params)) = found {
        if let Value::Map(m) = &req {
            m.borrow_mut().set("params", Value::map(params));
        }
        return match it.call1(&handler, req.clone()) {
            Ok(v) => to_resp(v, &ctx),
            Err(e) => handler_error(it, e, &ctx),
        };
    }

    if method == "GET" || method == "HEAD" {
        let statics = state.borrow().statics.clone();
        for (prefix, root) in statics {
            let rest = if prefix == "/" {
                Some(path.as_str())
            } else if path == prefix || path.starts_with(&format!("{}/", prefix)) {
                Some(&path[prefix.len()..])
            } else {
                None
            };
            if let Some(rest) = rest {
                if let Some(resp) = serve_static(&root, rest) {
                    return resp;
                }
            }
        }
    }

    let nf = state.borrow().not_found.clone();
    if let Some(nf) = nf {
        return match it.call1(&nf, req) {
            Ok(v) => {
                let mut r = to_resp(v, &ctx);
                if r.status == 200 {
                    r.status = 404;
                }
                r
            }
            Err(e) => handler_error(it, e, &ctx),
        };
    }
    error_page(404, "Not Found")
}

fn handler_error(it: &Interp, e: Flow, ctx: &str) -> Resp {
    {
        let Flow::Throw(v) = e;
        let file = it.files.last().map(|s| s.to_string()).unwrap_or_default();
        let ke = korr_error_from_value(&v, &file);
        let src = ke.file.as_ref().and_then(|f| it.sources.get(f)).map(|s| s.to_string());
        eprintln!("[korr] 500 while handling {}", ctx);
        eprint!("{}", ke.render(src.as_deref()));
        if std::env::var("KORR_DEBUG").is_ok_and(|v| v == "1") {
            return plain(500, &format!("{}: {} (line {})", ke.kind, ke.message, ke.line));
        }
    }
    error_page(500, "Internal Server Error")
}

fn to_resp(v: Value, ctx: &str) -> Resp {
    let json_resp = |v: &Value| match encode_value(v) {
        Ok(s) => Resp {
            status: 200,
            headers: vec![("content-type".into(), "application/json; charset=utf-8".into())],
            body: s.into_bytes(),
            sse: None,
        },
        Err(_) => {
            eprintln!("[korr] 500 while handling {}: response is not JSON-serialisable", ctx);
            error_page(500, "Internal Server Error")
        }
    };
    match &v {
        Value::Str(s) | Value::Html(s) => Resp {
            status: 200,
            headers: vec![("content-type".into(), "text/html; charset=utf-8".into())],
            body: s.as_bytes().to_vec(),
            sse: None,
        },
        Value::Null => Resp { status: 204, headers: Vec::new(), body: Vec::new(), sse: None },
        Value::Map(m) if m.borrow().contains(RESPONSE_MARK) => {
            let m = m.borrow();
            let status = match m.get("status") {
                Some(Value::Int(n)) if (100..=599).contains(n) => *n as u16,
                _ => 200,
            };
            let mut headers = Vec::new();
            if let Some(Value::Map(h)) = m.get("headers") {
                for (k, val) in h.borrow().iter() {
                    match val {
                        Value::Array(a) => {
                            for x in a.borrow().iter() {
                                headers.push((k.to_string(), x.to_display()));
                            }
                        }
                        other => headers.push((k.to_string(), other.to_display())),
                    }
                }
            }
            let body = match m.get("body") {
                Some(Value::Null) | None => Vec::new(),
                Some(b @ (Value::Map(_) | Value::Array(_))) => encode_value(b).unwrap_or_default().into_bytes(),
                Some(b) => b.to_display().into_bytes(),
            };
            let sse = match m.get(SSE_MARK) {
                Some(Value::Array(t)) => Some(t.borrow().iter().map(|v| v.to_display()).collect()),
                _ => None,
            };
            Resp { status, headers, body, sse }
        }
        Value::Map(_) | Value::Array(_) | Value::Instance(_) => json_resp(&v),
        other => Resp {
            status: 200,
            headers: vec![("content-type".into(), "text/plain; charset=utf-8".into())],
            body: other.to_display().into_bytes(),
            sse: None,
        },
    }
}

fn content_type(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("json") | Some("map") => "application/json",
        Some("txt") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("pdf") => "application/pdf",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Serves a file from `root`, refusing anything that would escape it.
fn serve_static(root: &std::path::Path, rest: &str) -> Option<Resp> {
    let rel = rest.trim_start_matches('/');
    if rel.contains('\0')
        || rel.contains('\\')
        || rel.split('/').any(|s| s == ".." || s.starts_with('.') && s.len() > 1 && s != ".well-known")
    {
        return None;
    }
    let mut full = root.join(rel);
    if full.is_dir() {
        full = full.join("index.html");
    }
    let canon = full.canonicalize().ok()?;
    if !canon.starts_with(root) || !canon.is_file() {
        return None;
    }
    let body = std::fs::read(&canon).ok()?;
    Some(Resp {
        status: 200,
        headers: vec![
            ("content-type".into(), content_type(&canon).into()),
            ("cache-control".into(), "public, max-age=300".into()),
        ],
        body,
        sse: None,
    })
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    }
}

fn valid_header(k: &str, v: &str) -> bool {
    !k.is_empty()
        && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_!#$%&'*+.^`|~".contains(&b))
        && !v.contains(['\r', '\n', '\0'])
}

fn write_response(stream: &mut TcpStream, mut resp: Resp, head_only: bool) -> std::io::Result<()> {
    if resp.headers.iter().any(|(k, v)| !valid_header(k, v)) {
        eprintln!("[korr] refused to send a response header containing invalid characters (header injection?)");
        resp = error_page(500, "Internal Server Error");
    }
    let mut out = format!("HTTP/1.1 {} {}\r\n", resp.status, reason(resp.status));
    let has = |name: &str| resp.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name));
    let defaults = [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "SAMEORIGIN"),
        ("referrer-policy", "strict-origin-when-cross-origin"),
    ];
    for (k, v) in defaults {
        if !has(k) {
            out.push_str(&format!("{}: {}\r\n", k, v));
        }
    }
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    out.push_str(&format!("date: {}\r\n", http_date(now)));
    for (k, v) in &resp.headers {
        if k.eq_ignore_ascii_case("content-length") || k.eq_ignore_ascii_case("connection") {
            continue;
        }
        out.push_str(&format!("{}: {}\r\n", k, v));
    }
    out.push_str(&format!("content-length: {}\r\nconnection: close\r\n\r\n", resp.body.len()));
    stream.write_all(out.as_bytes())?;
    if !head_only {
        stream.write_all(&resp.body)?;
    }
    stream.flush()
}

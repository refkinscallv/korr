//! WebSockets, Server-Sent Events and publish/subscribe for the web server.
//!
//! Each server worker runs an event loop (`serve` in `mod.rs`) that receives
//! `Event`s over a channel and runs Korr handlers on its own thread. Other
//! threads only move bytes:
//!
//! * reader threads accept connections and read HTTP requests;
//! * every WebSocket connection has a thread that reads its frames;
//! * `http.publish` sends a message (plain text) to every worker's channel.
//!
//! Korr values (`Rc`, `RefCell`) never leave the worker thread; only `String`s,
//! byte buffers and sockets cross threads, so there are no data races.
//!
//! The WebSocket code follows RFC 6455 and is strict by default: client frames
//! must be masked, text must be valid UTF-8, binary messages and extensions are
//! refused, messages have a size limit, and the server pings every connection
//! so that dead peers are noticed.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::RawReq;
use crate::stdlib::crypto::sha1;
use crate::stdlib::sys::base64_encode;

/// Something for a worker's event loop to do.
pub(super) enum Event {
    /// A connection with its request read (or the error to answer with).
    Request { stream: TcpStream, raw: Result<Option<RawReq>, (u16, &'static str)>, started: Instant },
    /// A complete text message from a WebSocket client.
    WsText { conn: u64, text: String },
    /// A WebSocket connection ended (closed by either side, or failed).
    WsClosed { conn: u64 },
    /// `http.publish(topic, message, event)` from any worker.
    Publish { topic: Arc<str>, message: Arc<str>, event: Option<Arc<str>> },
}

/// Work for the dispatcher: the reader threads' requests, and the workers'
/// "ready for the next request".
pub(super) enum Dispatch {
    Request(TcpStream, Result<Option<RawReq>, (u16, &'static str)>, Instant),
    /// A worker starts (id, its event channel); it is ready for a request.
    Join(usize, Sender<Event>),
    /// The worker finished its request.
    Idle(usize),
}

/// Requests waiting for a worker at most; more are answered with 503.
const MAX_QUEUED: usize = 1024;

/// The dispatcher of each server, by port, for the workers' `app.listen`.
static DISPATCHERS: Mutex<Vec<(u16, Sender<Dispatch>)>> = Mutex::new(Vec::new());

pub(super) fn dispatcher_for(port: u16) -> Option<Sender<Dispatch>> {
    DISPATCHERS.lock().ok()?.iter().find(|(p, _)| *p == port).map(|(_, d)| d.clone())
}

/// Starts the thread that hands each request to an idle worker, so requests
/// never wait behind a slow one while another worker is free. A worker gets
/// one request at a time; the rest wait here, in arrival order.
pub(super) fn start_dispatcher(port: u16, mut limits: Option<Limiter>) -> std::io::Result<Sender<Dispatch>> {
    let (tx, rx) = std::sync::mpsc::channel::<Dispatch>();
    if let Ok(mut all) = DISPATCHERS.lock() {
        all.retain(|(p, _)| *p != port);
        all.push((port, tx.clone()));
    }
    std::thread::Builder::new().name("korr-dispatch".into()).stack_size(256 * 1024).spawn(move || {
        let mut workers: std::collections::HashMap<usize, Sender<Event>> = std::collections::HashMap::new();
        let mut idle: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
        let mut queue: std::collections::VecDeque<Event> = std::collections::VecDeque::new();
        for msg in rx {
            match msg {
                Dispatch::Join(id, worker) => {
                    workers.insert(id, worker);
                    idle.push_back(id);
                }
                Dispatch::Idle(id) => idle.push_back(id),
                Dispatch::Request(mut stream, raw, started) => {
                    if let (Some(limits), Ok(Some(req))) = (limits.as_mut(), &raw) {
                        if let Some(wait) = limits.check(req, Instant::now()) {
                            let resp = super::Resp {
                                status: 429,
                                headers: vec![
                                    ("retry-after".into(), wait.to_string()),
                                    ("content-type".into(), "text/plain; charset=utf-8".into()),
                                ],
                                body: b"Too Many Requests".to_vec(),
                                sse: None,
                            };
                            let _ = super::write_response(&mut stream, resp, false);
                            continue;
                        }
                    }
                    if queue.len() >= MAX_QUEUED {
                        let _ = super::write_response(&mut stream, super::plain(503, "Service Unavailable"), false);
                        continue;
                    }
                    queue.push_back(Event::Request { stream, raw, started });
                }
            }
            while !queue.is_empty() {
                let Some(id) = idle.pop_front() else { break };
                let Some(worker) = workers.get(&id) else { continue };
                let Some(ev) = queue.pop_front() else { break };
                if let Err(std::sync::mpsc::SendError(ev)) = worker.send(ev) {
                    // that worker stopped; give the request to another one
                    workers.remove(&id);
                    queue.push_front(ev);
                }
            }
        }
    })?;
    Ok(tx)
}

/// `app.rate_limit`: one token bucket per client address. A bucket holds up to
/// `requests` tokens and refills at `requests / per` tokens a second; a request
/// takes one token or is refused. Full buckets are forgotten when the table
/// grows, so memory stays bounded.
pub(super) struct Limiter {
    cfg: super::RateLimit,
    trust_proxy: bool,
    buckets: std::collections::HashMap<String, (f64, Instant)>,
}

const MAX_BUCKETS: usize = 100_000;

impl Limiter {
    pub(super) fn new(cfg: super::RateLimit, trust_proxy: bool) -> Limiter {
        Limiter { cfg, trust_proxy, buckets: std::collections::HashMap::new() }
    }

    /// `None` when the request may go on; otherwise the seconds to wait.
    pub(super) fn check(&mut self, req: &RawReq, now: Instant) -> Option<u64> {
        let path = req.target.split('?').next().unwrap_or("");
        let limited = self.cfg.paths.is_empty()
            || self.cfg.paths.iter().any(|p| {
                let p = p.trim_end_matches('/');
                p.is_empty() || path == p || path.starts_with(&format!("{}/", p))
            });
        if !limited {
            return None;
        }
        let rate = self.cfg.requests / self.cfg.per;
        if self.buckets.len() >= MAX_BUCKETS {
            let full = self.cfg.requests;
            self.buckets.retain(|_, (tokens, last)| *tokens + now.duration_since(*last).as_secs_f64() * rate < full);
        }
        let ip = super::client_ip(req, self.trust_proxy);
        let (tokens, last) = self.buckets.entry(ip).or_insert((self.cfg.requests, now));
        *tokens = (*tokens + now.duration_since(*last).as_secs_f64() * rate).min(self.cfg.requests);
        *last = now;
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            None
        } else {
            Some(((1.0 - *tokens) / rate).ceil().max(1.0) as u64)
        }
    }
}

/// Every running worker's channel, for `http.publish`.
static BUS: Mutex<Vec<Sender<Event>>> = Mutex::new(Vec::new());

pub(super) fn join_bus(tx: Sender<Event>) {
    if let Ok(mut bus) = BUS.lock() {
        bus.push(tx);
    }
}

/// Sends a message to the subscribers of `topic` in every worker. Returns the
/// number of workers reached (0 when no server is running).
pub(super) fn publish(topic: &str, message: &str, event: Option<&str>) -> usize {
    let Ok(mut bus) = BUS.lock() else { return 0 };
    let (topic, message): (Arc<str>, Arc<str>) = (Arc::from(topic), Arc::from(message));
    let event: Option<Arc<str>> = event.map(Arc::from);
    // a worker whose loop ended has dropped its receiver: forget it
    bus.retain(|tx| {
        tx.send(Event::Publish { topic: topic.clone(), message: message.clone(), event: event.clone() }).is_ok()
    });
    bus.len()
}

/// A new connection id, unique across workers.
pub(super) fn next_conn_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

// ---------- WebSocket handshake ----------

pub(super) fn header<'a>(raw: &'a RawReq, name: &str) -> Option<&'a str> {
    raw.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Whether the request asks to switch to the WebSocket protocol.
pub(super) fn is_upgrade(raw: &RawReq) -> bool {
    raw.method == "GET"
        && header(raw, "upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
        && header(raw, "connection").is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("upgrade")))
}

/// `Sec-WebSocket-Accept` for a client's `Sec-WebSocket-Key` (RFC 6455, 4.2.2).
pub(super) fn accept_key(key: &str) -> String {
    base64_encode(&sha1(format!("{}258EAFA5-E914-47DA-95CA-C5AB0DC85B11", key.trim()).as_bytes()))
}

/// Checks the handshake headers; returns the accept key, or the reason to refuse.
pub(super) fn check_handshake(raw: &RawReq) -> Result<String, &'static str> {
    if header(raw, "sec-websocket-version") != Some("13") {
        return Err("unsupported WebSocket version (only 13)");
    }
    let key = header(raw, "sec-websocket-key").ok_or("missing Sec-WebSocket-Key")?;
    match crate::stdlib::sys::base64_decode(key.trim()) {
        Some(bytes) if bytes.len() == 16 => Ok(accept_key(key)),
        _ => Err("invalid Sec-WebSocket-Key"),
    }
}

/// Whether the browser page that opens the connection may do so. Browsers send
/// cookies with WebSocket requests, so without this check any website could
/// open a connection in the name of a logged-in user (cross-site WebSocket
/// hijacking). Clients that send no `Origin` (not browsers) are allowed.
pub(super) fn origin_allowed(raw: &RawReq, allowed: &[String]) -> bool {
    let Some(origin) = header(raw, "origin") else { return true };
    if allowed.iter().any(|a| a == "*" || a.eq_ignore_ascii_case(origin)) {
        return true;
    }
    let origin_host = origin.split_once("://").map_or(origin, |(_, h)| h).trim_end_matches('/');
    header(raw, "host").is_some_and(|host| host.eq_ignore_ascii_case(origin_host))
}

pub(super) fn handshake_response(accept: &str) -> String {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {}\r\n\r\n",
        accept
    )
}

// ---------- frames ----------

pub(super) const OP_CONT: u8 = 0x0;
pub(super) const OP_TEXT: u8 = 0x1;
pub(super) const OP_BINARY: u8 = 0x2;
pub(super) const OP_CLOSE: u8 = 0x8;
pub(super) const OP_PING: u8 = 0x9;
pub(super) const OP_PONG: u8 = 0xA;

/// A complete, unfragmented server frame (servers do not mask).
pub(super) fn encode_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 10);
    out.push(0x80 | opcode);
    match payload.len() {
        n if n < 126 => out.push(n as u8),
        n if n <= u16::MAX as usize => {
            out.push(126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(payload);
    out
}

pub(super) fn close_payload(code: u16, reason: &str) -> Vec<u8> {
    let mut p = code.to_be_bytes().to_vec();
    // control frames carry at most 125 bytes
    let mut end = reason.len().min(123);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    p.extend_from_slice(&reason.as_bytes()[..end]);
    p
}

/// The writing side of a WebSocket connection, shared by the worker (messages)
/// and the connection's reader thread (pongs, close replies). The lock keeps
/// frames from two threads from interleaving.
pub(super) type Writer = Arc<Mutex<TcpStream>>;

pub(super) fn send_frame(w: &Writer, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let frame = encode_frame(opcode, payload);
    let mut s = w.lock().map_err(|_| std::io::Error::other("connection lock poisoned"))?;
    s.write_all(&frame)?;
    s.flush()
}

/// One frame as read from a client.
#[derive(Debug, PartialEq)]
pub(super) struct Frame {
    pub fin: bool,
    pub opcode: u8,
    pub payload: Vec<u8>,
}

/// Why reading stopped: the peer went away, or a close code to send.
#[derive(Debug, PartialEq)]
pub(super) enum ReadError {
    Gone,
    Close(u16, &'static str),
}

/// Reads one client frame, enforcing the rules of RFC 6455 and the size limit.
pub(super) fn read_frame(r: &mut impl Read, max: usize) -> Result<Frame, ReadError> {
    let mut head = [0u8; 2];
    r.read_exact(&mut head).map_err(|_| ReadError::Gone)?;
    let fin = head[0] & 0x80 != 0;
    if head[0] & 0x70 != 0 {
        return Err(ReadError::Close(1002, "extensions are not supported"));
    }
    let opcode = head[0] & 0x0F;
    if head[1] & 0x80 == 0 {
        return Err(ReadError::Close(1002, "client frames must be masked"));
    }
    let len = match head[1] & 0x7F {
        126 => {
            let mut b = [0u8; 2];
            r.read_exact(&mut b).map_err(|_| ReadError::Gone)?;
            u16::from_be_bytes(b) as u64
        }
        127 => {
            let mut b = [0u8; 8];
            r.read_exact(&mut b).map_err(|_| ReadError::Gone)?;
            u64::from_be_bytes(b)
        }
        n => n as u64,
    };
    if opcode >= 0x8 && (!fin || len > 125) {
        return Err(ReadError::Close(1002, "invalid control frame"));
    }
    if len > max as u64 {
        return Err(ReadError::Close(1009, "message too big"));
    }
    let mut mask = [0u8; 4];
    r.read_exact(&mut mask).map_err(|_| ReadError::Gone)?;
    let mut payload = vec![0u8; len as usize];
    r.read_exact(&mut payload).map_err(|_| ReadError::Gone)?;
    for (i, b) in payload.iter_mut().enumerate() {
        *b ^= mask[i % 4];
    }
    Ok(Frame { fin, opcode, payload })
}

/// Reads complete messages from one connection until it ends, answering pings
/// and close frames itself, and sends each text message to the worker.
pub(super) fn spawn_ws_reader(conn: u64, mut stream: TcpStream, writer: Writer, tx: Sender<Event>, max: usize) {
    let run = move || {
        // The server pings every 15 seconds and a live client answers, so a
        // minute of silence means the peer is gone.
        let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
        let mut message: Option<Vec<u8>> = None;
        let close = loop {
            let frame = match read_frame(&mut stream, max) {
                Ok(f) => f,
                Err(ReadError::Gone) => break None,
                Err(ReadError::Close(code, why)) => break Some((code, why)),
            };
            match frame.opcode {
                OP_TEXT | OP_CONT => {
                    let buf = match (frame.opcode, message.take()) {
                        (OP_TEXT, None) => frame.payload,
                        (OP_CONT, Some(mut buf)) => {
                            buf.extend_from_slice(&frame.payload);
                            buf
                        }
                        _ => break Some((1002, "unexpected continuation frame")),
                    };
                    if buf.len() > max {
                        break Some((1009, "message too big"));
                    }
                    if !frame.fin {
                        message = Some(buf);
                        continue;
                    }
                    match String::from_utf8(buf) {
                        Ok(text) => {
                            if tx.send(Event::WsText { conn, text }).is_err() {
                                break Some((1001, "server stopping"));
                            }
                        }
                        Err(_) => break Some((1007, "text is not valid UTF-8")),
                    }
                }
                OP_BINARY => break Some((1003, "binary messages are not supported")),
                OP_CLOSE => {
                    // echo the client's close code, then end
                    let code = frame.payload.get(..2).map_or(1000, |b| u16::from_be_bytes([b[0], b[1]]));
                    let _ = send_frame(&writer, OP_CLOSE, &code.to_be_bytes());
                    break None;
                }
                OP_PING => {
                    let _ = send_frame(&writer, OP_PONG, &frame.payload);
                }
                OP_PONG => {}
                _ => break Some((1002, "unknown opcode")),
            }
        };
        if let Some((code, why)) = close {
            let _ = send_frame(&writer, OP_CLOSE, &close_payload(code, why));
        }
        let _ = stream.shutdown(Shutdown::Both);
        let _ = tx.send(Event::WsClosed { conn });
    };
    // A reader only moves bytes, so a small stack is plenty.
    if std::thread::Builder::new().name(format!("korr-ws-{conn}")).stack_size(256 * 1024).spawn(run).is_err() {
        eprintln!("korr: cannot start a thread for WebSocket connection {conn}");
    }
}

// ---------- Server-Sent Events ----------

/// One `http.publish` message in the SSE wire format.
pub(super) fn sse_event(message: &str, event: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(e) = event {
        // an event name cannot span lines
        out.push_str("event: ");
        out.push_str(&e.replace(['\r', '\n'], " "));
        out.push('\n');
    }
    for line in message.split('\n') {
        out.push_str("data: ");
        out.push_str(line.trim_end_matches('\r'));
        out.push('\n');
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
        let mask = [1u8, 2, 3, 4];
        let mut out = vec![(if fin { 0x80 } else { 0 }) | opcode];
        match payload.len() {
            n if n < 126 => out.push(0x80 | n as u8),
            n => {
                out.push(0x80 | 126);
                out.extend_from_slice(&(n as u16).to_be_bytes());
            }
        }
        out.extend_from_slice(&mask);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        out
    }

    #[test]
    fn accept_key_matches_the_rfc_example() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn reads_masked_frames() {
        let bytes = client_frame(true, OP_TEXT, b"hello");
        let f = read_frame(&mut bytes.as_slice(), 1024).unwrap();
        assert_eq!(f, Frame { fin: true, opcode: OP_TEXT, payload: b"hello".to_vec() });
        let long = vec![b'x'; 300];
        let f = read_frame(&mut client_frame(true, OP_TEXT, &long).as_slice(), 1024).unwrap();
        assert_eq!(f.payload.len(), 300);
    }

    #[test]
    fn refuses_bad_frames() {
        let mut unmasked = encode_frame(OP_TEXT, b"hi");
        assert_eq!(
            read_frame(&mut unmasked.as_slice(), 1024),
            Err(ReadError::Close(1002, "client frames must be masked"))
        );
        unmasked.clear();
        let big = client_frame(true, OP_TEXT, &[b'a'; 200]);
        assert_eq!(read_frame(&mut big.as_slice(), 100), Err(ReadError::Close(1009, "message too big")));
        let ping = client_frame(false, OP_PING, b"");
        assert_eq!(read_frame(&mut ping.as_slice(), 100), Err(ReadError::Close(1002, "invalid control frame")));
        assert_eq!(read_frame(&mut [0x81u8].as_slice(), 100), Err(ReadError::Gone));
    }

    #[test]
    fn encodes_lengths() {
        assert_eq!(encode_frame(OP_TEXT, b"hi"), vec![0x81, 2, b'h', b'i']);
        assert_eq!(&encode_frame(OP_TEXT, &[0; 300])[..4], &[0x81, 126, 1, 44]);
        assert_eq!(&encode_frame(OP_TEXT, &vec![0; 70_000])[..2], &[0x81, 127]);
    }

    #[test]
    fn sse_format() {
        assert_eq!(sse_event("a\nb", Some("news")), "event: news\ndata: a\ndata: b\n\n");
        assert_eq!(sse_event("x", None), "data: x\n\n");
        assert_eq!(sse_event("x", Some("a\nb")), "event: a b\ndata: x\n\n");
    }

    #[test]
    fn origin_check() {
        let req = |origin: Option<&str>| RawReq {
            method: "GET".into(),
            target: "/ws".into(),
            headers: [("host".to_string(), "example.com".to_string())]
                .into_iter()
                .chain(origin.map(|o| ("origin".to_string(), o.to_string())))
                .collect(),
            body: Vec::new(),
            peer: String::new(),
        };
        assert!(origin_allowed(&req(None), &[]));
        assert!(origin_allowed(&req(Some("https://example.com")), &[]));
        assert!(!origin_allowed(&req(Some("https://evil.test")), &[]));
        assert!(origin_allowed(&req(Some("https://app.test")), &["https://app.test".into()]));
    }
}

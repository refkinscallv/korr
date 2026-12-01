//! End-to-end security checks: a real Korr server, attacked over real sockets.
//!
//! Every check here describes an attack and what Korr must do about it. The
//! suite runs in CI on Linux, macOS and Windows, and before every release
//! (`scripts/release-check.sh`). Add a check here whenever a new protection is
//! added, or when a bug in one is fixed.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

fn korr() -> std::process::Command {
    std::process::Command::new(env!("CARGO_BIN_EXE_korr"))
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// A Korr server running a program from a temporary folder; stopped on drop.
struct Server {
    child: std::process::Child,
    dir: std::path::PathBuf,
    port: u16,
}

impl Server {
    fn start(name: &str, program: &str, files: &[(&str, &str)]) -> Server {
        let port = free_port();
        let dir = std::env::temp_dir().join(format!("korr-sec-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("public")).unwrap();
        for (path, content) in files {
            let p = dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        }
        let app = dir.join("app.krr");
        std::fs::write(&app, program.replace("PORT", &port.to_string())).unwrap();
        let child = korr()
            .arg(&app)
            .current_dir(&dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let ready = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            TcpStream::connect(("127.0.0.1", port)).is_ok()
        });
        assert!(ready, "server did not start");
        std::thread::sleep(Duration::from_millis(200));
        Server { child, dir, port }
    }

    /// Sends raw bytes and returns the whole response.
    fn raw(&self, request: &[u8]) -> String {
        let mut c = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let _ = c.write_all(request);
        let mut out = Vec::new();
        let _ = c.read_to_end(&mut out);
        String::from_utf8_lossy(&out).to_string()
    }

    fn get(&self, path: &str, headers: &str) -> String {
        self.raw(format!("GET {} HTTP/1.1\r\nHost: localhost\r\n{}Connection: close\r\n\r\n", path, headers).as_bytes())
    }

    fn post(&self, path: &str, headers: &str, body: &str) -> String {
        self.raw(
            format!(
                "POST {} HTTP/1.1\r\nHost: localhost\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                path,
                headers,
                body.len(),
                body
            )
            .as_bytes(),
        )
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn status(resp: &str) -> u16 {
    resp.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
}

fn body(resp: &str) -> &str {
    resp.split_once("\r\n\r\n").map_or("", |(_, b)| b)
}

const WEB_APP: &str = r#"
let app = http.app()
app.logging(false)
app.static("/static", "public")
app.get("/hello", fn(req) => html"<p>Hello {req.query.name ?? ""}</p>")
app.get("/json", fn(req) => { text: req.query.q ?? "" })
app.get("/header", fn(req) => http.text("ok", 200, { "x-echo": req.query.v ?? "" }))
app.get("/crash", fn(req) => [][5])
let conn = db.open("sqlite::memory:")
conn.exec("CREATE TABLE users (name TEXT, secret TEXT)")
conn.exec("INSERT INTO users VALUES ('ana', 's1'), ('bob', 's2')")
app.get("/user", fn(req) => conn.query("SELECT name FROM users WHERE name = ?", [req.query.name ?? ""]))
app.limit(1000)
app.listen(PORT)
"#;

#[test]
fn static_files_cannot_escape_their_folder() {
    let s = Server::start(
        "static",
        WEB_APP,
        &[("public/ok.txt", "public file"), ("secret.txt", "TOP SECRET"), ("public/.env", "PASSWORD=x")],
    );
    assert!(body(&s.get("/static/ok.txt", "")).contains("public file"));
    for attack in [
        "/static/../secret.txt",
        "/static/..%2fsecret.txt",
        "/static/%2e%2e/secret.txt",
        "/static/%2e%2e%2fsecret.txt",
        "/static/..%5csecret.txt",
        "/static/....//secret.txt",
        "/static/ok.txt%00.png",
        "/static/.env",
        "/static//etc/passwd",
    ] {
        let r = s.get(attack, "");
        assert!(!r.contains("TOP SECRET") && !r.contains("PASSWORD"), "{} leaked: {}", attack, r);
        assert!(status(&r) >= 400, "{} should be refused: {}", attack, r);
    }
}

#[test]
fn output_is_escaped_and_headers_cannot_be_injected() {
    let s = Server::start("escape", WEB_APP, &[]);
    // XSS through an html template: the value is escaped
    let r = s.get("/hello?name=%3Cscript%3Ealert(1)%3C%2Fscript%3E", "");
    assert!(r.contains("&lt;script&gt;") && !r.contains("<script>"), "{}", r);
    // JSON responses are safe inside <script> tags too
    let r = s.get("/json?q=%3C%2Fscript%3E", "");
    assert!(body(&r).contains("\\u003c/script\\u003e"), "{}", r);
    // a newline in a header value would let an attacker add headers or a body
    let r = s.get("/header?v=a%0d%0aSet-Cookie:%20pwned=1", "");
    assert!(!r.to_lowercase().contains("set-cookie: pwned"), "header injection: {}", r);
    assert_eq!(status(&r), 500, "{}", r);
    // security headers on every response
    let r = s.get("/hello", "");
    for h in ["x-content-type-options: nosniff", "x-frame-options: sameorigin", "referrer-policy:"] {
        assert!(r.to_lowercase().contains(h), "missing {}: {}", h, r);
    }
}

#[test]
fn errors_do_not_leak_details() {
    let s = Server::start("errors", WEB_APP, &[]);
    let r = s.get("/crash", "");
    assert_eq!(status(&r), 500);
    assert!(!r.contains("IndexError") && !r.contains("app.krr") && !r.contains("line"), "{}", r);
}

#[test]
fn sql_values_cannot_change_queries() {
    let s = Server::start("sql", WEB_APP, &[]);
    assert!(body(&s.get("/user?name=ana", "")).contains("ana"));
    for attack in [
        "%27%20OR%201%3D1%20--",
        "ana%27%3B%20DROP%20TABLE%20users%3B%20--",
        "%27%20UNION%20SELECT%20secret%20FROM%20users%20--",
    ] {
        let r = s.get(&format!("/user?name={}", attack), "");
        assert_eq!(body(&r), "[]", "{} changed the query: {}", attack, r);
    }
    assert!(body(&s.get("/user?name=bob", "")).contains("bob"), "the table must still exist");
}

#[test]
fn malformed_and_oversized_requests_are_refused() {
    let s = Server::start("limits", WEB_APP, &[]);
    // body over app.limit
    assert_eq!(status(&s.post("/json", "", &"x".repeat(2000))), 413);
    // chunked bodies are refused rather than mis-parsed (request smuggling)
    assert_eq!(status(&s.raw(b"POST /json HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n")), 411);
    // too many headers, and too large headers
    let many: String = (0..150).map(|i| format!("X-H{}: v\r\n", i)).collect();
    assert_eq!(status(&s.get("/hello", &many)), 431);
    let big = format!("X-Big: {}\r\n", "a".repeat(70 * 1024));
    assert_eq!(status(&s.get("/hello", &big)), 431);
    // broken request lines
    for bad in [
        &b"GARBAGE\r\n\r\n"[..],
        b"get /hello HTTP/1.1\r\n\r\n",
        b"GET hello HTTP/1.1\r\n\r\n",
        b"GET / FTP/1.0\r\n\r\n",
    ] {
        assert_eq!(status(&s.raw(bad)), 400, "{:?}", String::from_utf8_lossy(bad));
    }
    // a bad Content-Length
    assert_eq!(status(&s.raw(b"POST /json HTTP/1.1\r\nHost: x\r\nContent-Length: abc\r\n\r\n")), 400);
}

#[test]
fn slow_clients_do_not_block_the_server() {
    let s = Server::start("slow", WEB_APP, &[]);
    let mut stalled = Vec::new();
    for _ in 0..3 {
        let mut c = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
        c.write_all(b"GET /hello HTTP/1.1\r\nHost: x\r\n").unwrap(); // never finished
        stalled.push(c);
    }
    let started = Instant::now();
    let r = s.get("/hello", "");
    assert_eq!(status(&r), 200);
    assert!(started.elapsed() < Duration::from_secs(2), "blocked for {:?}", started.elapsed());
}

const SESSION_APP: &str = r#"
let app = http.app()
app.logging(false)
app.sessions("0123456789abcdef0123456789abcdef-test-secret")
app.get("/form", fn(req) => html"<form>{req.csrf_field}</form>")
app.post("/login", fn(req)
    req.session.user = req.form.user
    return "welcome"
)
app.get("/me", fn(req) => req.session.user ?? "nobody")
app.listen(PORT)
"#;

fn cookie_of(resp: &str) -> Option<String> {
    resp.lines()
        .find(|l| l.to_lowercase().starts_with("set-cookie:"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.trim().split(';').next().unwrap_or("").to_string())
}

#[test]
fn sessions_cannot_be_forged_and_forms_need_the_csrf_token() {
    let s = Server::start("session", SESSION_APP, &[]);
    let form = s.get("/form", "");
    let cookie = cookie_of(&form).expect("session cookie");
    let set = form.lines().find(|l| l.to_lowercase().starts_with("set-cookie:")).unwrap().to_lowercase();
    assert!(set.contains("httponly") && set.contains("samesite=lax"), "{}", set);
    let token = form.split("value=\"").nth(1).and_then(|t| t.split('"').next()).unwrap().to_string();
    let form_type = "Content-Type: application/x-www-form-urlencoded\r\n";
    // a form post without the token (a forged cross-site form) is refused
    let r = s.post("/login", &format!("Cookie: {}\r\n{}", cookie, form_type), "user=mallory");
    assert_eq!(status(&r), 403, "{}", r);
    // with the token it works
    let r = s.post("/login", &format!("Cookie: {}\r\n{}", cookie, form_type), &format!("user=ana&_csrf={}", token));
    assert_eq!(status(&r), 200, "{}", r);
    let logged_in = cookie_of(&r).expect("updated cookie");
    assert!(body(&s.get("/me", &format!("Cookie: {}\r\n", logged_in))).contains("ana"));
    // changing one character of the signed cookie makes it worthless
    let (name, value) = logged_in.split_once('=').unwrap();
    let mut bytes = value.as_bytes().to_vec();
    let i = bytes.len() / 3;
    bytes[i] = if bytes[i] == b'A' { b'B' } else { b'A' };
    let forged = format!("{}={}", name, String::from_utf8(bytes).unwrap());
    assert!(body(&s.get("/me", &format!("Cookie: {}\r\n", forged))).contains("nobody"));
}

const REALTIME_APP: &str = r#"
let app = http.app()
app.logging(false)
app.cors({ origins: ["https://app.test"], credentials: true })
app.rate_limit({ requests: 3, per: 60, paths: ["/limited"] })
app.get("/limited", fn(req) => "ok")
app.get("/api", fn(req) => { ok: true })
app.ws("/ws", { message: fn(ws, text) => ws.send(text), max_message: 100 })
app.listen(PORT, { workers: 2 })
"#;

fn ws_handshake(s: &Server, origin: Option<&str>) -> (TcpStream, String) {
    let mut c = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let origin = origin.map(|o| format!("Origin: {}\r\n", o)).unwrap_or_default();
    write!(
        c,
        "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{}\r\n",
        s.port, origin
    )
    .unwrap();
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && c.read_exact(&mut b).is_ok() {
        head.push(b[0]);
    }
    (c, String::from_utf8_lossy(&head).to_string())
}

/// Reads the close frame the server sends and returns its code.
fn close_code(c: &mut TcpStream) -> u16 {
    let mut h = [0u8; 2];
    c.read_exact(&mut h).unwrap();
    assert_eq!(h[0], 0x88, "expected a close frame");
    let mut p = vec![0u8; (h[1] & 0x7F) as usize];
    c.read_exact(&mut p).unwrap();
    u16::from_be_bytes([p[0], p[1]])
}

#[test]
fn websockets_refuse_other_sites_and_bad_frames() {
    let s = Server::start("ws", REALTIME_APP, &[]);
    // cross-site WebSocket hijacking: another site's page may not connect
    let (_, head) = ws_handshake(&s, Some("https://evil.test"));
    assert!(head.starts_with("HTTP/1.1 403"), "{}", head);
    let (_, head) = ws_handshake(&s, Some(&format!("http://127.0.0.1:{}", s.port)));
    assert!(head.starts_with("HTTP/1.1 101"), "{}", head);
    // unmasked frame
    let (mut c, _) = ws_handshake(&s, None);
    c.write_all(&[0x81, 0x02, b'h', b'i']).unwrap();
    assert_eq!(close_code(&mut c), 1002);
    // message over max_message
    let (mut c, _) = ws_handshake(&s, None);
    let mut f = vec![0x81, 0x80 | 126, 0, 200, 0, 0, 0, 0];
    f.extend(std::iter::repeat_n(b'a', 200));
    c.write_all(&f).unwrap();
    assert_eq!(close_code(&mut c), 1009);
    // invalid UTF-8
    let (mut c, _) = ws_handshake(&s, None);
    c.write_all(&[0x81, 0x82, 0, 0, 0, 0, 0xff, 0xfe]).unwrap();
    assert_eq!(close_code(&mut c), 1007);
}

#[test]
fn cors_only_for_listed_sites_and_rate_limits_hold() {
    let s = Server::start("cors", REALTIME_APP, &[]);
    let ok = s.get("/api", "Origin: https://app.test\r\n").to_lowercase();
    assert!(ok.contains("access-control-allow-origin: https://app.test"), "{}", ok);
    let evil = s.get("/api", "Origin: https://evil.test\r\n").to_lowercase();
    assert!(!evil.contains("access-control-allow-origin"), "{}", evil);
    let codes: Vec<u16> = (0..5).map(|_| status(&s.get("/limited", ""))).collect();
    assert_eq!(codes.iter().filter(|c| **c == 200).count(), 3, "{:?}", codes);
    assert_eq!(codes.iter().filter(|c| **c == 429).count(), 2, "{:?}", codes);
}

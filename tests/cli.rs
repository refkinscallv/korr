//! Cargo integration tests: run the Korr test suites and examples through
//! the real binary. Run with `cargo test --release`.

use std::process::Command;

fn korr() -> Command {
    Command::new(env!("CARGO_BIN_EXE_korr"))
}

fn run_ok(args: &[&str]) -> String {
    let out = korr().args(args).output().expect("failed to run korr");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "korr {:?} failed:\n{}\n{}", args, stdout, String::from_utf8_lossy(&out.stderr));
    stdout
}

#[test]
fn language_and_stdlib_suites_pass() {
    let out = run_ok(&["test", "tests"]);
    assert!(out.contains(" 0 failed"), "{}", out);
}

#[test]
fn starter_project_tests_pass() {
    let out = run_ok(&["test", "examples/starter"]);
    assert!(out.contains(" 0 failed"), "{}", out);
}

#[test]
fn tour_runs() {
    let out = run_ok(&["examples/tour.krr"]);
    assert!(out.contains("fib(25) = 75025"));
}

#[test]
fn cli_example_runs() {
    assert_eq!(run_ok(&["examples/cli.krr", "sum", "1", "2", "3"]).trim(), "6");
}

#[test]
fn inline_code_runs() {
    assert_eq!(run_ok(&["-e", "print([x * 2 for x in 1..=3])"]).trim(), "[2, 4, 6]");
}

#[test]
fn undefined_variables_are_caught_before_running() {
    let out = korr().args(["-e", "print(\"side effect\")\nprint(totl)"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).is_empty(), "program must not start");
    assert!(String::from_utf8_lossy(&out.stderr).contains("Undefined variable 'totl'"));
}

/// A free TCP port on 127.0.0.1 (the OS picks it; released right away).
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn http_get(port: u16, path: &str) -> String {
    use std::io::{Read, Write};
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
    write!(c, "GET {} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n", path).unwrap();
    let mut out = String::new();
    c.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn server_workers_handle_requests_at_the_same_time() {
    let dir = std::env::temp_dir().join(format!("korr-workers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.krr");
    let port = free_port();
    std::fs::write(
        &app,
        format!(
            "let app = http.app()\napp.logging(false)\napp.get(\"/slow\", fn(req)\n    time.sleep(400)\n    \
             return {{ worker: http.worker_id() }}\n)\napp.listen({port}, {{ workers: 4 }})\n"
        ),
    )
    .unwrap();
    let mut server = korr().arg(&app).stdout(std::process::Stdio::piped()).spawn().unwrap();
    // wait until the server accepts connections
    let ready = (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    assert!(ready, "server did not start");
    std::thread::sleep(std::time::Duration::from_millis(300)); // let every worker reach app.listen
    let started = std::time::Instant::now();
    // start all four requests first, then wait for them
    let handles: Vec<_> = (0..4).map(|_| std::thread::spawn(move || http_get(port, "/slow"))).collect();
    let replies: Vec<String> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let took = started.elapsed();
    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&dir);
    for r in &replies {
        assert!(r.starts_with("HTTP/1.1 200"), "{}", r);
    }
    let mut workers: Vec<&str> = replies.iter().filter_map(|r| r.split("\"worker\":").nth(1)).collect();
    workers.sort();
    workers.dedup();
    assert!(workers.len() > 1, "all requests went to one worker: {:?}", replies);
    // four 400 ms requests one after another would take 1.6 s
    assert!(took < std::time::Duration::from_millis(1200), "requests were not handled concurrently: {:?}", took);
}

/// Starts `korr <program>` (written to a temp dir) and waits until `port` accepts.
fn start_server(name: &str, program: &str, port: u16) -> (std::process::Child, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("korr-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.krr");
    std::fs::write(&app, program).unwrap();
    let server = korr().arg(&app).stdout(std::process::Stdio::null()).spawn().unwrap();
    let ready = (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    assert!(ready, "server did not start");
    (server, dir)
}

/// A minimal WebSocket client: handshake, masked text frames, unmasked replies.
struct WsClient(std::net::TcpStream);

impl WsClient {
    fn connect(port: u16, path: &str) -> WsClient {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .unwrap();
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut b).unwrap();
            head.push(b[0]);
        }
        let head = String::from_utf8_lossy(&head);
        assert!(head.starts_with("HTTP/1.1 101"), "{}", head);
        assert!(head.contains("sec-websocket-accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "{}", head);
        WsClient(s)
    }

    fn send(&mut self, text: &str) {
        use std::io::Write;
        let mask = [7u8, 1, 9, 3];
        let mut f = vec![0x81, 0x80 | text.len() as u8];
        f.extend_from_slice(&mask);
        f.extend(text.bytes().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.0.write_all(&f).unwrap();
    }

    fn recv(&mut self) -> String {
        use std::io::Read;
        let mut h = [0u8; 2];
        self.0.read_exact(&mut h).unwrap();
        assert_eq!(h[0], 0x81, "expected a text frame");
        let mut data = vec![0u8; (h[1] & 0x7F) as usize];
        self.0.read_exact(&mut data).unwrap();
        String::from_utf8(data).unwrap()
    }
}

#[test]
fn websockets_and_server_sent_events() {
    use std::io::{Read, Write};
    let port = free_port();
    let program = format!(
        "let app = http.app()\napp.logging(false)\n\
         app.ws(\"/chat\", {{\n    open: fn(ws) => ws.subscribe(\"room\"),\n    \
         message: fn(ws, text) => http.publish(\"room\", \"got \" + text),\n}})\n\
         app.get(\"/events\", fn(req) => http.sse(\"room\"))\n\
         app.get(\"/say\", fn(req)\n    http.publish(\"room\", req.query.text ?? \"\", \"note\")\n    return \"ok\"\n)\n\
         app.listen({port}, {{ workers: 2 }})\n"
    );
    let (mut server, dir) = start_server("ws", &program, port);
    std::thread::sleep(std::time::Duration::from_millis(300));

    let mut a = WsClient::connect(port, "/chat");
    let mut b = WsClient::connect(port, "/chat");
    let mut sse = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    sse.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    write!(sse, "GET /events HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));

    a.send("hello");
    assert_eq!(a.recv(), "got hello");
    assert_eq!(b.recv(), "got hello", "the other client gets the published message");
    assert!(http_get(port, "/say?text=hi").ends_with("ok"));
    assert_eq!(a.recv(), "hi");

    let mut text = String::new();
    let mut buf = [0u8; 1024];
    while !text.contains("data: hi\n") {
        let n = sse.read(&mut buf).unwrap();
        assert!(n > 0, "SSE stream ended early: {}", text);
        text.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    assert!(text.starts_with("HTTP/1.1 200"), "{}", text);
    assert!(text.contains("content-type: text/event-stream"), "{}", text);
    assert!(text.contains("data: got hello\n"), "{}", text);
    assert!(text.contains("event: note\ndata: hi\n"), "{}", text);

    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rate_limit_is_shared_by_all_workers() {
    let port = free_port();
    let program = format!(
        "let app = http.app()\napp.logging(false)\napp.rate_limit({{ requests: 3, per: 60, paths: [\"/api\"] }})\n\
         app.get(\"/api/x\", fn(req) => \"ok\")\napp.get(\"/free\", fn(req) => \"ok\")\n\
         app.listen({port}, {{ workers: 2 }})\n"
    );
    let (mut server, dir) = start_server("rate", &program, port);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let statuses: Vec<String> =
        (0..5).map(|_| http_get(port, "/api/x").lines().next().unwrap_or("").to_string()).collect();
    let limited = http_get(port, "/api/x");
    let free = http_get(port, "/free");
    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&dir);
    // 3 requests allowed in total, although two workers serve them
    assert_eq!(statuses.iter().filter(|s| s.contains(" 200 ")).count(), 3, "{:?}", statuses);
    assert_eq!(statuses.iter().filter(|s| s.contains(" 429 ")).count(), 2, "{:?}", statuses);
    assert!(limited.contains("retry-after: 20"), "{}", limited);
    assert!(free.starts_with("HTTP/1.1 200"), "paths outside the limit are not counted: {}", free);
}

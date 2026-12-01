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

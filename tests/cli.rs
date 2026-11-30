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

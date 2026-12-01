//! The `korr` command: argument dispatch, running scripts, `korr check`, and
//! the help text. Larger commands live in their own files:
//! `repl.rs`, `test.rs` (`korr test`), `bundle.rs` (`korr build` and running
//! bundled executables) and `project.rs` (`korr new`).

mod bundle;
mod project;
mod repl;
mod test;

pub use bundle::PKG_KEY;
use bundle::{build, read_bundle, run_bundle};
use project::new_project;
use repl::repl;
use test::test;

use std::collections::HashMap;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::error;
use crate::runtime::interp::{Flow, Interp, korr_error_from_value, normalize_path};
use crate::runtime::value::{Env, Value};
use crate::syntax::ast::{Stmt, StmtKind};
use crate::tools::{pkg, setup};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Codename of the current minor release (rocks and minerals, A to Z); see
/// docs/internals/09-releases.md.
pub const CODENAME: &str = "Corundum";

/// Runs the `korr` command line; returns the process exit code.
pub fn run() -> i32 {
    if let Some((main_key, files)) = read_bundle() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        return run_bundle(main_key, files, args);
    }
    if setup::is_setup_download() {
        return setup::main(&[], true);
    }
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        None | Some("help") | Some("-h") | Some("--help") => {
            print_help();
            0
        }
        Some("version") | Some("-v") | Some("--version") => {
            println!("korr {} ({})", VERSION, CODENAME);
            0
        }
        Some("run") => match args.get(2) {
            Some(f) => run_file(f, args[3..].to_vec()),
            None => usage_error("korr run <file.krr> [args...]"),
        },
        Some("-e") => match args.get(2) {
            Some(code) => run_source(code, "<inline>", args[3..].to_vec()),
            None => usage_error("korr -e \"print(1 + 2)\""),
        },
        Some("repl") => repl(),
        Some("setup") => setup::main(&args[2..], false),
        Some(cmd @ ("init" | "add" | "install" | "remove" | "list")) => pkg::main(cmd, &args[2..]),
        Some("check") => {
            let json = args.iter().any(|a| a == "--json");
            match args[2..].iter().find(|a| *a != "--json") {
                Some(f) => check(f, json),
                None => usage_error("korr check [--json] <file.krr>"),
            }
        }
        Some("fmt") => crate::tools::fmt::main(&args[2..]),
        Some("disasm") => match args.get(2) {
            Some(f) => disasm(f),
            None => usage_error("korr disasm <file.krr>"),
        },
        Some("test") => test(args.get(2).map(String::as_str).unwrap_or(".")),
        Some("build") => build(&args[2..]),
        Some("new") => match args.get(2) {
            Some(name) => new_project(name),
            None => usage_error("korr new <project-name>"),
        },
        Some(f) if f.ends_with(".krr") => run_file(f, args[2..].to_vec()),
        Some(other) => {
            eprintln!("Unknown command or file '{}'. Korr scripts must end with .krr; run 'korr help'.", other);
            2
        }
    }
}

fn usage_error(usage: &str) -> i32 {
    eprintln!("usage: {}", usage);
    2
}

fn print_help() {
    println!(
        "Korr {VERSION} ({CODENAME}): simple to write, safe to run, ready to ship.

USAGE
  korr <file.krr> [args...]      Run a script (same as 'korr run')
  korr run <file.krr> [args...]  Run a script
  korr -e \"<code>\"               Run inline code
  korr repl                      Interactive shell
  korr check [--json] <file.krr> Check syntax and names without running
  korr disasm <file.krr>         Print the bytecode (for working on Korr itself)
  korr fmt [--check] [paths]     Format .krr files (korr fmt - formats stdin)
  korr test [path]               Run test_* functions in *_test.krr files
  korr build <file.krr> [-o out] [--runtime <korr binary>]
                                 Bundle a program into a standalone executable
  korr new <name>                Create a new full-stack project
  korr setup [--help]            Install korr on your PATH + editor support
  korr version                   Show the version
  korr help                      Show this help

PACKAGES (Git repositories, imported with: import \"name\")
  korr init                      Create korr.json in this folder
  korr add <source> [--name n]   Add + install: github:user/repo[@version] or https://...git
  korr install                   Install everything in korr.json (exact commits from korr.lock)
  korr remove <name>             Remove a dependency
  korr list                      Show installed packages

Docs: docs/en/README.md"
    );
}

pub(crate) fn report(it: &Interp, e: &error::KorrError) {
    let src = e.file.as_ref().and_then(|f| it.sources.get(f)).map(|s| s.to_string());
    eprint!("{}", e.render(src.as_deref()));
}

pub(crate) fn read_source(path: &str) -> Result<String, i32> {
    if !path.ends_with(".krr") {
        eprintln!("error: Korr source files must have a '.krr' extension (got '{}')", path);
        return Err(2);
    }
    std::fs::read_to_string(path).map_err(|e| {
        eprintln!("error: cannot read '{}': {}", path, e);
        2
    })
}

fn run_file(path: &str, script_args: Vec<String>) -> i32 {
    match read_source(path) {
        Ok(src) => run_source(&src, path, script_args),
        Err(code) => code,
    }
}

pub(crate) fn run_source(src: &str, file: &str, script_args: Vec<String>) -> i32 {
    let mut it = Interp::new(script_args.clone());
    it.program = Some(std::sync::Arc::new(crate::runtime::workers::ProgramSpec {
        src: src.to_string(),
        file: file.to_string(),
        args: script_args,
        bundle: None,
    }));
    match it.run_main(src, file) {
        Ok(_) => 0,
        Err(e) => {
            report(&it, &e);
            1
        }
    }
}

/// `korr disasm`: prints the bytecode of every function in a file, for people
/// working on the compiler and the VM (see docs/internals/02-pipeline.md).
fn disasm(path: &str) -> i32 {
    let src = match read_source(path) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let it = Interp::new(Vec::new());
    let mut resolver = it.resolver_for(path);
    match it.compile(&src, &mut resolver) {
        Ok((ast, info)) => {
            let proto = crate::compiler::compile_module(&ast, info.num_slots, Rc::from(path), false, false);
            let mut out = String::new();
            print_proto(&proto, &mut out);
            print!("{}", out);
            0
        }
        Err(mut e) => {
            e.file = Some(path.to_string());
            eprint!("{}", e.render(Some(&src)));
            1
        }
    }
}

fn print_proto(p: &crate::runtime::vm::Proto, out: &mut String) {
    use std::fmt::Write as _;
    let params: Vec<&str> = p.params.iter().map(|q| &*q.name).collect();
    let _ = writeln!(out, "fn {}({})  registers: {}", p.name, params.join(", "), p.nregs);
    for (pc, op) in p.code.iter().enumerate() {
        let _ = writeln!(out, "  {:4}  line {:<4} {:?}", pc, p.lines.get(pc).copied().unwrap_or(0), op);
    }
    if !p.consts.is_empty() {
        let consts: Vec<String> = p.consts.iter().map(|v| v.repr()).collect();
        let _ = writeln!(out, "  consts: {}", consts.join(", "));
    }
    if !p.names.is_empty() {
        let names: Vec<&str> = p.names.iter().map(|n| &**n).collect();
        let _ = writeln!(out, "  names: {}", names.join(", "));
    }
    out.push('\n');
    for child in &p.children {
        print_proto(child, out);
    }
}

/// `korr check [--json] <file>`: syntax and name errors without running.
/// With `--json` the result is a JSON array of `{ kind, message, line, hint,
/// file }` on stdout (empty when the file is fine), for editors.
fn check(path: &str, json: bool) -> i32 {
    let src = match read_source(path) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let it = Interp::new(Vec::new());
    let mut resolver = it.resolver_for(path);
    let result = it.compile(&src, &mut resolver);
    if json {
        let mut items = Vec::new();
        if let Err(e) = &result {
            let mut m = crate::runtime::value::Map::new();
            m.set("kind", Value::str(&e.kind));
            m.set("message", Value::str(&e.message));
            m.set("line", Value::Int(e.line as i64));
            m.set("hint", e.hint.as_deref().map(Value::str).unwrap_or(Value::Null));
            m.set("file", Value::str(path));
            items.push(Value::map(m));
        }
        println!("{}", crate::stdlib::json::encode_value(&Value::array(items)).unwrap_or_else(|_| "[]".into()));
        return if result.is_ok() { 0 } else { 1 };
    }
    match result {
        Ok(_) => {
            println!("ok: {} has no syntax or name errors", path);
            0
        }
        Err(mut e) => {
            e.file = Some(path.to_string());
            eprint!("{}", e.render(Some(&src)));
            1
        }
    }
}

// ---------- REPL ----------

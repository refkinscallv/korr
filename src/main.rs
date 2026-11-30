//! Korr command-line interface.

mod ast;
mod error;
mod interp;
mod compiler;
mod lexer;
mod parser;
mod pkg;
mod resolver;
mod setup;
mod stdlib;
mod value;
mod vm;

use std::collections::HashMap;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ast::{Stmt, StmtKind};
use interp::{korr_error_from_value, normalize_path, Flow, Interp};
use value::{Env, Value};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUNDLE_MAGIC: &[u8; 8] = b"KORRBNDL";
/// Bundle entries mapping a package name to its module key.
pub const PKG_KEY: &str = "\0pkg/";

fn main() {
    // Run on a thread with a large stack so deep (but bounded) recursion in
    // Korr programs never overflows the native stack.
    let child = std::thread::Builder::new()
        .name("korr".into())
        .stack_size(512 * 1024 * 1024)
        .spawn(real_main)
        .expect("failed to start interpreter thread");
    let code = child.join().unwrap_or(101);
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}

fn real_main() -> i32 {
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
            println!("korr {}", VERSION);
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
        Some("check") => match args.get(2) {
            Some(f) => check(f),
            None => usage_error("korr check <file.krr>"),
        },
        Some("test") => test(args.get(2).map(String::as_str).unwrap_or(".")),
        Some("build") => build(&args[2..]),
        Some("new") => match args.get(2) {
            Some(name) => new_project(name),
            None => usage_error("korr new <project-name>"),
        },
        Some(f) if f.ends_with(".krr") => run_file(f, args[2..].to_vec()),
        Some(other) => {
            eprintln!("Unknown command or file '{}'. Korr scripts must end with .krr — run 'korr help'.", other);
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
        "Korr {VERSION} — simple to write, safe to run, fast to ship.

USAGE
  korr <file.krr> [args...]      Run a script (same as 'korr run')
  korr run <file.krr> [args...]  Run a script
  korr -e \"<code>\"               Run inline code
  korr repl                      Interactive shell
  korr check <file.krr>          Check syntax and names without running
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

fn report(it: &Interp, e: &error::KorrError) {
    let src = e.file.as_ref().and_then(|f| it.sources.get(f)).map(|s| s.to_string());
    eprint!("{}", e.render(src.as_deref()));
}

fn read_source(path: &str) -> Result<String, i32> {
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

fn run_source(src: &str, file: &str, script_args: Vec<String>) -> i32 {
    let mut it = Interp::new(script_args);
    match it.run_main(src, file) {
        Ok(_) => 0,
        Err(e) => {
            report(&it, &e);
            1
        }
    }
}

fn check(path: &str) -> i32 {
    let src = match read_source(path) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let it = Interp::new(Vec::new());
    let mut resolver = it.new_resolver();
    match it.compile(&src, &mut resolver) {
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

fn needs_more(line: &str) -> bool {
    let t = line.trim_start();
    let first = t.split_whitespace().next().unwrap_or("");
    matches!(first, "fn" | "if" | "while" | "for" | "struct" | "impl" | "try" | "match")
        || t.contains("= match ")
        || (t.contains("fn(") && t.trim_end().ends_with(')'))
}

fn repl() -> i32 {
    println!("Korr {} REPL — 'exit' to quit. End a multi-line block with an empty line.", VERSION);
    let mut it = Interp::new(Vec::new());
    let mut resolver = it.new_resolver();
    resolver.repl = true;
    let env = Env::new(0);
    it.dirs.push(std::env::current_dir().unwrap_or_default());
    it.files.push(Rc::from("<repl>"));
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        print!(">>> ");
        let _ = std::io::stdout().flush();
        let Some(Ok(line)) = lines.next() else { break };
        let trimmed = line.trim();
        if trimmed == "exit" || trimmed == "quit" {
            break;
        }
        if trimmed.is_empty() {
            continue;
        }
        let mut src = line.clone();
        if needs_more(&line) {
            loop {
                print!("... ");
                let _ = std::io::stdout().flush();
                match lines.next() {
                    Some(Ok(l)) if !l.trim().is_empty() => {
                        src.push('\n');
                        src.push_str(&l);
                    }
                    _ => break,
                }
            }
        }
        it.sources.insert("<repl>".into(), Rc::from(src.as_str()));
        let (ast, info) = match it.compile(&src, &mut resolver) {
            Ok(r) => r,
            Err(mut e) => {
                e.file = Some("<repl>".into());
                eprint!("{}", e.render(Some(&src)));
                resolver.recover();
                continue;
            }
        };
        {
            let mut slots = env.slots.borrow_mut();
            if slots.len() < info.num_slots as usize {
                slots.resize(info.num_slots as usize, Value::Null);
            }
        }
        let shows_value = matches!(ast.last().map(|s| &s.kind), Some(StmtKind::Expr(_)));
        match it.run_repl(&ast, &info, &env) {
            Ok(Value::Null) => {}
            Ok(v) if shows_value => println!("{}", v.repr()),
            Ok(_) => {}
            Err(Flow::Throw(v)) => eprint!("{}", korr_error_from_value(&v, "<repl>").render(Some(&src))),
        }
    }
    0
}

// ---------- test runner ----------

fn collect_tests(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        out.push(path.to_path_buf());
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else { return };
    let mut entries: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        if p.is_dir() {
            collect_tests(&p, out);
        } else if name.ends_with("_test.krr") {
            out.push(p);
        }
    }
}

fn test(target: &str) -> i32 {
    let mut files = Vec::new();
    collect_tests(Path::new(target), &mut files);
    if files.is_empty() {
        println!("No test files found (test files are named *_test.krr).");
        return 0;
    }
    let (mut passed, mut failed) = (0, 0);
    let started = std::time::Instant::now();
    use std::io::IsTerminal;
    let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let (pass_s, fail_s) = if color { ("\x1b[32mPASS\x1b[0m", "\x1b[31mFAIL\x1b[0m") } else { ("PASS", "FAIL") };
    for file in files {
        let path = file.to_string_lossy().to_string();
        println!("{}", path);
        let src = match std::fs::read_to_string(&file) {
            Ok(s) => s,
            Err(e) => {
                println!("  error: cannot read file: {}", e);
                failed += 1;
                continue;
            }
        };
        let mut it = Interp::new(Vec::new());
        let (env, info) = match it.run_main(&src, &path) {
            Ok(r) => r,
            Err(e) => {
                report(&it, &e);
                failed += 1;
                continue;
            }
        };
        let dir = file.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        for (name, slot) in &info.exports {
            if !name.starts_with("test_") {
                continue;
            }
            let f = env.slots.borrow()[*slot as usize].clone();
            if !matches!(f, Value::Func(_)) {
                continue;
            }
            it.dirs.push(dir.clone());
            it.files.push(Rc::from(path.as_str()));
            let t = std::time::Instant::now();
            let r = it.call_simple(&f, Vec::new());
            it.dirs.pop();
            it.files.pop();
            match r {
                Ok(_) => {
                    passed += 1;
                    println!("  {} {} ({:.1}ms)", pass_s, name, t.elapsed().as_secs_f64() * 1000.0);
                }
                Err(Flow::Throw(v)) => {
                    failed += 1;
                    let e = korr_error_from_value(&v, &path);
                    println!("  {} {} — {}: {} (line {})", fail_s, name, e.kind, e.message, e.line);
                }
            }
        }
    }
    println!("\n{} passed, {} failed ({:.2}s)", passed, failed, started.elapsed().as_secs_f64());
    if failed > 0 { 1 } else { 0 }
}

// ---------- bundling (korr build) ----------

fn collect_imports(stmts: &[Stmt], out: &mut Vec<String>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Import(p, _) => out.push(p.to_string()),
            StmtKind::If(_, a, b) => {
                collect_imports(a, out);
                if let Some(b) = b {
                    collect_imports(b, out);
                }
            }
            StmtKind::While(_, b) | StmtKind::For(_, _, _, b) => collect_imports(b, out),
            StmtKind::Fn(_, d) => collect_imports(&d.body, out),
            StmtKind::Impl(_, ms) => {
                for m in ms {
                    collect_imports(&m.body, out);
                }
            }
            StmtKind::Try(a, c, f) => {
                collect_imports(a, out);
                if let Some((_, c)) = c {
                    collect_imports(c, out);
                }
                if let Some(f) = f {
                    collect_imports(f, out);
                }
            }
            _ => {}
        }
    }
}

fn build(args: &[String]) -> i32 {
    let Some(main_path) = args.first() else { return usage_error("korr build <file.krr> [-o output]") };
    let mut output: Option<String> = None;
    let mut runtime: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                output = args.get(i + 1).cloned();
                i += 1;
            }
            "--runtime" => {
                runtime = args.get(i + 1).cloned();
                i += 1;
            }
            other => {
                eprintln!("error: unknown option '{}' (expected -o <file> or --runtime <korr binary>)", other);
                return 2;
            }
        }
        i += 1;
    }
    let main_file = Path::new(main_path);
    let root = main_file.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let main_key = main_file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();

    // Compile every reachable module first so a bundle never contains broken code.
    let it = Interp::new(Vec::new());
    let mut files: Vec<(String, String)> = Vec::new();
    let mut packages: Vec<(String, String)> = Vec::new();
    let mut queue = vec![main_key.clone()];
    while let Some(key) = queue.pop() {
        if files.iter().any(|(k, _)| *k == key) {
            continue;
        }
        let disk = root.join(&key);
        let src = match read_source(&disk.to_string_lossy()) {
            Ok(s) => s,
            Err(c) => return c,
        };
        let mut resolver = it.new_resolver();
        let ast = match it.compile(&src, &mut resolver) {
            Ok((ast, _)) => ast,
            Err(mut e) => {
                e.file = Some(disk.to_string_lossy().to_string());
                eprint!("{}", e.render(Some(&src)));
                return 1;
            }
        };
        let mut imports = Vec::new();
        collect_imports(&ast, &mut imports);
        let parent = Path::new(&key).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        for imp in imports {
            if pkg::is_package_import(&imp) {
                // korr_modules/<name>/<entry>, relative to the project folder
                let abs_root = std::fs::canonicalize(if root.as_os_str().is_empty() { Path::new(".") } else { root.as_path() }).unwrap_or_else(|_| root.clone());
                let Some(dir) = pkg::find_package(&abs_root.join(&parent), &imp) else {
                    eprintln!("error: package '{}' (imported in {}) is not installed — run 'korr install'", imp, key);
                    return 1;
                };
                let entry = dir.join(pkg::entry_of(&dir));
                let rel = entry.strip_prefix(&abs_root).ok().map(|p| p.to_string_lossy().replace('\\', "/"));
                match rel {
                    Some(k) => {
                        if !packages.iter().any(|(n, _)| *n == imp) {
                            packages.push((imp.clone(), k.clone()));
                        }
                        queue.push(k);
                    }
                    None => {
                        eprintln!("error: package '{}' is installed outside the project folder; run 'korr install' in the project", imp);
                        return 1;
                    }
                }
                continue;
            }
            match normalize_path(&parent.join(&imp)) {
                Some(k) => queue.push(k),
                None => {
                    eprintln!("error: import '{}' in {} points outside the project folder", imp, key);
                    return 1;
                }
            }
        }
        files.push((key, src));
    }
    // main module first
    files.sort_by_key(|(k, _)| *k != main_key);
    // package name -> module key (looked up by `import "name"` at run time)
    for (name, key) in packages {
        files.push((format!("{}{}", PKG_KEY, name), key));
    }

    let mut archive = Vec::new();
    archive.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for (k, s) in &files {
        archive.extend_from_slice(&(k.len() as u32).to_le_bytes());
        archive.extend_from_slice(k.as_bytes());
        archive.extend_from_slice(&(s.len() as u32).to_le_bytes());
        archive.extend_from_slice(s.as_bytes());
    }
    // The base executable: this korr binary, or another platform's korr
    // binary given with --runtime (cross-bundling, e.g. for Windows).
    let runtime_path = match &runtime {
        Some(p) => PathBuf::from(p),
        None => match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("error: cannot locate the korr executable: {}", e);
                return 1;
            }
        },
    };
    let mut exe = match std::fs::read(&runtime_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: cannot read runtime '{}': {}", runtime_path.display(), e);
            return 1;
        }
    };
    // If the runtime is itself a bundle, strip the old payload first.
    if exe.len() >= 16 && &exe[exe.len() - 8..] == BUNDLE_MAGIC {
        let len = u64::from_le_bytes(exe[exe.len() - 16..exe.len() - 8].try_into().unwrap()) as usize;
        exe.truncate(exe.len().saturating_sub(16 + len));
    }
    let windows_target = runtime_path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) || (runtime.is_none() && cfg!(windows));
    let out_name = output.unwrap_or_else(|| {
        let stem = main_file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "app".into());
        if windows_target { format!("{}.exe", stem) } else { stem }
    });
    let mut bytes = exe;
    bytes.extend_from_slice(&archive);
    bytes.extend_from_slice(&(archive.len() as u64).to_le_bytes());
    bytes.extend_from_slice(BUNDLE_MAGIC);
    if let Err(e) = std::fs::write(&out_name, &bytes) {
        eprintln!("error: cannot write '{}': {}", out_name, e);
        return 1;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&out_name, std::fs::Permissions::from_mode(0o755));
    }
    println!("built {} ({} module(s), {:.1} MB)", out_name, files.len(), bytes.len() as f64 / 1_048_576.0);
    0
}

fn read_bundle() -> Option<(String, HashMap<String, String>)> {
    let exe = std::env::current_exe().ok()?;
    let mut f = std::fs::File::open(exe).ok()?;
    let size = f.metadata().ok()?.len();
    if size < 16 {
        return None;
    }
    f.seek(SeekFrom::End(-16)).ok()?;
    let mut footer = [0u8; 16];
    f.read_exact(&mut footer).ok()?;
    if &footer[8..] != BUNDLE_MAGIC {
        return None;
    }
    let len = u64::from_le_bytes(footer[..8].try_into().ok()?);
    if len + 16 > size {
        return None;
    }
    f.seek(SeekFrom::End(-16 - len as i64)).ok()?;
    let mut data = vec![0u8; len as usize];
    f.read_exact(&mut data).ok()?;
    let mut pos = 0usize;
    let take_u32 = |data: &[u8], pos: &mut usize| -> Option<usize> {
        let v = u32::from_le_bytes(data.get(*pos..*pos + 4)?.try_into().ok()?) as usize;
        *pos += 4;
        Some(v)
    };
    let count = take_u32(&data, &mut pos)?;
    let mut files = HashMap::new();
    let mut main_key = None;
    for _ in 0..count {
        let kl = take_u32(&data, &mut pos)?;
        let key = String::from_utf8(data.get(pos..pos + kl)?.to_vec()).ok()?;
        pos += kl;
        let sl = take_u32(&data, &mut pos)?;
        let src = String::from_utf8(data.get(pos..pos + sl)?.to_vec()).ok()?;
        pos += sl;
        main_key.get_or_insert_with(|| key.clone());
        files.insert(key, src);
    }
    Some((main_key?, files))
}

fn run_bundle(main_key: String, files: HashMap<String, String>, args: Vec<String>) -> i32 {
    let mut it = Interp::new(args);
    let src = files.get(&main_key).cloned().unwrap_or_default();
    it.bundle = Some(Rc::new(files));
    match it.run_main(&src, &main_key) {
        Ok(_) => 0,
        Err(e) => {
            report(&it, &e);
            1
        }
    }
}

// ---------- project scaffolding (korr new) ----------

const TEMPLATE_MAIN: &str = include_str!("../examples/starter/main.krr");
const TEMPLATE_VIEWS: &str = include_str!("../examples/starter/views.krr");
const TEMPLATE_TEST: &str = include_str!("../examples/starter/app_test.krr");
const TEMPLATE_CSS: &str = include_str!("../examples/starter/public/style.css");
const TEMPLATE_FAVICON: &str = include_str!("../examples/starter/public/favicon.svg");

fn new_project(name: &str) -> i32 {
    let dir = Path::new(name);
    if dir.exists() {
        eprintln!("error: '{}' already exists", name);
        return 1;
    }
    let write = |rel: &str, content: &str| -> std::io::Result<()> {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(p, content)
    };
    let result = write("main.krr", TEMPLATE_MAIN)
        .and_then(|_| write("views.krr", TEMPLATE_VIEWS))
        .and_then(|_| write("app_test.krr", TEMPLATE_TEST))
        .and_then(|_| write("public/style.css", TEMPLATE_CSS))
        .and_then(|_| write("public/favicon.svg", TEMPLATE_FAVICON));
    if let Err(e) = result {
        eprintln!("error: cannot create project: {}", e);
        return 1;
    }
    println!("Created {name}/\n\n  cd {name}\n  korr main.krr        # start the dev server on http://localhost:8080\n  korr test            # run the tests\n  korr build main.krr  # ship a single executable");
    0
}

//! `korr test`: finds `*_test.krr` files and runs their `test_*` functions.

use super::*;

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

pub(super) fn test(target: &str) -> i32 {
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

//! `korr repl`: the interactive shell.

use super::*;

fn needs_more(line: &str) -> bool {
    let t = line.trim_start();
    let first = t.split_whitespace().next().unwrap_or("");
    matches!(first, "fn" | "if" | "while" | "for" | "struct" | "impl" | "try" | "match")
        || t.contains("= match ")
        || (t.contains("fn(") && t.trim_end().ends_with(')'))
}

pub(super) fn repl() -> i32 {
    println!("Korr {} REPL. Type 'exit' to quit; end a multi-line block with an empty line.", VERSION);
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

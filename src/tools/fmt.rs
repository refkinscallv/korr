//! `korr fmt`: one official layout for Korr code.
//!
//! The formatter is deliberately conservative. It changes layout only:
//!
//! * indentation becomes 4 spaces per block level (block structure is taken
//!   from the original indentation, exactly as the lexer reads it), and lines
//!   inside open brackets are indented one level per bracket;
//! * trailing spaces are removed, at most two blank lines are kept in a row,
//!   and the file ends with one newline;
//! * one space after commas, and around `=`, `==`, `!=`, `<=`, `>=`, `+=`,
//!   `-=`, `*=`, `/=`, `%=`, `=>`, `->`, `|>` and `??`.
//!
//! Strings (including multi-line `"""` strings), comments and the spacing
//! before a trailing comment are never touched. As a safety net, the token
//! stream of the result must equal the token stream of the input; otherwise
//! the file is left unchanged and an error is reported.

use crate::syntax::lexer::{TPart, Tok, Token, tokenize};

#[derive(Clone, Copy, PartialEq)]
enum Str {
    /// `"..."` or `html"..."`; the brace depth of an interpolation.
    Double(usize),
    /// `'...'` (raw, no escapes, no interpolation)
    Single,
    /// `"""..."""`
    Triple,
}

/// Scanner state carried from one line to the next.
#[derive(Default)]
struct State {
    string: Option<Str>,
    block_comment: bool,
    brackets: usize,
    /// bracket depth saved by each open multi-line lambda (innermost last)
    saved: Vec<usize>,
    /// lambdas closed by a bracket on the current line (as the lexer does)
    closed: usize,
}

/// A piece of a line: code (may be re-spaced) or verbatim text.
enum Piece {
    Code(String),
    Verbatim(String),
}

/// Splits one line into code and verbatim pieces and updates the state.
fn scan(line: &str, st: &mut State) -> Vec<Piece> {
    let chars: Vec<char> = line.chars().collect();
    let mut pieces = Vec::new();
    let mut code = String::new();
    let mut verb = String::new();
    let mut i = 0;
    let flush_code = |code: &mut String, pieces: &mut Vec<Piece>| {
        if !code.is_empty() {
            pieces.push(Piece::Code(std::mem::take(code)));
        }
    };
    let flush_verb = |verb: &mut String, pieces: &mut Vec<Piece>| {
        if !verb.is_empty() {
            pieces.push(Piece::Verbatim(std::mem::take(verb)));
        }
    };
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if st.block_comment {
            verb.push(c);
            if c == '*' && next == Some('/') {
                verb.push('/');
                i += 2;
                st.block_comment = false;
                flush_verb(&mut verb, &mut pieces);
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(s) = st.string {
            verb.push(c);
            match s {
                Str::Triple => {
                    if c == '"' && next == Some('"') && chars.get(i + 2) == Some(&'"') {
                        verb.push_str("\"\"");
                        i += 3;
                        st.string = None;
                        flush_verb(&mut verb, &mut pieces);
                        continue;
                    }
                }
                Str::Single => {
                    if c == '\'' {
                        st.string = None;
                        flush_verb(&mut verb, &mut pieces);
                    }
                }
                Str::Double(depth) => {
                    if c == '\\' && depth == 0 {
                        if let Some(n) = next {
                            verb.push(n);
                            i += 2;
                            continue;
                        }
                    } else if c == '{' && depth == 0 && next == Some('{') {
                        verb.push('{');
                        i += 2;
                        continue;
                    } else if c == '{' {
                        st.string = Some(Str::Double(depth + 1));
                    } else if c == '}' && depth > 0 {
                        st.string = Some(Str::Double(depth - 1));
                    } else if c == '"' && depth == 0 {
                        st.string = None;
                        flush_verb(&mut verb, &mut pieces);
                    } else if c == '"' && depth > 0 {
                        // a string inside an interpolation: copy it whole
                        i += 1;
                        while i < chars.len() && chars[i] != '"' {
                            verb.push(chars[i]);
                            i += 1;
                        }
                        if i < chars.len() {
                            verb.push('"');
                        }
                    }
                }
            }
            i += 1;
            continue;
        }
        // code
        if c == '/' && next == Some('/') {
            flush_code(&mut code, &mut pieces);
            pieces.push(Piece::Verbatim(chars[i..].iter().collect()));
            return pieces;
        }
        if c == '/' && next == Some('*') {
            flush_code(&mut code, &mut pieces);
            verb.push_str("/*");
            i += 2;
            st.block_comment = true;
            continue;
        }
        if c == '"' {
            flush_code(&mut code, &mut pieces);
            if next == Some('"') && chars.get(i + 2) == Some(&'"') {
                verb.push_str("\"\"\"");
                i += 3;
                st.string = Some(Str::Triple);
            } else {
                verb.push('"');
                i += 1;
                st.string = Some(Str::Double(0));
            }
            continue;
        }
        if c == '\'' {
            flush_code(&mut code, &mut pieces);
            verb.push('\'');
            i += 1;
            st.string = Some(Str::Single);
            continue;
        }
        match c {
            '(' | '[' | '{' => st.brackets += 1,
            ')' | ']' | '}' => {
                if st.brackets == 0 {
                    // a closing bracket inside a lambda body ends the lambda
                    if let Some(saved) = st.saved.pop() {
                        st.brackets = saved;
                        st.closed += 1;
                    }
                }
                st.brackets = st.brackets.saturating_sub(1);
            }
            _ => {}
        }
        code.push(c);
        i += 1;
    }
    flush_code(&mut code, &mut pieces);
    flush_verb(&mut verb, &mut pieces);
    pieces
}

const SPACED: [&str; 14] = ["==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "%=", "=>", "->", "|>", "??", "="];

/// Re-spaces commas and the operators in `SPACED` inside a code piece.
/// `first`: the piece starts the line (a leading operator such as a `|>`
/// continuation gets no space before it); `last`: nothing follows on the line.
fn space_code(code: &str, first: bool, last: bool) -> String {
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len() + 8);
    let mut i = 0;
    let trim_end = |out: &mut String| {
        while out.ends_with(' ') {
            out.pop();
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if c == ',' {
            trim_end(&mut out);
            out.push(',');
            i += 1;
            while i < chars.len() && chars[i] == ' ' {
                i += 1;
            }
            let closer = chars.get(i).is_some_and(|n| matches!(n, ')' | ']' | '}'));
            if (i < chars.len() && !closer) || (i == chars.len() && !last) {
                out.push(' ');
            }
            continue;
        }
        // `..=` (inclusive range) and `**` are not touched
        if c == '.' && chars.get(i + 1) == Some(&'.') {
            out.push_str("..");
            i += 2;
            if chars.get(i) == Some(&'=') {
                out.push('=');
                i += 1;
            }
            continue;
        }
        let op = SPACED.iter().find(|op| {
            let n = op.chars().count();
            i + n <= chars.len() && chars[i..i + n].iter().copied().eq(op.chars())
        });
        if let Some(op) = op {
            // `=` that is part of a longer operator was matched above; a lone `=`
            // after `<`, `>`, `!`, `+`, ... cannot reach here.
            let line_start = first && out.trim_end().is_empty();
            trim_end(&mut out);
            if !line_start {
                out.push(' ');
            }
            out.push_str(op);
            i += op.chars().count();
            while i < chars.len() && chars[i] == ' ' {
                i += 1;
            }
            if i < chars.len() || !last {
                out.push(' ');
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn indent_width(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// Does this line (code only) end with a lambda header `fn(...)`, optionally
/// followed by `-> T`? Inside brackets the lexer then reads an indented block.
fn ends_with_lambda_header(code: &str) -> bool {
    let mut t = code.trim_end();
    if let Some(pos) = t.rfind("->") {
        let ty = t[pos + 2..].trim().trim_start_matches('?');
        if !ty.is_empty() && ty.chars().all(|c| c.is_alphanumeric() || c == '_') {
            t = t[..pos].trim_end();
        }
    }
    if !t.ends_with(')') {
        return false;
    }
    let bytes = t.as_bytes();
    let mut depth = 0i32;
    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    let before = t[..i].trim_end();
                    return before.ends_with("fn")
                        && !before[..before.len() - 2].ends_with(|c: char| c.is_alphanumeric() || c == '_');
                }
            }
            _ => {}
        }
    }
    false
}

/// One indentation context: the top level, or the body of a multi-line lambda
/// written inside brackets.
struct Frame {
    /// original indentation widths of the open blocks; `[0]` is the frame's base
    stack: Vec<usize>,
    /// formatted level of the frame's base
    base_level: usize,
    /// level of the statement whose brackets are open
    statement_level: usize,
}

/// Formats Korr source. Errors when the source has a syntax error or when the
/// result would not have the same tokens.
pub fn format_source(src: &str) -> Result<String, String> {
    let before = tokenize(src).map_err(|e| format!("line {}: {}", e.line, e.message))?;
    let mut out: Vec<String> = Vec::new();
    let mut st = State::default();
    let mut frames = vec![Frame { stack: vec![0], base_level: 0, statement_level: 0 }];
    let lines: Vec<&str> = src.lines().collect();
    for (index, raw) in lines.iter().enumerate() {
        let line = raw.trim_end_matches(['\r']);
        if st.string.is_some() || st.block_comment {
            // inside a multi-line string or comment: keep the line as it is
            scan(line, &mut st);
            out.push(line.to_string());
            continue;
        }
        let content = line.trim_start();
        if content.is_empty() {
            out.push(String::new());
            continue;
        }
        let width = indent_width(line);
        let is_comment = content.starts_with("//") || content.starts_with("/*");
        // a line at or left of a lambda's header line ends that lambda
        // (such a line must stay at or left of the header, or the lambda would continue)
        let mut closed_at: Option<usize> = None;
        while st.brackets == 0 && frames.len() > 1 && !is_comment && width <= frames.last().unwrap().stack[0] {
            let f = frames.pop().unwrap();
            closed_at = Some(f.base_level);
            st.brackets = st.saved.pop().unwrap_or(0);
        }
        let frame = frames.last_mut().unwrap();
        let level = if let Some(header_level) = closed_at {
            header_level
        } else if st.brackets > 0 {
            let closes = content.starts_with([')', ']', '}']);
            frame.statement_level + st.brackets - usize::from(closes)
        } else if is_comment {
            // Comments do not open or close blocks. A comment as deep as the next
            // line of code belongs to it (e.g. the first line of a function body).
            let next = lines[index + 1..]
                .iter()
                .map(|l| l.trim_start())
                .zip(lines[index + 1..].iter())
                .find(|(t, _)| !t.is_empty() && !t.starts_with("//") && !t.starts_with("/*"));
            match next {
                Some((_, l)) if indent_width(l) <= width => {
                    let w = indent_width(l);
                    let kept = frame.stack.iter().take_while(|x| **x <= w).count().max(1);
                    let deeper = w > frame.stack[kept - 1];
                    frame.base_level + kept - 1 + usize::from(deeper)
                }
                _ => frame.base_level + frame.stack.iter().filter(|w| **w <= width).count().saturating_sub(1),
            }
        } else {
            while frame.stack.len() > 1 && width < *frame.stack.last().unwrap() {
                frame.stack.pop();
            }
            if width > *frame.stack.last().unwrap() {
                frame.stack.push(width);
            }
            frame.statement_level = frame.base_level + frame.stack.len() - 1;
            frame.statement_level
        };
        st.closed = 0;
        let pieces = scan(content, &mut st);
        for _ in 0..st.closed {
            if frames.len() > 1 {
                frames.pop();
            }
        }
        let count = pieces.len();
        let mut text = String::new();
        let mut code_only = String::new();
        for (n, p) in pieces.into_iter().enumerate() {
            match p {
                Piece::Code(c) => {
                    let spaced = space_code(&c, n == 0, n + 1 == count);
                    code_only.push_str(&spaced);
                    text.push_str(&spaced);
                }
                Piece::Verbatim(v) => {
                    if !v.starts_with("//") && !v.starts_with("/*") {
                        code_only.push_str("\"\"");
                    }
                    text.push_str(&v);
                }
            }
        }
        out.push(format!("{}{}", "    ".repeat(level), text.trim_end()));
        if st.brackets > 0 && st.string.is_none() && ends_with_lambda_header(&code_only) {
            // the lambda's body follows as an indented block
            frames.push(Frame { stack: vec![width], base_level: level, statement_level: level });
            st.saved.push(st.brackets);
            st.brackets = 0;
        }
    }
    // blank lines: none at the start or end, at most two in a row
    let mut result = String::with_capacity(src.len());
    let mut blanks = 0;
    for l in out.iter().skip_while(|l| l.is_empty()) {
        if l.is_empty() {
            blanks += 1;
            if blanks > 2 {
                continue;
            }
        } else {
            for _ in 0..blanks.min(2) {
                result.push('\n');
            }
            blanks = 0;
            result.push_str(l);
            result.push('\n');
            continue;
        }
    }
    let after = tokenize(&result).map_err(|e| format!("internal error at line {}: {}", e.line, e.message))?;
    if !same_tokens(&before, &after) {
        return Err("the formatted code would differ from the original; file left unchanged \
                    (please report this with the file)"
            .into());
    }
    Ok(result)
}

/// Token equality ignoring line numbers.
fn same_tokens(a: &[Token], b: &[Token]) -> bool {
    fn key(t: &Tok) -> String {
        match t {
            Tok::Template(parts, html) => {
                let p: Vec<String> = parts
                    .iter()
                    .map(|p| match p {
                        TPart::Lit(s) => format!("L{s}"),
                        TPart::Code(c, _) => format!("C{}", c.trim()),
                    })
                    .collect();
                format!("T{html}{p:?}")
            }
            other => format!("{other:?}"),
        }
    }
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| key(&x.tok) == key(&y.tok))
}

/// `korr fmt [--check] [paths...]`, or `korr fmt -` (stdin to stdout).
pub fn main(args: &[String]) -> i32 {
    let check = args.iter().any(|a| a == "--check");
    let paths: Vec<&String> = args.iter().filter(|a| *a != "--check").collect();
    if paths.len() == 1 && paths[0] == "-" {
        let mut src = String::new();
        if std::io::Read::read_to_string(&mut std::io::stdin(), &mut src).is_err() {
            eprintln!("error: cannot read standard input");
            return 2;
        }
        return match format_source(&src) {
            Ok(f) => {
                print!("{f}");
                0
            }
            Err(e) => {
                eprintln!("error: {e}");
                1
            }
        };
    }
    let mut files = Vec::new();
    let roots: Vec<String> =
        if paths.is_empty() { vec![".".into()] } else { paths.iter().map(|s| s.to_string()).collect() };
    for r in &roots {
        collect(std::path::Path::new(r), &mut files);
    }
    let (mut changed, mut failed) = (0, 0);
    for f in &files {
        let Ok(src) = std::fs::read_to_string(f) else {
            eprintln!("error: cannot read {}", f.display());
            failed += 1;
            continue;
        };
        match format_source(&src) {
            Ok(formatted) if formatted == src => {}
            Ok(formatted) => {
                changed += 1;
                if check {
                    println!("would reformat {}", f.display());
                } else if let Err(e) = std::fs::write(f, formatted) {
                    eprintln!("error: cannot write {}: {}", f.display(), e);
                    failed += 1;
                } else {
                    println!("formatted {}", f.display());
                }
            }
            Err(e) => {
                eprintln!("error: {}: {}", f.display(), e);
                failed += 1;
            }
        }
    }
    if failed > 0 {
        1
    } else if check && changed > 0 {
        println!("{changed} file(s) need formatting (run: korr fmt)");
        1
    } else {
        if !check && changed == 0 {
            println!("{} file(s) already formatted", files.len());
        }
        0
    }
}

fn collect(p: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    if p.is_file() {
        if p.extension().is_some_and(|e| e == "krr") {
            out.push(p.to_path_buf());
        }
        return;
    }
    let Ok(rd) = std::fs::read_dir(p) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for e in entries {
        let name = e.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if e.is_dir() && (name.starts_with('.') || name == "korr_modules" || name == "target" || name == "node_modules")
        {
            continue;
        }
        collect(&e, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        let src = "fn f(a,b=1)\n  let x=a+b\n  if x==2\n      return [1,2 ,3]\n  return x\n\n\n\n\nprint(f(1))   // keep this comment\n";
        let out = format_source(src).unwrap();
        assert_eq!(
            out,
            "fn f(a, b = 1)\n    let x = a+b\n    if x == 2\n        return [1, 2, 3]\n    return x\n\n\nprint(f(1))   // keep this comment\n"
        );
        assert_eq!(format_source(&out).unwrap(), out, "idempotent");
    }

    #[test]
    fn strings_and_continuations_are_kept() {
        let src = "let s = \"a,b=c {x==1}\"\nlet t = \"\"\"\n   keep   this ,\n\"\"\"\nlet xs = [\n1,\n  2,\n]\n";
        let out = format_source(src).unwrap();
        assert_eq!(
            out,
            "let s = \"a,b=c {x==1}\"\nlet t = \"\"\"\n   keep   this ,\n\"\"\"\nlet xs = [\n    1,\n    2,\n]\n"
        );
    }

    #[test]
    fn ranges_are_not_split() {
        assert_eq!(format_source("for i in 1..=3\n  print(i)\n").unwrap(), "for i in 1..=3\n    print(i)\n");
        assert_eq!(format_source("f(a,\"b\")==\"c\"\n").unwrap(), "f(a, \"b\") == \"c\"\n");
        assert_eq!(format_source("let y = xs\n    |> sum()\n").unwrap(), "let y = xs\n    |> sum()\n");
    }

    #[test]
    fn lambdas_inside_calls() {
        let src = "run(\"x\", fn()\n  let s = 0\n  for i in 0..3\n        s += i\n  return s\n)\nprint(1)\n";
        assert_eq!(
            format_source(src).unwrap(),
            "run(\"x\", fn()\n    let s = 0\n    for i in 0..3\n        s += i\n    return s\n)\nprint(1)\n"
        );
        let same_line = "let xs = items.map(fn(item)\n    return item * 2)\nprint(xs)\n";
        assert_eq!(format_source(same_line).unwrap(), same_line);
        let comment = "fn f(x)\n    // first line of the body\n    return x\n";
        assert_eq!(format_source(comment).unwrap(), comment);
        let trailing = "let t = xs.reduce(fn(acc, n)\n    return acc + n\n, 0)\n";
        assert_eq!(format_source(trailing).unwrap(), trailing);
    }
}

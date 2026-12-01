//! Building blocks for command-line programs: `cli.parse` (arguments and
//! options with generated help), `term` (colors and terminal facts) and the
//! `fs.walk` / `fs.glob` helpers.

use std::io::{IsTerminal, Write};

use super::{arity, make_module, str_arg};
use crate::runtime::interp::{Interp, R, rt, rt_hint, type_error};
use crate::runtime::value::{Map, Value};

// ---------- cli.parse ----------

#[derive(Clone, Copy, PartialEq)]
enum OptType {
    Bool,
    Str,
    Int,
    Float,
}

struct OptSpec {
    name: String,
    short: Option<char>,
    ty: OptType,
    default: Value,
    required: bool,
    help: String,
}

struct ArgSpec {
    name: String,
    optional: bool,
    rest: bool,
}

struct Spec {
    name: String,
    about: String,
    options: Vec<OptSpec>,
    args: Vec<ArgSpec>,
    exit: bool,
}

fn get<'a>(m: &'a Map, k: &str) -> Option<&'a Value> {
    m.get(k).filter(|v| !matches!(v, Value::Null))
}

fn read_spec(v: &Value, default_name: &str) -> R<Spec> {
    let Value::Map(m) = v else {
        return Err(type_error("cli.parse() needs a map: { options: {...}, args: [...] }"));
    };
    let m = m.borrow();
    let mut options = Vec::new();
    if let Some(Value::Map(opts)) = get(&m, "options") {
        for (name, o) in opts.borrow().iter() {
            let o = match o {
                Value::Map(o) => o.borrow().clone(),
                Value::Str(help) => {
                    let mut x = Map::new();
                    x.set("help", Value::Str(help.clone()));
                    x
                }
                _ => return Err(type_error(format!("cli.parse: option '{}' must be a map or a help string", name))),
            };
            let ty = match get(&o, "type").map(|v| v.to_display()).as_deref() {
                None | Some("bool") => OptType::Bool,
                Some("str") => OptType::Str,
                Some("int") => OptType::Int,
                Some("float") => OptType::Float,
                Some(t) => {
                    return Err(type_error(format!(
                        "cli.parse: option '{}' has unknown type '{}' (bool, str, int, float)",
                        name, t
                    )));
                }
            };
            let short = match get(&o, "short").map(|v| v.to_display()) {
                Some(s) if s.chars().count() == 1 => s.chars().next(),
                Some(s) => {
                    return Err(type_error(format!(
                        "cli.parse: short name '{}' of '{}' must be one character",
                        s, name
                    )));
                }
                None => None,
            };
            let default = match get(&o, "default") {
                Some(v) => v.clone(),
                None if ty == OptType::Bool => Value::Bool(false),
                None => Value::Null,
            };
            options.push(OptSpec {
                name: name.to_string(),
                short,
                ty,
                default,
                required: get(&o, "required").is_some_and(|v| v.truthy()),
                help: get(&o, "help").map(|v| v.to_display()).unwrap_or_default(),
            });
        }
    }
    let mut args = Vec::new();
    if let Some(Value::Array(list)) = get(&m, "args") {
        for a in list.borrow().iter() {
            let s = a.to_display();
            let (rest, s) = match s.strip_suffix("...") {
                Some(n) => (true, n.to_string()),
                None => (false, s),
            };
            let (optional, s) = match s.strip_suffix('?') {
                Some(n) => (true, n.to_string()),
                None => (false, s),
            };
            args.push(ArgSpec { name: s, optional: optional || rest, rest });
        }
    }
    Ok(Spec {
        name: get(&m, "name").map(|v| v.to_display()).unwrap_or_else(|| default_name.to_string()),
        about: get(&m, "about").map(|v| v.to_display()).unwrap_or_default(),
        options,
        args,
        exit: get(&m, "exit").map(|v| v.truthy()).unwrap_or(true),
    })
}

fn usage(s: &Spec) -> String {
    let mut out = String::new();
    if !s.about.is_empty() {
        out.push_str(&s.about);
        out.push_str("\n\n");
    }
    out.push_str("Usage: ");
    out.push_str(&s.name);
    if !s.options.is_empty() {
        out.push_str(" [options]");
    }
    for a in &s.args {
        let n = if a.rest { format!("{}...", a.name) } else { a.name.clone() };
        out.push_str(&if a.optional { format!(" [{}]", n) } else { format!(" <{}>", n) });
    }
    out.push_str("\n\nOptions:\n");
    let mut rows: Vec<(String, String)> = s
        .options
        .iter()
        .map(|o| {
            let value = match o.ty {
                OptType::Bool => String::new(),
                OptType::Str => " <text>".into(),
                OptType::Int => " <int>".into(),
                OptType::Float => " <number>".into(),
            };
            let flag = match o.short {
                Some(c) => format!("-{}, --{}{}", c, o.name.replace('_', "-"), value),
                None => format!("    --{}{}", o.name.replace('_', "-"), value),
            };
            let mut help = o.help.clone();
            if o.required {
                help.push_str(" (required)");
            } else if o.ty != OptType::Bool && !matches!(o.default, Value::Null) {
                help.push_str(&format!(" (default: {})", o.default.to_display()));
            }
            (flag, help)
        })
        .collect();
    rows.push(("-h, --help".into(), "show this help".into()));
    let width = rows.iter().map(|(f, _)| f.len()).max().unwrap_or(0);
    for (f, h) in rows {
        out.push_str(&format!("  {:width$}  {}\n", f, h, width = width));
    }
    out
}

fn convert(o: &OptSpec, raw: &str) -> Result<Value, String> {
    match o.ty {
        OptType::Bool => Ok(Value::Bool(true)),
        OptType::Str => Ok(Value::str(raw)),
        OptType::Int => raw
            .parse::<i64>()
            .map(Value::Int)
            .map_err(|_| format!("--{} expects a whole number, got '{}'", o.name, raw)),
        OptType::Float => raw
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(Value::Float)
            .ok_or_else(|| format!("--{} expects a number, got '{}'", o.name, raw)),
    }
}

/// Parses `argv` against the spec. Ok(None) means `--help` was given.
fn parse_args(s: &Spec, argv: &[String]) -> Result<Option<Map>, String> {
    let mut values: Vec<Option<Value>> = vec![None; s.options.len()];
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0;
    let mut only_positional = false;
    let find_long = |name: &str| s.options.iter().position(|o| o.name == name || o.name.replace('_', "-") == name);
    while i < argv.len() {
        let a = &argv[i];
        i += 1;
        if only_positional || a == "-" || !a.starts_with('-') {
            positional.push(a.clone());
            continue;
        }
        if a == "--" {
            only_positional = true;
            continue;
        }
        if a == "-h" || a == "--help" {
            return Ok(None);
        }
        if let Some(long) = a.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            };
            let k = find_long(name).ok_or_else(|| format!("unknown option --{}", name))?;
            let o = &s.options[k];
            let raw = match (o.ty, inline) {
                (OptType::Bool, None) => String::new(),
                (OptType::Bool, Some(_)) => return Err(format!("--{} does not take a value", o.name)),
                (_, Some(v)) => v,
                (_, None) => {
                    let v = argv.get(i).cloned().ok_or_else(|| format!("--{} needs a value", o.name))?;
                    i += 1;
                    v
                }
            };
            values[k] = Some(convert(o, &raw)?);
            continue;
        }
        // short options: -v, -vq (several flags), -n 5, -n5
        let chars: Vec<char> = a[1..].chars().collect();
        let mut j = 0;
        while j < chars.len() {
            let c = chars[j];
            let k =
                s.options.iter().position(|o| o.short == Some(c)).ok_or_else(|| format!("unknown option -{}", c))?;
            let o = &s.options[k];
            if o.ty == OptType::Bool {
                values[k] = Some(Value::Bool(true));
                j += 1;
                continue;
            }
            let rest: String = chars[j + 1..].iter().collect();
            let raw = if !rest.is_empty() {
                rest
            } else {
                let v = argv.get(i).cloned().ok_or_else(|| format!("-{} needs a value", c))?;
                i += 1;
                v
            };
            values[k] = Some(convert(o, &raw)?);
            break;
        }
    }
    let mut out = Map::new();
    for (o, v) in s.options.iter().zip(values) {
        match v {
            Some(v) => out.set(&o.name, v),
            None if o.required => return Err(format!("missing required option --{}", o.name.replace('_', "-"))),
            None => out.set(&o.name, o.default.clone()),
        }
    }
    let mut pos = positional.into_iter();
    for a in &s.args {
        if a.rest {
            out.set(&a.name, Value::array(pos.by_ref().map(Value::string).collect()));
            continue;
        }
        match pos.next() {
            Some(p) => out.set(&a.name, Value::string(p)),
            None if a.optional => out.set(&a.name, Value::Null),
            None => return Err(format!("missing argument <{}>", a.name)),
        }
    }
    if let Some(extra) = pos.next() {
        return Err(format!("unexpected argument '{}'", extra));
    }
    Ok(Some(out))
}

pub fn cli_module() -> Value {
    make_module(vec![
        (
            "parse",
            Value::native("cli.parse", |it: &mut Interp, args| {
                arity("cli.parse", &args, 1, 2)?;
                let script = it.files.first().map(|f| f.to_string()).unwrap_or_default();
                let default_name = std::path::Path::new(&script)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "program".into());
                let spec = read_spec(&args[0], &default_name)?;
                let argv: Vec<String> = match args.get(1) {
                    Some(Value::Array(a)) => a.borrow().iter().map(|v| v.to_display()).collect(),
                    Some(Value::Null) | None => it.script_args.clone(),
                    Some(_) => return Err(type_error("cli.parse: the second argument must be an array of strings")),
                };
                match parse_args(&spec, &argv) {
                    Ok(Some(m)) => Ok(Value::map(m)),
                    Ok(None) if spec.exit => {
                        print!("{}", usage(&spec));
                        let _ = std::io::stdout().flush();
                        std::process::exit(0);
                    }
                    Ok(None) => {
                        let mut m = Map::new();
                        m.set("help", Value::string(usage(&spec)));
                        Ok(Value::map(m))
                    }
                    Err(msg) if spec.exit => {
                        let _ = std::io::stdout().flush();
                        eprintln!("error: {}\n\n{}", msg, usage(&spec));
                        std::process::exit(2);
                    }
                    Err(msg) => Err(rt_hint("UsageError", msg, format!("run {} --help", spec.name))),
                }
            }),
        ),
        (
            "usage",
            Value::native("cli.usage", |it: &mut Interp, args| {
                arity("cli.usage", &args, 1, 1)?;
                let script = it.files.first().map(|f| f.to_string()).unwrap_or_default();
                let name = std::path::Path::new(&script)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                Ok(Value::string(usage(&read_spec(&args[0], &name)?)))
            }),
        ),
    ])
}

// ---------- term ----------

/// Colors are used when stdout is a terminal and NO_COLOR is not set, or
/// when FORCE_COLOR is set.
fn colors_on() -> bool {
    if std::env::var_os("FORCE_COLOR").is_some_and(|v| !v.is_empty()) {
        return true;
    }
    std::env::var_os("NO_COLOR").is_none() && std::io::stdout().is_terminal()
}

fn style(code: &str, args: &[Value], name: &str) -> R<Value> {
    arity(name, args, 1, 1)?;
    let text = args[0].to_display();
    Ok(Value::string(if colors_on() { format!("\x1b[{}m{}\x1b[0m", code, text) } else { text }))
}

pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

pub fn term_module() -> Value {
    let colors: [(&str, &str); 9] = [
        ("black", "30"),
        ("red", "31"),
        ("green", "32"),
        ("yellow", "33"),
        ("blue", "34"),
        ("magenta", "35"),
        ("cyan", "36"),
        ("white", "37"),
        ("gray", "90"),
    ];
    let mut items: Vec<(&str, Value)> = vec![
        ("bold", Value::native("term.bold", |_, args| style("1", &args, "term.bold"))),
        ("dim", Value::native("term.dim", |_, args| style("2", &args, "term.dim"))),
        ("italic", Value::native("term.italic", |_, args| style("3", &args, "term.italic"))),
        ("underline", Value::native("term.underline", |_, args| style("4", &args, "term.underline"))),
        (
            "color",
            Value::native("term.color", move |_, args| {
                arity("term.color", &args, 2, 2)?;
                let name = str_arg("term.color", &args, 1)?;
                let code = colors.iter().find(|(n, _)| *n == name.as_str()).map(|(_, c)| *c).ok_or_else(|| {
                    rt_hint(
                        "ValueError",
                        format!("Unknown color '{}'", name),
                        "black, red, green, yellow, blue, magenta, cyan, white, gray",
                    )
                })?;
                style(code, &args[..1], "term.color")
            }),
        ),
        (
            "strip",
            Value::native("term.strip", |_, args| {
                arity("term.strip", &args, 1, 1)?;
                Ok(Value::string(strip_ansi(&args[0].to_display())))
            }),
        ),
        ("is_tty", Value::native("term.is_tty", |_, _| Ok(Value::Bool(std::io::stdout().is_terminal())))),
        ("colors", Value::native("term.colors", |_, _| Ok(Value::Bool(colors_on())))),
        (
            "width",
            Value::native("term.width", |_, _| {
                let w = std::env::var("COLUMNS").ok().and_then(|c| c.trim().parse::<i64>().ok()).filter(|w| *w > 0);
                Ok(Value::Int(w.unwrap_or(80)))
            }),
        ),
    ];
    for (name, code) in colors {
        let fname: &'static str = Box::leak(format!("term.{}", name).into_boxed_str());
        items.push((name, Value::native(fname, move |_, args| style(code, &args, fname))));
    }
    make_module(items)
}

// ---------- fs.walk / fs.glob ----------

/// Files below `root` (relative paths with `/`), sorted; hidden entries and
/// symbolic links to folders are skipped.
pub fn walk(root: &str) -> R<Vec<String>> {
    fn visit(dir: &std::path::Path, prefix: &str, out: &mut Vec<String>, depth: usize) -> std::io::Result<()> {
        if depth > 64 {
            return Ok(());
        }
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let rel = if prefix.is_empty() { name.clone() } else { format!("{}/{}", prefix, name) };
            let ft = e.file_type()?;
            if ft.is_dir() {
                visit(&e.path(), &rel, out, depth + 1)?;
            } else if ft.is_file() {
                out.push(rel);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    visit(std::path::Path::new(root), "", &mut out, 0)
        .map_err(|e| rt("IOError", format!("Cannot list '{}': {}", root, e)))?;
    Ok(out)
}

/// Does `path` (with `/`) match `pattern` (`*`, `?` and `**` for any folders)?
pub fn glob_match(pattern: &str, path: &str) -> bool {
    fn seg(p: &[char], s: &[char]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some('*'), _) => seg(&p[1..], s) || (!s.is_empty() && seg(p, &s[1..])),
            (Some('?'), Some(_)) => seg(&p[1..], &s[1..]),
            (Some(a), Some(b)) if a == b => seg(&p[1..], &s[1..]),
            _ => false,
        }
    }
    fn parts(p: &[&str], s: &[&str]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(&"**"), _) => parts(&p[1..], s) || (!s.is_empty() && parts(p, &s[1..])),
            (Some(a), Some(b)) => {
                let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
                seg(&a, &b) && parts(&p[1..], &s[1..])
            }
            _ => false,
        }
    }
    let p: Vec<&str> = pattern.split('/').filter(|x| !x.is_empty() && *x != ".").collect();
    let s: Vec<&str> = path.split('/').filter(|x| !x.is_empty()).collect();
    parts(&p, &s)
}

/// `fs.glob("src/**/*.krr")`: matching files, relative to the folder the
/// pattern starts in (the part before the first wildcard).
pub fn glob(pattern: &str) -> R<Vec<String>> {
    let pattern = pattern.replace('\\', "/");
    let first_wild = pattern.find(['*', '?']).unwrap_or(pattern.len());
    let base = match pattern[..first_wild].rfind('/') {
        Some(i) => pattern[..i].to_string(),
        None => String::new(),
    };
    let root = if base.is_empty() { ".".to_string() } else { base.clone() };
    if !std::path::Path::new(&root).is_dir() {
        return Ok(Vec::new());
    }
    let rest = if base.is_empty() { pattern.as_str() } else { &pattern[base.len() + 1..] };
    Ok(walk(&root)?
        .into_iter()
        .filter(|f| glob_match(rest, f))
        .map(|f| if base.is_empty() { f } else { format!("{}/{}", base, f) })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        let src = r#"{"name":"todo","options":{"verbose":{"short":"v"},"limit":{"short":"n","type":"int","default":10},"out":{"type":"str"}},"args":["command","files..."]}"#;
        read_spec(&crate::stdlib::json::decode(src).unwrap(), "x").unwrap()
    }

    fn argv(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn error_of(r: Result<Option<Map>, String>) -> String {
        match r {
            Err(e) => e,
            Ok(_) => panic!("expected an error"),
        }
    }

    #[test]
    fn parses_options_and_arguments() {
        let m = parse_args(&spec(), &argv("add -v -n 3 --out=x.txt a.txt b.txt")).unwrap().unwrap();
        assert_eq!(
            Value::map(m).to_display(),
            r#"{ verbose: true, limit: 3, out: "x.txt", command: "add", files: ["a.txt", "b.txt"] }"#
        );
        let m = parse_args(&spec(), &argv("ls")).unwrap().unwrap();
        assert_eq!(Value::map(m).to_display(), r#"{ verbose: false, limit: 10, out: null, command: "ls", files: [] }"#);
        assert!(parse_args(&spec(), &argv("ls -vn5")).unwrap().is_some());
        assert!(parse_args(&spec(), &argv("--help")).unwrap().is_none());
        assert_eq!(error_of(parse_args(&spec(), &argv("ls -n x"))), "--limit expects a whole number, got 'x'");
        assert_eq!(error_of(parse_args(&spec(), &argv("ls --nope"))), "unknown option --nope");
        assert_eq!(error_of(parse_args(&spec(), &argv(""))), "missing argument <command>");
        assert!(usage(&spec()).contains("-n, --limit <int>"));
    }

    #[test]
    fn globs() {
        assert!(glob_match("**/*.krr", "a/b/c.krr"));
        assert!(glob_match("**/*.krr", "c.krr"));
        assert!(glob_match("src/*.rs", "src/main.rs"));
        assert!(!glob_match("src/*.rs", "src/a/main.rs"));
        assert!(glob_match("data/?.csv", "data/1.csv"));
        assert!(!glob_match("*.krr", "a.txt"));
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m"), "red");
    }
}

//! System modules: math, fs, os, time, encoding.

use std::io::Write;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{arity, int_arg, make_module, num_arg, opt_int, str_arg, to_int};
use crate::runtime::interp::{Interp, rt, rt_hint, type_error};
use crate::runtime::value::{Map, Value};

// ---------- math ----------

pub fn next_random(it: &Interp) -> u64 {
    // xorshift64*: fast, non-cryptographic. Use crypto.token() for secrets.
    let mut x = it.rng.get();
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    it.rng.set(x);
    x.wrapping_mul(0x2545F4914F6CDD1D)
}

fn f1(name: &'static str, f: fn(f64) -> f64) -> (&'static str, Value) {
    let short = name.trim_start_matches("math.");
    (
        short,
        Value::native(name, move |_, args| {
            arity(name, &args, 1, 1)?;
            Ok(Value::Float(f(num_arg(name, &args, 0)?)))
        }),
    )
}

fn minmax(name: &'static str, want_max: bool) -> Value {
    Value::native(name, move |_, args| {
        let items: Vec<Value> = match args.as_slice() {
            [Value::Array(a)] => a.borrow().clone(),
            _ => args.clone(),
        };
        if items.is_empty() {
            return Err(type_error(format!("{}() needs at least one value", name)));
        }
        let mut best = items[0].clone();
        for v in &items[1..] {
            let o = crate::runtime::interp::compare(v, &best)
                .ok_or_else(|| type_error(format!("{}() needs numbers", name)))?;
            if (want_max && o == std::cmp::Ordering::Greater) || (!want_max && o == std::cmp::Ordering::Less) {
                best = v.clone();
            }
        }
        Ok(best)
    })
}

pub fn math_module() -> Value {
    make_module(vec![
        ("pi", Value::Float(std::f64::consts::PI)),
        ("e", Value::Float(std::f64::consts::E)),
        ("inf", Value::Float(f64::INFINITY)),
        (
            "abs",
            Value::native("math.abs", |_, args| {
                arity("math.abs", &args, 1, 1)?;
                match &args[0] {
                    Value::Int(n) => {
                        n.checked_abs().map(Value::Int).ok_or_else(|| rt("OverflowError", "Integer overflow in abs()"))
                    }
                    Value::Float(f) => Ok(Value::Float(f.abs())),
                    v => Err(type_error(format!("math.abs() needs a number, got {}", v.type_name()))),
                }
            }),
        ),
        (
            "floor",
            Value::native("math.floor", |_, args| {
                Ok(Value::Int(to_int(&Value::Float(num_arg("math.floor", &args, 0)?.floor()))?))
            }),
        ),
        (
            "ceil",
            Value::native("math.ceil", |_, args| {
                Ok(Value::Int(to_int(&Value::Float(num_arg("math.ceil", &args, 0)?.ceil()))?))
            }),
        ),
        (
            "round",
            Value::native("math.round", |_, args| {
                arity("math.round", &args, 1, 2)?;
                let x = num_arg("math.round", &args, 0)?;
                let d = opt_int("math.round", &args, 1, 0)?;
                if d <= 0 {
                    Ok(Value::Int(to_int(&Value::Float(x.round()))?))
                } else {
                    let p = 10f64.powi(d.min(15) as i32);
                    Ok(Value::Float((x * p).round() / p))
                }
            }),
        ),
        (
            "div",
            Value::native("math.div", |_, args| {
                arity("math.div", &args, 2, 2)?;
                let a = int_arg("math.div", &args, 0)?;
                let b = int_arg("math.div", &args, 1)?;
                if b == 0 {
                    return Err(rt("ZeroDivisionError", "Division by zero"));
                }
                a.checked_div_euclid(b)
                    .map(Value::Int)
                    .ok_or_else(|| rt("OverflowError", "Integer overflow in math.div()"))
            }),
        ),
        f1("math.sqrt", f64::sqrt),
        f1("math.sin", f64::sin),
        f1("math.cos", f64::cos),
        f1("math.tan", f64::tan),
        f1("math.exp", f64::exp),
        f1("math.log10", f64::log10),
        f1("math.log2", f64::log2),
        (
            "log",
            Value::native("math.log", |_, args| {
                arity("math.log", &args, 1, 2)?;
                let x = num_arg("math.log", &args, 0)?;
                Ok(Value::Float(match args.get(1) {
                    Some(_) => x.log(num_arg("math.log", &args, 1)?),
                    None => x.ln(),
                }))
            }),
        ),
        (
            "pow",
            Value::native("math.pow", |it, args| {
                arity("math.pow", &args, 2, 2)?;
                it.binary(crate::syntax::ast::BinOp::Pow, args[0].clone(), args[1].clone())
            }),
        ),
        (
            "atan2",
            Value::native("math.atan2", |_, args| {
                arity("math.atan2", &args, 2, 2)?;
                Ok(Value::Float(num_arg("math.atan2", &args, 0)?.atan2(num_arg("math.atan2", &args, 1)?)))
            }),
        ),
        ("min", minmax("math.min", false)),
        ("max", minmax("math.max", true)),
        (
            "random",
            Value::native("math.random", |it, _| {
                Ok(Value::Float((next_random(it) >> 11) as f64 / (1u64 << 53) as f64))
            }),
        ),
        (
            "random_int",
            Value::native("math.random_int", |it, args| {
                arity("math.random_int", &args, 2, 2)?;
                let lo = int_arg("math.random_int", &args, 0)?;
                let hi = int_arg("math.random_int", &args, 1)?;
                if lo > hi {
                    return Err(rt("ValueError", "math.random_int(lo, hi) needs lo <= hi"));
                }
                let span = (hi as i128 - lo as i128 + 1) as u128;
                Ok(Value::Int((lo as i128 + (next_random(it) as u128 % span) as i128) as i64))
            }),
        ),
    ])
}

// ---------- fs ----------

fn io_err(op: &str, path: &str, e: std::io::Error) -> crate::runtime::interp::Flow {
    rt("IOError", format!("{} '{}': {}", op, path, e))
}

pub fn fs_module() -> Value {
    make_module(vec![
        (
            "walk",
            Value::native("fs.walk", |_, args| {
                arity("fs.walk", &args, 1, 1)?;
                let root = str_arg("fs.walk", &args, 0)?;
                Ok(Value::array(super::cli::walk(&root)?.into_iter().map(Value::string).collect()))
            }),
        ),
        (
            "glob",
            Value::native("fs.glob", |_, args| {
                arity("fs.glob", &args, 1, 1)?;
                let pattern = str_arg("fs.glob", &args, 0)?;
                Ok(Value::array(super::cli::glob(&pattern)?.into_iter().map(Value::string).collect()))
            }),
        ),
        (
            "read",
            Value::native("fs.read", |_, args| {
                arity("fs.read", &args, 1, 1)?;
                let p = str_arg("fs.read", &args, 0)?;
                std::fs::read_to_string(&*p).map(Value::string).map_err(|e| io_err("Cannot read", &p, e))
            }),
        ),
        (
            "write",
            Value::native("fs.write", |_, args| {
                arity("fs.write", &args, 2, 2)?;
                let p = str_arg("fs.write", &args, 0)?;
                std::fs::write(&*p, args[1].to_display()).map_err(|e| io_err("Cannot write", &p, e))?;
                Ok(Value::Null)
            }),
        ),
        (
            "append",
            Value::native("fs.append", |_, args| {
                arity("fs.append", &args, 2, 2)?;
                let p = str_arg("fs.append", &args, 0)?;
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&*p)
                    .map_err(|e| io_err("Cannot open", &p, e))?;
                f.write_all(args[1].to_display().as_bytes()).map_err(|e| io_err("Cannot write", &p, e))?;
                Ok(Value::Null)
            }),
        ),
        (
            "exists",
            Value::native("fs.exists", |_, args| {
                Ok(Value::Bool(std::path::Path::new(&*str_arg("fs.exists", &args, 0)?).exists()))
            }),
        ),
        (
            "is_file",
            Value::native("fs.is_file", |_, args| {
                Ok(Value::Bool(std::path::Path::new(&*str_arg("fs.is_file", &args, 0)?).is_file()))
            }),
        ),
        (
            "is_dir",
            Value::native("fs.is_dir", |_, args| {
                Ok(Value::Bool(std::path::Path::new(&*str_arg("fs.is_dir", &args, 0)?).is_dir()))
            }),
        ),
        (
            "list",
            Value::native("fs.list", |_, args| {
                let p = str_arg("fs.list", &args, 0)?;
                let mut names: Vec<String> = std::fs::read_dir(&*p)
                    .map_err(|e| io_err("Cannot list", &p, e))?
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .collect();
                names.sort();
                Ok(Value::array(names.into_iter().map(Value::string).collect()))
            }),
        ),
        (
            "mkdir",
            Value::native("fs.mkdir", |_, args| {
                let p = str_arg("fs.mkdir", &args, 0)?;
                std::fs::create_dir_all(&*p).map_err(|e| io_err("Cannot create directory", &p, e))?;
                Ok(Value::Null)
            }),
        ),
        (
            "remove",
            Value::native("fs.remove", |_, args| {
                let p = str_arg("fs.remove", &args, 0)?;
                let path = std::path::Path::new(&*p);
                let r = if path.is_dir() { std::fs::remove_dir(path) } else { std::fs::remove_file(path) };
                r.map_err(|e| io_err("Cannot remove", &p, e))?;
                Ok(Value::Null)
            }),
        ),
        (
            "copy",
            Value::native("fs.copy", |_, args| {
                arity("fs.copy", &args, 2, 2)?;
                let a = str_arg("fs.copy", &args, 0)?;
                let b = str_arg("fs.copy", &args, 1)?;
                std::fs::copy(&*a, &*b).map_err(|e| io_err("Cannot copy", &a, e))?;
                Ok(Value::Null)
            }),
        ),
        (
            "rename",
            Value::native("fs.rename", |_, args| {
                arity("fs.rename", &args, 2, 2)?;
                let a = str_arg("fs.rename", &args, 0)?;
                let b = str_arg("fs.rename", &args, 1)?;
                std::fs::rename(&*a, &*b).map_err(|e| io_err("Cannot rename", &a, e))?;
                Ok(Value::Null)
            }),
        ),
        (
            "size",
            Value::native("fs.size", |_, args| {
                let p = str_arg("fs.size", &args, 0)?;
                let m = std::fs::metadata(&*p).map_err(|e| io_err("Cannot stat", &p, e))?;
                Ok(Value::Int(m.len() as i64))
            }),
        ),
    ])
}

// ---------- os ----------

pub fn os_module() -> Value {
    make_module(vec![
        (
            "args",
            Value::native("os.args", |it, _| Ok(Value::array(it.script_args.iter().map(|s| Value::str(s)).collect()))),
        ),
        (
            "env",
            Value::native("os.env", |it, args| {
                // Real environment variables win over values loaded from a .env file.
                arity("os.env", &args, 1, 2)?;
                let k = str_arg("os.env", &args, 0)?;
                Ok(match std::env::var(&*k) {
                    Ok(v) => Value::string(v),
                    Err(_) => match it.dotenv.get(&*k) {
                        Some(v) => Value::str(v),
                        None => args.get(1).cloned().unwrap_or(Value::Null),
                    },
                })
            }),
        ),
        (
            "load_env",
            Value::native("os.load_env", |it, args| {
                arity("os.load_env", &args, 0, 1)?;
                let path = match args.first() {
                    Some(_) => str_arg("os.load_env", &args, 0)?.to_string(),
                    None => ".env".to_string(),
                };
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| rt("IOError", format!("Cannot read '{}': {}", path, e)))?;
                let mut loaded = Map::new();
                for (k, v) in parse_dotenv(&text) {
                    loaded.set(&k, Value::str(&v));
                    it.dotenv.insert(k, v);
                }
                Ok(Value::map(loaded))
            }),
        ),
        (
            "cwd",
            Value::native("os.cwd", |_, _| {
                Ok(Value::string(std::env::current_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()))
            }),
        ),
        ("platform", Value::str(std::env::consts::OS)),
        ("is_main", Value::native("os.is_main", |it, _| Ok(Value::Bool(it.files.len() <= 1)))),
        (
            "exit",
            Value::native("os.exit", |_, args| {
                let code = opt_int("os.exit", &args, 0, 0)?;
                let _ = std::io::stdout().flush();
                std::process::exit(code as i32);
            }),
        ),
        (
            "exec",
            Value::native("os.exec", |_, args| {
                // Runs a program directly (no shell), so arguments can never be
                // interpreted as shell syntax; this prevents command injection.
                arity("os.exec", &args, 1, 2)?;
                let cmd = str_arg("os.exec", &args, 0)?;
                let mut argv: Vec<String> = Vec::new();
                match args.get(1) {
                    None | Some(Value::Null) => {}
                    Some(Value::Array(a)) => {
                        for v in a.borrow().iter() {
                            argv.push(v.to_display());
                        }
                    }
                    Some(v) => {
                        return Err(type_error(format!("os.exec() arguments must be an array, got {}", v.type_name())));
                    }
                }
                let out = std::process::Command::new(&*cmd).args(&argv).output().map_err(|e| {
                    rt_hint(
                        "OSError",
                        format!("Cannot run '{}': {}", cmd, e),
                        "os.exec(\"ls\", [\"-la\"]): the program must be on PATH",
                    )
                })?;
                let mut m = Map::new();
                m.set("code", Value::Int(out.status.code().unwrap_or(-1) as i64));
                m.set("ok", Value::Bool(out.status.success()));
                m.set("stdout", Value::string(String::from_utf8_lossy(&out.stdout).to_string()));
                m.set("stderr", Value::string(String::from_utf8_lossy(&out.stderr).to_string()));
                Ok(Value::map(m))
            }),
        ),
    ])
}

/// Parses KEY=VALUE lines (supports comments, `export`, '...' and "..." quoting).
pub fn parse_dotenv(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((k, v)) = line.split_once('=') else { continue };
        let key = k.trim().to_string();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let v = v.trim();
        let value = if let Some(rest) = v.strip_prefix('"') {
            let mut s = String::new();
            let mut chars = rest.chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => match chars.next() {
                        Some('n') => s.push('\n'),
                        Some('t') => s.push('\t'),
                        Some(o) => s.push(o),
                        None => {}
                    },
                    c => s.push(c),
                }
            }
            s
        } else if let Some(rest) = v.strip_prefix('\'') {
            rest.split('\'').next().unwrap_or("").to_string()
        } else {
            v.split(" #").next().unwrap_or("").trim().to_string()
        };
        out.push((key, value));
    }
    out
}

// ---------- time ----------

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Converts days since 1970-01-01 into (year, month, day). (Howard Hinnant's algorithm.)
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn date_parts(ms: i64) -> (i64, u32, u32, i64, i64, i64, i64) {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let weekday = (days + 4).rem_euclid(7); // 1970-01-01 was a Thursday (4)
    (y, m, d, rem / 3600, (rem % 3600) / 60, rem % 60, weekday)
}

/// Days since 1970-01-01 for a civil date (inverse of `civil_from_days`).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

const DAY_NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// strftime-style formatting with a fixed UTC offset in minutes.
pub fn format_time(fmt: &str, ms: i64, offset_min: i64) -> String {
    let local = ms + offset_min * 60_000;
    let (y, mo, d, h, mi, s, wd) = date_parts(local);
    let doy = days_from_civil(y, mo, d) - days_from_civil(y, 1, 1) + 1;
    let off = |colon: bool| {
        let sign = if offset_min < 0 { '-' } else { '+' };
        let a = offset_min.abs();
        if colon {
            format!("{}{:02}:{:02}", sign, a / 60, a % 60)
        } else {
            format!("{}{:02}{:02}", sign, a / 60, a % 60)
        }
    };
    let mut out = String::new();
    let mut chars = fmt.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('Y') => out.push_str(&format!("{:04}", y)),
            Some('y') => out.push_str(&format!("{:02}", y.rem_euclid(100))),
            Some('m') => out.push_str(&format!("{:02}", mo)),
            Some('d') => out.push_str(&format!("{:02}", d)),
            Some('e') => out.push_str(&d.to_string()),
            Some('H') => out.push_str(&format!("{:02}", h)),
            Some('I') => out.push_str(&format!("{:02}", if h % 12 == 0 { 12 } else { h % 12 })),
            Some('p') => out.push_str(if h < 12 { "AM" } else { "PM" }),
            Some('M') => out.push_str(&format!("{:02}", mi)),
            Some('S') => out.push_str(&format!("{:02}", s)),
            Some('L') => out.push_str(&format!("{:03}", local.rem_euclid(1000))),
            Some('j') => out.push_str(&format!("{:03}", doy)),
            Some('a') => out.push_str(&DAY_NAMES[wd as usize][..3]),
            Some('A') => out.push_str(DAY_NAMES[wd as usize]),
            Some('b') => out.push_str(&MONTH_NAMES[(mo - 1) as usize][..3]),
            Some('B') => out.push_str(MONTH_NAMES[(mo - 1) as usize]),
            Some('z') => out.push_str(&off(false)),
            Some(':') if chars.clone().next() == Some('z') => {
                chars.next();
                out.push_str(&off(true));
            }
            Some('Z') => out.push_str(&if offset_min == 0 { "UTC".to_string() } else { off(true) }),
            Some('s') => out.push_str(&(ms.div_euclid(1000)).to_string()),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}

/// Parses ISO-8601 dates: `2026-11-28`, `2026-11-28 14:30`, `2026-11-28T14:30:05.250Z`,
/// `2026-11-28T14:30:05+07:00`. Without an offset the time is taken as UTC.
pub fn parse_time(text: &str) -> Option<i64> {
    let t = text.trim();
    let b = t.as_bytes();
    let num = |s: &str| -> Option<i64> {
        if s.chars().all(|c| c.is_ascii_digit()) && !s.is_empty() { s.parse().ok() } else { None }
    };
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (y, mo, d) = (num(&t[0..4])?, num(&t[5..7])? as u32, num(&t[8..10])? as u32);
    let days_in = [
        31,
        if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&mo) || d < 1 || d > days_in[(mo - 1) as usize] {
        return None;
    }
    let mut ms = days_from_civil(y, mo, d) * 86_400_000;
    let mut rest = &t[10..];
    if rest.is_empty() {
        return Some(ms);
    }
    if !(rest.starts_with('T') || rest.starts_with(' ')) || rest.len() < 6 {
        return None;
    }
    rest = &rest[1..];
    let h = num(rest.get(0..2)?)?;
    if rest.as_bytes().get(2) != Some(&b':') {
        return None;
    }
    let mi = num(rest.get(3..5)?)?;
    rest = &rest[5..];
    let mut s = 0;
    let mut frac_ms = 0;
    if let Some(r) = rest.strip_prefix(':') {
        s = num(r.get(0..2)?)?;
        rest = &r[2..];
        if let Some(r) = rest.strip_prefix('.') {
            let digits: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                return None;
            }
            frac_ms = num(&format!("{:0<3}", &digits[..digits.len().min(3)]))?;
            rest = &r[digits.len()..];
        }
    }
    if h > 23 || mi > 59 || s > 60 {
        return None;
    }
    ms += h * 3_600_000 + mi * 60_000 + s * 1000 + frac_ms;
    match rest {
        "" | "Z" | "z" => Some(ms),
        _ => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let o = rest[1..].replace(':', "");
            if o.len() != 4 {
                return None;
            }
            let offset = num(&o[0..2])? * 60 + num(&o[2..4])?;
            Some(ms - sign * offset * 60_000)
        }
    }
}

pub fn http_date(ms: i64) -> String {
    let (y, m, d, hh, mm, ss, wd) = date_parts(ms);
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{}, {:02} {} {} {:02}:{:02}:{:02} GMT", DAYS[wd as usize], d, MONTHS[(m - 1) as usize], y, hh, mm, ss)
}

pub fn time_module() -> Value {
    make_module(vec![
        ("now", Value::native("time.now", |_, _| Ok(Value::Int(now_ms())))),
        ("unix", Value::native("time.unix", |_, _| Ok(Value::Int(now_ms() / 1000)))),
        (
            "sleep",
            Value::native("time.sleep", |_, args| {
                let ms = int_arg("time.sleep", &args, 0)?;
                std::thread::sleep(Duration::from_millis(ms.max(0) as u64));
                Ok(Value::Null)
            }),
        ),
        (
            "date",
            Value::native("time.date", |_, args| {
                let ms = match args.first() {
                    None | Some(Value::Null) => now_ms(),
                    Some(_) => int_arg("time.date", &args, 0)?,
                };
                let (y, mo, d, h, mi, s, wd) = date_parts(ms);
                let mut m = Map::new();
                m.set("year", Value::Int(y));
                m.set("month", Value::Int(mo as i64));
                m.set("day", Value::Int(d as i64));
                m.set("hour", Value::Int(h));
                m.set("minute", Value::Int(mi));
                m.set("second", Value::Int(s));
                m.set("weekday", Value::Int(wd));
                Ok(Value::map(m))
            }),
        ),
        (
            "format",
            Value::native("time.format", |_, args| {
                // time.format(fmt, ms = now, utc_offset_minutes = 0)
                arity("time.format", &args, 1, 3)?;
                let fmt = str_arg("time.format", &args, 0)?;
                let ms = match args.get(1) {
                    None | Some(Value::Null) => now_ms(),
                    Some(_) => int_arg("time.format", &args, 1)?,
                };
                let offset = opt_int("time.format", &args, 2, 0)?;
                if offset.abs() > 18 * 60 {
                    return Err(rt("ValueError", "UTC offset must be between -1080 and 1080 minutes"));
                }
                Ok(Value::string(format_time(&fmt, ms, offset)))
            }),
        ),
        (
            "parse",
            Value::native("time.parse", |_, args| {
                arity("time.parse", &args, 1, 1)?;
                let t = str_arg("time.parse", &args, 0)?;
                parse_time(&t).map(Value::Int).ok_or_else(|| {
                    rt_hint(
                        "ValueError",
                        format!("Cannot parse date '{}'", t),
                        "use ISO-8601: 2026-11-28, 2026-11-28 14:30:00 or 2026-11-28T14:30:00+07:00",
                    )
                })
            }),
        ),
        (
            "iso",
            Value::native("time.iso", |_, args| {
                let ms = match args.first() {
                    None | Some(Value::Null) => now_ms(),
                    Some(_) => int_arg("time.iso", &args, 0)?,
                };
                let (y, mo, d, h, mi, s, _) = date_parts(ms);
                Ok(Value::string(format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", y, mo, d, h, mi, s)))
            }),
        ),
    ])
}

// ---------- encoding ----------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub fn url_decode(s: &str, plus_as_space: bool) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plus_as_space => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(b) => {
                        out.push(b);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn encoding_module() -> Value {
    make_module(vec![
        (
            "base64_encode",
            Value::native("encoding.base64_encode", |_, args| {
                Ok(Value::string(base64_encode(str_arg("encoding.base64_encode", &args, 0)?.as_bytes())))
            }),
        ),
        (
            "base64_decode",
            Value::native("encoding.base64_decode", |_, args| {
                let s = str_arg("encoding.base64_decode", &args, 0)?;
                let bytes = base64_decode(&s).ok_or_else(|| rt("ValueError", "Invalid base64 input"))?;
                String::from_utf8(bytes)
                    .map(Value::string)
                    .map_err(|_| rt("ValueError", "Decoded base64 is not valid UTF-8 text"))
            }),
        ),
        (
            "url_encode",
            Value::native("encoding.url_encode", |_, args| {
                Ok(Value::string(url_encode(&str_arg("encoding.url_encode", &args, 0)?)))
            }),
        ),
        (
            "url_decode",
            Value::native("encoding.url_decode", |_, args| {
                Ok(Value::string(url_decode(&str_arg("encoding.url_decode", &args, 0)?, true)))
            }),
        ),
        (
            "hex_encode",
            Value::native("encoding.hex_encode", |_, args| {
                let s = str_arg("encoding.hex_encode", &args, 0)?;
                Ok(Value::string(s.bytes().map(|b| format!("{:02x}", b)).collect()))
            }),
        ),
    ])
}

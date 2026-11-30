//! Built-in functions and modules.
//!
//! Every built-in is an ordinary `Value::Native`, so adding a new one in Rust
//! is a single closure (see docs/en/13-extending-with-rust.md).

pub mod cli;
pub mod crypto;
pub mod db;
#[cfg(feature = "http-client")]
pub mod fetch;
pub mod http;
pub mod json;
pub mod log;
pub mod methods;
pub mod misc;
pub mod multipart;
#[cfg(feature = "regex")]
pub mod re;
pub mod session;
pub mod sys;
pub mod validate;

use std::io::{BufRead, Write};
use std::rc::Rc;

use crate::runtime::interp::{Flow, Interp, R, make_error, rt, rt_hint, type_error};
use crate::runtime::value::{Map, Value, values_equal};

pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

pub fn make_module(items: Vec<(&str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in items {
        m.set(k, v);
    }
    Value::map(m)
}

// ---------- argument helpers ----------

pub fn arity(name: &str, args: &[Value], min: usize, max: usize) -> R<()> {
    if args.len() < min || args.len() > max {
        let expect = if min == max {
            format!("{}", min)
        } else if max == usize::MAX {
            format!("at least {}", min)
        } else {
            format!("{} to {}", min, max)
        };
        return Err(type_error(format!("{}() takes {} argument(s), got {}", name, expect, args.len())));
    }
    Ok(())
}

fn arg_err(name: &str, i: usize, want: &str, got: &Value) -> Flow {
    type_error(format!("{}() argument {} must be {}, got {}", name, i + 1, want, got.type_name()))
}

pub fn str_arg(name: &str, args: &[Value], i: usize) -> R<Rc<str>> {
    match args.get(i) {
        Some(Value::Str(s)) | Some(Value::Html(s)) => Ok(s.clone()),
        Some(v) => Err(arg_err(name, i, "str", v)),
        None => Err(type_error(format!("{}() is missing argument {}", name, i + 1))),
    }
}

pub fn int_arg(name: &str, args: &[Value], i: usize) -> R<i64> {
    match args.get(i) {
        Some(Value::Int(n)) => Ok(*n),
        Some(v) => Err(arg_err(name, i, "int", v)),
        None => Err(type_error(format!("{}() is missing argument {}", name, i + 1))),
    }
}

pub fn num_arg(name: &str, args: &[Value], i: usize) -> R<f64> {
    match args.get(i) {
        Some(Value::Int(n)) => Ok(*n as f64),
        Some(Value::Float(f)) => Ok(*f),
        Some(v) => Err(arg_err(name, i, "a number", v)),
        None => Err(type_error(format!("{}() is missing argument {}", name, i + 1))),
    }
}

pub fn fn_arg(name: &str, args: &[Value], i: usize) -> R<Value> {
    match args.get(i) {
        Some(v) if v.is_callable() => Ok(v.clone()),
        Some(v) => Err(arg_err(name, i, "a function", v)),
        None => Err(type_error(format!("{}() is missing argument {}", name, i + 1))),
    }
}

pub fn opt_int(name: &str, args: &[Value], i: usize, default: i64) -> R<i64> {
    match args.get(i) {
        None | Some(Value::Null) => Ok(default),
        _ => int_arg(name, args, i),
    }
}

pub fn opt_str(name: &str, args: &[Value], i: usize) -> R<Option<Rc<str>>> {
    match args.get(i) {
        None | Some(Value::Null) => Ok(None),
        _ => str_arg(name, args, i).map(Some),
    }
}

pub fn len_of(v: &Value) -> Option<usize> {
    Some(match v {
        Value::Str(s) | Value::Html(s) => s.chars().count(),
        Value::Array(a) => a.borrow().len(),
        Value::Map(m) => m.borrow().len(),
        Value::Range(a, b) => (b - a).max(0) as usize,
        Value::Instance(i) => i.fields.borrow().len(),
        _ => return None,
    })
}

// ---------- conversions ----------

pub fn to_int(v: &Value) -> R<i64> {
    match v {
        Value::Int(n) => Ok(*n),
        Value::Float(f) => {
            if !f.is_finite() || f.abs() >= 9.2e18 {
                return Err(rt(
                    "ValueError",
                    format!("Cannot convert {} to int", crate::runtime::value::fmt_float(*f)),
                ));
            }
            Ok(f.trunc() as i64)
        }
        Value::Bool(b) => Ok(*b as i64),
        Value::Str(s) => {
            let t = s.trim().replace('_', "");
            t.parse::<i64>()
                .or_else(|_| {
                    t.parse::<f64>()
                        .map_err(|_| ())
                        .and_then(|f| if f.fract() == 0.0 && f.abs() < 9.2e18 { Ok(f as i64) } else { Err(()) })
                })
                .map_err(|_| {
                    rt_hint(
                        "ValueError",
                        format!("Cannot convert \"{}\" to int", s),
                        "check the text contains only digits",
                    )
                })
        }
        other => Err(type_error(format!("Cannot convert {} to int", other.type_name()))),
    }
}

pub fn to_float(v: &Value) -> R<f64> {
    match v {
        Value::Int(n) => Ok(*n as f64),
        Value::Float(f) => Ok(*f),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Str(s) => {
            s.trim().parse::<f64>().map_err(|_| rt("ValueError", format!("Cannot convert \"{}\" to float", s)))
        }
        other => Err(type_error(format!("Cannot convert {} to float", other.type_name()))),
    }
}

pub fn builtins() -> Vec<(&'static str, Value)> {
    vec![
        (
            "print",
            Value::native("print", |_, args| {
                let out: Vec<String> = args.iter().map(|v| v.to_display()).collect();
                let stdout = std::io::stdout();
                let mut lock = stdout.lock();
                let _ = writeln!(lock, "{}", out.join(" "));
                Ok(Value::Null)
            }),
        ),
        (
            "input",
            Value::native("input", |_, args| {
                arity("input", &args, 0, 1)?;
                if let Some(p) = args.first() {
                    print!("{}", p.to_display());
                    let _ = std::io::stdout().flush();
                }
                let mut line = String::new();
                match std::io::stdin().lock().read_line(&mut line) {
                    Ok(0) => Ok(Value::Null),
                    Ok(_) => Ok(Value::string(line.trim_end_matches(['\n', '\r']).to_string())),
                    Err(e) => Err(rt("IOError", format!("Cannot read input: {}", e))),
                }
            }),
        ),
        (
            "len",
            Value::native("len", |_, args| {
                arity("len", &args, 1, 1)?;
                len_of(&args[0])
                    .map(|n| Value::Int(n as i64))
                    .ok_or_else(|| type_error(format!("{} has no length", args[0].type_name())))
            }),
        ),
        (
            "type",
            Value::native("type", |_, args| {
                arity("type", &args, 1, 1)?;
                Ok(Value::string(args[0].type_name()))
            }),
        ),
        (
            "str",
            Value::native("str", |_, args| {
                arity("str", &args, 1, 1)?;
                Ok(Value::string(args[0].to_display()))
            }),
        ),
        (
            "int",
            Value::native("int", |_, args| {
                // int(x) raises ValueError on bad input; int(x, default) returns default instead.
                arity("int", &args, 1, 2)?;
                match (to_int(&args[0]), args.get(1)) {
                    (Ok(n), _) => Ok(Value::Int(n)),
                    (Err(_), Some(d)) => Ok(d.clone()),
                    (Err(e), None) => Err(e),
                }
            }),
        ),
        (
            "float",
            Value::native("float", |_, args| {
                arity("float", &args, 1, 2)?;
                match (to_float(&args[0]), args.get(1)) {
                    (Ok(f), _) => Ok(Value::Float(f)),
                    (Err(_), Some(d)) => Ok(d.clone()),
                    (Err(e), None) => Err(e),
                }
            }),
        ),
        (
            "bool",
            Value::native("bool", |_, args| {
                arity("bool", &args, 1, 1)?;
                Ok(Value::Bool(args[0].truthy()))
            }),
        ),
        (
            "range",
            Value::native("range", |_, args| {
                arity("range", &args, 1, 3)?;
                let (start, end) = if args.len() == 1 {
                    (0, int_arg("range", &args, 0)?)
                } else {
                    (int_arg("range", &args, 0)?, int_arg("range", &args, 1)?)
                };
                let step = opt_int("range", &args, 2, 1)?;
                if step == 0 {
                    return Err(rt("ValueError", "range() step cannot be 0"));
                }
                let count = if step > 0 {
                    (end.saturating_sub(start) + step - 1) / step
                } else {
                    (start.saturating_sub(end) + (-step) - 1) / (-step)
                };
                if count > 50_000_000 {
                    return Err(rt_hint(
                        "ValueError",
                        "range() is too large",
                        "use 'for i in a..b' to loop without building an array",
                    ));
                }
                let mut out = Vec::with_capacity(count.max(0) as usize);
                let mut i = start;
                while (step > 0 && i < end) || (step < 0 && i > end) {
                    out.push(Value::Int(i));
                    i += step;
                }
                Ok(Value::array(out))
            }),
        ),
        (
            "error",
            Value::native("error", |_, args| {
                arity("error", &args, 1, 2)?;
                let msg = str_arg("error", &args, 0)?;
                let kind = opt_str("error", &args, 1)?.unwrap_or_else(|| Rc::from("Error"));
                Ok(make_error(&kind, msg.to_string(), None))
            }),
        ),
        (
            "assert",
            Value::native("assert", |_, args| {
                arity("assert", &args, 1, 2)?;
                if !args[0].truthy() {
                    let msg = args.get(1).map(|v| v.to_display()).unwrap_or_else(|| "Assertion failed".into());
                    return Err(rt("AssertionError", msg));
                }
                Ok(Value::Null)
            }),
        ),
        (
            "assert_eq",
            Value::native("assert_eq", |_, args| {
                arity("assert_eq", &args, 2, 3)?;
                if !values_equal(&args[0], &args[1]) {
                    let mut msg = format!("assert_eq failed: {} != {}", args[0].repr(), args[1].repr());
                    if let Some(m) = args.get(2) {
                        msg = format!("{} ({})", m.to_display(), msg);
                    }
                    return Err(rt("AssertionError", msg));
                }
                Ok(Value::Null)
            }),
        ),
        ("validate", Value::native("validate", |_, args| validate::validate(&args))),
        (
            "clock",
            Value::native("clock", |it, _| {
                let ms = it.start.elapsed().as_secs_f64() * 1000.0;
                Ok(Value::Float((ms * 100.0).round() / 100.0))
            }),
        ),
        ("math", sys::math_module()),
        ("json", json::module()),
        ("fs", sys::fs_module()),
        ("os", sys::os_module()),
        ("time", sys::time_module()),
        ("encoding", sys::encoding_module()),
        ("crypto", crypto::module()),
        (
            "html",
            make_module(vec![
                (
                    "escape",
                    Value::native("html.escape", |_, args| {
                        arity("html.escape", &args, 1, 1)?;
                        Ok(Value::string(html_escape(&args[0].to_display())))
                    }),
                ),
                (
                    "raw",
                    Value::native("html.raw", |_, args| {
                        arity("html.raw", &args, 1, 1)?;
                        Ok(Value::Html(Rc::from(args[0].to_display().as_str())))
                    }),
                ),
            ]),
        ),
        ("http", http::module()),
        ("db", db::module()),
        ("log", log::module()),
        ("path", misc::path_module()),
        ("csv", misc::csv_module()),
        ("cli", cli::cli_module()),
        ("term", cli::term_module()),
        #[cfg(feature = "regex")]
        ("re", re::module()),
    ]
}

/// Calls a callback with `(item)` or `(item, index)` depending on how many
/// parameters the callback declares.
pub fn call_cb(it: &mut Interp, f: &Value, item: Value, idx: usize) -> R<Value> {
    let wants_index = match f {
        Value::Func(c) => c.proto.params.len() >= 2,
        _ => false,
    };
    if wants_index { it.call2(f, item, Value::Int(idx as i64)) } else { it.call1(f, item) }
}

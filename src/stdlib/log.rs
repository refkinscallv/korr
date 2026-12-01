//! `log` module: levelled, structured logging.
//!
//! ```korr
//! log.info("user signed in", { user_id: 42 })
//! log.level("debug")          // debug | info | warn | error | off
//! log.format("json")          // text (default) | json
//! log.output("logs/app.log")  // stderr (default) | stdout | a file path
//! ```
//!
//! Defaults can also come from the environment: `KORR_LOG_LEVEL`,
//! `KORR_LOG_FORMAT`.

use std::cell::RefCell;
use std::io::{IsTerminal, Write};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::json::encode_value;
use super::sys::date_parts;
use super::{arity, make_module, str_arg};
use crate::runtime::interp::{R, rt, rt_hint, type_error};
use crate::runtime::value::{Map, Value, quote};

const LEVELS: [(&str, u8); 5] = [("debug", 10), ("info", 20), ("warn", 30), ("error", 40), ("off", 100)];

enum Output {
    Stderr,
    Stdout,
    File(std::fs::File),
}

struct LogState {
    level: u8,
    json: bool,
    out: Output,
}

fn level_value(name: &str) -> Option<u8> {
    LEVELS.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

fn timestamp() -> String {
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let (y, mo, d, h, mi, s, _) = date_parts(ms);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", y, mo, d, h, mi, s, ms.rem_euclid(1000))
}

fn field_text(v: &Value) -> String {
    match v {
        Value::Str(s) if !s.is_empty() && !s.contains([' ', '"', '=', '\n', '\t']) => s.to_string(),
        Value::Str(s) => quote(s),
        other => other.repr(),
    }
}

fn write_line(st: &mut LogState, level: &str, msg: &str, fields: Option<&Value>) -> R<()> {
    let line = if st.json {
        let mut m = Map::new();
        m.set("time", Value::string(timestamp()));
        m.set("level", Value::str(level));
        m.set("msg", Value::str(msg));
        if let Some(Value::Map(f)) = fields {
            for (k, v) in f.borrow().iter() {
                m.insert(k.clone(), v.clone());
            }
        }
        encode_value(&Value::map(m))?
    } else {
        let color = matches!(st.out, Output::Stderr)
            && std::io::stderr().is_terminal()
            && std::env::var_os("NO_COLOR").is_none();
        let tag = level.to_uppercase();
        let tag = if color {
            let c = match level {
                "debug" => "2",
                "info" => "32",
                "warn" => "33",
                _ => "31;1",
            };
            format!("\x1b[{}m{:<5}\x1b[0m", c, tag)
        } else {
            format!("{:<5}", tag)
        };
        let mut line = format!("{} {} {}", timestamp(), tag, msg);
        if let Some(Value::Map(f)) = fields {
            for (k, v) in f.borrow().iter() {
                line.push_str(&format!(" {}={}", k, field_text(v)));
            }
        }
        line
    };
    let r = match &mut st.out {
        Output::Stderr => writeln!(std::io::stderr(), "{}", line),
        Output::Stdout => writeln!(std::io::stdout(), "{}", line),
        Output::File(f) => writeln!(f, "{}", line),
    };
    r.map_err(|e| rt("IOError", format!("Cannot write log: {}", e)))
}

fn logger(state: &Rc<RefCell<LogState>>, level: &'static str) -> Value {
    let st = state.clone();
    let lv = level_value(level).unwrap();
    Value::native(&format!("log.{}", level), move |_, args| {
        arity(level, &args, 1, 2)?;
        let mut s = st.borrow_mut();
        if lv < s.level {
            return Ok(Value::Null);
        }
        let msg = args[0].to_display();
        let fields = args.get(1);
        if let Some(f) = fields {
            if !matches!(f, Value::Map(_) | Value::Null) {
                return Err(type_error(format!("log.{}() fields must be a map, got {}", level, f.type_name())));
            }
        }
        write_line(&mut s, level, &msg, fields)?;
        Ok(Value::Null)
    })
}

pub fn module() -> Value {
    let level = std::env::var("KORR_LOG_LEVEL").ok().and_then(|l| level_value(&l.to_lowercase())).unwrap_or(20);
    let json = std::env::var("KORR_LOG_FORMAT").is_ok_and(|f| f.eq_ignore_ascii_case("json"));
    let state = Rc::new(RefCell::new(LogState { level, json, out: Output::Stderr }));

    let st_level = state.clone();
    let st_format = state.clone();
    let st_output = state.clone();
    make_module(vec![
        ("debug", logger(&state, "debug")),
        ("info", logger(&state, "info")),
        ("warn", logger(&state, "warn")),
        ("error", logger(&state, "error")),
        (
            "level",
            Value::native("log.level", move |_, args| {
                arity("log.level", &args, 0, 1)?;
                if let Some(v) = args.first() {
                    let name = v.to_display().to_lowercase();
                    let lv = level_value(&name).ok_or_else(|| {
                        rt_hint(
                            "ValueError",
                            format!("Unknown log level '{}'", name),
                            "use debug, info, warn, error or off",
                        )
                    })?;
                    st_level.borrow_mut().level = lv;
                }
                let cur = st_level.borrow().level;
                Ok(Value::str(LEVELS.iter().find(|(_, v)| *v == cur).map(|(n, _)| *n).unwrap_or("info")))
            }),
        ),
        (
            "format",
            Value::native("log.format", move |_, args| {
                arity("log.format", &args, 1, 1)?;
                let f = str_arg("log.format", &args, 0)?;
                st_format.borrow_mut().json = match f.as_str() {
                    "json" => true,
                    "text" => false,
                    other => {
                        return Err(rt_hint(
                            "ValueError",
                            format!("Unknown log format '{}'", other),
                            "use \"text\" or \"json\"",
                        ));
                    }
                };
                Ok(Value::Null)
            }),
        ),
        (
            "output",
            Value::native("log.output", move |_, args| {
                arity("log.output", &args, 1, 1)?;
                let target = str_arg("log.output", &args, 0)?;
                st_output.borrow_mut().out = match target.as_str() {
                    "stderr" => Output::Stderr,
                    "stdout" => Output::Stdout,
                    path => {
                        if let Some(dir) = std::path::Path::new(path).parent().filter(|d| !d.as_os_str().is_empty()) {
                            std::fs::create_dir_all(dir)
                                .map_err(|e| rt("IOError", format!("Cannot create log directory: {}", e)))?;
                        }
                        let f = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(path)
                            .map_err(|e| rt("IOError", format!("Cannot open log file '{}': {}", path, e)))?;
                        Output::File(f)
                    }
                };
                Ok(Value::Null)
            }),
        ),
    ])
}

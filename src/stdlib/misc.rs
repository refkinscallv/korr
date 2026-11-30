//! `path` and `csv` modules.

use std::path::{Component, Path, PathBuf};

use super::{arity, make_module, str_arg};
use crate::runtime::interp::{R, rt, type_error};
use crate::runtime::value::{Map, Value};

// ---------- path ----------

fn lexical_normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() && !p.is_absolute() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

fn s(p: &Path) -> Value {
    Value::string(p.to_string_lossy().to_string())
}

pub fn path_module() -> Value {
    make_module(vec![
        ("sep", Value::str(std::path::MAIN_SEPARATOR_STR)),
        (
            "join",
            Value::native("path.join", |_, args| {
                if args.is_empty() {
                    return Err(type_error("path.join() needs at least one part"));
                }
                let mut p = PathBuf::new();
                for (i, a) in args.iter().enumerate() {
                    match a {
                        Value::Str(part) => p.push(&**part),
                        other => {
                            return Err(type_error(format!(
                                "path.join() argument {} must be str, got {}",
                                i + 1,
                                other.type_name()
                            )));
                        }
                    }
                }
                Ok(s(&lexical_normalize(&p)))
            }),
        ),
        (
            "normalize",
            Value::native("path.normalize", |_, args| {
                arity("path.normalize", &args, 1, 1)?;
                Ok(s(&lexical_normalize(Path::new(&*str_arg("path.normalize", &args, 0)?))))
            }),
        ),
        (
            "abs",
            Value::native("path.abs", |_, args| {
                arity("path.abs", &args, 1, 1)?;
                let p = PathBuf::from(&*str_arg("path.abs", &args, 0)?);
                let full = if p.is_absolute() { p } else { std::env::current_dir().unwrap_or_default().join(p) };
                Ok(s(&lexical_normalize(&full)))
            }),
        ),
        (
            "is_abs",
            Value::native("path.is_abs", |_, args| {
                Ok(Value::Bool(Path::new(&*str_arg("path.is_abs", &args, 0)?).is_absolute()))
            }),
        ),
        (
            "basename",
            Value::native("path.basename", |_, args| {
                let p = str_arg("path.basename", &args, 0)?;
                Ok(Value::string(
                    Path::new(&*p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                ))
            }),
        ),
        (
            "dirname",
            Value::native("path.dirname", |_, args| {
                let p = str_arg("path.dirname", &args, 0)?;
                let d = Path::new(&*p).parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
                Ok(Value::string(if d.is_empty() { ".".into() } else { d }))
            }),
        ),
        (
            "ext",
            Value::native("path.ext", |_, args| {
                let p = str_arg("path.ext", &args, 0)?;
                Ok(Value::string(
                    Path::new(&*p).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default(),
                ))
            }),
        ),
        (
            "stem",
            Value::native("path.stem", |_, args| {
                let p = str_arg("path.stem", &args, 0)?;
                Ok(Value::string(
                    Path::new(&*p).file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                ))
            }),
        ),
    ])
}

// ---------- csv ----------

fn csv_options(name: &str, opts: Option<&Value>) -> R<(char, bool)> {
    let m = match opts {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Map(m)) => m.borrow().clone(),
        Some(v) => return Err(type_error(format!("{}() options must be a map, got {}", name, v.type_name()))),
    };
    let sep = match m.get("sep") {
        None => ',',
        Some(v) => {
            let t = v.to_display();
            let mut chars = t.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c != '"' && c != '\n' && c != '\r' => c,
                _ => return Err(rt("ValueError", format!("{}(): 'sep' must be a single character", name))),
            }
        }
    };
    Ok((sep, m.get("header").is_some_and(|v| v.truthy())))
}

/// RFC 4180 parser: quoted fields, doubled quotes, newlines inside quotes.
fn parse_csv(text: &str, sep: char) -> R<Vec<Vec<String>>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;
    let mut line = 1;
    let mut any = false;
    while let Some(c) = chars.next() {
        any = true;
        if in_quotes {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => in_quotes = false,
                '\n' => {
                    line += 1;
                    field.push(c);
                }
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => in_quotes = true,
            c if c == sep => row.push(std::mem::take(&mut field)),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                line += 1;
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                any = false;
            }
            _ => field.push(c),
        }
    }
    if in_quotes {
        return Err(rt("ValueError", format!("csv.parse(): unterminated quoted field (line {})", line)));
    }
    if any || !row.is_empty() || !field.is_empty() {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

fn csv_field(v: &str, sep: char) -> String {
    if v.contains([sep, '"', '\n', '\r']) || v.starts_with(' ') || v.ends_with(' ') {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

pub fn csv_module() -> Value {
    make_module(vec![
        (
            "parse",
            Value::native("csv.parse", |_, args| {
                arity("csv.parse", &args, 1, 2)?;
                let text = str_arg("csv.parse", &args, 0)?;
                let (sep, header) = csv_options("csv.parse", args.get(1))?;
                let rows = parse_csv(&text, sep)?;
                if !header {
                    return Ok(Value::array(
                        rows.into_iter().map(|r| Value::array(r.into_iter().map(Value::string).collect())).collect(),
                    ));
                }
                let mut iter = rows.into_iter();
                let names = iter.next().unwrap_or_default();
                let out = iter
                    .map(|r| {
                        let mut m = Map::new();
                        for (i, name) in names.iter().enumerate() {
                            m.set(name, r.get(i).map(|v| Value::str(v)).unwrap_or(Value::Null));
                        }
                        Value::map(m)
                    })
                    .collect();
                Ok(Value::array(out))
            }),
        ),
        (
            "encode",
            Value::native("csv.encode", |_, args| {
                arity("csv.encode", &args, 1, 2)?;
                let (sep, _) = csv_options("csv.encode", args.get(1))?;
                let Value::Array(rows) = &args[0] else {
                    return Err(type_error("csv.encode() needs an array of rows"));
                };
                let rows = rows.borrow();
                let mut lines: Vec<String> = Vec::new();
                let sep_s = sep.to_string();
                let header: Option<Vec<std::rc::Rc<str>>> = match rows.first() {
                    Some(Value::Map(m)) => Some(m.borrow().keys().to_vec()),
                    _ => None,
                };
                if let Some(h) = &header {
                    lines.push(h.iter().map(|k| csv_field(k, sep)).collect::<Vec<_>>().join(&sep_s));
                }
                for r in rows.iter() {
                    let fields: Vec<String> = match (r, &header) {
                        (Value::Array(a), _) => a.borrow().iter().map(|v| csv_field(&v.to_display(), sep)).collect(),
                        (Value::Map(m), Some(h)) => {
                            let m = m.borrow();
                            h.iter()
                                .map(|k| csv_field(&m.get(k).map(|v| v.to_display()).unwrap_or_default(), sep))
                                .collect()
                        }
                        (other, _) => {
                            return Err(type_error(format!(
                                "csv.encode(): every row must be an array or map, got {}",
                                other.type_name()
                            )));
                        }
                    };
                    lines.push(fields.join(&sep_s));
                }
                let mut out = lines.join("\n");
                if !out.is_empty() {
                    out.push('\n');
                }
                Ok(Value::string(out))
            }),
        ),
    ])
}

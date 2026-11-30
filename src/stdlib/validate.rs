//! `validate(data, rules)`: checks and converts input such as `req.form`,
//! `req.json` or `req.query`.
//!
//! ```korr
//! // no-check
//! let v = validate(req.form, {
//!     name: "str min:2 max:50",
//!     email: "email",
//!     age: "int min:0 max:150 optional",
//!     role: "in:admin,editor,viewer default:viewer",
//!     terms: "bool",
//! })
//! if not v.ok
//!     return http.json({ errors: v.errors }, 422)
//! db.exec("INSERT INTO users (name, email) VALUES (?, ?)", [v.data.name, v.data.email])
//! ```
//!
//! Rules are words separated by spaces:
//!
//! * a type: `str` (default), `int`, `float`, `bool`, `email`, `url`, `date`
//!   (YYYY-MM-DD), `array`, `map`, `any`
//! * `optional`, or `default:VALUE` (also optional): the field may be missing
//! * `min:N` / `max:N`: length for strings and arrays, value for numbers
//! * `in:a,b,c`: one of the listed values
//! * `raw`: keep surrounding spaces in strings (they are trimmed otherwise)
//!
//! Fields are required unless marked otherwise. Strings from forms are
//! converted to the requested type. The result is
//! `{ ok, errors: { field: message }, data: { field: value } }`, and `data`
//! contains only the fields listed in the rules, so extra input never reaches
//! the database by accident.

use super::arity;
use super::sys::days_from_civil;
use crate::runtime::interp::{R, type_error};
use crate::runtime::value::{Map, Value};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Str,
    Int,
    Float,
    Bool,
    Email,
    Url,
    Date,
    Array,
    Map,
    Any,
}

struct Rule {
    kind: Kind,
    optional: bool,
    default: Option<String>,
    min: Option<f64>,
    max: Option<f64>,
    one_of: Option<Vec<String>>,
    raw: bool,
}

fn parse_rule(field: &str, text: &str) -> R<Rule> {
    let mut r =
        Rule { kind: Kind::Str, optional: false, default: None, min: None, max: None, one_of: None, raw: false };
    for word in text.split_whitespace() {
        let (name, arg) = match word.split_once(':') {
            Some((n, a)) => (n, Some(a)),
            None => (word, None),
        };
        let number = |a: Option<&str>| -> R<f64> {
            a.and_then(|a| a.parse::<f64>().ok())
                .ok_or_else(|| type_error(format!("validate: '{}' in the rule for '{}' needs a number", word, field)))
        };
        match (name, arg) {
            ("str", None) => r.kind = Kind::Str,
            ("int", None) => r.kind = Kind::Int,
            ("float", None) => r.kind = Kind::Float,
            ("bool", None) => r.kind = Kind::Bool,
            ("email", None) => r.kind = Kind::Email,
            ("url", None) => r.kind = Kind::Url,
            ("date", None) => r.kind = Kind::Date,
            ("array", None) => r.kind = Kind::Array,
            ("map", None) => r.kind = Kind::Map,
            ("any", None) => r.kind = Kind::Any,
            ("optional", None) => r.optional = true,
            ("raw", None) => r.raw = true,
            ("required", None) => r.optional = false,
            ("min", a) => r.min = Some(number(a)?),
            ("max", a) => r.max = Some(number(a)?),
            ("default", Some(a)) => {
                r.default = Some(a.to_string());
                r.optional = true;
            }
            ("in", Some(a)) => r.one_of = Some(a.split(',').map(str::to_string).collect()),
            _ => {
                return Err(type_error(format!(
                    "validate: unknown rule '{}' for '{}' (types: str int float bool email url date array map any; \
                     options: optional default:x min:n max:n in:a,b raw)",
                    word, field
                )));
            }
        }
    }
    Ok(r)
}

fn is_email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else { return false };
    s.len() <= 254
        && !local.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn is_url(s: &str) -> bool {
    let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://"));
    matches!(rest, Some(r) if !r.is_empty() && !r.starts_with('/') && !s.chars().any(|c| c.is_whitespace() || c.is_control()))
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (s[0..4].parse::<i64>(), s[5..7].parse::<u32>(), s[8..10].parse::<u32>()) else {
        return false;
    };
    if !(1..=12).contains(&m) || d == 0 {
        return false;
    }
    // the day exists if it is before the first day of the next month
    let next = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) };
    days_from_civil(y, m, d) < next
}

/// Converts and checks one value; Err is the message for the field.
fn check(r: &Rule, v: &Value) -> Result<Value, String> {
    let text = |v: &Value| -> String {
        let s = v.to_display();
        if r.raw { s } else { s.trim().to_string() }
    };
    let out = match r.kind {
        Kind::Any => v.clone(),
        Kind::Str | Kind::Email | Kind::Url | Kind::Date => {
            if matches!(v, Value::Array(_) | Value::Map(_)) {
                return Err("must be text".into());
            }
            let s = text(v);
            let ok = match r.kind {
                Kind::Email => is_email(&s),
                Kind::Url => is_url(&s),
                Kind::Date => is_date(&s),
                _ => true,
            };
            if !ok {
                return Err(match r.kind {
                    Kind::Email => "must be a valid email address",
                    Kind::Url => "must be a valid http or https URL",
                    _ => "must be a date (YYYY-MM-DD)",
                }
                .into());
            }
            Value::string(s)
        }
        Kind::Int => match v {
            Value::Int(n) => Value::Int(*n),
            Value::Float(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => Value::Int(*f as i64),
            Value::Str(s) => Value::Int(s.trim().parse::<i64>().map_err(|_| "must be a whole number".to_string())?),
            _ => return Err("must be a whole number".into()),
        },
        Kind::Float => match v {
            Value::Int(n) => Value::Float(*n as f64),
            Value::Float(f) => Value::Float(*f),
            Value::Str(s) => match s.trim().parse::<f64>() {
                Ok(f) if f.is_finite() => Value::Float(f),
                _ => return Err("must be a number".into()),
            },
            _ => return Err("must be a number".into()),
        },
        Kind::Bool => match v {
            Value::Bool(b) => Value::Bool(*b),
            Value::Int(0) => Value::Bool(false),
            Value::Int(1) => Value::Bool(true),
            Value::Str(s) => match s.trim().to_lowercase().as_str() {
                "true" | "1" | "on" | "yes" => Value::Bool(true),
                "false" | "0" | "off" | "no" | "" => Value::Bool(false),
                _ => return Err("must be true or false".into()),
            },
            _ => return Err("must be true or false".into()),
        },
        Kind::Array => match v {
            Value::Array(_) => v.clone(),
            _ => return Err("must be a list".into()),
        },
        Kind::Map => match v {
            Value::Map(_) => v.clone(),
            _ => return Err("must be an object".into()),
        },
    };
    // min / max
    let fmt = |n: f64| if n.fract() == 0.0 { format!("{}", n as i64) } else { format!("{}", n) };
    let (size, unit) = match &out {
        Value::Str(s) => (Some(s.chars().count() as f64), " characters"),
        Value::Array(a) => (Some(a.borrow().len() as f64), " items"),
        Value::Int(n) => (Some(*n as f64), ""),
        Value::Float(f) => (Some(*f), ""),
        _ => (None, ""),
    };
    if let Some(size) = size {
        if let Some(min) = r.min {
            if size < min {
                return Err(format!("must be at least {}{}", fmt(min), unit));
            }
        }
        if let Some(max) = r.max {
            if size > max {
                return Err(format!("must be at most {}{}", fmt(max), unit));
            }
        }
    }
    if let Some(options) = &r.one_of {
        if !options.iter().any(|o| *o == out.to_display()) {
            return Err(format!("must be one of: {}", options.join(", ")));
        }
    }
    Ok(out)
}

fn is_missing(r: &Rule, v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        // An unchecked HTML checkbox sends nothing: that means false, not missing.
        Some(Value::Str(s)) => r.kind != Kind::Bool && s.trim().is_empty(),
        _ => false,
    }
}

pub fn validate(args: &[Value]) -> R<Value> {
    arity("validate", args, 2, 2)?;
    let input = match &args[0] {
        Value::Map(m) => m.borrow().clone(),
        Value::Null => Map::new(),
        other => return Err(type_error(format!("validate() needs a map of input data, got {}", other.type_name()))),
    };
    let Value::Map(rules) = &args[1] else {
        return Err(type_error("validate() needs a map of rules: { field: \"int min:0\" }"));
    };
    let mut errors = Map::new();
    let mut data = Map::new();
    for (field, rule) in rules.borrow().iter() {
        let Value::Str(text) = rule else {
            return Err(type_error(format!("validate: the rule for '{}' must be a string", field)));
        };
        let r = parse_rule(field, text)?;
        let given = input.get(field);
        if is_missing(&r, given) {
            if r.kind == Kind::Bool && given.is_none() && r.default.is_none() {
                data.insert(field.clone(), Value::Bool(false));
                continue;
            }
            match &r.default {
                Some(d) => match check(&r, &Value::str(d)) {
                    Ok(v) => data.insert(field.clone(), v),
                    Err(e) => {
                        return Err(type_error(format!("validate: default for '{}' is invalid: {}", field, e)));
                    }
                },
                None if r.optional => data.insert(field.clone(), Value::Null),
                None => errors.set(field, Value::str("is required")),
            }
            continue;
        }
        match check(&r, given.unwrap_or(&Value::Null)) {
            Ok(v) => data.insert(field.clone(), v),
            Err(msg) => errors.set(field, Value::string(msg)),
        }
    }
    let mut out = Map::new();
    out.set("ok", Value::Bool(errors.len() == 0));
    out.set("errors", Value::map(errors));
    out.set("data", Value::map(data));
    Ok(Value::map(out))
}

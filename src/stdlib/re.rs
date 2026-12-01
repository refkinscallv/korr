//! `re` module: regular expressions (Rust's `regex` engine, matching is
//! always linear time, so a hostile pattern or input cannot hang the
//! program, unlike backtracking engines).
//!
//! ```korr
//! re.test("^\\d+$", "2026")                       // true
//! re.find_all("[a-z]+@[a-z.]+", text)             // ["a@b.com", ...]
//! re.replace("(\\w+)@", "ana@x.com", "<$1>@")     // "<ana>@x.com"
//! let m = re.match("(?<year>\\d{4})-(?<month>\\d{2})", "2026-11")
//! print(m.named.year)                             // 2026
//! ```

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use regex::Regex;

use super::{arity, make_module, str_arg};
use crate::runtime::interp::{Interp, R, rt_hint};
use crate::runtime::value::{Map, Value};

type Cache = Rc<RefCell<HashMap<String, Regex>>>;

fn compile(cache: &Cache, pattern: &str) -> R<Regex> {
    if let Some(r) = cache.borrow().get(pattern) {
        return Ok(r.clone());
    }
    let r = regex::RegexBuilder::new(pattern).size_limit(10 * 1024 * 1024).build().map_err(|e| {
        rt_hint(
            "ValueError",
            format!("Invalid regular expression: {}", e),
            "remember to escape backslashes in strings: \"\\\\d+\"",
        )
    })?;
    let mut c = cache.borrow_mut();
    if c.len() > 256 {
        c.clear();
    }
    c.insert(pattern.to_string(), r.clone());
    Ok(r)
}

fn char_index(s: &str, byte: usize) -> i64 {
    s[..byte].chars().count() as i64
}

fn match_value(re: &Regex, text: &str, caps: &regex::Captures) -> Value {
    let whole = caps.get(0).unwrap();
    let mut m = Map::new();
    m.set("text", Value::str(whole.as_str()));
    m.set("start", Value::Int(char_index(text, whole.start())));
    m.set("end", Value::Int(char_index(text, whole.end())));
    let groups: Vec<Value> =
        (1..caps.len()).map(|i| caps.get(i).map(|g| Value::str(g.as_str())).unwrap_or(Value::Null)).collect();
    m.set("groups", Value::array(groups));
    let mut named = Map::new();
    for name in re.capture_names().flatten() {
        named.set(name, caps.name(name).map(|g| Value::str(g.as_str())).unwrap_or(Value::Null));
    }
    m.set("named", Value::map(named));
    Value::map(m)
}

fn two(name: &str, args: &[Value]) -> R<(Rc<String>, Rc<String>)> {
    arity(name, args, 2, 2)?;
    Ok((str_arg(name, args, 0)?, str_arg(name, args, 1)?))
}

pub fn module() -> Value {
    let cache: Cache = Rc::new(RefCell::new(HashMap::new()));
    let c1 = cache.clone();
    let c2 = cache.clone();
    let c3 = cache.clone();
    let c4 = cache.clone();
    let c5 = cache.clone();
    let c6 = cache.clone();
    let c7 = cache;
    make_module(vec![
        (
            "test",
            Value::native("re.test", move |_, args| {
                let (p, t) = two("re.test", &args)?;
                Ok(Value::Bool(compile(&c1, &p)?.is_match(&t)))
            }),
        ),
        (
            "find",
            Value::native("re.find", move |_, args| {
                let (p, t) = two("re.find", &args)?;
                Ok(compile(&c2, &p)?.find(&t).map(|m| Value::str(m.as_str())).unwrap_or(Value::Null))
            }),
        ),
        (
            "find_all",
            Value::native("re.find_all", move |_, args| {
                let (p, t) = two("re.find_all", &args)?;
                Ok(Value::array(compile(&c3, &p)?.find_iter(&t).map(|m| Value::str(m.as_str())).collect()))
            }),
        ),
        (
            "match",
            Value::native("re.match", move |_, args| {
                let (p, t) = two("re.match", &args)?;
                let re = compile(&c4, &p)?;
                Ok(re.captures(&t).map(|c| match_value(&re, &t, &c)).unwrap_or(Value::Null))
            }),
        ),
        (
            "match_all",
            Value::native("re.match_all", move |_, args| {
                let (p, t) = two("re.match_all", &args)?;
                let re = compile(&c5, &p)?;
                Ok(Value::array(re.captures_iter(&t).map(|c| match_value(&re, &t, &c)).collect()))
            }),
        ),
        (
            "replace",
            Value::native("re.replace", move |it: &mut Interp, args| {
                // replacement: a string with $1 / ${name}, or fn(match) => str
                arity("re.replace", &args, 3, 3)?;
                let p = str_arg("re.replace", &args, 0)?;
                let t = str_arg("re.replace", &args, 1)?;
                let re = compile(&c6, &p)?;
                if args[2].is_callable() {
                    let f = args[2].clone();
                    let mut out = String::with_capacity(t.len());
                    let mut last = 0;
                    for caps in re.captures_iter(&t) {
                        let whole = caps.get(0).unwrap();
                        out.push_str(&t[last..whole.start()]);
                        let r = it.call1(&f, match_value(&re, &t, &caps))?;
                        out.push_str(&r.to_display());
                        last = whole.end();
                    }
                    out.push_str(&t[last..]);
                    return Ok(Value::string(out));
                }
                let rep = str_arg("re.replace", &args, 2)?;
                Ok(Value::string(re.replace_all(&t, &*rep).to_string()))
            }),
        ),
        (
            "split",
            Value::native("re.split", move |_, args| {
                let (p, t) = two("re.split", &args)?;
                Ok(Value::array(compile(&c7, &p)?.split(&t).map(Value::str).collect()))
            }),
        ),
        (
            "escape",
            Value::native("re.escape", |_, args| {
                arity("re.escape", &args, 1, 1)?;
                Ok(Value::string(regex::escape(&str_arg("re.escape", &args, 0)?)))
            }),
        ),
    ])
}

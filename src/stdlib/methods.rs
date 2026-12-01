//! Methods on built-in types: `"text".upper()`, `[1, 2].map(...)`, `m.keys()`.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;

use super::{arity, call_cb, fn_arg, int_arg, num_arg, opt_int, opt_str, str_arg};
use crate::error::suggest;
use crate::runtime::interp::{Interp, R, compare, norm_index, rt, rt_hint, slice_bounds, type_error};
use crate::runtime::value::{Map, Value, fmt_float, values_equal};

const STR_METHODS: &[&str] = &[
    "len",
    "upper",
    "lower",
    "trim",
    "trim_start",
    "trim_end",
    "split",
    "lines",
    "chars",
    "contains",
    "starts_with",
    "ends_with",
    "index_of",
    "replace",
    "repeat",
    "reverse",
    "is_empty",
    "pad_start",
    "pad_end",
    "capitalize",
    "slice",
    "count",
];
const ARRAY_METHODS: &[&str] = &[
    "len",
    "push",
    "pop",
    "shift",
    "unshift",
    "insert",
    "remove_at",
    "remove",
    "clear",
    "contains",
    "index_of",
    "join",
    "reverse",
    "sort",
    "map",
    "filter",
    "reduce",
    "each",
    "find",
    "find_index",
    "any",
    "all",
    "count",
    "sum",
    "min",
    "max",
    "first",
    "last",
    "slice",
    "concat",
    "unique",
    "flatten",
    "chunk",
    "zip",
    "is_empty",
    "copy",
    "get",
    "take",
    "skip",
    "group_by",
];
const MAP_METHODS: &[&str] = &[
    "len", "clear", "keys", "values", "entries", "has", "get", "set", "remove", "merge", "is_empty", "copy", "each",
    "filter",
];
const NUM_METHODS: &[&str] = &["abs", "round", "floor", "ceil", "fixed", "clamp"];

fn no_method(v: &Value, name: &str, list: &[&str]) -> crate::runtime::interp::Flow {
    let mut msg = format!("{} has no method '{}'", v.type_name(), name);
    if let Some(s) = suggest(name, list.iter().copied()) {
        msg.push_str(&format!(" (did you mean '{}'?)", s));
    }
    type_error(msg)
}

pub fn call_method(it: &mut Interp, obj: Value, name: &str, args: Vec<Value>) -> R<Value> {
    match &obj {
        Value::Str(s) | Value::Html(s) => str_method(s.clone(), &obj, name, args),
        Value::Array(a) => array_method(it, a.clone(), &obj, name, args),
        Value::Map(m) => map_method(it, m.clone(), &obj, name, args),
        Value::Range(r) => match name {
            "len" => Ok(Value::Int((r.1 - r.0).max(0))),
            "contains" => {
                let n = int_arg("range.contains", &args, 0)?;
                Ok(Value::Bool(r.0 <= n && n < r.1))
            }
            "to_array" => range_array(r.0, r.1),
            _ => {
                let arr = range_array(r.0, r.1)?;
                let Value::Array(inner) = &arr else { unreachable!() };
                array_method(it, inner.clone(), &arr, name, args)
            }
        },
        Value::Int(_) | Value::Float(_) => num_method(&obj, name, args),
        other => Err(rt_hint(
            "TypeError",
            format!("{} has no method '{}'", other.type_name(), name),
            "check the value's type with type(value)",
        )),
    }
}

fn range_array(a: i64, b: i64) -> R<Value> {
    if b.saturating_sub(a) > 50_000_000 {
        return Err(rt("ValueError", "Range is too large to convert to an array"));
    }
    Ok(Value::array((a..b).map(Value::Int).collect()))
}

fn s(v: String) -> R<Value> {
    Ok(Value::string(v))
}

fn str_method(text: Rc<String>, obj: &Value, name: &str, args: Vec<Value>) -> R<Value> {
    let n = name;
    match name {
        "len" => Ok(Value::Int(text.chars().count() as i64)),
        "upper" => s(text.to_uppercase()),
        "lower" => s(text.to_lowercase()),
        "trim" => s(text.trim().to_string()),
        "trim_start" => s(text.trim_start().to_string()),
        "trim_end" => s(text.trim_end().to_string()),
        "split" => {
            arity(n, &args, 0, 2)?;
            let parts: Vec<Value> = match opt_str(n, &args, 0)? {
                None => text.split_whitespace().map(Value::str).collect(),
                Some(sep) if sep.is_empty() => text.chars().map(|c| Value::string(c.to_string())).collect(),
                Some(sep) => {
                    let limit = opt_int(n, &args, 1, 0)?;
                    if limit > 0 {
                        text.splitn(limit as usize, &*sep).map(Value::str).collect()
                    } else {
                        text.split(&*sep).map(Value::str).collect()
                    }
                }
            };
            Ok(Value::array(parts))
        }
        "lines" => Ok(Value::array(text.lines().map(Value::str).collect())),
        "chars" => Ok(Value::array(text.chars().map(|c| Value::string(c.to_string())).collect())),
        "contains" => Ok(Value::Bool(text.contains(&*str_arg(n, &args, 0)?))),
        "starts_with" => Ok(Value::Bool(text.starts_with(&*str_arg(n, &args, 0)?))),
        "ends_with" => Ok(Value::Bool(text.ends_with(&*str_arg(n, &args, 0)?))),
        "index_of" => {
            let sub = str_arg(n, &args, 0)?;
            Ok(Value::Int(match text.find(&*sub) {
                Some(byte) => text[..byte].chars().count() as i64,
                None => -1,
            }))
        }
        "count" => {
            let sub = str_arg(n, &args, 0)?;
            if sub.is_empty() {
                return Err(rt("ValueError", "str.count() needs a non-empty substring"));
            }
            Ok(Value::Int(text.matches(&*sub).count() as i64))
        }
        "replace" => {
            arity(n, &args, 2, 2)?;
            let from = str_arg(n, &args, 0)?;
            let to = str_arg(n, &args, 1)?;
            if from.is_empty() {
                return Err(rt("ValueError", "str.replace() needs a non-empty search string"));
            }
            s(text.replace(&*from, &to))
        }
        "repeat" => {
            let k = int_arg(n, &args, 0)?;
            if k < 0 || (text.len() as i64).saturating_mul(k) > 256 * 1024 * 1024 {
                return Err(rt("ValueError", "Invalid repeat count"));
            }
            s(text.repeat(k as usize))
        }
        "reverse" => s(text.chars().rev().collect()),
        "is_empty" => Ok(Value::Bool(text.is_empty())),
        "pad_start" | "pad_end" => {
            arity(n, &args, 1, 2)?;
            let width = int_arg(n, &args, 0)?.max(0) as usize;
            let fill = opt_str(n, &args, 1)?.unwrap_or_else(|| Rc::new(" ".to_string()));
            let fill_c = fill.chars().next().unwrap_or(' ');
            let len = text.chars().count();
            if len >= width {
                return Ok(obj.clone());
            }
            let pad: String = std::iter::repeat_n(fill_c, width - len).collect();
            s(if name == "pad_start" { format!("{}{}", pad, text) } else { format!("{}{}", text, pad) })
        }
        "capitalize" => {
            let mut c = text.chars();
            s(match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            })
        }
        "slice" => {
            arity(n, &args, 1, 2)?;
            let len = text.chars().count();
            let lo = int_arg(n, &args, 0)?;
            let hi = opt_int(n, &args, 1, len as i64)?;
            let (a, b) = slice_bounds(lo, hi, len);
            s(text.chars().skip(a).take(b - a).collect())
        }
        _ => Err(no_method(obj, name, STR_METHODS)),
    }
}

fn sort_values(it: &mut Interp, items: Vec<Value>, key: Option<&Value>) -> R<Vec<Value>> {
    let keys: Vec<Value> = match key {
        Some(f) => {
            let mut ks = Vec::with_capacity(items.len());
            for v in &items {
                ks.push(it.call1(f, v.clone())?);
            }
            ks
        }
        None => items.clone(),
    };
    let mut idx: Vec<usize> = (0..items.len()).collect();
    let err: RefCell<Option<String>> = RefCell::new(None);
    idx.sort_by(|&a, &b| match compare(&keys[a], &keys[b]) {
        Some(o) => o,
        None => {
            err.borrow_mut().get_or_insert_with(|| {
                format!("Cannot sort: cannot compare {} with {}", keys[a].type_name(), keys[b].type_name())
            });
            Ordering::Equal
        }
    });
    if let Some(e) = err.into_inner() {
        return Err(rt_hint("TypeError", e, "pass a key function: items.sort(fn(x) => x.name)"));
    }
    Ok(idx.into_iter().map(|i| items[i].clone()).collect())
}

fn array_method(it: &mut Interp, arr: Rc<RefCell<Vec<Value>>>, obj: &Value, name: &str, args: Vec<Value>) -> R<Value> {
    let n = name;
    let snapshot = || arr.borrow().clone();
    match name {
        "len" => Ok(Value::Int(arr.borrow().len() as i64)),
        "is_empty" => Ok(Value::Bool(arr.borrow().is_empty())),
        "push" => {
            arr.borrow_mut().extend(args);
            Ok(Value::Null)
        }
        "pop" => Ok(arr.borrow_mut().pop().unwrap_or(Value::Null)),
        "shift" => {
            let mut a = arr.borrow_mut();
            Ok(if a.is_empty() { Value::Null } else { a.remove(0) })
        }
        "unshift" => {
            let mut a = arr.borrow_mut();
            for (i, v) in args.into_iter().enumerate() {
                a.insert(i, v);
            }
            Ok(Value::Null)
        }
        "insert" => {
            arity(n, &args, 2, 2)?;
            let i = int_arg(n, &args, 0)?;
            let mut a = arr.borrow_mut();
            let len = a.len() as i64;
            let k = if i < 0 { i + len } else { i };
            if k < 0 || k > len {
                return Err(rt("IndexError", format!("Insert index {} is out of range (length {})", i, len)));
            }
            a.insert(k as usize, args[1].clone());
            Ok(Value::Null)
        }
        "remove_at" => {
            let i = int_arg(n, &args, 0)?;
            let mut a = arr.borrow_mut();
            let len = a.len();
            match norm_index(i, len) {
                Some(k) => Ok(a.remove(k)),
                None => Err(rt("IndexError", format!("Index {} is out of range (length {})", i, len))),
            }
        }
        "remove" => {
            arity(n, &args, 1, 1)?;
            let mut a = arr.borrow_mut();
            match a.iter().position(|v| values_equal(v, &args[0])) {
                Some(k) => {
                    a.remove(k);
                    Ok(Value::Bool(true))
                }
                None => Ok(Value::Bool(false)),
            }
        }
        "clear" => {
            arr.borrow_mut().clear();
            Ok(Value::Null)
        }
        "contains" => {
            arity(n, &args, 1, 1)?;
            Ok(Value::Bool(arr.borrow().iter().any(|v| values_equal(v, &args[0]))))
        }
        "index_of" => {
            arity(n, &args, 1, 1)?;
            Ok(Value::Int(arr.borrow().iter().position(|v| values_equal(v, &args[0])).map(|i| i as i64).unwrap_or(-1)))
        }
        "join" => {
            arity(n, &args, 0, 1)?;
            let sep = opt_str(n, &args, 0)?.unwrap_or_default();
            let a = arr.borrow();
            let all_html = !a.is_empty() && a.iter().all(|v| matches!(v, Value::Html(_)));
            let mut joined = String::new();
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    joined.push_str(&sep);
                }
                v.write_display(&mut joined);
            }
            Ok(if all_html { Value::html(joined) } else { Value::string(joined) })
        }
        "reverse" => {
            let mut v = snapshot();
            v.reverse();
            Ok(Value::array(v))
        }
        "sort" => {
            arity(n, &args, 0, 1)?;
            let key = match args.first() {
                Some(Value::Null) | None => None,
                Some(_) => Some(fn_arg(n, &args, 0)?),
            };
            Ok(Value::array(sort_values(it, snapshot(), key.as_ref())?))
        }
        "map" => {
            let f = fn_arg(n, &args, 0)?;
            let items = snapshot();
            let mut out = Vec::with_capacity(items.len());
            for (i, v) in items.into_iter().enumerate() {
                out.push(call_cb(it, &f, v, i)?);
            }
            Ok(Value::array(out))
        }
        "filter" => {
            let f = fn_arg(n, &args, 0)?;
            let mut out = Vec::new();
            for (i, v) in snapshot().into_iter().enumerate() {
                if call_cb(it, &f, v.clone(), i)?.truthy() {
                    out.push(v);
                }
            }
            Ok(Value::array(out))
        }
        "each" => {
            let f = fn_arg(n, &args, 0)?;
            for (i, v) in snapshot().into_iter().enumerate() {
                call_cb(it, &f, v, i)?;
            }
            Ok(Value::Null)
        }
        "reduce" => {
            arity(n, &args, 1, 2)?;
            let f = fn_arg(n, &args, 0)?;
            let mut items = snapshot().into_iter();
            let mut acc = match args.get(1) {
                Some(init) => init.clone(),
                None => items.next().ok_or_else(|| {
                    rt_hint(
                        "ValueError",
                        "reduce() of an empty array with no initial value",
                        "pass an initial value: arr.reduce(fn(a, b) => a + b, 0)",
                    )
                })?,
            };
            for v in items {
                acc = it.call2(&f, acc, v)?;
            }
            Ok(acc)
        }
        "find" | "find_index" => {
            let f = fn_arg(n, &args, 0)?;
            for (i, v) in snapshot().into_iter().enumerate() {
                if call_cb(it, &f, v.clone(), i)?.truthy() {
                    return Ok(if name == "find" { v } else { Value::Int(i as i64) });
                }
            }
            Ok(if name == "find" { Value::Null } else { Value::Int(-1) })
        }
        "any" | "all" => {
            let f = fn_arg(n, &args, 0)?;
            let want = name == "any";
            for (i, v) in snapshot().into_iter().enumerate() {
                if call_cb(it, &f, v, i)?.truthy() == want {
                    return Ok(Value::Bool(want));
                }
            }
            Ok(Value::Bool(!want))
        }
        "count" => {
            if args.is_empty() {
                return Ok(Value::Int(arr.borrow().len() as i64));
            }
            let f = fn_arg(n, &args, 0)?;
            let mut c = 0;
            for (i, v) in snapshot().into_iter().enumerate() {
                if call_cb(it, &f, v, i)?.truthy() {
                    c += 1;
                }
            }
            Ok(Value::Int(c))
        }
        "sum" => {
            let mut acc = Value::Int(0);
            for v in snapshot() {
                if !matches!(v, Value::Int(_) | Value::Float(_)) {
                    return Err(type_error(format!("sum() needs numbers, found {}", v.type_name())));
                }
                acc = it.binary(crate::syntax::ast::BinOp::Add, acc, v)?;
            }
            Ok(acc)
        }
        "min" | "max" => {
            let items = snapshot();
            let mut best: Option<Value> = None;
            for v in items {
                best = Some(match best {
                    None => v,
                    Some(b) => {
                        let o = compare(&v, &b).ok_or_else(|| {
                            type_error(format!("Cannot compare {} with {}", v.type_name(), b.type_name()))
                        })?;
                        if (name == "min" && o == Ordering::Less) || (name == "max" && o == Ordering::Greater) {
                            v
                        } else {
                            b
                        }
                    }
                });
            }
            Ok(best.unwrap_or(Value::Null))
        }
        "first" => Ok(arr.borrow().first().cloned().unwrap_or(Value::Null)),
        "last" => Ok(arr.borrow().last().cloned().unwrap_or(Value::Null)),
        "get" => {
            arity(n, &args, 1, 2)?;
            let i = int_arg(n, &args, 0)?;
            let a = arr.borrow();
            Ok(norm_index(i, a.len())
                .map(|k| a[k].clone())
                .unwrap_or_else(|| args.get(1).cloned().unwrap_or(Value::Null)))
        }
        "slice" => {
            arity(n, &args, 1, 2)?;
            let a = arr.borrow();
            let lo = int_arg(n, &args, 0)?;
            let hi = opt_int(n, &args, 1, a.len() as i64)?;
            let (x, y) = slice_bounds(lo, hi, a.len());
            Ok(Value::array(a[x..y].to_vec()))
        }
        "take" | "skip" => {
            let k = int_arg(n, &args, 0)?.max(0) as usize;
            let a = arr.borrow();
            let k = k.min(a.len());
            Ok(Value::array(if name == "take" { a[..k].to_vec() } else { a[k..].to_vec() }))
        }
        "concat" => {
            let mut v = snapshot();
            for a in &args {
                match a {
                    Value::Array(o) => v.extend(o.borrow().iter().cloned()),
                    other => return Err(type_error(format!("concat() needs arrays, got {}", other.type_name()))),
                }
            }
            Ok(Value::array(v))
        }
        "unique" => {
            let mut out: Vec<Value> = Vec::new();
            for v in snapshot() {
                if !out.iter().any(|o| values_equal(o, &v)) {
                    out.push(v);
                }
            }
            Ok(Value::array(out))
        }
        "flatten" => {
            let mut out = Vec::new();
            for v in snapshot() {
                match v {
                    Value::Array(inner) => out.extend(inner.borrow().iter().cloned()),
                    other => out.push(other),
                }
            }
            Ok(Value::array(out))
        }
        "chunk" => {
            let size = int_arg(n, &args, 0)?;
            if size <= 0 {
                return Err(rt("ValueError", "chunk() size must be positive"));
            }
            Ok(Value::array(snapshot().chunks(size as usize).map(|c| Value::array(c.to_vec())).collect()))
        }
        "zip" => {
            let Some(Value::Array(other)) = args.first() else {
                return Err(type_error("zip() needs an array"));
            };
            let other = other.borrow().clone();
            Ok(Value::array(snapshot().into_iter().zip(other).map(|(a, b)| Value::array(vec![a, b])).collect()))
        }
        "group_by" => {
            let f = fn_arg(n, &args, 0)?;
            let mut groups = Map::new();
            for v in snapshot() {
                let key = match it.call1(&f, v.clone())? {
                    Value::Str(s) => s.to_string(),
                    other => other.to_display(),
                };
                match groups.get(&key) {
                    Some(Value::Array(g)) => g.borrow_mut().push(v),
                    _ => groups.set(&key, Value::array(vec![v])),
                }
            }
            Ok(Value::map(groups))
        }
        "copy" => Ok(Value::array(snapshot())),
        _ => Err(no_method(obj, name, ARRAY_METHODS)),
    }
}

fn map_method(it: &mut Interp, m: Rc<RefCell<Map>>, obj: &Value, name: &str, args: Vec<Value>) -> R<Value> {
    let n = name;
    match name {
        "len" => Ok(Value::Int(m.borrow().len() as i64)),
        "is_empty" => Ok(Value::Bool(m.borrow().len() == 0)),
        "clear" => {
            arity(n, &args, 0, 0)?;
            *m.borrow_mut() = Map::new();
            Ok(Value::Null)
        }
        "keys" => Ok(Value::array(m.borrow().keys().iter().map(|k| Value::str(k)).collect())),
        "values" => Ok(Value::array(m.borrow().values().to_vec())),
        "entries" => {
            Ok(Value::array(m.borrow().iter().map(|(k, v)| Value::array(vec![Value::str(k), v.clone()])).collect()))
        }
        "has" => Ok(Value::Bool(m.borrow().contains(&str_arg(n, &args, 0)?))),
        "get" => {
            arity(n, &args, 1, 2)?;
            let k = str_arg(n, &args, 0)?;
            Ok(m.borrow().get(&k).cloned().unwrap_or_else(|| args.get(1).cloned().unwrap_or(Value::Null)))
        }
        "set" => {
            arity(n, &args, 2, 2)?;
            let k = str_arg(n, &args, 0)?;
            m.borrow_mut().set(&k, args[1].clone());
            Ok(Value::Null)
        }
        "remove" => {
            let k = str_arg(n, &args, 0)?;
            Ok(m.borrow_mut().remove(&k).unwrap_or(Value::Null))
        }
        "merge" => {
            let mut out = m.borrow().clone();
            for a in &args {
                match a {
                    Value::Map(o) => {
                        for (k, v) in o.borrow().iter() {
                            out.insert(k.clone(), v.clone());
                        }
                    }
                    other => return Err(type_error(format!("merge() needs maps, got {}", other.type_name()))),
                }
            }
            Ok(Value::map(out))
        }
        "copy" => Ok(Value::map(m.borrow().clone())),
        "each" | "filter" => {
            let f = fn_arg(n, &args, 0)?;
            let entries: Vec<(Rc<str>, Value)> = m.borrow().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            let mut out = Map::new();
            for (k, v) in entries {
                let r = it.call2(&f, Value::str(&k), v.clone())?;
                if name == "filter" && r.truthy() {
                    out.insert(k, v);
                }
            }
            Ok(if name == "filter" { Value::map(out) } else { Value::Null })
        }
        _ => Err(no_method(obj, name, MAP_METHODS)),
    }
}

fn num_method(obj: &Value, name: &str, args: Vec<Value>) -> R<Value> {
    let n = name;
    let x = match obj {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        _ => unreachable!(),
    };
    match name {
        "abs" => Ok(match obj {
            Value::Int(i) => {
                Value::Int(i.checked_abs().ok_or_else(|| rt("OverflowError", "Integer overflow in abs()"))?)
            }
            _ => Value::Float(x.abs()),
        }),
        "floor" => Ok(Value::Int(super::to_int(&Value::Float(x.floor()))?)),
        "ceil" => Ok(Value::Int(super::to_int(&Value::Float(x.ceil()))?)),
        "round" => {
            let d = opt_int(n, &args, 0, 0)?;
            if d <= 0 {
                Ok(Value::Int(super::to_int(&Value::Float(x.round()))?))
            } else {
                let p = 10f64.powi(d.min(15) as i32);
                Ok(Value::Float((x * p).round() / p))
            }
        }
        "fixed" => {
            let d = opt_int(n, &args, 0, 2)?.clamp(0, 20) as usize;
            Ok(Value::string(format!("{:.*}", d, x)))
        }
        "clamp" => {
            arity(n, &args, 2, 2)?;
            let lo = num_arg(n, &args, 0)?;
            let hi = num_arg(n, &args, 1)?;
            if lo.is_nan() || hi.is_nan() || lo > hi {
                return Err(rt("ValueError", "clamp(lo, hi) needs lo <= hi"));
            }
            Ok(match obj {
                Value::Int(i) if matches!((&args[0], &args[1]), (Value::Int(_), Value::Int(_))) => {
                    Value::Int((*i).clamp(lo as i64, hi as i64))
                }
                _ => Value::Float(x.clamp(lo, hi)),
            })
        }
        _ => {
            let _ = fmt_float;
            Err(no_method(obj, name, NUM_METHODS))
        }
    }
}

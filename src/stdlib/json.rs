//! `json.encode(value, pretty?)` and `json.decode(text)`.

use std::rc::Rc;

use super::{arity, make_module, str_arg};
use crate::runtime::interp::{R, rt, type_error};
use crate::runtime::value::{Map, Value};

const MAX_DEPTH: usize = 256;

pub fn module() -> Value {
    make_module(vec![
        (
            "encode",
            Value::native("json.encode", |_, args| {
                arity("json.encode", &args, 1, 2)?;
                let pretty = args.get(1).is_some_and(|v| v.truthy());
                let mut out = String::new();
                encode(&args[0], pretty, 0, &mut out)?;
                Ok(Value::string(out))
            }),
        ),
        (
            "decode",
            Value::native("json.decode", |_, args| {
                arity("json.decode", &args, 1, 1)?;
                let text = str_arg("json.decode", &args, 0)?;
                decode(&text)
            }),
        ),
    ])
}

pub fn encode_pretty(v: &Value) -> R<String> {
    let mut out = String::new();
    encode(v, true, 0, &mut out)?;
    Ok(out)
}

pub fn encode_value(v: &Value) -> R<String> {
    let mut out = String::new();
    encode(v, false, 0, &mut out)?;
    Ok(out)
}

fn encode_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Escaping these keeps JSON safe to embed inside <script> tags.
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn newline(pretty: bool, depth: usize, out: &mut String) {
    if pretty {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    }
}

fn encode(v: &Value, pretty: bool, depth: usize, out: &mut String) -> R<()> {
    if depth > MAX_DEPTH {
        return Err(rt("ValueError", "json.encode: value is nested too deeply (circular reference?)"));
    }
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => out.push_str(&n.to_string()),
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(rt("ValueError", "json.encode: NaN and infinity are not valid JSON"));
            }
            out.push_str(&crate::runtime::value::fmt_float(*f));
        }
        Value::Str(s) | Value::Html(s) => encode_str(s, out),
        Value::Array(a) => {
            let a = a.borrow();
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(pretty, depth + 1, out);
                encode(item, pretty, depth + 1, out)?;
            }
            if !a.is_empty() {
                newline(pretty, depth, out);
            }
            out.push(']');
        }
        Value::Map(m) => {
            let m = m.borrow();
            encode_object(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(), pretty, depth, out)?;
        }
        Value::Instance(inst) => {
            let mut pairs: Vec<(std::rc::Rc<str>, Value)> = Vec::new();
            if inst.def.decl.variant_of.is_some() {
                // enum values say which variant they are
                pairs.push((std::rc::Rc::from("variant"), Value::Str(inst.def.decl.name.clone())));
            }
            pairs.extend(inst.def.decl.fields.iter().map(|f| f.name.clone()).zip(inst.fields.borrow().iter().cloned()));
            encode_object(pairs, pretty, depth, out)?;
        }
        Value::Range(a, b) => {
            let arr = Value::array((*a..*b).take(10_000_000).map(Value::Int).collect());
            encode(&arr, pretty, depth, out)?;
        }
        Value::Error(e) => {
            let mut m = Map::new();
            m.set("kind", Value::Str(e.kind.clone()));
            m.set("message", Value::Str(e.message.clone()));
            encode(&Value::map(m), pretty, depth, out)?;
        }
        other => return Err(type_error(format!("json.encode: cannot encode {}", other.type_name()))),
    }
    Ok(())
}

fn encode_object(pairs: Vec<(Rc<str>, Value)>, pretty: bool, depth: usize, out: &mut String) -> R<()> {
    out.push('{');
    let mut first = true;
    for (k, v) in &pairs {
        if k.starts_with("__korr") || v.is_callable() {
            continue;
        }
        if !first {
            out.push(',');
        }
        first = false;
        newline(pretty, depth + 1, out);
        encode_str(k, out);
        out.push(':');
        if pretty {
            out.push(' ');
        }
        encode(v, pretty, depth + 1, out)?;
    }
    if !first {
        newline(pretty, depth, out);
    }
    out.push('}');
    Ok(())
}

pub fn decode(text: &str) -> R<Value> {
    let mut p = JsonParser { s: text.as_bytes(), i: 0, depth: 0 };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(p.err("unexpected trailing characters"));
    }
    Ok(v)
}

struct JsonParser<'a> {
    s: &'a [u8],
    i: usize,
    depth: usize,
}

impl JsonParser<'_> {
    fn err(&self, msg: &str) -> crate::runtime::interp::Flow {
        rt("JSONError", format!("Invalid JSON at position {}: {}", self.i, msg))
    }
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }
    fn lit(&mut self, word: &str, v: Value) -> R<Value> {
        if self.s[self.i..].starts_with(word.as_bytes()) {
            self.i += word.len();
            Ok(v)
        } else {
            Err(self.err("unexpected token"))
        }
    }
    fn value(&mut self) -> R<Value> {
        if self.i >= self.s.len() {
            return Err(self.err("unexpected end of input"));
        }
        match self.s[self.i] {
            b'n' => self.lit("null", Value::Null),
            b't' => self.lit("true", Value::Bool(true)),
            b'f' => self.lit("false", Value::Bool(false)),
            b'"' => Ok(Value::string(self.string()?)),
            b'[' => {
                self.enter()?;
                self.i += 1;
                let mut out = Vec::new();
                self.ws();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    self.depth -= 1;
                    return Ok(Value::array(out));
                }
                loop {
                    self.ws();
                    out.push(self.value()?);
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            break;
                        }
                        _ => return Err(self.err("expected ',' or ']'")),
                    }
                }
                self.depth -= 1;
                Ok(Value::array(out))
            }
            b'{' => {
                self.enter()?;
                self.i += 1;
                let mut m = Map::new();
                self.ws();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    self.depth -= 1;
                    return Ok(Value::map(m));
                }
                loop {
                    self.ws();
                    if self.peek() != Some(b'"') {
                        return Err(self.err("expected a string key"));
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.peek() != Some(b':') {
                        return Err(self.err("expected ':'"));
                    }
                    self.i += 1;
                    self.ws();
                    let v = self.value()?;
                    m.set(&k, v);
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            break;
                        }
                        _ => return Err(self.err("expected ',' or '}'")),
                    }
                }
                self.depth -= 1;
                Ok(Value::map(m))
            }
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(self.err("unexpected character")),
        }
    }
    fn enter(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.err("nested too deeply"));
        }
        Ok(())
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn number(&mut self) -> R<Value> {
        let start = self.i;
        let mut float = false;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        while let Some(c) = self.peek() {
            match c {
                b'0'..=b'9' => self.i += 1,
                b'.' | b'e' | b'E' | b'+' | b'-' => {
                    float = true;
                    self.i += 1;
                }
                _ => break,
            }
        }
        let txt = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
        if !float {
            if let Ok(n) = txt.parse::<i64>() {
                return Ok(Value::Int(n));
            }
        }
        txt.parse::<f64>().map(Value::Float).map_err(|_| self.err("invalid number"))
    }
    fn hex4(&mut self) -> R<u32> {
        let h = self.s.get(self.i..self.i + 4).ok_or_else(|| self.err("bad \\u escape"))?;
        let h = std::str::from_utf8(h).map_err(|_| self.err("bad \\u escape"))?;
        let n = u32::from_str_radix(h, 16).map_err(|_| self.err("bad \\u escape"))?;
        self.i += 4;
        Ok(n)
    }
    fn string(&mut self) -> R<String> {
        self.i += 1;
        let mut out = String::new();
        loop {
            let start = self.i;
            while self.i < self.s.len() && self.s[self.i] != b'"' && self.s[self.i] != b'\\' {
                if self.s[self.i] < 0x20 {
                    return Err(self.err("control character in string"));
                }
                self.i += 1;
            }
            out.push_str(std::str::from_utf8(&self.s[start..self.i]).map_err(|_| self.err("invalid UTF-8"))?);
            match self.peek() {
                None => return Err(self.err("unterminated string")),
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                _ => {
                    self.i += 1;
                    let c = self.peek().ok_or_else(|| self.err("unterminated string"))?;
                    self.i += 1;
                    match c {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let mut code = self.hex4()?;
                            if (0xD800..0xDC00).contains(&code) && self.s.get(self.i..self.i + 2) == Some(b"\\u") {
                                self.i += 2;
                                let low = self.hex4()?;
                                code = 0x10000 + ((code - 0xD800) << 10) + (low.wrapping_sub(0xDC00) & 0x3FF);
                            }
                            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        }
                        _ => return Err(self.err("invalid escape")),
                    }
                }
            }
        }
    }
}

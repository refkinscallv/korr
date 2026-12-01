//! `json.encode(value, pretty?)` and `json.decode(text)`.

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
    // Copy runs of characters that need no escaping in one go; every byte
    // that needs one is ASCII, so splitting at it keeps UTF-8 intact.
    let bytes = s.as_bytes();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            // Escaping these keeps JSON safe to embed inside <script> tags.
            b'<' => "\\u003c",
            b'>' => "\\u003e",
            b'&' => "\\u0026",
            b if b < 0x20 => "",
            _ => continue,
        };
        out.push_str(&s[start..i]);
        if esc.is_empty() {
            out.push_str(&format!("\\u{:04x}", b));
        } else {
            out.push_str(esc);
        }
        start = i + 1;
    }
    out.push_str(&s[start..]);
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
        Value::Int(n) => crate::runtime::value::push_int(out, *n),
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
            encode_object(m.iter().map(|(k, v)| (&**k, v)), pretty, depth, out)?;
        }
        Value::Instance(inst) => {
            let fields = inst.fields.borrow();
            // enum values say which variant they are
            let variant = inst.def.decl.variant_of.as_ref().map(|_| Value::str(&inst.def.decl.name));
            let tag = variant.as_ref().map(|v| ("variant", v));
            let rest = inst.def.decl.fields.iter().map(|f| &*f.name).zip(fields.iter());
            encode_object(tag.into_iter().chain(rest), pretty, depth, out)?;
        }
        Value::Range(r) => {
            let arr = Value::array((r.0..r.1).take(10_000_000).map(Value::Int).collect());
            encode(&arr, pretty, depth, out)?;
        }
        Value::Error(e) => {
            let mut m = Map::new();
            m.set("kind", Value::str(&e.kind));
            m.set("message", Value::str(&e.message));
            encode(&Value::map(m), pretty, depth, out)?;
        }
        other => return Err(type_error(format!("json.encode: cannot encode {}", other.type_name()))),
    }
    Ok(())
}

fn encode_object<'a>(
    pairs: impl Iterator<Item = (&'a str, &'a Value)>,
    pretty: bool,
    depth: usize,
    out: &mut String,
) -> R<()> {
    out.push('{');
    let mut first = true;
    for (k, v) in pairs {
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
    let mut p = JsonParser {
        s: text.as_bytes(),
        i: 0,
        depth: 0,
        keys: std::collections::HashMap::new(),
        scratch: String::new(),
    };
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
    /// Object keys seen so far: an array of objects repeats the same keys,
    /// which then share one allocation. Capped, so memory stays bounded.
    keys: std::collections::HashMap<Box<str>, std::rc::Rc<str>>,
    scratch: String,
}

const MAX_SHARED_KEYS: usize = 256;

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
            b'"' => {
                let mut out = String::new();
                self.string_into(&mut out)?;
                Ok(Value::string(out))
            }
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
                    let k = self.key()?;
                    self.ws();
                    if self.peek() != Some(b':') {
                        return Err(self.err("expected ':'"));
                    }
                    self.i += 1;
                    self.ws();
                    let v = self.value()?;
                    m.insert(k, v);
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
    /// An object key, shared with earlier identical keys.
    fn key(&mut self) -> R<std::rc::Rc<str>> {
        let mut buf = std::mem::take(&mut self.scratch);
        buf.clear();
        let r = self.string_into(&mut buf);
        let key = r.map(|()| match self.keys.get(buf.as_str()) {
            Some(k) => k.clone(),
            None => {
                let k: std::rc::Rc<str> = std::rc::Rc::from(buf.as_str());
                if self.keys.len() < MAX_SHARED_KEYS {
                    self.keys.insert(Box::from(buf.as_str()), k.clone());
                }
                k
            }
        });
        self.scratch = buf;
        key
    }
    /// Reads a string literal (the cursor is at its opening quote) into `out`.
    fn string_into(&mut self, out: &mut String) -> R<()> {
        self.i += 1;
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
                    return Ok(());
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

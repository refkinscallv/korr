//! Runtime values.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::Rc;

use crate::runtime::interp::{Interp, R};
use crate::runtime::vm::{IterState, Proto};
use crate::syntax::ast::StructDecl;

/// A module's global variables. Slots are assigned by the resolver.
pub struct Env {
    pub slots: RefCell<Vec<Value>>,
}

impl Env {
    pub fn new(size: usize) -> Rc<Env> {
        Rc::new(Env { slots: RefCell::new(vec![Value::Null; size]) })
    }
}

/// A function value: compiled code + captured variables + its module.
pub struct Closure {
    pub proto: Rc<Proto>,
    pub upvals: Vec<Rc<RefCell<Value>>>,
    pub module: Rc<Env>,
}

pub type NativeFn = dyn Fn(&mut Interp, Vec<Value>) -> R<Value>;

pub struct Native {
    pub name: Rc<str>,
    pub f: Box<NativeFn>,
}

/// FNV-1a: a fast hasher for maps whose keys come from the program source
/// (method names), never from user input. Maps that hold user data (`Map`)
/// keep std's randomly keyed SipHash, which resists hash-flooding attacks.
#[derive(Default)]
pub struct FnvHasher(u64);

impl std::hash::Hasher for FnvHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 { 0xcbf2_9ce4_8422_2325 } else { self.0 };
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = h;
    }
}

/// Appends the decimal form of `n` (no allocation, no formatting machinery).
pub fn push_int(out: &mut String, n: i64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut u = n.unsigned_abs();
    loop {
        i -= 1;
        buf[i] = b'0' + (u % 10) as u8;
        u /= 10;
        if u == 0 {
            break;
        }
    }
    if n < 0 {
        out.push('-');
    }
    for &b in &buf[i..] {
        out.push(b as char);
    }
}

pub type MethodMap = HashMap<Rc<str>, Rc<Closure>, std::hash::BuildHasherDefault<FnvHasher>>;

pub struct StructDef {
    /// Unique for the life of the process (never reused, unlike an address),
    /// so inline caches can remember "struct #id has field x at index i".
    pub id: u64,
    pub decl: Rc<StructDecl>,
    /// Zero-argument closures computing each field's default (if any).
    pub defaults: Vec<Option<Value>>,
    pub methods: RefCell<MethodMap>,
}

/// A new, never used `StructDef::id`.
pub fn next_struct_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl StructDef {
    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.decl.fields.iter().position(|f| &*f.name == name)
    }
}

pub struct Instance {
    pub def: Rc<StructDef>,
    pub fields: RefCell<Vec<Value>>,
}

pub struct KError {
    pub kind: Rc<str>,
    pub message: Rc<str>,
    pub line: Cell<u32>,
    pub file: RefCell<Option<Rc<str>>>,
    pub trace: RefCell<Vec<String>>,
    pub hint: Option<String>,
}

/// Insertion-ordered string-keyed map (like JS objects, PHP arrays, Python dicts).
///
/// Small maps (records, JSON objects, options) are searched linearly, which is
/// faster than hashing and allocates nothing extra. The hash index is built
/// once a map grows past `LINEAR_MAX` keys; it uses std's randomly keyed
/// SipHash, so large maps filled from user input resist hash flooding.
#[derive(Clone, Default)]
pub struct Map {
    keys: Vec<Rc<str>>,
    vals: Vec<Value>,
    /// Empty while the map is small; otherwise maps every key to its position.
    index: HashMap<Rc<str>, usize>,
}

const LINEAR_MAX: usize = 8;

impl Map {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    #[inline]
    fn find(&self, k: &str) -> Option<usize> {
        if self.index.is_empty() { self.keys.iter().position(|x| &**x == k) } else { self.index.get(k).copied() }
    }
    pub fn get(&self, k: &str) -> Option<&Value> {
        self.find(k).map(|i| &self.vals[i])
    }
    /// `get` with a remembered position (an inline cache at one `map.key` site
    /// in the code). The hint is only trusted after checking that the key there
    /// is still `k`; keys are unique, so that position then holds the current
    /// value whatever happened to the map in between.
    #[inline]
    pub fn get_hinted(&self, k: &str, hint: &Cell<u32>) -> Option<&Value> {
        let h = hint.get() as usize;
        if let Some(key) = self.keys.get(h) {
            if &**key == k {
                return Some(&self.vals[h]);
            }
        }
        let i = self.find(k)?;
        hint.set(i as u32);
        Some(&self.vals[i])
    }
    pub fn contains(&self, k: &str) -> bool {
        self.find(k).is_some()
    }
    fn push_new(&mut self, k: Rc<str>, v: Value) {
        if !self.index.is_empty() {
            self.index.insert(k.clone(), self.keys.len());
        } else if self.keys.len() == LINEAR_MAX {
            self.index.reserve(LINEAR_MAX * 2);
            for (i, key) in self.keys.iter().enumerate() {
                self.index.insert(key.clone(), i);
            }
            self.index.insert(k.clone(), self.keys.len());
        }
        self.keys.push(k);
        self.vals.push(v);
    }
    pub fn insert(&mut self, k: Rc<str>, v: Value) {
        match self.find(&k) {
            Some(i) => self.vals[i] = v,
            None => self.push_new(k, v),
        }
    }
    /// Inserts or replaces; allocates the key only when it is new.
    pub fn set(&mut self, k: &str, v: Value) {
        match self.find(k) {
            Some(i) => self.vals[i] = v,
            None => self.push_new(Rc::from(k), v),
        }
    }
    pub fn remove(&mut self, k: &str) -> Option<Value> {
        let i = self.find(k)?;
        self.keys.remove(i);
        let v = self.vals.remove(i);
        if !self.index.is_empty() {
            self.index.remove(k);
            for (j, key) in self.keys.iter().enumerate().skip(i) {
                self.index.insert(key.clone(), j);
            }
        }
        Some(v)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&Rc<str>, &Value)> {
        self.keys.iter().zip(self.vals.iter())
    }
    pub fn keys(&self) -> &[Rc<str>] {
        &self.keys
    }
    pub fn values(&self) -> &[Value] {
        &self.vals
    }
}

#[derive(Clone)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// Text. `Rc<String>` rather than `Rc<str>`: a string with a single owner
    /// can grow in place (`s += "x"` is amortised O(1) instead of a full copy),
    /// and a string built in a buffer becomes a value without being copied.
    Str(Rc<String>),
    /// Trusted HTML produced by `html"..."` templates (never re-escaped).
    Html(Rc<String>),
    Array(Rc<RefCell<Vec<Value>>>),
    Map(Rc<RefCell<Map>>),
    Func(Rc<Closure>),
    Native(Rc<Native>),
    Bound(Rc<(Value, Rc<Closure>)>),
    Struct(Rc<StructDef>),
    Instance(Rc<Instance>),
    /// Half-open integer range `start..end`. Boxed so that `Value` stays
    /// 16 bytes (every register, array element and map value is a `Value`).
    Range(Rc<(i64, i64)>),
    Error(Rc<KError>),
    // ---- VM-internal values; never visible to Korr programs ----
    /// A variable captured by a closure (shared, mutable cell).
    Boxed(Rc<RefCell<Value>>),
    /// State of a running `for` loop.
    Iter(Rc<RefCell<IterState>>),
    /// A parameter that was not passed (its default will be computed).
    Missing,
}

impl Value {
    pub fn str(s: &str) -> Value {
        Value::Str(Rc::new(s.to_owned()))
    }
    pub fn string(s: String) -> Value {
        Value::Str(Rc::new(s))
    }
    pub fn html(s: String) -> Value {
        Value::Html(Rc::new(s))
    }
    pub fn array(v: Vec<Value>) -> Value {
        Value::Array(Rc::new(RefCell::new(v)))
    }
    pub fn map(m: Map) -> Value {
        Value::Map(Rc::new(RefCell::new(m)))
    }
    pub fn native(name: &str, f: impl Fn(&mut Interp, Vec<Value>) -> R<Value> + 'static) -> Value {
        Value::Native(Rc::new(Native { name: Rc::from(name), f: Box::new(f) }))
    }

    pub fn type_name(&self) -> String {
        match self {
            Value::Null => "null".into(),
            Value::Bool(_) => "bool".into(),
            Value::Int(_) => "int".into(),
            Value::Float(_) => "float".into(),
            Value::Str(_) => "str".into(),
            Value::Html(_) => "html".into(),
            Value::Array(_) => "array".into(),
            Value::Map(_) => "map".into(),
            Value::Func(_) | Value::Native(_) | Value::Bound(_) => "fn".into(),
            Value::Struct(_) => "struct".into(),
            Value::Instance(i) => i.def.decl.variant_of.as_deref().unwrap_or(&i.def.decl.name).to_string(),
            Value::Range(..) => "range".into(),
            Value::Error(_) => "error".into(),
            Value::Boxed(b) => b.borrow().type_name(),
            Value::Iter(_) | Value::Missing => "internal".into(),
        }
    }

    #[inline]
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Int(n) => *n != 0,
            Value::Float(f) => *f != 0.0,
            Value::Str(s) | Value::Html(s) => !s.is_empty(),
            Value::Array(a) => !a.borrow().is_empty(),
            Value::Map(m) => m.borrow().len() > 0,
            Value::Range(r) => r.0 < r.1,
            _ => true,
        }
    }

    pub fn is_callable(&self) -> bool {
        matches!(self, Value::Func(_) | Value::Native(_) | Value::Bound(_) | Value::Struct(_))
    }

    /// Text used by print() and string interpolation.
    pub fn to_display(&self) -> String {
        match self {
            Value::Str(s) | Value::Html(s) => s.to_string(),
            other => other.repr(),
        }
    }

    /// Appends the `to_display` text to `out` without a temporary string.
    pub fn write_display(&self, out: &mut String) {
        match self {
            Value::Str(s) | Value::Html(s) => out.push_str(s),
            Value::Int(n) => push_int(out, *n),
            other => other.write_repr(out, 0),
        }
    }

    /// Source-like representation (strings quoted).
    pub fn repr(&self) -> String {
        let mut out = String::new();
        self.write_repr(&mut out, 0);
        out
    }

    fn write_repr(&self, out: &mut String, depth: usize) {
        if depth > 64 {
            out.push_str("...");
            return;
        }
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Int(n) => push_int(out, *n),
            Value::Float(f) => out.push_str(&fmt_float(*f)),
            Value::Str(s) => out.push_str(&quote(s)),
            Value::Html(s) => {
                out.push_str("html");
                out.push_str(&quote(s));
            }
            Value::Array(a) => {
                out.push('[');
                for (i, v) in a.borrow().iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    v.write_repr(out, depth + 1);
                }
                out.push(']');
            }
            Value::Map(m) => {
                let m = m.borrow();
                if m.len() == 0 {
                    out.push_str("{}");
                    return;
                }
                out.push_str("{ ");
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if is_plain_key(k) {
                        out.push_str(k);
                    } else {
                        out.push_str(&quote(k));
                    }
                    out.push_str(": ");
                    v.write_repr(out, depth + 1);
                }
                out.push_str(" }");
            }
            Value::Func(c) => {
                let _ = write!(out, "<fn {}>", c.proto.name);
            }
            Value::Native(n) => {
                let _ = write!(out, "<builtin fn {}>", n.name);
            }
            Value::Bound(b) => {
                let _ = write!(out, "<method {}>", b.1.proto.name);
            }
            Value::Struct(s) => {
                let _ = write!(out, "<struct {}>", s.decl.name);
            }
            Value::Instance(inst) if inst.def.decl.variant_of.is_some() => {
                // Shape.Circle(r: 2.0), or Shape.Empty
                let _ = write!(out, "{}.{}", inst.def.decl.variant_of.as_deref().unwrap_or(""), inst.def.decl.name);
                if !inst.def.decl.fields.is_empty() {
                    out.push('(');
                    for (i, (f, v)) in inst.def.decl.fields.iter().zip(inst.fields.borrow().iter()).enumerate() {
                        if i > 0 {
                            out.push_str(", ");
                        }
                        let _ = write!(out, "{}: ", f.name);
                        v.write_repr(out, depth + 1);
                    }
                    out.push(')');
                }
            }
            Value::Instance(inst) => {
                let _ = write!(out, "{} {{ ", inst.def.decl.name);
                for (i, (f, v)) in inst.def.decl.fields.iter().zip(inst.fields.borrow().iter()).enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{}: ", f.name);
                    v.write_repr(out, depth + 1);
                }
                out.push_str(" }");
            }
            Value::Range(r) => {
                let _ = write!(out, "{}..{}", r.0, r.1);
            }
            Value::Error(e) => {
                let _ = write!(out, "{}: {}", e.kind, e.message);
            }
            Value::Boxed(b) => b.borrow().write_repr(out, depth),
            Value::Iter(_) | Value::Missing => out.push_str("<internal>"),
        }
    }
}

fn is_plain_key(k: &str) -> bool {
    let mut chars = k.chars();
    matches!(chars.next(), Some(c) if c.is_alphabetic() || c == '_') && chars.all(|c| c.is_alphanumeric() || c == '_')
}

pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn fmt_float(f: f64) -> String {
    if f.is_nan() {
        "nan".into()
    } else if f.is_infinite() {
        if f > 0.0 { "inf".into() } else { "-inf".into() }
    } else if f.fract() == 0.0 && f.abs() < 1e16 {
        format!("{:.1}", f)
    } else {
        format!("{}", f)
    }
}

/// Structural equality (like Python / PHP `==`), numbers compare across int/float.
pub fn values_equal(a: &Value, b: &Value) -> bool {
    eq_depth(a, b, 0)
}

fn eq_depth(a: &Value, b: &Value, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Int(x), Value::Float(y)) | (Value::Float(y), Value::Int(x)) => (*x as f64) == *y,
        (Value::Str(x) | Value::Html(x), Value::Str(y) | Value::Html(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => {
            if Rc::ptr_eq(x, y) {
                return true;
            }
            let (x, y) = (x.borrow(), y.borrow());
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| eq_depth(a, b, depth + 1))
        }
        (Value::Map(x), Value::Map(y)) => {
            if Rc::ptr_eq(x, y) {
                return true;
            }
            let (x, y) = (x.borrow(), y.borrow());
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| eq_depth(v, w, depth + 1)))
        }
        (Value::Instance(x), Value::Instance(y)) => {
            Rc::ptr_eq(x, y)
                || (Rc::ptr_eq(&x.def, &y.def)
                    && x.fields.borrow().iter().zip(y.fields.borrow().iter()).all(|(a, b)| eq_depth(a, b, depth + 1)))
        }
        (Value::Range(x), Value::Range(y)) => x == y,
        (Value::Func(x), Value::Func(y)) => Rc::ptr_eq(x, y),
        (Value::Native(x), Value::Native(y)) => Rc::ptr_eq(x, y),
        (Value::Struct(x), Value::Struct(y)) => Rc::ptr_eq(x, y),
        (Value::Error(x), Value::Error(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn value_is_two_words() {
        // Registers, array elements and map values are all `Value`s; keeping it
        // at 16 bytes halves memory traffic compared with 24.
        assert_eq!(std::mem::size_of::<super::Value>(), 16);
    }
}

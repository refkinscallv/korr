//! The interpreter: owns the runtime state (globals, modules, the VM stack)
//! and implements the semantics shared by the VM and the standard library
//! (operators, field access, indexing, calls, type checks, imports).
//!
//! Execution itself happens in the bytecode VM (`vm.rs`); programs are
//! compiled by `compiler.rs`.
//!
//! Safety properties:
//! * no `unsafe` code; all indexing is bounds-checked,
//! * integer overflow, division by zero and out-of-range indexes raise errors
//!   instead of silently producing wrong values,
//! * call depth is limited so runaway recursion cannot exhaust memory.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use crate::compiler::resolver::{ProgramInfo, Resolver};
use crate::error::{KorrError, suggest};
use crate::runtime::value::*;
use crate::runtime::vm::Frame;
use crate::stdlib;
use crate::syntax::ast::*;
use crate::syntax::lexer::tokenize;
use crate::syntax::parser::parse;

/// A runtime error travelling up the call stack.
pub enum Flow {
    Throw(Value),
}

impl std::fmt::Debug for Flow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Flow::Throw(v) = self;
        write!(f, "Throw({})", v.repr())
    }
}

pub type R<T> = Result<T, Flow>;

pub const MAX_DEPTH: usize = 2500;

pub fn make_error(kind: &str, msg: impl Into<String>, hint: Option<String>) -> Value {
    let msg: String = msg.into();
    Value::Error(Rc::new(KError {
        kind: Rc::from(kind),
        message: Rc::from(msg.as_str()),
        line: Cell::new(0),
        file: RefCell::new(None),
        trace: RefCell::new(Vec::new()),
        hint,
    }))
}

/// Creates a runtime error to be propagated with `?`.
pub fn rt(kind: &str, msg: impl Into<String>) -> Flow {
    Flow::Throw(make_error(kind, msg, None))
}

pub fn rt_hint(kind: &str, msg: impl Into<String>, hint: impl Into<String>) -> Flow {
    Flow::Throw(make_error(kind, msg, Some(hint.into())))
}

pub fn type_error(msg: impl Into<String>) -> Flow {
    rt("TypeError", msg)
}

pub fn korr_error_from_value(v: &Value, default_file: &str) -> KorrError {
    match v {
        Value::Error(e) => KorrError {
            kind: e.kind.to_string(),
            message: e.message.to_string(),
            line: e.line.get(),
            file: Some(e.file.borrow().as_deref().unwrap_or(default_file).to_string()),
            hint: e.hint.clone(),
            trace: e.trace.borrow().clone(),
        },
        other => KorrError::new("Error", other.to_display(), 0),
    }
}

fn error_from_korr(e: &KorrError, file: &str) -> Value {
    let v = make_error(&e.kind, e.message.clone(), e.hint.clone());
    if let Value::Error(k) = &v {
        k.line.set(e.line);
        *k.file.borrow_mut() = Some(Rc::from(file));
    }
    v
}

pub struct Interp {
    pub builtins: Vec<Value>,
    pub builtin_index: Rc<HashMap<String, u32>>,
    modules: HashMap<String, Value>,
    loading: HashSet<String>,
    pub dirs: Vec<PathBuf>,
    pub files: Vec<Rc<str>>,
    pub sources: HashMap<String, Rc<str>>,
    pub bundle: Option<Rc<HashMap<String, String>>>,
    /// How to start this program again, for server workers (`None` in the REPL).
    pub program: Option<std::sync::Arc<crate::runtime::workers::ProgramSpec>>,
    pub start: Instant,
    pub script_args: Vec<String>,
    pub rng: Cell<u64>,
    /// Variables loaded with os.load_env() (real environment variables take precedence).
    pub dotenv: HashMap<String, String>,
    /// VM registers of every active call.
    pub stack: Vec<Value>,
    /// VM call frames.
    pub frames: Vec<Frame>,
    /// Active `try` handlers of all frames, innermost last (each records its frame).
    pub handlers: Vec<crate::runtime::vm::Handler>,
}

impl Interp {
    pub fn new(script_args: Vec<String>) -> Self {
        let list = stdlib::builtins();
        let mut index = HashMap::new();
        let mut builtins = Vec::new();
        for (i, (name, v)) in list.into_iter().enumerate() {
            index.insert(name.to_string(), i as u32);
            builtins.push(v);
        }
        let seed = {
            use std::hash::{BuildHasher, Hasher};
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(1),
            );
            h.finish() | 1
        };
        Interp {
            builtins,
            builtin_index: Rc::new(index),
            modules: HashMap::new(),
            loading: HashSet::new(),
            dirs: Vec::new(),
            files: Vec::new(),
            sources: HashMap::new(),
            bundle: None,
            program: None,
            start: Instant::now(),
            script_args,
            rng: Cell::new(seed),
            dotenv: HashMap::new(),
            stack: Vec::with_capacity(1024),
            frames: Vec::with_capacity(64),
            handlers: Vec::new(),
        }
    }

    pub fn new_resolver(&self) -> Resolver {
        Resolver::new(self.builtin_index.clone())
    }

    /// A resolver whose `__dir__` / `__file__` point at `file` (made absolute).
    pub fn resolver_for(&self, file: &str) -> Resolver {
        let mut r = self.new_resolver();
        let path = Path::new(file);
        let abs = if self.bundle.is_some() {
            // A bundled program's files (public/, .env, ...) live next to the
            // executable, wherever it is started from (e.g. by systemd).
            let exe_dir = std::env::current_exe()
                .and_then(|e| e.canonicalize())
                .map(plain_path)
                .ok()
                .and_then(|e| e.parent().map(Path::to_path_buf));
            Some(match exe_dir {
                Some(d) => d.join(path),
                None => path.to_path_buf(),
            })
        } else {
            path.canonicalize().ok().map(plain_path)
        };
        match abs {
            Some(p) => {
                r.file = Rc::from(p.to_string_lossy().as_ref());
                let dir = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
                r.dir = Rc::from(if dir.is_empty() { ".".to_string() } else { dir }.as_str());
            }
            None => {
                r.file = Rc::from(file);
                r.dir = Rc::from(
                    std::env::current_dir()
                        .map(|d| d.to_string_lossy().to_string())
                        .unwrap_or_else(|_| ".".into())
                        .as_str(),
                );
            }
        }
        r
    }

    pub fn compile(&self, src: &str, resolver: &mut Resolver) -> Result<(Vec<Stmt>, ProgramInfo), KorrError> {
        let toks = tokenize(src)?;
        let mut ast = parse(toks)?;
        let info = resolver.resolve_program(&mut ast)?;
        Ok((ast, info))
    }

    /// Compiles and runs a whole program. `file` is used for error messages
    /// and as the base directory for relative imports.
    pub fn run_main(&mut self, src: &str, file: &str) -> Result<(Rc<Env>, ProgramInfo), KorrError> {
        self.sources.insert(file.to_string(), Rc::from(src));
        let mut resolver = self.resolver_for(file);
        let (ast, info) = self.compile(src, &mut resolver).map_err(|mut e| {
            e.file = Some(file.to_string());
            e
        })?;
        let env = Env::new(info.num_slots as usize);
        let dir = Path::new(file).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        self.dirs.push(dir);
        self.files.push(Rc::from(file));
        let r = self.exec_program(&ast, &info, &env);
        self.dirs.pop();
        self.files.pop();
        match r {
            Ok(()) => Ok((env, info)),
            Err(Flow::Throw(v)) => Err(korr_error_from_value(&v, file)),
        }
    }

    /// Compiles a module body to bytecode and runs it with `env` as its globals.
    pub fn exec_program(&mut self, stmts: &[Stmt], info: &ProgramInfo, env: &Rc<Env>) -> R<()> {
        let file: Rc<str> = self.files.last().cloned().unwrap_or_else(|| Rc::from("<input>"));
        let proto = crate::compiler::compile_module(stmts, info.num_slots, file.clone(), false, false);
        let r = self.run_module_proto(proto, env.clone());
        if let Err(Flow::Throw(Value::Error(e))) = &r {
            if e.file.borrow().is_none() {
                *e.file.borrow_mut() = Some(file);
            }
        }
        r.map(|_| ())
    }

    /// Runs one REPL entry; returns the value of a trailing expression.
    pub fn run_repl(&mut self, stmts: &[Stmt], info: &ProgramInfo, env: &Rc<Env>) -> R<Value> {
        let proto = crate::compiler::compile_module(stmts, info.num_slots, Rc::from("<repl>"), true, true);
        self.run_module_proto(proto, env.clone())
    }

    // ---------- calls ----------

    /// Calls any callable value (used by natives and the standard library).
    pub fn call(&mut self, f: &Value, args: Vec<Value>, named: Vec<(Rc<str>, Value)>) -> R<Value> {
        match f {
            Value::Func(c) => {
                let c = c.clone();
                self.call_closure(&c, None, args, named)
            }
            Value::Bound(b) => {
                let (this, c) = (b.0.clone(), b.1.clone());
                self.call_closure(&c, Some(this), args, named)
            }
            Value::Native(n) => {
                if !named.is_empty() {
                    return Err(type_error(format!("Built-in function {}() does not accept named arguments", n.name)));
                }
                let n = n.clone();
                (n.f)(self, args)
            }
            Value::Struct(sd) => {
                let sd = sd.clone();
                self.construct(&sd, args, named)
            }
            other => Err(type_error(format!("{} is not a function", other.type_name()))),
        }
    }

    /// Convenience for natives calling back into Korr code.
    pub fn call_simple(&mut self, f: &Value, args: Vec<Value>) -> R<Value> {
        self.call(f, args, Vec::new())
    }

    fn construct(&mut self, sd: &Rc<StructDef>, args: Vec<Value>, named: Vec<(Rc<str>, Value)>) -> R<Value> {
        let fields = &sd.decl.fields;
        let name = &sd.decl.name;
        if args.len() > fields.len() {
            return Err(type_error(format!(
                "{} has {} field(s) but {} values were given",
                name,
                fields.len(),
                args.len()
            )));
        }
        // Positional values first, then named ones; `Missing` marks a field
        // that still needs its default.
        let mut out = args;
        out.resize_with(fields.len(), || Value::Missing);
        for (k, v) in named {
            place_named(sd, &mut out, &k, v)?;
        }
        self.finish_instance(sd, out)
    }

    /// Completes a struct instance whose fields are in `out` (`Missing` where
    /// nothing was given): computes defaults and checks the declared field types.
    pub fn finish_instance(&mut self, sd: &Rc<StructDef>, mut out: Vec<Value>) -> R<Value> {
        let fields = &sd.decl.fields;
        let name = &sd.decl.name;
        for (fi, f) in fields.iter().enumerate() {
            if matches!(out[fi], Value::Missing) {
                out[fi] = match &sd.defaults[fi] {
                    Some(thunk) => {
                        let thunk = thunk.clone();
                        self.call(&thunk, Vec::new(), Vec::new())?
                    }
                    None => {
                        return Err(rt_hint(
                            "TypeError",
                            format!("Missing field '{}' when creating {}", f.name, name),
                            format!("pass it by name: {}({}: ...)", name, f.name),
                        ));
                    }
                };
            }
            if let Some(t) = &f.ty {
                let v = &out[fi];
                if !self.type_matches(v, t) {
                    return Err(type_error(format!(
                        "Field '{}' of {} expects {}, got {}",
                        f.name,
                        name,
                        t.name(),
                        v.type_name()
                    )));
                }
            }
        }
        Ok(Value::Instance(Rc::new(Instance { def: sd.clone(), fields: RefCell::new(out) })))
    }

    pub fn call_method(&mut self, obj: Value, name: &str, args: Vec<Value>, named: Vec<(Rc<str>, Value)>) -> R<Value> {
        match &obj {
            Value::Instance(inst) => {
                let m = inst.def.methods.borrow().get(name).cloned();
                if let Some(m) = m {
                    return self.call_closure(&m, Some(obj.clone()), args, named);
                }
                if let Some(i) = inst.def.field_index(name) {
                    let f = inst.fields.borrow()[i].clone();
                    if f.is_callable() {
                        return self.call(&f, args, named);
                    }
                }
                let methods: Vec<String> = inst.def.methods.borrow().keys().map(|k| k.to_string()).collect();
                let mut e = format!("{} has no method '{}'", inst.def.decl.name, name);
                if let Some(s) = suggest(name, methods.iter().map(|s| s.as_str())) {
                    e.push_str(&format!(" (did you mean '{}'?)", s));
                }
                return Err(type_error(e));
            }
            Value::Struct(sd) => {
                let m = sd.methods.borrow().get(name).cloned();
                return match m {
                    Some(m) => self.call_closure(&m, None, args, named),
                    None => Err(type_error(format!("{} has no static method '{}'", sd.decl.name, name))),
                };
            }
            Value::Map(m) => {
                let v = m.borrow().get(name).cloned();
                if let Some(v) = v {
                    if v.is_callable() {
                        return self.call(&v, args, named);
                    }
                }
            }
            _ => {}
        }
        if !named.is_empty() {
            return Err(type_error(format!("Method {}() does not accept named arguments", name)));
        }
        stdlib::methods::call_method(self, obj, name, args)
    }

    // ---------- fields & indexing ----------

    pub fn get_field(&mut self, obj: &Value, name: &str) -> R<Value> {
        match obj {
            Value::Map(m) => Ok(m.borrow().get(name).cloned().unwrap_or(Value::Null)),
            Value::Instance(inst) => {
                if let Some(i) = inst.def.field_index(name) {
                    return Ok(inst.fields.borrow()[i].clone());
                }
                if let Some(m) = inst.def.methods.borrow().get(name) {
                    return Ok(Value::Bound(Rc::new((obj.clone(), m.clone()))));
                }
                let mut e = format!("{} has no field '{}'", inst.def.decl.name, name);
                if let Some(s) = suggest(name, inst.def.decl.fields.iter().map(|f| &*f.name)) {
                    e.push_str(&format!(" (did you mean '{}'?)", s));
                }
                Err(type_error(e))
            }
            Value::Struct(sd) => match sd.methods.borrow().get(name) {
                Some(m) => Ok(Value::Func(m.clone())),
                None => Err(type_error(format!("{} has no static method '{}'", sd.decl.name, name))),
            },
            Value::Error(e) => Ok(match name {
                "message" => Value::str(&e.message),
                "kind" => Value::str(&e.kind),
                "line" => Value::Int(e.line.get() as i64),
                "trace" => Value::array(e.trace.borrow().iter().map(|s| Value::str(s)).collect()),
                _ => return Err(type_error(format!("error has no field '{}' (use .message, .kind, .line)", name))),
            }),
            Value::Null => Err(rt_hint(
                "TypeError",
                format!("Cannot read field '{}' of null", name),
                format!("use optional chaining: value?.{}", name),
            )),
            other => Err(rt_hint(
                "TypeError",
                format!("{} has no field '{}'", other.type_name(), name),
                format!("methods need parentheses: value.{}()", name),
            )),
        }
    }

    pub fn set_field(&mut self, obj: &Value, name: &str, v: Value) -> R<()> {
        match obj {
            Value::Map(m) => {
                m.borrow_mut().set(name, v);
                Ok(())
            }
            Value::Instance(inst) => {
                let Some(i) = inst.def.field_index(name) else {
                    return Err(type_error(format!("{} has no field '{}'", inst.def.decl.name, name)));
                };
                if let Some(t) = &inst.def.decl.fields[i].ty {
                    if !self.type_matches(&v, t) {
                        return Err(type_error(format!(
                            "Field '{}' of {} expects {}, got {}",
                            name,
                            inst.def.decl.name,
                            t.name(),
                            v.type_name()
                        )));
                    }
                }
                inst.fields.borrow_mut()[i] = v;
                Ok(())
            }
            other => Err(type_error(format!("Cannot set field '{}' on {}", name, other.type_name()))),
        }
    }

    pub fn index_get(&mut self, o: &Value, i: &Value) -> R<Value> {
        match (o, i) {
            (Value::Array(a), Value::Int(n)) => {
                let a = a.borrow();
                match norm_index(*n, a.len()) {
                    Some(k) => Ok(a[k].clone()),
                    None => Err(rt_hint(
                        "IndexError",
                        format!("Index {} is out of range (array length is {})", n, a.len()),
                        "use arr.get(i) to get null instead of an error",
                    )),
                }
            }
            (Value::Array(a), Value::Range(r)) => {
                let a = a.borrow();
                let (s, e) = slice_bounds(r.0, r.1, a.len());
                Ok(Value::array(a[s..e].to_vec()))
            }
            (Value::Str(s), Value::Int(n)) => {
                let len = s.chars().count();
                match norm_index(*n, len) {
                    Some(k) => Ok(Value::string(s.chars().nth(k).unwrap().to_string())),
                    None => Err(rt("IndexError", format!("Index {} is out of range (string length is {})", n, len))),
                }
            }
            (Value::Str(s), Value::Range(r)) => {
                let len = s.chars().count();
                let (a, b) = slice_bounds(r.0, r.1, len);
                Ok(Value::string(s.chars().skip(a).take(b - a).collect()))
            }
            (Value::Map(m), Value::Str(k)) => Ok(m.borrow().get(k).cloned().unwrap_or(Value::Null)),
            (Value::Map(_), other) => Err(type_error(format!("Map keys must be str, got {}", other.type_name()))),
            (Value::Instance(_), Value::Str(k)) => self.get_field(o, k),
            (Value::Range(r), Value::Int(n)) => {
                let len = (r.1 - r.0).max(0) as usize;
                match norm_index(*n, len) {
                    Some(k) => Ok(Value::Int(r.0 + k as i64)),
                    None => Err(rt("IndexError", format!("Index {} is out of range", n))),
                }
            }
            (Value::Null, _) => {
                Err(rt_hint("TypeError", "Cannot index into null", "use optional chaining: value?.[i]"))
            }
            (o, i) => Err(type_error(format!("Cannot index {} with {}", o.type_name(), i.type_name()))),
        }
    }

    pub fn index_set(&mut self, o: &Value, i: &Value, v: Value) -> R<()> {
        match (o, i) {
            (Value::Array(a), Value::Int(n)) => {
                let mut a = a.borrow_mut();
                let len = a.len();
                match norm_index(*n, len) {
                    Some(k) => {
                        a[k] = v;
                        Ok(())
                    }
                    None => Err(rt_hint(
                        "IndexError",
                        format!("Index {} is out of range (array length is {})", n, len),
                        "use arr.push(value) to add new items",
                    )),
                }
            }
            (Value::Map(m), Value::Str(k)) => {
                m.borrow_mut().set(k, v);
                Ok(())
            }
            (Value::Map(_), other) => Err(type_error(format!("Map keys must be str, got {}", other.type_name()))),
            (Value::Instance(_), Value::Str(k)) => self.set_field(o, k, v),
            (Value::Str(_), _) => Err(type_error("Strings are immutable; build a new string instead")),
            (o, i) => Err(type_error(format!("Cannot assign to index {} of {}", i.type_name(), o.type_name()))),
        }
    }

    // ---------- operators ----------

    #[inline(never)]
    pub fn binary(&self, op: BinOp, a: Value, b: Value) -> R<Value> {
        use Value::{Float, Int};
        if let (Int(x), Int(y)) = (&a, &b) {
            let (x, y) = (*x, *y);
            let r = match op {
                BinOp::Add => x.checked_add(y),
                BinOp::Sub => x.checked_sub(y),
                BinOp::Mul => x.checked_mul(y),
                BinOp::Lt => return Ok(Value::Bool(x < y)),
                BinOp::Le => return Ok(Value::Bool(x <= y)),
                BinOp::Gt => return Ok(Value::Bool(x > y)),
                BinOp::Ge => return Ok(Value::Bool(x >= y)),
                BinOp::Eq => return Ok(Value::Bool(x == y)),
                BinOp::Ne => return Ok(Value::Bool(x != y)),
                BinOp::Div => {
                    if y == 0 {
                        return Err(rt("ZeroDivisionError", "Division by zero"));
                    }
                    return Ok(Float(x as f64 / y as f64));
                }
                BinOp::Mod => {
                    if y == 0 {
                        return Err(rt("ZeroDivisionError", "Modulo by zero"));
                    }
                    x.checked_rem(y)
                }
                BinOp::Pow => {
                    if y < 0 {
                        return Ok(Float((x as f64).powf(y as f64)));
                    }
                    u32::try_from(y).ok().and_then(|e| x.checked_pow(e))
                }
                BinOp::In | BinOp::NotIn => {
                    return Err(type_error("The right side of 'in' must be an array, str, map or range"));
                }
            };
            return r.map(Int).ok_or_else(|| {
                rt_hint(
                    "OverflowError",
                    format!("Integer overflow in {} {} {}", x, op.symbol(), y),
                    "use floats (e.g. 1.0) for very large numbers",
                )
            });
        }
        match op {
            BinOp::Eq => return Ok(Value::Bool(values_equal(&a, &b))),
            BinOp::Ne => return Ok(Value::Bool(!values_equal(&a, &b))),
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let ord = compare(&a, &b).ok_or_else(|| {
                    type_error(format!(
                        "Cannot compare {} with {} using '{}'",
                        a.type_name(),
                        b.type_name(),
                        op.symbol()
                    ))
                })?;
                return Ok(Value::Bool(match op {
                    BinOp::Lt => ord == Ordering::Less,
                    BinOp::Le => ord != Ordering::Greater,
                    BinOp::Gt => ord == Ordering::Greater,
                    _ => ord != Ordering::Less,
                }));
            }
            BinOp::In => return Ok(Value::Bool(contains(&b, &a)?)),
            BinOp::NotIn => return Ok(Value::Bool(!contains(&b, &a)?)),
            _ => {}
        }
        if let (Some(x), Some(y)) = (as_f64(&a), as_f64(&b)) {
            return match op {
                BinOp::Add => Ok(Float(x + y)),
                BinOp::Sub => Ok(Float(x - y)),
                BinOp::Mul => Ok(Float(x * y)),
                BinOp::Div => {
                    if y == 0.0 {
                        Err(rt("ZeroDivisionError", "Division by zero"))
                    } else {
                        Ok(Float(x / y))
                    }
                }
                BinOp::Mod => {
                    if y == 0.0 {
                        Err(rt("ZeroDivisionError", "Modulo by zero"))
                    } else {
                        Ok(Float(x % y))
                    }
                }
                BinOp::Pow => Ok(Float(x.powf(y))),
                _ => unreachable!(),
            };
        }
        match (op, &a, &b) {
            (BinOp::Add, Value::Str(x), Value::Str(y)) => {
                let mut s = String::with_capacity(x.len() + y.len());
                s.push_str(x);
                s.push_str(y);
                Ok(Value::string(s))
            }
            (BinOp::Add, Value::Html(x), Value::Html(y)) => Ok(Value::html(format!("{}{}", x, y))),
            (BinOp::Add, Value::Array(x), Value::Array(y)) => {
                let mut v = x.borrow().clone();
                v.extend(y.borrow().iter().cloned());
                Ok(Value::array(v))
            }
            (BinOp::Mul, Value::Str(s), Value::Int(n)) | (BinOp::Mul, Value::Int(n), Value::Str(s)) => {
                if *n < 0 || (s.len() as i64).saturating_mul(*n) > 256 * 1024 * 1024 {
                    return Err(rt("ValueError", "Invalid string repeat count"));
                }
                Ok(Value::string(s.repeat(*n as usize)))
            }
            (BinOp::Mul, Value::Array(a), Value::Int(n)) => {
                let a = a.borrow();
                if *n < 0 || (a.len() as i64).saturating_mul(*n) > 50_000_000 {
                    return Err(rt("ValueError", "Invalid array repeat count"));
                }
                let mut out = Vec::with_capacity(a.len() * *n as usize);
                for _ in 0..*n {
                    out.extend(a.iter().cloned());
                }
                Ok(Value::array(out))
            }
            (BinOp::Add, Value::Str(_), _) | (BinOp::Add, _, Value::Str(_)) => Err(rt_hint(
                "TypeError",
                format!("Cannot add {} and {}", a.type_name(), b.type_name()),
                "Korr never converts types silently. Use interpolation \"text {value}\" or str(value)",
            )),
            _ => Err(type_error(format!(
                "Unsupported operand types for '{}': {} and {}",
                op.symbol(),
                a.type_name(),
                b.type_name()
            ))),
        }
    }

    // ---------- types ----------

    pub fn type_matches(&self, v: &Value, t: &TypeAnn) -> bool {
        match t {
            TypeAnn::Any => true,
            TypeAnn::Int => matches!(v, Value::Int(_)),
            TypeAnn::Float | TypeAnn::Num => matches!(v, Value::Int(_) | Value::Float(_)),
            TypeAnn::Str => matches!(v, Value::Str(_) | Value::Html(_)),
            TypeAnn::Bool => matches!(v, Value::Bool(_)),
            TypeAnn::Array => matches!(v, Value::Array(_)),
            TypeAnn::Map => matches!(v, Value::Map(_)),
            TypeAnn::Fn => v.is_callable(),
            TypeAnn::Null => matches!(v, Value::Null),
            TypeAnn::Named(n) => match v {
                Value::Instance(i) => i.def.decl.name == *n || i.def.decl.variant_of.as_deref() == Some(&**n),
                Value::Error(_) => &**n == "error",
                Value::Html(_) => &**n == "html",
                Value::Range(..) => &**n == "range",
                _ => false,
            },
            TypeAnn::Nullable(inner) => matches!(v, Value::Null) || self.type_matches(v, inner),
        }
    }

    // ---------- modules ----------

    pub fn import(&mut self, path: &str) -> R<Value> {
        let package = crate::tools::pkg::is_package_import(path);
        if !package && !path.ends_with(".krr") {
            return Err(rt_hint(
                "ImportError",
                format!("Cannot import '{}': modules must be .krr files, packages are plain lowercase names", path),
                "import \"./utils.krr\" as utils   or   import \"slug\" (after: korr add github:user/korr-slug)",
            ));
        }
        let base = self.dirs.last().cloned().unwrap_or_default();
        let (key, src) = if let Some(bundle) = self.bundle.clone() {
            let key = if package {
                bundle
                    .get(&format!("{}{}", crate::cli::PKG_KEY, path))
                    .cloned()
                    .ok_or_else(|| rt("ImportError", format!("Package '{}' was not included in this bundle", path)))?
            } else {
                normalize_path(&base.join(path))
                    .ok_or_else(|| rt("ImportError", format!("Import path '{}' escapes the bundle root", path)))?
            };
            match bundle.get(&key) {
                Some(s) => (key, s.clone()),
                None => return Err(rt("ImportError", format!("Module '{}' was not included in this bundle", path))),
            }
        } else {
            let full = if package {
                let start = if base.as_os_str().is_empty() {
                    std::env::current_dir().unwrap_or_default()
                } else {
                    base.canonicalize().map(plain_path).unwrap_or_else(|_| base.clone())
                };
                let dir = crate::tools::pkg::find_package(&start, path).ok_or_else(|| {
                    rt_hint(
                        "ImportError",
                        format!("Package '{}' is not installed", path),
                        format!("run 'korr install' (or add it: korr add github:user/repo --name {})", path),
                    )
                })?;
                dir.join(crate::tools::pkg::entry_of(&dir))
            } else {
                base.join(path)
            };
            let canon = full.canonicalize().map(plain_path).map_err(|_| {
                rt("ImportError", format!("Cannot find module '{}' (looked in {})", path, full.display()))
            })?;
            let src = std::fs::read_to_string(&canon)
                .map_err(|e| rt("ImportError", format!("Cannot read module '{}': {}", path, e)))?;
            (canon.to_string_lossy().to_string(), src)
        };
        if let Some(m) = self.modules.get(&key) {
            return Ok(m.clone());
        }
        if self.loading.contains(&key) {
            return Err(rt_hint(
                "ImportError",
                format!("Circular import of '{}'", path),
                "move the shared code into a third module",
            ));
        }
        self.loading.insert(key.clone());
        let r = self.load_module(&key, &src);
        self.loading.remove(&key);
        let m = r?;
        self.modules.insert(key, m.clone());
        Ok(m)
    }

    fn load_module(&mut self, key: &str, src: &str) -> R<Value> {
        self.sources.insert(key.to_string(), Rc::from(src));
        let mut resolver = self.resolver_for(key);
        let (ast, info) = self.compile(src, &mut resolver).map_err(|e| Flow::Throw(error_from_korr(&e, key)))?;
        let env = Env::new(info.num_slots as usize);
        let dir = Path::new(key).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        self.dirs.push(dir);
        self.files.push(Rc::from(key));
        let r = self.exec_program(&ast, &info, &env);
        self.dirs.pop();
        self.files.pop();
        r?;
        let mut m = Map::new();
        let slots = env.slots.borrow();
        for (name, slot) in &info.exports {
            m.insert(name.clone(), slots[*slot as usize].clone());
        }
        Ok(Value::map(m))
    }
}

// ---------- helpers ----------

/// `canonicalize()` on Windows returns `\\?\C:\...` paths, in which `/` is not
/// a separator, so `"{__dir__}/public"` would break. Use the plain form.
pub fn plain_path(p: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = p.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{}", rest));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            if rest.len() >= 2 && rest.as_bytes()[1] == b':' {
                return PathBuf::from(rest.to_string());
            }
        }
    }
    p
}

/// Integer fast path for the most common operators. Returns None on overflow
/// (or for other operators) so the caller falls back to `binary`, which
/// reports the error properly.
#[inline(always)]
pub fn int_fast(op: BinOp, x: i64, y: i64) -> Option<Value> {
    Some(match op {
        BinOp::Add => Value::Int(x.checked_add(y)?),
        BinOp::Sub => Value::Int(x.checked_sub(y)?),
        BinOp::Mul => Value::Int(x.checked_mul(y)?),
        BinOp::Lt => Value::Bool(x < y),
        BinOp::Le => Value::Bool(x <= y),
        BinOp::Gt => Value::Bool(x > y),
        BinOp::Ge => Value::Bool(x >= y),
        BinOp::Eq => Value::Bool(x == y),
        BinOp::Ne => Value::Bool(x != y),
        BinOp::Mod if y != 0 => Value::Int(x.checked_rem(y)?),
        _ => return None,
    })
}

pub fn push_html(out: &mut String, v: &Value) {
    match v {
        Value::Html(s) => out.push_str(s),
        Value::Array(a) => {
            for item in a.borrow().iter() {
                push_html(out, item);
            }
        }
        Value::Null => {}
        other => out.push_str(&stdlib::html_escape(&other.to_display())),
    }
}

#[inline]
fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Int(n) => Some(*n as f64),
        Value::Float(f) => Some(*f),
        _ => None,
    }
}

/// Puts the named value `k: v` into its field slot of a struct being built.
pub fn place_named(sd: &StructDef, out: &mut [Value], k: &str, v: Value) -> R<()> {
    let fields = &sd.decl.fields;
    let name = &sd.decl.name;
    match sd.field_index(k) {
        Some(i) if !matches!(out[i], Value::Missing) => {
            Err(type_error(format!("Field '{}' of {} was given twice", k, name)))
        }
        Some(i) => {
            out[i] = v;
            Ok(())
        }
        None => {
            let mut e = format!("{} has no field '{}'", name, k);
            if let Some(s) = suggest(k, fields.iter().map(|f| &*f.name)) {
                e.push_str(&format!(" (did you mean '{}'?)", s));
            }
            Err(type_error(e))
        }
    }
}

pub fn compare(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => Some(x.cmp(y)),
        (Value::Str(x), Value::Str(y)) => Some(x.cmp(y)),
        _ => {
            let (x, y) = (as_f64(a)?, as_f64(b)?);
            x.partial_cmp(&y)
        }
    }
}

fn contains(container: &Value, item: &Value) -> R<bool> {
    match (container, item) {
        (Value::Array(a), _) => Ok(a.borrow().iter().any(|v| values_equal(v, item))),
        (Value::Str(s), Value::Str(sub)) => Ok(s.contains(&**sub)),
        (Value::Map(m), Value::Str(k)) => Ok(m.borrow().contains(k)),
        (Value::Range(r), Value::Int(n)) => Ok(r.0 <= *n && *n < r.1),
        (Value::Range(..), _) => Ok(false),
        (Value::Str(_), other) => {
            Err(type_error(format!("'in <str>' needs a str on the left, got {}", other.type_name())))
        }
        (Value::Map(_), other) => {
            Err(type_error(format!("'in <map>' needs a str key on the left, got {}", other.type_name())))
        }
        (c, _) => Err(type_error(format!("Cannot use 'in' with {}", c.type_name()))),
    }
}

/// Python-style index normalisation (negative indexes count from the end).
pub fn norm_index(i: i64, len: usize) -> Option<usize> {
    let len_i = len as i64;
    let k = if i < 0 { i + len_i } else { i };
    if k >= 0 && k < len_i { Some(k as usize) } else { None }
}

/// Clamped slice bounds; negative values count from the end.
pub fn slice_bounds(lo: i64, hi: i64, len: usize) -> (usize, usize) {
    let len_i = len as i64;
    let fix = |x: i64| -> usize {
        let x = if x < 0 { x + len_i } else { x };
        x.clamp(0, len_i) as usize
    };
    let (a, b) = (fix(lo), fix(hi));
    if a > b { (a, a) } else { (a, b) }
}

/// Lexically normalises a path (resolving `.` and `..`) into a `/`-separated
/// key. Returns None if the path escapes its root.
pub fn normalize_path(p: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for c in p.components() {
        match c {
            Component::Normal(s) => parts.push(s.to_string_lossy().to_string()),
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => {}
        }
    }
    Some(parts.join("/"))
}

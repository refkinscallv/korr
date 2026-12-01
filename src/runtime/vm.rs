//! Register-based bytecode virtual machine.
//!
//! Every Korr function is compiled (see `compiler.rs`) into a `Proto`: a flat
//! list of `Op`s working on numbered registers. All registers of all active
//! calls live in one `Vec<Value>` owned by the interpreter, and a Korr call
//! pushes a small `Frame` instead of recursing on the Rust stack. This keeps
//! the hot paths (arithmetic, loops, calls) tight while staying 100% safe
//! Rust: every register access is bounds-checked.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::runtime::interp::{
    Flow, Interp, MAX_DEPTH, R, int_fast, make_error, norm_index, push_html, rt, rt_hint, type_error,
};
use crate::runtime::value::*;
use crate::syntax::ast::{BinOp, StructDecl, TypeAnn};

/// Copies the value at place `$src` into the register slot `$slot`.
///
/// Scalars are written straight into the slot. Going through a temporary
/// `Value` (or `Option<Value>`) makes rustc assemble it byte-wise on the
/// stack and read it back with one wide load, which the CPU cannot forward
/// from the narrow stores: a store-forwarding stall of ~15+ cycles each time,
/// several times per instruction. Measured: array `for` loops went from
/// ~25 ns to a few ns per element.
macro_rules! copy_in {
    ($slot:expr, $src:expr) => {
        match $src {
            Value::Int(n) => {
                let slot: &mut Value = $slot;
                if let Value::Int(old) = slot {
                    *old = n;
                } else {
                    put(slot, Value::Int(n));
                }
            }
            Value::Float(f) => put($slot, Value::Float(f)),
            Value::Bool(b) => put($slot, Value::Bool(b)),
            Value::Null => put($slot, Value::Null),
            ref other => {
                let v = other.clone();
                *$slot = v;
            }
        }
    };
}

pub type Reg = u16;
pub const NO_NAMES: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub enum Op {
    LoadNull(Reg),
    LoadBool(Reg, bool),
    LoadInt(Reg, i32),
    LoadConst(Reg, u32),
    Move(Reg, Reg),
    LoadGlobal(Reg, u32),
    StoreGlobal(u32, Reg),
    LoadBuiltin(Reg, u32),
    LoadUpval(Reg, u16),
    StoreUpval(u16, Reg),
    /// reg = new shared cell holding null
    BoxNew(Reg),
    /// reg = new shared cell holding the register's current value
    BoxWrap(Reg),
    LoadBox(Reg, Reg),
    StoreBox(Reg, Reg),
    // ---- integer fast paths (fall back to the generic operator otherwise) ----
    AddRR(Reg, Reg, Reg),
    AddRI(Reg, Reg, i32),
    SubRR(Reg, Reg, Reg),
    SubRI(Reg, Reg, i32),
    MulRR(Reg, Reg, Reg),
    MulRI(Reg, Reg, i32),
    /// jump unless a Lt b
    JLtRR(Reg, Reg, u32),
    JLtRI(Reg, i32, u32),
    /// jump unless a Le b
    JLeRR(Reg, Reg, u32),
    JLeRI(Reg, i32, u32),
    /// jump unless a Gt b
    JGtRR(Reg, Reg, u32),
    JGtRI(Reg, i32, u32),
    /// jump unless a Ge b
    JGeRR(Reg, Reg, u32),
    JGeRI(Reg, i32, u32),
    /// jump unless a Eq b
    JEqRR(Reg, Reg, u32),
    JEqRI(Reg, i32, u32),
    /// jump unless a Ne b
    JNeRR(Reg, Reg, u32),
    JNeRI(Reg, i32, u32),
    /// a = b op c
    Bin(BinOp, Reg, Reg, Reg),
    /// a = b op immediate
    BinI(BinOp, Reg, Reg, i32),
    Not(Reg, Reg),
    Neg(Reg, Reg),
    Jump(u32),
    JumpIfFalse(Reg, u32),
    JumpIfTrue(Reg, u32),
    JumpIfNull(Reg, u32),
    JumpIfNotNull(Reg, u32),
    /// jump unless (a op b)
    CmpJump(BinOp, Reg, Reg, u32),
    /// jump unless (a op immediate)
    CmpJumpI(BinOp, Reg, i32, u32),
    /// numeric for-loop setup: counter, end, inclusive, exit
    ForPrep(Reg, Reg, bool, u32),
    /// counter += 1; if counter < end jump to body
    ForStep(Reg, Reg, u32),
    IterInit(Reg, Reg),
    /// iterator, destination (dst, dst+1 when two values), two values?, exit
    IterNext(Reg, Reg, bool, u32),
    /// dst, function, first argument, argument count
    Call(Reg, Reg, Reg, u16),
    /// dst, global slot holding the function, first argument, argument count
    CallGlobal(Reg, u32, Reg, u16),
    /// dst, function, array of positional arguments, names list (named values follow the array)
    CallArr(Reg, Reg, Reg, u32),
    /// dst, function, first argument, positional count, names list: the
    /// positional values, then the named values, in consecutive registers
    CallNamed(Reg, Reg, Reg, u16, u32),
    /// dst, object, method name, first argument, argument count
    Method(Reg, Reg, u32, Reg, u16),
    /// dst, object, method name, array of positional arguments, names list
    MethodArr(Reg, Reg, u32, Reg, u32),
    Return(Reg),
    ReturnNull,
    Closure(Reg, u32),
    Struct(Reg, u32),
    Impl(Reg, u32),
    Import(Reg, u32),
    NewArray(Reg, Reg, u16),
    ArrayPush(Reg, Reg),
    ArrayExtend(Reg, Reg),
    NewMap(Reg),
    MapSet(Reg, u32, Reg),
    MapSetDyn(Reg, Reg, Reg),
    MapSpread(Reg, Reg),
    Index(Reg, Reg, Reg),
    SetIndex(Reg, Reg, Reg),
    Field(Reg, Reg, u32),
    SetField(Reg, u32, Reg),
    Range(Reg, Reg, Reg, bool),
    Template(Reg, Reg, u16, bool),
    Throw(Reg),
    TryBegin(u32, Reg),
    TryEnd,
    TypeCheck(Reg, u32),
    /// jump if the parameter was given (not Missing)
    IfGiven(Reg, u32),
    MatchFail(Reg),
    /// subject, low, high, inclusive, fail
    RangeTest(Reg, Reg, Reg, bool, u32),
    /// subject, element count, has rest, fail
    ArrayPat(Reg, u16, bool, u32),
    /// `Enum.Variant` pattern: jump to target unless the value is that variant
    /// (names[k] is "Enum.Variant").
    VariantPat(Reg, u32, u32),
    /// a = field i of the struct or enum instance in s
    FieldAt(Reg, Reg, u16),
    /// a = the enum declared at enums[k] (a map from variant names to constructors)
    Enum(Reg, u32),
    IndexConst(Reg, Reg, u16),
    SliceFrom(Reg, Reg, u16),
    /// source, first destination, count, has rest
    Unpack(Reg, Reg, u16, bool),
    DestructField(Reg, Reg, u32),
}

pub struct ParamInfo {
    pub name: Rc<str>,
    pub has_default: bool,
}

pub enum UpvalDesc {
    /// The enclosing function's register (which holds a shared cell).
    ParentReg(Reg),
    /// One of the enclosing function's own captured cells.
    ParentUpval(u16),
}

pub enum CheckKind {
    Let(Rc<str>),
    Assign(Rc<str>),
    Param(Rc<str>),
    Return,
}

pub struct TypeCheckInfo {
    pub ty: TypeAnn,
    pub kind: CheckKind,
}

pub struct StructInfo {
    pub decl: Rc<StructDecl>,
    /// child proto computing each field's default
    pub defaults: Vec<Option<u32>>,
}

/// A compiled function (or module body).
pub struct Proto {
    pub name: Rc<str>,
    pub file: Rc<str>,
    pub is_module: bool,
    pub params: Vec<ParamInfo>,
    pub has_rest: bool,
    pub nregs: usize,
    pub code: Vec<Op>,
    pub lines: Vec<u32>,
    pub consts: Vec<Value>,
    pub names: Vec<Rc<str>>,
    pub name_lists: Vec<Vec<Rc<str>>>,
    pub children: Vec<Rc<Proto>>,
    pub upvals: Vec<UpvalDesc>,
    pub checks: Vec<TypeCheckInfo>,
    pub structs: Vec<StructInfo>,
    pub enums: Vec<Rc<crate::syntax::ast::EnumDecl>>,
    pub impls: Vec<(Rc<str>, Vec<u32>)>,
    /// (pc of a call, callee variable name): for "'x' is not a function" errors
    pub callee_names: Vec<(u32, Rc<str>)>,
    /// Inline cache for `obj.name` on struct instances, one entry per entry of
    /// `names`: (struct id, field index) of the last struct seen there.
    pub field_cache: Vec<Cell<(u64, u32)>>,
    /// Inline cache for `map.name` (fields of maps, functions of modules): the
    /// position where `names[k]` was found last time (see `Map::get_hinted`).
    pub map_hint: Vec<Cell<u32>>,
}

impl Proto {
    /// Index of field `names[k]` in `def`, through the inline cache.
    #[inline(always)]
    pub fn field_slot(&self, k: u32, def: &StructDef) -> Option<usize> {
        let slot = self.field_cache.get(k as usize)?;
        let (id, i) = slot.get();
        if id == def.id {
            return Some(i as usize);
        }
        let i = def.field_index(&self.names[k as usize])?;
        slot.set((def.id, i as u32));
        Some(i)
    }
}

/// Whether `v` clearly satisfies a field's declared type without the full
/// check (`Interp::type_matches`). `false` only means "check it properly".
#[inline(always)]
fn quick_type_ok(ty: &Option<TypeAnn>, v: &Value) -> bool {
    match ty {
        None | Some(TypeAnn::Any) => true,
        Some(TypeAnn::Int) => matches!(v, Value::Int(_)),
        Some(TypeAnn::Float | TypeAnn::Num) => matches!(v, Value::Int(_) | Value::Float(_)),
        Some(TypeAnn::Str) => matches!(v, Value::Str(_)),
        Some(TypeAnn::Bool) => matches!(v, Value::Bool(_)),
        _ => false,
    }
}

pub struct Handler {
    pub pc: usize,
    pub err: Reg,
    /// index of the frame that owns it
    pub frame: u32,
}

pub struct Frame {
    pub closure: Rc<Closure>,
    pub pc: usize,
    pub base: usize,
    /// absolute stack index receiving the result (usize::MAX for calls from Rust)
    pub ret: usize,
}

pub enum IterState {
    Range { i: i64, end: i64, n: i64 },
    Array { arr: Rc<RefCell<Vec<Value>>>, idx: usize },
    Entries { items: Vec<(Rc<str>, Value)>, idx: usize },
    Chars { chars: Vec<char>, idx: usize },
}

impl IterState {
    pub fn new(v: Value) -> R<IterState> {
        Ok(match v {
            Value::Range(r) => IterState::Range { i: r.0, end: r.1, n: 0 },
            Value::Array(arr) => IterState::Array { arr, idx: 0 },
            Value::Map(m) => {
                IterState::Entries { items: m.borrow().iter().map(|(k, v)| (k.clone(), v.clone())).collect(), idx: 0 }
            }
            Value::Str(s) | Value::Html(s) => IterState::Chars { chars: s.chars().collect(), idx: 0 },
            Value::Instance(inst) => IterState::Entries {
                items: inst
                    .def
                    .decl
                    .fields
                    .iter()
                    .map(|f| f.name.clone())
                    .zip(inst.fields.borrow().iter().cloned())
                    .collect(),
                idx: 0,
            },
            other => return Err(type_error(format!("Cannot iterate over {}", other.type_name()))),
        })
    }

    /// Next element: (value, _) for one loop variable, (key/index, value) for two.
    #[inline]
    fn next(&mut self, two: bool) -> Option<(Value, Value)> {
        match self {
            IterState::Range { i, end, n } => {
                if *i >= *end {
                    return None;
                }
                let r = if two { (Value::Int(*n), Value::Int(*i)) } else { (Value::Int(*i), Value::Null) };
                *i += 1;
                *n += 1;
                Some(r)
            }
            IterState::Array { arr, idx } => {
                let item = arr.borrow().get(*idx).cloned()?;
                let r = if two { (Value::Int(*idx as i64), item) } else { (item, Value::Null) };
                *idx += 1;
                Some(r)
            }
            IterState::Entries { items, idx } => {
                let (k, v) = items.get(*idx).cloned()?;
                *idx += 1;
                Some(if two { (Value::str(&k), v) } else { (Value::str(&k), Value::Null) })
            }
            IterState::Chars { chars, idx } => {
                let c = Value::string(chars.get(*idx)?.to_string());
                let r = if two { (Value::Int(*idx as i64), c) } else { (c, Value::Null) };
                *idx += 1;
                Some(r)
            }
        }
    }
}

fn recursion_error(name: &str) -> Flow {
    rt_hint(
        "RecursionError",
        format!("Maximum call depth ({}) exceeded in {}()", MAX_DEPTH, name),
        "check that your recursive function has a base case that stops it",
    )
}

#[inline(always)]
fn int_cmp(op: BinOp, x: i64, y: i64) -> Option<bool> {
    Some(match op {
        BinOp::Lt => x < y,
        BinOp::Le => x <= y,
        BinOp::Gt => x > y,
        BinOp::Ge => x >= y,
        BinOp::Eq => x == y,
        BinOp::Ne => x != y,
        _ => return None,
    })
}

/// What the hot loop should do after a `slow_op`.
enum Next {
    /// continue at this pc
    Go(usize),
    /// frames changed (call pushed / returned): reload the current frame
    Reload,
    Err(Flow),
}

/// Outcome of starting a call from inside the VM loop.
enum Called {
    /// A Korr frame was pushed; the loop continues in it.
    Pushed,
    /// A native / constructor finished immediately with this value.
    Done(Value),
}

impl Interp {
    pub fn make_closure(&self, proto: &Rc<Proto>, base: usize, parent: &Closure) -> Rc<Closure> {
        let upvals = proto
            .upvals
            .iter()
            .map(|d| match d {
                UpvalDesc::ParentReg(r) => match &self.stack[base + *r as usize] {
                    Value::Boxed(b) => b.clone(),
                    other => Rc::new(RefCell::new(other.clone())),
                },
                UpvalDesc::ParentUpval(u) => parent.upvals[*u as usize].clone(),
            })
            .collect();
        Rc::new(Closure { proto: proto.clone(), upvals, module: parent.module.clone() })
    }

    /// Binds arguments and pushes a frame for closure `c`. Its result will be
    /// written to `stack[ret]` when it returns.
    pub fn push_frame(
        &mut self,
        c: &Rc<Closure>,
        this: Option<Value>,
        mut args: Vec<Value>,
        named: Vec<(Rc<str>, Value)>,
        ret: usize,
    ) -> R<()> {
        let p = &c.proto;
        if self.frames.len() >= MAX_DEPTH {
            return Err(recursion_error(&p.name));
        }
        let np = p.params.len();
        let base = self.stack.len();
        let given = args.len() + this.is_some() as usize;
        if named.is_empty() && !p.has_rest && given == np {
            if let Some(t) = this {
                self.stack.push(t);
            }
            self.stack.extend(args);
            self.stack.resize_with(base + p.nregs.max(np), || Value::Null);
            self.frames.push(Frame { closure: c.clone(), pc: 0, base, ret });
            return Ok(());
        }
        if let Some(t) = this {
            args.insert(0, t);
        }
        let fixed = if p.has_rest { np - 1 } else { np };
        if args.len() > fixed && !p.has_rest {
            return Err(type_error(format!("{}() takes {} argument(s) but {} were given", p.name, fixed, args.len())));
        }
        let mut regs = vec![Value::Missing; np];
        let mut rest = Vec::new();
        for (i, a) in args.into_iter().enumerate() {
            if i < fixed {
                regs[i] = a;
            } else {
                rest.push(a);
            }
        }
        if p.has_rest {
            regs[np - 1] = Value::array(rest);
        }
        for (name, v) in named {
            match p.params.iter().take(fixed).position(|q| q.name == name) {
                Some(i) if !matches!(regs[i], Value::Missing) => {
                    return Err(type_error(format!("{}() got argument '{}' twice", p.name, name)));
                }
                Some(i) => regs[i] = v,
                None => {
                    let mut e = format!("{}() has no parameter named '{}'", p.name, name);
                    if let Some(s) = crate::error::suggest(&name, p.params.iter().map(|q| &*q.name)) {
                        e.push_str(&format!(" (did you mean '{}'?)", s));
                    }
                    return Err(type_error(e));
                }
            }
        }
        for (i, q) in p.params.iter().enumerate().take(fixed) {
            if matches!(regs[i], Value::Missing) && !q.has_default {
                return Err(type_error(format!("{}() is missing the argument '{}'", p.name, q.name)));
            }
        }
        self.stack.extend(regs);
        self.stack.resize_with(base + p.nregs.max(np), || Value::Null);
        self.frames.push(Frame { closure: c.clone(), pc: 0, base, ret });
        Ok(())
    }

    /// Calls a closure from Rust (natives, struct defaults, `call_simple`)
    /// and runs it to completion.
    pub fn call_closure(
        &mut self,
        c: &Rc<Closure>,
        this: Option<Value>,
        args: Vec<Value>,
        named: Vec<(Rc<str>, Value)>,
    ) -> R<Value> {
        self.push_frame(c, this, args, named, usize::MAX)?;
        let stop = self.frames.len() - 1;
        self.run(stop)
    }

    /// Calls `f` with one or two positional arguments from Rust without
    /// allocating an argument vector (used for callbacks: map, filter, sort...).
    pub fn call_fast(&mut self, f: &Value, a: Value, b: Option<Value>) -> R<Value> {
        if let Value::Func(c) = f {
            let p = &c.proto;
            let n = 1 + b.is_some() as usize;
            if !p.has_rest && p.params.len() == n {
                if self.frames.len() >= MAX_DEPTH {
                    return Err(recursion_error(&p.name));
                }
                let base = self.stack.len();
                self.stack.push(a);
                if let Some(b) = b {
                    self.stack.push(b);
                }
                let extra = p.nregs.saturating_sub(n);
                self.stack.extend(std::iter::repeat_with(|| Value::Null).take(extra));
                self.frames.push(Frame { closure: c.clone(), pc: 0, base, ret: usize::MAX });
                let stop = self.frames.len() - 1;
                return self.run(stop);
            }
        }
        let mut args = vec![a];
        if let Some(b) = b {
            args.push(b);
        }
        self.call(f, args, Vec::new())
    }

    pub fn call1(&mut self, f: &Value, a: Value) -> R<Value> {
        self.call_fast(f, a, None)
    }

    pub fn call2(&mut self, f: &Value, a: Value, b: Value) -> R<Value> {
        self.call_fast(f, a, Some(b))
    }

    /// Runs a compiled module body against its global environment.
    pub fn run_module_proto(&mut self, proto: Rc<Proto>, env: Rc<Env>) -> R<Value> {
        let c = Rc::new(Closure { proto, upvals: Vec::new(), module: env });
        self.call_closure(&c, None, Vec::new(), Vec::new())
    }

    /// Finds the Korr function behind `obj.name(...)`, if it is one.
    fn method_target(&self, obj: &Value, name: &str) -> Option<(Rc<Closure>, Option<Value>)> {
        match obj {
            Value::Instance(inst) => {
                if let Some(m) = inst.def.methods.borrow().get(name) {
                    return Some((m.clone(), Some(obj.clone())));
                }
                let i = inst.def.field_index(name)?;
                match &inst.fields.borrow()[i] {
                    Value::Func(c) => Some((c.clone(), None)),
                    Value::Bound(b) => Some((b.1.clone(), Some(b.0.clone()))),
                    _ => None,
                }
            }
            Value::Struct(sd) => sd.methods.borrow().get(name).map(|m| (m.clone(), None)),
            Value::Map(m) => match m.borrow().get(name) {
                Some(Value::Func(c)) => Some((c.clone(), None)),
                Some(Value::Bound(b)) => Some((b.1.clone(), Some(b.0.clone()))),
                _ => None,
            },
            _ => None,
        }
    }

    /// Starts a call of any callable value from inside the VM.
    fn start_call(&mut self, f: &Value, args: Vec<Value>, named: Vec<(Rc<str>, Value)>, ret: usize) -> R<Called> {
        match f {
            Value::Func(c) => {
                self.push_frame(c, None, args, named, ret)?;
                Ok(Called::Pushed)
            }
            Value::Bound(b) => {
                let (this, c) = (b.0.clone(), b.1.clone());
                self.push_frame(&c, Some(this), args, named, ret)?;
                Ok(Called::Pushed)
            }
            other => self.call(other, args, named).map(Called::Done),
        }
    }

    fn not_callable(&self, proto: &Proto, pc: usize, f: &Value) -> Flow {
        let what = proto
            .callee_names
            .iter()
            .find(|(p, _)| *p as usize == pc)
            .map(|(_, n)| format!("'{}'", n))
            .unwrap_or_else(|| "This value".into());
        type_error(format!("{} is {}, not a function", what, f.type_name()))
    }

    /// Unwinds to the nearest `try` handler at or above frame `stop`.
    /// Returns Err with the error if no handler exists there.
    fn handle_error(&mut self, err: Value, stop: usize) -> Result<(), Value> {
        if let Value::Error(e) = &err {
            if e.line.get() == 0 {
                if let Some(f) = self.frames.last() {
                    e.line.set(f.closure.proto.lines.get(f.pc.saturating_sub(1)).copied().unwrap_or(0));
                }
            }
        }
        loop {
            let top_i = self.frames.len() - 1;
            if self.handlers.last().is_some_and(|h| h.frame as usize == top_i) {
                let h = self.handlers.pop().expect("handler");
                let top = &mut self.frames[top_i];
                top.pc = h.pc;
                let idx = top.base + h.err as usize;
                self.stack[idx] = err;
                return Ok(());
            }
            let f = self.frames.pop().expect("frame");
            if let Value::Error(e) = &err {
                if e.file.borrow().is_none() {
                    *e.file.borrow_mut() = Some(f.closure.proto.file.clone());
                }
                if !f.closure.proto.is_module {
                    let call_line = self
                        .frames
                        .last()
                        .map(|c| c.closure.proto.lines.get(c.pc.saturating_sub(1)).copied().unwrap_or(0))
                        .unwrap_or(0);
                    let mut trace = e.trace.borrow_mut();
                    if trace.len() < 12 {
                        trace.push(format!("in {}() called from line {}", f.closure.proto.name, call_line));
                    }
                }
            }
            self.stack.truncate(f.base);
            if self.frames.len() <= stop {
                return Err(err);
            }
        }
    }

    /// The interpreter loop. Executes frames until the frame at index `stop`
    /// returns, and gives back its result.
    pub fn run(&mut self, stop: usize) -> R<Value> {
        let mut fi;
        let mut closure;
        let mut pc;
        let mut base;
        'frames: loop {
            fi = self.frames.len() - 1;
            {
                let f = &self.frames[fi];
                closure = f.closure.clone();
                pc = f.pc;
                base = f.base;
            }

            macro_rules! r {
                ($x:expr) => {
                    self.stack[base + $x as usize]
                };
            }
            macro_rules! fail {
                ($e:expr) => {{
                    self.frames[fi].pc = pc;
                    let err = match $e {
                        Flow::Throw(v) => v,
                    };
                    match self.handle_error(err, stop) {
                        Ok(()) => continue 'frames,
                        Err(v) => return Err(Flow::Throw(v)),
                    }
                }};
            }
            // Writes an int into a register without dropping the old value
            // when it already holds an int (the common case in loops).
            macro_rules! put_int {
                ($x:expr, $n:expr) => {{
                    let n = $n;
                    let slot = &mut r!($x);
                    if let Value::Int(old) = slot {
                        *old = n;
                    } else {
                        *slot = Value::Int(n);
                    }
                }};
            }
            macro_rules! tri {
                ($e:expr) => {
                    match $e {
                        Ok(v) => v,
                        Err(e) => fail!(e),
                    }
                };
            }
            // Calls the Korr function `$c` with arguments in registers start..start+n.
            macro_rules! call_fn {
                ($c:expr, $dst:expr, $start:expr, $n:expr) => {{
                    let (dst, start, n): (Reg, Reg, u16) = ($dst, $start, $n);
                    let c: Rc<Closure> = $c;
                    if !c.proto.has_rest && n as usize == c.proto.params.len() {
                        if self.frames.len() >= MAX_DEPTH {
                            fail!(recursion_error(&c.proto.name));
                        }
                        // Fast path: copy the arguments into a new frame and
                        // keep executing in this loop (no Rust recursion).
                        let nb = self.stack.len();
                        let s0 = base + start as usize;
                        // Grow with nulls first, then copy each argument in place.
                        self.stack.resize_with(nb + c.proto.nregs.max(n as usize), || Value::Null);
                        for i in 0..n as usize {
                            copy_in!(&mut self.stack[nb + i], self.stack[s0 + i]);
                        }
                        self.frames[fi].pc = pc;
                        self.frames.push(Frame { closure: c.clone(), pc: 0, base: nb, ret: base + dst as usize });
                        fi += 1;
                        closure = c;
                        base = nb;
                        pc = 0;
                        continue;
                    }
                    let fv = Value::Func(c);
                    let args: Vec<Value> = (0..n).map(|i| r!(start + i).clone()).collect();
                    self.frames[fi].pc = pc;
                    match tri!(self.start_call(&fv, args, Vec::new(), base + dst as usize)) {
                        Called::Pushed => continue 'frames,
                        Called::Done(v) => r!(dst) = v,
                    }
                }};
            }
            // Calls any callable value `$fv` (natives, bound methods, structs, ...).
            macro_rules! call_value {
                ($fv:expr, $dst:expr, $start:expr, $n:expr) => {{
                    let (dst, start, n): (Reg, Reg, u16) = ($dst, $start, $n);
                    let fv: Value = $fv;
                    if !fv.is_callable() {
                        fail!(self.not_callable(&closure.proto, pc - 1, &fv));
                    }
                    let args: Vec<Value> = (0..n).map(|i| r!(start + i).clone()).collect();
                    self.frames[fi].pc = pc;
                    match tri!(self.start_call(&fv, args, Vec::new(), base + dst as usize)) {
                        Called::Pushed => continue 'frames,
                        Called::Done(v) => r!(dst) = v,
                    }
                }};
            }
            // Discards `try` handlers still registered by frame `$fi` (normally
            // none: the compiler ends every `try` before a `return`).
            macro_rules! drop_handlers {
                ($fi:expr) => {
                    while self.handlers.last().is_some_and(|h| h.frame as usize >= $fi) {
                        self.handlers.pop();
                    }
                };
            }
            // Pops the current frame and resumes the caller directly.
            macro_rules! do_return {
                ($v:expr) => {{
                    let v = $v;
                    drop_handlers!(fi);
                    let f = self.frames.pop().expect("frame");
                    pop_regs(&mut self.stack, f.base);
                    if self.frames.len() <= stop {
                        return Ok(v);
                    }
                    self.stack[f.ret] = v;
                    fi -= 1;
                    resume_caller!();
                }};
            }
            // Switches the loop state to the frame below the one just popped.
            macro_rules! resume_caller {
                () => {{
                    {
                        let caller = &self.frames[fi];
                        closure = caller.closure.clone();
                        pc = caller.pc;
                        base = caller.base;
                    }
                    continue;
                }};
            }

            loop {
                // Run as many plain register instructions as possible in the
                // tight inner loop; it stops at the first one it cannot do.
                // (Skipped when the next instruction is one it never runs.)
                if !matches!(
                    closure.proto.code.get(pc),
                    Some(Op::Call(..) | Op::CallGlobal(..) | Op::Return(_) | Op::ReturnNull | Op::Method(..))
                ) {
                    pc = fast_run(&mut self.stack[base..], &closure.proto, &closure, pc);
                }
                let at = pc;
                pc += 1;
                match closure.proto.code[at] {
                    Op::AddRR(a, b, c) => {
                        if let (Value::Int(x), Value::Int(y)) = (&r!(b), &r!(c)) {
                            if let Some(n) = x.checked_add(*y) {
                                put_int!(a, n);
                                continue;
                            }
                        }
                        // `s += t` / `s = s + t` on strings: append in place when
                        // this register is the string's only owner.
                        if a == b && str_append(&mut self.stack, base + a as usize, base + c as usize) {
                            continue;
                        }
                        let (x, y) = (r!(b).clone(), r!(c).clone());
                        r!(a) = tri!(self.binary(BinOp::Add, x, y));
                    }
                    Op::AddRI(a, b, k) => {
                        if let Value::Int(x) = r!(b) {
                            if let Some(n) = x.checked_add(k as i64) {
                                put_int!(a, n);
                                continue;
                            }
                        }
                        let x = r!(b).clone();
                        r!(a) = tri!(self.binary(BinOp::Add, x, Value::Int(k as i64)));
                    }
                    Op::SubRR(a, b, c) => {
                        if let (Value::Int(x), Value::Int(y)) = (&r!(b), &r!(c)) {
                            if let Some(n) = x.checked_sub(*y) {
                                put_int!(a, n);
                                continue;
                            }
                        }
                        let (x, y) = (r!(b).clone(), r!(c).clone());
                        r!(a) = tri!(self.binary(BinOp::Sub, x, y));
                    }
                    Op::SubRI(a, b, k) => {
                        if let Value::Int(x) = r!(b) {
                            if let Some(n) = x.checked_sub(k as i64) {
                                put_int!(a, n);
                                continue;
                            }
                        }
                        let x = r!(b).clone();
                        r!(a) = tri!(self.binary(BinOp::Sub, x, Value::Int(k as i64)));
                    }
                    Op::MulRR(a, b, c) => {
                        if let (Value::Int(x), Value::Int(y)) = (&r!(b), &r!(c)) {
                            if let Some(n) = x.checked_mul(*y) {
                                put_int!(a, n);
                                continue;
                            }
                        }
                        let (x, y) = (r!(b).clone(), r!(c).clone());
                        r!(a) = tri!(self.binary(BinOp::Mul, x, y));
                    }
                    Op::MulRI(a, b, k) => {
                        if let Value::Int(x) = r!(b) {
                            if let Some(n) = x.checked_mul(k as i64) {
                                put_int!(a, n);
                                continue;
                            }
                        }
                        let x = r!(b).clone();
                        r!(a) = tri!(self.binary(BinOp::Mul, x, Value::Int(k as i64)));
                    }
                    Op::JLtRR(a, b, t) => {
                        let ok = match (&r!(a), &r!(b)) {
                            (Value::Int(x), Value::Int(y)) => *x < *y,
                            _ => {
                                let (x, y) = (r!(a).clone(), r!(b).clone());
                                tri!(self.binary(BinOp::Lt, x, y)).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JLtRI(a, k, t) => {
                        let ok = match r!(a) {
                            Value::Int(x) => x < k as i64,
                            _ => {
                                let x = r!(a).clone();
                                tri!(self.binary(BinOp::Lt, x, Value::Int(k as i64))).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JLeRR(a, b, t) => {
                        let ok = match (&r!(a), &r!(b)) {
                            (Value::Int(x), Value::Int(y)) => *x <= *y,
                            _ => {
                                let (x, y) = (r!(a).clone(), r!(b).clone());
                                tri!(self.binary(BinOp::Le, x, y)).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JLeRI(a, k, t) => {
                        let ok = match r!(a) {
                            Value::Int(x) => x <= k as i64,
                            _ => {
                                let x = r!(a).clone();
                                tri!(self.binary(BinOp::Le, x, Value::Int(k as i64))).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JGtRR(a, b, t) => {
                        let ok = match (&r!(a), &r!(b)) {
                            (Value::Int(x), Value::Int(y)) => *x > *y,
                            _ => {
                                let (x, y) = (r!(a).clone(), r!(b).clone());
                                tri!(self.binary(BinOp::Gt, x, y)).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JGtRI(a, k, t) => {
                        let ok = match r!(a) {
                            Value::Int(x) => x > k as i64,
                            _ => {
                                let x = r!(a).clone();
                                tri!(self.binary(BinOp::Gt, x, Value::Int(k as i64))).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JGeRR(a, b, t) => {
                        let ok = match (&r!(a), &r!(b)) {
                            (Value::Int(x), Value::Int(y)) => *x >= *y,
                            _ => {
                                let (x, y) = (r!(a).clone(), r!(b).clone());
                                tri!(self.binary(BinOp::Ge, x, y)).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JGeRI(a, k, t) => {
                        let ok = match r!(a) {
                            Value::Int(x) => x >= k as i64,
                            _ => {
                                let x = r!(a).clone();
                                tri!(self.binary(BinOp::Ge, x, Value::Int(k as i64))).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JEqRR(a, b, t) => {
                        let ok = match (&r!(a), &r!(b)) {
                            (Value::Int(x), Value::Int(y)) => *x == *y,
                            _ => {
                                let (x, y) = (r!(a).clone(), r!(b).clone());
                                tri!(self.binary(BinOp::Eq, x, y)).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JEqRI(a, k, t) => {
                        let ok = match r!(a) {
                            Value::Int(x) => x == k as i64,
                            _ => {
                                let x = r!(a).clone();
                                tri!(self.binary(BinOp::Eq, x, Value::Int(k as i64))).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JNeRR(a, b, t) => {
                        let ok = match (&r!(a), &r!(b)) {
                            (Value::Int(x), Value::Int(y)) => *x != *y,
                            _ => {
                                let (x, y) = (r!(a).clone(), r!(b).clone());
                                tri!(self.binary(BinOp::Ne, x, y)).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::JNeRI(a, k, t) => {
                        let ok = match r!(a) {
                            Value::Int(x) => x != k as i64,
                            _ => {
                                let x = r!(a).clone();
                                tri!(self.binary(BinOp::Ne, x, Value::Int(k as i64))).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::BinI(o, a, b, k) => {
                        if let Value::Int(x) = r!(b) {
                            if let Some(v) = int_fast(o, x, k as i64) {
                                r!(a) = v;
                                continue;
                            }
                        }
                        let x = r!(b).clone();
                        r!(a) = tri!(self.binary(o, x, Value::Int(k as i64)));
                    }
                    Op::Bin(o, a, b, c) => {
                        if let (Value::Int(x), Value::Int(y)) = (&r!(b), &r!(c)) {
                            if let Some(v) = int_fast(o, *x, *y) {
                                r!(a) = v;
                                continue;
                            }
                        }
                        let (x, y) = (r!(b).clone(), r!(c).clone());
                        r!(a) = tri!(self.binary(o, x, y));
                    }
                    Op::ForStep(c, e, body) => {
                        let end = match r!(e) {
                            Value::Int(n) => n,
                            _ => i64::MIN,
                        };
                        if let Value::Int(i) = &mut r!(c) {
                            *i += 1;
                            if *i < end {
                                pc = body as usize;
                            }
                        }
                    }
                    Op::CmpJumpI(o, a, k, t) => {
                        let ok = match r!(a) {
                            Value::Int(x) => int_cmp(o, x, k as i64),
                            _ => None,
                        };
                        let ok = match ok {
                            Some(b) => b,
                            None => {
                                let x = r!(a).clone();
                                tri!(self.binary(o, x, Value::Int(k as i64))).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::CmpJump(o, a, b, t) => {
                        let ok = match (&r!(a), &r!(b)) {
                            (Value::Int(x), Value::Int(y)) => int_cmp(o, *x, *y),
                            _ => None,
                        };
                        let ok = match ok {
                            Some(v) => v,
                            None => {
                                let (x, y) = (r!(a).clone(), r!(b).clone());
                                tri!(self.binary(o, x, y)).truthy()
                            }
                        };
                        if !ok {
                            pc = t as usize;
                        }
                    }
                    Op::Move(a, b) => copy_in!(&mut r!(a), r!(b)),
                    Op::LoadInt(a, n) => put_int!(a, n as i64),
                    Op::LoadNull(a) => r!(a) = Value::Null,
                    Op::LoadBool(a, b) => r!(a) = Value::Bool(b),
                    Op::LoadConst(a, k) => copy_in!(&mut r!(a), closure.proto.consts[k as usize]),
                    Op::LoadGlobal(a, g) => match closure.module.slots.borrow().get(g as usize) {
                        Some(v) => copy_in!(&mut r!(a), *v),
                        None => r!(a) = Value::Null,
                    },
                    Op::StoreGlobal(g, a) => {
                        let v = r!(a).clone();
                        let mut slots = closure.module.slots.borrow_mut();
                        let g = g as usize;
                        if g >= slots.len() {
                            slots.resize(g + 1, Value::Null);
                        }
                        slots[g] = v;
                    }
                    Op::LoadBuiltin(a, i) => r!(a) = self.builtins[i as usize].clone(),
                    Op::LoadUpval(a, u) => copy_in!(&mut r!(a), *closure.upvals[u as usize].borrow()),
                    Op::StoreUpval(u, a) => {
                        let v = r!(a).clone();
                        *closure.upvals[u as usize].borrow_mut() = v;
                    }
                    Op::LoadBox(a, b) => match &r!(b) {
                        Value::Boxed(x) => {
                            let x = x.clone();
                            copy_in!(&mut r!(a), *x.borrow());
                        }
                        _ => copy_in!(&mut r!(a), r!(b)),
                    },
                    Op::StoreBox(b, a) => {
                        let v = r!(a).clone();
                        let cell = match &r!(b) {
                            Value::Boxed(x) => Some(x.clone()),
                            _ => None,
                        };
                        match cell {
                            Some(x) => *x.borrow_mut() = v,
                            None => r!(b) = v,
                        }
                    }
                    Op::Not(a, b) => {
                        let t = r!(b).truthy();
                        r!(a) = Value::Bool(!t);
                    }
                    Op::Jump(t) => pc = t as usize,
                    Op::JumpIfFalse(a, t) => {
                        if !r!(a).truthy() {
                            pc = t as usize;
                        }
                    }
                    Op::JumpIfTrue(a, t) => {
                        if r!(a).truthy() {
                            pc = t as usize;
                        }
                    }
                    Op::JumpIfNull(a, t) => {
                        if matches!(r!(a), Value::Null) {
                            pc = t as usize;
                        }
                    }
                    Op::JumpIfNotNull(a, t) => {
                        if !matches!(r!(a), Value::Null) {
                            pc = t as usize;
                        }
                    }
                    Op::IterNext(it, dst, two, exit) => {
                        let state = match &r!(it) {
                            Value::Iter(s) => s.clone(),
                            _ => {
                                pc = exit as usize;
                                continue;
                            }
                        };
                        let mut st = state.borrow_mut();
                        // Arrays and ranges: no temporary tuple.
                        match &mut *st {
                            IterState::Array { arr, idx } => {
                                let items = arr.borrow();
                                match items.get(*idx) {
                                    Some(item) => {
                                        if two {
                                            put_int!(dst, *idx as i64);
                                            copy_in!(&mut r!(dst + 1), *item);
                                        } else {
                                            copy_in!(&mut r!(dst), *item);
                                        }
                                        drop(items);
                                        *idx += 1;
                                    }
                                    None => pc = exit as usize,
                                }
                                continue;
                            }
                            IterState::Range { i, end, n } if !two => {
                                if *i < *end {
                                    put_int!(dst, *i);
                                    *i += 1;
                                    *n += 1;
                                } else {
                                    pc = exit as usize;
                                }
                                continue;
                            }
                            _ => {}
                        }
                        let next = st.next(two);
                        drop(st);
                        match next {
                            Some((x, y)) => {
                                r!(dst) = x;
                                if two {
                                    r!(dst + 1) = y;
                                }
                            }
                            None => pc = exit as usize,
                        }
                    }
                    Op::Call(dst, f, start, n) => {
                        if let Value::Func(c) = &r!(f) {
                            let c = c.clone();
                            call_fn!(c, dst, start, n);
                        } else if let Value::Native(_) = &r!(f) {
                            // built-in function: call it directly
                            self.frames[fi].pc = pc;
                            let v = tri!(self.call_native_at(base + f as usize, base + start as usize, n));
                            r!(dst) = v;
                        } else {
                            let fv = r!(f).clone();
                            call_value!(fv, dst, start, n);
                        }
                    }
                    Op::CallGlobal(dst, g, start, n) => {
                        let c = match closure.module.slots.borrow().get(g as usize) {
                            Some(Value::Func(c)) => Some(c.clone()),
                            _ => None,
                        };
                        match c {
                            Some(c) => call_fn!(c, dst, start, n),
                            None => {
                                let fv = closure.module.slots.borrow().get(g as usize).cloned().unwrap_or(Value::Null);
                                call_value!(fv, dst, start, n);
                            }
                        }
                    }
                    Op::Return(a) => {
                        if fi > stop {
                            // Copy the result straight into the caller's register.
                            let ret = self.frames[fi].ret;
                            copy_in!(&mut self.stack[ret], r!(a));
                            drop_handlers!(fi);
                            let f = self.frames.pop().expect("frame");
                            pop_regs(&mut self.stack, f.base);
                            fi -= 1;
                            resume_caller!();
                        }
                        let v = std::mem::replace(&mut r!(a), Value::Null);
                        do_return!(v);
                    }
                    Op::ReturnNull => do_return!(Value::Null),
                    // `obj.name(args)` where obj is a struct instance and name one of
                    // its Korr methods: switch to the method's frame in this loop.
                    Op::Method(dst, o, k, start, n) => {
                        let target = match &r!(o) {
                            Value::Instance(inst) => {
                                inst.def.methods.borrow().get(&*closure.proto.names[k as usize]).cloned()
                            }
                            // `module.function(args)` with a built-in function
                            // (`math.sqrt(x)`): cached lookup, direct call.
                            Value::Map(_) => {
                                self.frames[fi].pc = pc;
                                if let Some(v) = self.call_module_native(
                                    &closure.proto,
                                    k,
                                    base + o as usize,
                                    base + start as usize,
                                    n,
                                ) {
                                    r!(dst) = tri!(v);
                                    continue;
                                }
                                None
                            }
                            _ => None,
                        };
                        if let Some(c) = target {
                            let np = c.proto.params.len();
                            if !c.proto.has_rest && np == n as usize + 1 {
                                if self.frames.len() >= MAX_DEPTH {
                                    fail!(recursion_error(&c.proto.name));
                                }
                                let nb = self.stack.len();
                                self.stack.resize_with(nb + c.proto.nregs.max(np), || Value::Null);
                                let this = r!(o).clone();
                                self.stack[nb] = this;
                                for i in 0..n as usize {
                                    copy_in!(&mut self.stack[nb + 1 + i], self.stack[base + start as usize + i]);
                                }
                                self.frames[fi].pc = pc;
                                self.frames.push(Frame {
                                    closure: c.clone(),
                                    pc: 0,
                                    base: nb,
                                    ret: base + dst as usize,
                                });
                                fi += 1;
                                closure = c;
                                base = nb;
                                pc = 0;
                                continue;
                            }
                        }
                        match self.slow_op(Op::Method(dst, o, k, start, n), &closure.proto, &closure, fi, base, pc) {
                            Next::Go(next) => pc = next,
                            Next::Reload => continue 'frames,
                            Next::Err(e) => fail!(e),
                        }
                    }
                    other => match self.slow_op(other, &closure.proto, &closure, fi, base, pc) {
                        Next::Go(next) => pc = next,
                        Next::Reload => continue 'frames,
                        Next::Err(e) => fail!(e),
                    },
                }
            }
        }
    }

    /// Less frequent instructions, kept out of `run` so the hot loop stays
    /// small enough for the compiler to keep its state in registers.
    #[inline(never)]
    fn slow_op(
        &mut self,
        op: Op,
        proto: &Rc<Proto>,
        closure: &Rc<Closure>,
        fi: usize,
        base: usize,
        mut pc: usize,
    ) -> Next {
        macro_rules! r {
            ($x:expr) => {
                self.stack[base + $x as usize]
            };
        }
        macro_rules! fail {
            ($e:expr) => {
                return Next::Err($e)
            };
        }
        macro_rules! tri {
            ($e:expr) => {
                match $e {
                    Ok(v) => v,
                    Err(e) => return Next::Err(e),
                }
            };
        }
        match op {
            Op::BoxNew(a) => r!(a) = Value::Boxed(Rc::new(RefCell::new(Value::Null))),
            Op::BoxWrap(a) => {
                let v = std::mem::replace(&mut r!(a), Value::Null);
                r!(a) = Value::Boxed(Rc::new(RefCell::new(v)));
            }
            Op::Neg(a, b) => {
                let v = match &r!(b) {
                    Value::Int(n) => match n.checked_neg() {
                        Some(n) => Value::Int(n),
                        None => fail!(rt("OverflowError", "Integer overflow in negation")),
                    },
                    Value::Float(f) => Value::Float(-f),
                    other => fail!(type_error(format!("Cannot negate {}", other.type_name()))),
                };
                r!(a) = v;
            }
            Op::ForPrep(c, e, inclusive, exit) => {
                let lo = match &r!(c) {
                    Value::Int(n) => *n,
                    other => fail!(type_error(format!("The range start must be an int, got {}", other.type_name()))),
                };
                let mut hi = match &r!(e) {
                    Value::Int(n) => *n,
                    other => fail!(type_error(format!("The range end must be an int, got {}", other.type_name()))),
                };
                if inclusive {
                    hi = match hi.checked_add(1) {
                        Some(h) => h,
                        None => fail!(rt("OverflowError", "Range end is too large")),
                    };
                    r!(e) = Value::Int(hi);
                }
                if lo >= hi {
                    pc = exit as usize;
                }
            }
            Op::IterInit(it, src) => {
                let v = r!(src).clone();
                let st = tri!(IterState::new(v));
                r!(it) = Value::Iter(Rc::new(RefCell::new(st)));
            }
            Op::CallNamed(dst, f, start, npos, names) => {
                let fv = r!(f).clone();
                let list = &proto.name_lists[names as usize];
                let named_at = start as usize + npos as usize;
                // Struct construction: fill the fields straight from the registers.
                if let Value::Struct(sd) = &fv {
                    let nf = sd.decl.fields.len();
                    if npos as usize <= nf {
                        let mut out = Vec::with_capacity(nf);
                        for i in 0..npos {
                            out.push(r!(start + i).clone());
                        }
                        out.resize_with(nf, || Value::Missing);
                        for (j, k) in list.iter().enumerate() {
                            let v = r!(named_at + j).clone();
                            tri!(crate::runtime::interp::place_named(sd, &mut out, k, v));
                        }
                        self.frames[fi].pc = pc;
                        r!(dst) = tri!(self.finish_instance(sd, out));
                        return Next::Go(pc);
                    }
                }
                if !fv.is_callable() {
                    fail!(self.not_callable(proto, pc - 1, &fv));
                }
                let args: Vec<Value> = (0..npos).map(|i| r!(start + i).clone()).collect();
                let named = list.iter().enumerate().map(|(j, k)| (k.clone(), r!(named_at + j).clone())).collect();
                self.frames[fi].pc = pc;
                match tri!(self.start_call(&fv, args, named, base + dst as usize)) {
                    Called::Pushed => return Next::Reload,
                    Called::Done(v) => r!(dst) = v,
                }
            }
            Op::CallArr(dst, f, arr, names) => {
                let fv = r!(f).clone();
                if !fv.is_callable() {
                    fail!(self.not_callable(proto, pc - 1, &fv));
                }
                let args = match &r!(arr) {
                    Value::Array(a) => a.borrow().clone(),
                    _ => Vec::new(),
                };
                let named = self.named_args(proto, base, arr, names);
                self.frames[fi].pc = pc;
                match tri!(self.start_call(&fv, args, named, base + dst as usize)) {
                    Called::Pushed => return Next::Reload,
                    Called::Done(v) => r!(dst) = v,
                }
            }
            Op::Method(dst, o, k, start, n) => {
                // Common built-in methods run inline (no argument vector, no
                // name dispatch through the standard library).
                let name = &proto.names[k as usize];
                if let Value::Array(arr) = &r!(o) {
                    let arr = arr.clone();
                    match (&**name, n) {
                        ("push", _) => {
                            let mut a = arr.borrow_mut();
                            for i in 0..n {
                                a.push(r!(start + i).clone());
                            }
                            drop(a);
                            r!(dst) = Value::Null;
                            return Next::Go(pc);
                        }
                        ("len", 0) => {
                            let len = arr.borrow().len() as i64;
                            r!(dst) = Value::Int(len);
                            return Next::Go(pc);
                        }
                        ("pop", 0) => {
                            let v = arr.borrow_mut().pop().unwrap_or(Value::Null);
                            r!(dst) = v;
                            return Next::Go(pc);
                        }
                        _ => {}
                    }
                }
                // `module.function(args)` with a built-in function (`math.sqrt(x)`):
                // one lookup and a direct call.
                if let Value::Map(m) = &r!(o) {
                    let found = match m.borrow().get_hinted(name, &proto.map_hint[k as usize]) {
                        Some(Value::Native(nf)) => Some(nf.clone()),
                        _ => None,
                    };
                    if let Some(nf) = found {
                        let args: Vec<Value> = (0..n).map(|i| r!(start + i).clone()).collect();
                        self.frames[fi].pc = pc;
                        r!(dst) = tri!((nf.f)(self, args));
                        return Next::Go(pc);
                    }
                }
                let obj = r!(o).clone();
                let name = &proto.names[k as usize];
                self.frames[fi].pc = pc;
                let target = self.method_target(&obj, name);
                // Korr method with a plain positional call: build its frame
                // straight from the argument registers.
                if let Some((c, this)) = &target {
                    let p = &c.proto;
                    if !p.has_rest && p.params.len() == n as usize + this.is_some() as usize {
                        if self.frames.len() >= MAX_DEPTH {
                            fail!(recursion_error(&p.name));
                        }
                        let nb = self.stack.len();
                        self.stack.resize_with(nb + p.nregs.max(p.params.len()), || Value::Null);
                        let mut at = nb;
                        if let Some(t) = this {
                            self.stack[at] = t.clone();
                            at += 1;
                        }
                        for i in 0..n as usize {
                            copy_in!(&mut self.stack[at + i], self.stack[base + start as usize + i]);
                        }
                        let c = c.clone();
                        self.frames.push(Frame { closure: c, pc: 0, base: nb, ret: base + dst as usize });
                        return Next::Reload;
                    }
                }
                let args: Vec<Value> = (0..n).map(|i| r!(start + i).clone()).collect();
                match target {
                    Some((c, this)) => {
                        tri!(self.push_frame(&c, this, args, Vec::new(), base + dst as usize));
                        return Next::Reload;
                    }
                    None => r!(dst) = tri!(self.call_method(obj, name, args, Vec::new())),
                }
            }
            Op::MethodArr(dst, o, k, arr, names) => {
                let obj = r!(o).clone();
                let args = match &r!(arr) {
                    Value::Array(a) => a.borrow().clone(),
                    _ => Vec::new(),
                };
                let named = self.named_args(proto, base, arr, names);
                let name = &proto.names[k as usize];
                self.frames[fi].pc = pc;
                match self.method_target(&obj, name) {
                    Some((c, this)) => {
                        tri!(self.push_frame(&c, this, args, named, base + dst as usize));
                        return Next::Reload;
                    }
                    None => r!(dst) = tri!(self.call_method(obj, name, args, named)),
                }
            }
            Op::Closure(a, k) => {
                let c = self.make_closure(&proto.children[k as usize], base, closure);
                r!(a) = Value::Func(c);
            }
            Op::Struct(a, k) => {
                let info = &proto.structs[k as usize];
                let defaults = info
                    .defaults
                    .iter()
                    .map(|d| d.map(|ci| Value::Func(self.make_closure(&proto.children[ci as usize], base, closure))))
                    .collect();
                r!(a) = Value::Struct(Rc::new(StructDef {
                    id: next_struct_id(),
                    decl: info.decl.clone(),
                    defaults,
                    methods: RefCell::new(MethodMap::default()),
                }));
            }
            Op::Impl(s, k) => {
                let (name, children) = &proto.impls[k as usize];
                let target = r!(s).clone();
                if let Value::Map(variants) = &target {
                    // `impl` on an enum: methods go to every variant, functions
                    // without `self` become `Enum.name(...)`
                    let is_enum = variants.borrow().values().iter().all(|v| match v {
                        Value::Struct(sd) => sd.decl.variant_of.is_some(),
                        Value::Instance(i) => i.def.decl.variant_of.is_some(),
                        _ => false,
                    });
                    if is_enum {
                        let defs: Vec<Rc<StructDef>> = variants
                            .borrow()
                            .values()
                            .iter()
                            .filter_map(|v| match v {
                                Value::Struct(sd) => Some(sd.clone()),
                                Value::Instance(i) => Some(i.def.clone()),
                                _ => None,
                            })
                            .collect();
                        for ci in children {
                            let child = &proto.children[*ci as usize];
                            let c = self.make_closure(child, base, closure);
                            if child.params.first().is_some_and(|p| &*p.name == "self") {
                                for sd in &defs {
                                    sd.methods.borrow_mut().insert(child.name.clone(), c.clone());
                                }
                            } else {
                                variants.borrow_mut().set(&child.name, Value::Func(c));
                            }
                        }
                        return Next::Go(pc);
                    }
                }
                let Value::Struct(sd) = &target else {
                    fail!(type_error(format!(
                        "'impl {}' needs a struct, but '{}' is {}",
                        name,
                        name,
                        target.type_name()
                    )));
                };
                for ci in children {
                    let child = &proto.children[*ci as usize];
                    let c = self.make_closure(child, base, closure);
                    sd.methods.borrow_mut().insert(child.name.clone(), c);
                }
            }
            Op::Import(a, k) => {
                self.frames[fi].pc = pc;
                let path = proto.names[k as usize].clone();
                r!(a) = tri!(self.import(&path));
            }
            Op::NewArray(a, start, n) => {
                let items: Vec<Value> = (0..n).map(|i| r!(start + i).clone()).collect();
                r!(a) = Value::array(items);
            }
            Op::ArrayPush(a, v) => {
                let v = r!(v).clone();
                if let Value::Array(arr) = &r!(a) {
                    arr.borrow_mut().push(v);
                }
            }
            Op::ArrayExtend(a, v) => {
                let v = r!(v).clone();
                let target = r!(a).clone();
                if let Value::Array(arr) = target {
                    tri!(spread_into(&mut arr.borrow_mut(), v));
                }
            }
            Op::NewMap(a) => r!(a) = Value::map(Map::new()),
            Op::MapSet(m, k, v) => {
                let v = r!(v).clone();
                if let Value::Map(map) = &r!(m) {
                    map.borrow_mut().insert(proto.names[k as usize].clone(), v);
                }
            }
            Op::MapSetDyn(m, k, v) => {
                let key = match &r!(k) {
                    Value::Str(s) => s.clone(),
                    other => fail!(type_error(format!("Map keys must be str, got {}", other.type_name()))),
                };
                let v = r!(v).clone();
                if let Value::Map(map) = &r!(m) {
                    map.borrow_mut().set(&key, v);
                }
            }
            Op::MapSpread(m, v) => {
                let src = r!(v).clone();
                let Value::Map(map) = r!(m).clone() else { return Next::Go(pc) };
                let mut map = map.borrow_mut();
                match src {
                    Value::Map(s) => {
                        for (k, v) in s.borrow().iter() {
                            map.insert(k.clone(), v.clone());
                        }
                    }
                    Value::Instance(inst) => {
                        for (f, v) in inst.def.decl.fields.iter().zip(inst.fields.borrow().iter()) {
                            map.insert(f.name.clone(), v.clone());
                        }
                    }
                    Value::Null => {}
                    other => {
                        drop(map);
                        fail!(type_error(format!("Cannot spread {} into a map", other.type_name())));
                    }
                }
            }
            Op::Index(a, o, i) => {
                let (ov, iv) = (r!(o).clone(), r!(i).clone());
                r!(a) = tri!(self.index_get(&ov, &iv));
            }
            Op::SetIndex(o, i, v) => {
                let (ov, iv, vv) = (r!(o).clone(), r!(i).clone(), r!(v).clone());
                tri!(self.index_set(&ov, &iv, vv));
            }
            Op::Field(a, o, k) => {
                let ov = r!(o).clone();
                r!(a) = tri!(self.get_field(&ov, &proto.names[k as usize]));
            }
            Op::SetField(o, k, v) => {
                let (ov, vv) = (r!(o).clone(), r!(v).clone());
                tri!(self.set_field(&ov, &proto.names[k as usize], vv));
            }
            Op::Range(a, lo, hi, inclusive) => {
                let lo = match &r!(lo) {
                    Value::Int(n) => *n,
                    other => fail!(type_error(format!("The range start must be an int, got {}", other.type_name()))),
                };
                let hi = match &r!(hi) {
                    Value::Int(n) => *n,
                    other => fail!(type_error(format!("The range end must be an int, got {}", other.type_name()))),
                };
                let hi = if inclusive {
                    match hi.checked_add(1) {
                        Some(h) => h,
                        None => fail!(rt("OverflowError", "Range end is too large")),
                    }
                } else {
                    hi
                };
                r!(a) = Value::Range(Rc::new((lo, hi)));
            }
            Op::Template(a, start, n, html) => {
                // Size the buffer once: text parts exactly, ~20 bytes for others.
                let cap: usize = (0..n)
                    .map(|i| match &r!(start + i) {
                        Value::Str(s) | Value::Html(s) => s.len(),
                        _ => 20,
                    })
                    .sum();
                let mut out = String::with_capacity(cap);
                for i in 0..n {
                    let v = &r!(start + i);
                    if html {
                        push_html(&mut out, v);
                    } else {
                        v.write_display(&mut out);
                    }
                }
                r!(a) = if html { Value::html(out) } else { Value::string(out) };
            }
            Op::Throw(a) => {
                let err = match r!(a).clone() {
                    v @ Value::Error(_) => v,
                    Value::Str(s) => make_error("Error", s.to_string(), None),
                    other => make_error("Error", other.repr(), None),
                };
                fail!(Flow::Throw(err));
            }
            Op::TryBegin(t, e) => self.handlers.push(Handler { pc: t as usize, err: e, frame: fi as u32 }),
            Op::TryEnd => {
                self.handlers.pop();
            }
            Op::TypeCheck(a, k) => {
                let check = &proto.checks[k as usize];
                if !self.type_matches(&r!(a), &check.ty) {
                    let got = r!(a).type_name();
                    let t = check.ty.name();
                    let msg = match &check.kind {
                        CheckKind::Let(n) => format!("Variable '{}' is declared as {}, but got {}", n, t, got),
                        CheckKind::Assign(n) => format!("Variable '{}' is declared as {}, cannot assign {}", n, t, got),
                        CheckKind::Param(n) => {
                            format!("Parameter '{}' of {}() expects {}, got {}", n, proto.name, t, got)
                        }
                        CheckKind::Return => format!("{}() must return {}, but returned {}", proto.name, t, got),
                    };
                    fail!(type_error(msg));
                }
            }
            Op::IfGiven(a, t) => {
                if !matches!(r!(a), Value::Missing) {
                    pc = t as usize;
                }
            }
            Op::MatchFail(a) => {
                let shown = r!(a).repr();
                fail!(rt_hint(
                    "MatchError",
                    format!("No match arm matched the value {}", shown),
                    "add a fallback arm: _ => ..."
                ));
            }
            Op::RangeTest(s, lo, hi, inclusive, t) => {
                let v = &r!(s);
                let ok = matches!(v, Value::Int(_) | Value::Float(_) | Value::Str(_)) && {
                    let above =
                        crate::runtime::interp::compare(v, &r!(lo)).is_some_and(|o| o != std::cmp::Ordering::Less);
                    let below = crate::runtime::interp::compare(v, &r!(hi)).is_some_and(|o| {
                        if inclusive { o != std::cmp::Ordering::Greater } else { o == std::cmp::Ordering::Less }
                    });
                    above && below
                };
                if !ok {
                    pc = t as usize;
                }
            }
            Op::Enum(a, k) => {
                let decl = &proto.enums[k as usize];
                let mut m = Map::new();
                for v in &decl.variants {
                    let sd = Rc::new(StructDef {
                        id: next_struct_id(),
                        decl: v.clone(),
                        defaults: vec![None; v.fields.len()],
                        methods: RefCell::new(MethodMap::default()),
                    });
                    // a variant without fields is a value; one with fields is a constructor
                    let value = if v.fields.is_empty() {
                        Value::Instance(Rc::new(Instance { def: sd, fields: RefCell::new(Vec::new()) }))
                    } else {
                        Value::Struct(sd)
                    };
                    m.set(&v.name, value);
                }
                r!(a) = Value::map(m);
            }
            Op::VariantPat(s, k, t) => {
                let full = &proto.names[k as usize];
                let (enum_name, variant) = full.split_once('.').unwrap_or(("", full));
                let ok = match &r!(s) {
                    Value::Instance(i) => {
                        &*i.def.decl.name == variant && i.def.decl.variant_of.as_deref() == Some(enum_name)
                    }
                    _ => false,
                };
                if !ok {
                    pc = t as usize;
                }
            }
            Op::FieldAt(a, s, i) => {
                let v = match &r!(s) {
                    Value::Instance(inst) => inst.fields.borrow().get(i as usize).cloned().unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                r!(a) = v;
            }
            Op::ArrayPat(s, n, rest, t) => {
                let ok = match &r!(s) {
                    Value::Array(a) => {
                        let len = a.borrow().len();
                        if rest { len >= n as usize } else { len == n as usize }
                    }
                    _ => false,
                };
                if !ok {
                    pc = t as usize;
                }
            }
            Op::IndexConst(a, s, i) => {
                let v = match &r!(s) {
                    Value::Array(arr) => arr.borrow().get(i as usize).cloned().unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                r!(a) = v;
            }
            Op::SliceFrom(a, s, from) => {
                let v = match &r!(s) {
                    Value::Array(arr) => {
                        Value::array(arr.borrow().get(from as usize..).map(|x| x.to_vec()).unwrap_or_default())
                    }
                    _ => Value::array(Vec::new()),
                };
                r!(a) = v;
            }
            Op::Unpack(src, dst, n, rest) => {
                let items = match &r!(src) {
                    Value::Array(a) => a.borrow().clone(),
                    other => fail!(type_error(format!("Cannot destructure {} as an array", other.type_name()))),
                };
                let n = n as usize;
                if items.len() < n || (!rest && items.len() != n) {
                    fail!(rt_hint(
                        "ValueError",
                        format!("Cannot destructure: expected {} items, got {}", n, items.len()),
                        "use [a, b, ...rest] to collect extra items"
                    ));
                }
                for (i, v) in items.iter().take(n).enumerate() {
                    r!(dst as usize + i) = v.clone();
                }
                if rest {
                    r!(dst as usize + n) = Value::array(items[n..].to_vec());
                }
            }
            Op::DestructField(a, src, k) => {
                let v = r!(src).clone();
                let key = &proto.names[k as usize];
                r!(a) = match &v {
                    Value::Map(m) => m.borrow().get(key).cloned().unwrap_or(Value::Null),
                    Value::Instance(_) => tri!(self.get_field(&v, key)),
                    other => fail!(type_error(format!("Cannot destructure {} as a map", other.type_name()))),
                };
            }

            _ => unreachable!("hot instruction routed to slow_op"),
        }
        Next::Go(pc)
    }

    /// Calls the built-in function in `stack[f]` with `n` arguments starting at
    /// `stack[start]`. Out of line, so the main loop stays small.
    #[inline(never)]
    fn call_native_at(&mut self, f: usize, start: usize, n: u16) -> R<Value> {
        let Value::Native(nf) = &self.stack[f] else { unreachable!("checked by the caller") };
        let nf = nf.clone();
        let args: Vec<Value> = self.stack[start..start + n as usize].to_vec();
        (nf.f)(self, args)
    }

    /// `module.name(args)` when `stack[obj]` is a map whose `name` is a built-in
    /// function: looks it up through the inline cache and calls it. `None` when
    /// it is anything else (the caller takes the general path).
    #[inline(never)]
    fn call_module_native(&mut self, proto: &Proto, k: u32, obj: usize, start: usize, n: u16) -> Option<R<Value>> {
        let Value::Map(m) = &self.stack[obj] else { return None };
        let nf = match m.borrow().get_hinted(&proto.names[k as usize], &proto.map_hint[k as usize]) {
            Some(Value::Native(nf)) => nf.clone(),
            _ => return None,
        };
        let args: Vec<Value> = self.stack[start..start + n as usize].to_vec();
        Some((nf.f)(self, args))
    }

    fn named_args(&self, proto: &Proto, base: usize, arr: Reg, names: u32) -> Vec<(Rc<str>, Value)> {
        if names == NO_NAMES {
            return Vec::new();
        }
        proto.name_lists[names as usize]
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), self.stack[base + arr as usize + 1 + i].clone()))
            .collect()
    }
}

/// Shrinks the register stack to `base` (a returning frame). `Vec::truncate`
/// would call the out-of-line drop routine for every register; scalars need
/// no drop, so they are just popped and only heap values are dropped.
#[inline(always)]
fn pop_regs(stack: &mut Vec<Value>, base: usize) {
    while stack.len() > base {
        if matches!(stack.last(), Some(Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_))) {
            std::mem::forget(stack.pop());
        } else {
            stack.pop();
        }
    }
}

/// `regs[o].name = regs[v]` for a struct instance, through the inline cache.
/// The declared field type is still enforced: anything the quick check cannot
/// confirm returns `false`, and the full instruction checks it or reports the
/// error. Kept out of line so `fast_run` stays small.
#[inline(never)]
fn set_field_fast(regs: &mut [Value], proto: &Proto, o: Reg, k: u32, v: Reg) -> bool {
    let Value::Instance(inst) = &regs[o as usize] else { return false };
    let Some(i) = proto.field_slot(k, &inst.def) else { return false };
    let val = &regs[v as usize];
    if !quick_type_ok(&inst.def.decl.fields[i].ty, val) {
        return false;
    }
    let Ok(mut fields) = inst.fields.try_borrow_mut() else { return false };
    copy_in!(&mut fields[i], *val);
    true
}

/// `stack[dst] += stack[src]` for two strings (or two HTML values), growing
/// the left one in place. Only possible when nothing else holds the string
/// (`Rc::get_mut`): strings are values, so a shared string must not change and
/// the caller falls back to building a new one. Returns whether it appended.
#[inline(never)]
fn str_append(stack: &mut [Value], dst: usize, src: usize) -> bool {
    if dst == src {
        return false;
    }
    let (d, s) = if dst < src {
        let (lo, hi) = stack.split_at_mut(src);
        (&mut lo[dst], &hi[0])
    } else {
        let (lo, hi) = stack.split_at_mut(dst);
        (&mut hi[0], &lo[src])
    };
    match (d, s) {
        (Value::Str(x), Value::Str(y)) | (Value::Html(x), Value::Html(y)) => match Rc::get_mut(x) {
            Some(buf) => {
                buf.push_str(y);
                true
            }
            None => false,
        },
        _ => false,
    }
}

/// Copies a value; scalars are copied inline (no call into `Value::clone`).
#[allow(dead_code)]
#[inline(always)]
fn dup(v: &Value) -> Value {
    match v {
        Value::Int(n) => Value::Int(*n),
        Value::Null => Value::Null,
        Value::Bool(b) => Value::Bool(*b),
        Value::Float(f) => Value::Float(*f),
        other => other.clone(),
    }
}

/// Stores into a register; when the old value is a scalar nothing needs to
/// be dropped, so the drop call is skipped (forgetting a scalar is a no-op).
#[inline(always)]
fn put(slot: &mut Value, new: Value) {
    if matches!(slot, Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_)) {
        std::mem::forget(std::mem::replace(slot, new));
    } else {
        *slot = new;
    }
}

#[inline(always)]
fn num(v: &Value) -> Option<f64> {
    match *v {
        Value::Int(n) => Some(n as f64),
        Value::Float(f) => Some(f),
        _ => None,
    }
}

/// The innermost interpreter loop: executes register-only instructions on
/// integers (arithmetic, comparisons, jumps, loops, moves) without touching
/// the interpreter state, so the compiler can keep everything in CPU
/// registers. Returns the pc of the first instruction it did not execute
/// (anything else, or an int fast path that does not apply: non-integers,
/// overflow); the main loop then handles that instruction in full.
#[inline(never)]
fn fast_run(regs: &mut [Value], proto: &Proto, closure: &Closure, mut pc: usize) -> usize {
    let code: &[Op] = &proto.code;
    let consts: &[Value] = &proto.consts;
    macro_rules! int {
        ($r:expr) => {
            match regs[$r as usize] {
                Value::Int(n) => n,
                _ => return pc,
            }
        };
    }
    macro_rules! set_int {
        ($r:expr, $n:expr) => {{
            let n = $n;
            let slot = &mut regs[$r as usize];
            if let Value::Int(old) = slot {
                *old = n;
            } else {
                *slot = Value::Int(n);
            }
        }};
    }
    macro_rules! set_float {
        ($r:expr, $f:expr) => {{
            let f = $f;
            let slot = &mut regs[$r as usize];
            if let Value::Float(old) = slot {
                *old = f;
            } else {
                put(slot, Value::Float(f));
            }
        }};
    }
    // `a = b <op> c` for + - *: ints (overflow leaves it to the full
    // instruction, which reports the error), otherwise int/float mixes.
    // Registers are matched by reference: building temporary `Value`s here
    // would bring back the store-forwarding stalls described at `copy_in!`.
    macro_rules! arith_rr {
        ($a:expr, $b:expr, $c:expr, $m:ident, $op:tt) => {{
            match (&regs[$b as usize], &regs[$c as usize]) {
                (&Value::Int(x), &Value::Int(y)) => match x.$m(y) {
                    Some(n) => set_int!($a, n),
                    None => return pc,
                },
                (x, y) => match (num(x), num(y)) {
                    (Some(x), Some(y)) => set_float!($a, x $op y),
                    _ => return pc,
                },
            }
        }};
    }
    macro_rules! arith_ri {
        ($a:expr, $b:expr, $k:expr, $m:ident, $op:tt) => {{
            match regs[$b as usize] {
                Value::Int(x) => match x.$m($k as i64) {
                    Some(n) => set_int!($a, n),
                    None => return pc,
                },
                Value::Float(x) => set_float!($a, x $op $k as f64),
                _ => return pc,
            }
        }};
    }
    // Conditional jumps: ints, or numbers compared as floats (< <= > >=
    // only). NaN and every other type go to the full instruction.
    macro_rules! cmp_rr {
        ($a:expr, $b:expr, $t:expr, $op:tt, $ord:expr) => {{
            let ok = match (&regs[$a as usize], &regs[$b as usize]) {
                (&Value::Int(x), &Value::Int(y)) => x $op y,
                (x, y) if $ord => match (num(x), num(y)) {
                    (Some(x), Some(y)) if !x.is_nan() && !y.is_nan() => x $op y,
                    _ => return pc,
                },
                _ => return pc,
            };
            if !ok {
                pc = $t as usize;
                continue;
            }
        }};
    }
    macro_rules! cmp_ri {
        ($a:expr, $k:expr, $t:expr, $op:tt, $ord:expr) => {{
            let ok = match regs[$a as usize] {
                Value::Int(x) => x $op $k as i64,
                Value::Float(x) if $ord && !x.is_nan() => x $op $k as f64,
                _ => return pc,
            };
            if !ok {
                pc = $t as usize;
                continue;
            }
        }};
    }
    // Generic binary operator on numbers (same results as Interp::binary).
    macro_rules! bin {
        ($o:expr, $a:expr, $x:expr, $y:expr) => {{
            match ($x, $y) {
                (&Value::Int(x), &Value::Int(y)) => match $o {
                    BinOp::Add => set_int!(
                        $a,
                        match x.checked_add(y) {
                            Some(n) => n,
                            None => return pc,
                        }
                    ),
                    BinOp::Sub => set_int!(
                        $a,
                        match x.checked_sub(y) {
                            Some(n) => n,
                            None => return pc,
                        }
                    ),
                    BinOp::Mul => set_int!(
                        $a,
                        match x.checked_mul(y) {
                            Some(n) => n,
                            None => return pc,
                        }
                    ),
                    BinOp::Mod if y != 0 => set_int!(
                        $a,
                        match x.checked_rem(y) {
                            Some(n) => n,
                            None => return pc,
                        }
                    ),
                    BinOp::Div if y != 0 => set_float!($a, x as f64 / y as f64),
                    BinOp::Lt => put(&mut regs[$a as usize], Value::Bool(x < y)),
                    BinOp::Le => put(&mut regs[$a as usize], Value::Bool(x <= y)),
                    BinOp::Gt => put(&mut regs[$a as usize], Value::Bool(x > y)),
                    BinOp::Ge => put(&mut regs[$a as usize], Value::Bool(x >= y)),
                    BinOp::Eq => put(&mut regs[$a as usize], Value::Bool(x == y)),
                    BinOp::Ne => put(&mut regs[$a as usize], Value::Bool(x != y)),
                    _ => return pc,
                },
                (x, y) => {
                    let (Some(x), Some(y)) = (num(x), num(y)) else { return pc };
                    match $o {
                        BinOp::Add => set_float!($a, x + y),
                        BinOp::Sub => set_float!($a, x - y),
                        BinOp::Mul => set_float!($a, x * y),
                        BinOp::Div if y != 0.0 => set_float!($a, x / y),
                        BinOp::Mod if y != 0.0 => set_float!($a, x % y),
                        BinOp::Pow => set_float!($a, x.powf(y)),
                        BinOp::Lt if !x.is_nan() && !y.is_nan() => put(&mut regs[$a as usize], Value::Bool(x < y)),
                        BinOp::Le if !x.is_nan() && !y.is_nan() => put(&mut regs[$a as usize], Value::Bool(x <= y)),
                        BinOp::Gt if !x.is_nan() && !y.is_nan() => put(&mut regs[$a as usize], Value::Bool(x > y)),
                        BinOp::Ge if !x.is_nan() && !y.is_nan() => put(&mut regs[$a as usize], Value::Bool(x >= y)),
                        _ => return pc,
                    }
                }
            }
        }};
    }
    // Reads element `$k` of a borrowed container into register `$dst`;
    // scalars are written in place, anything else is cloned.
    macro_rules! load_item {
        ($dst:expr, $g:ident = $guard:expr, $item:expr) => {{
            let $g = $guard;
            match $item {
                Some(&Value::Int(n)) => {
                    drop($g);
                    set_int!($dst, n);
                }
                Some(&Value::Float(f)) => {
                    drop($g);
                    set_float!($dst, f);
                }
                Some(&Value::Bool(b)) => {
                    drop($g);
                    put(&mut regs[$dst as usize], Value::Bool(b));
                }
                Some(other) => {
                    let v = other.clone();
                    drop($g);
                    regs[$dst as usize] = v;
                }
                None => return pc,
            }
        }};
    }
    loop {
        match code[pc] {
            Op::AddRR(a, b, c) => arith_rr!(a, b, c, checked_add, +),
            Op::AddRI(a, b, k) => arith_ri!(a, b, k, checked_add, +),
            Op::SubRR(a, b, c) => arith_rr!(a, b, c, checked_sub, -),
            Op::SubRI(a, b, k) => arith_ri!(a, b, k, checked_sub, -),
            Op::MulRR(a, b, c) => arith_rr!(a, b, c, checked_mul, *),
            Op::MulRI(a, b, k) => arith_ri!(a, b, k, checked_mul, *),
            Op::JLtRR(a, b, t) => cmp_rr!(a, b, t, <, true),
            Op::JLeRR(a, b, t) => cmp_rr!(a, b, t, <=, true),
            Op::JGtRR(a, b, t) => cmp_rr!(a, b, t, >, true),
            Op::JGeRR(a, b, t) => cmp_rr!(a, b, t, >=, true),
            Op::JEqRR(a, b, t) => cmp_rr!(a, b, t, ==, false),
            Op::JNeRR(a, b, t) => cmp_rr!(a, b, t, !=, false),
            Op::JLtRI(a, k, t) => cmp_ri!(a, k, t, <, true),
            Op::JLeRI(a, k, t) => cmp_ri!(a, k, t, <=, true),
            Op::JGtRI(a, k, t) => cmp_ri!(a, k, t, >, true),
            Op::JGeRI(a, k, t) => cmp_ri!(a, k, t, >=, true),
            Op::JEqRI(a, k, t) => cmp_ri!(a, k, t, ==, false),
            Op::JNeRI(a, k, t) => cmp_ri!(a, k, t, !=, false),
            Op::BinI(o, a, b, k) => bin!(o, a, &regs[b as usize], &Value::Int(k as i64)),
            Op::Bin(o, a, b, c) => bin!(o, a, &regs[b as usize], &regs[c as usize]),
            Op::Index(a, o, i) => match (&regs[o as usize], &regs[i as usize]) {
                (Value::Array(arr), &Value::Int(n)) => {
                    load_item!(a, v = arr.borrow(), norm_index(n, v.len()).map(|k| &v[k]))
                }
                (Value::Map(m), Value::Str(k)) => {
                    let k = k.clone();
                    load_item!(a, g = m.borrow(), g.get(&k))
                }
                _ => return pc,
            },
            Op::SetIndex(o, i, v) => match (&regs[o as usize], &regs[i as usize]) {
                (Value::Array(arr), &Value::Int(n)) => {
                    let mut items = arr.borrow_mut();
                    let Some(k) = norm_index(n, items.len()) else { return pc };
                    copy_in!(&mut items[k], regs[v as usize]);
                }
                (Value::Map(m), Value::Str(k)) => {
                    let val = regs[v as usize].clone();
                    m.borrow_mut().set(k, val);
                }
                _ => return pc,
            },
            Op::Field(a, o, k) => match &regs[o as usize] {
                Value::Instance(inst) => {
                    let Some(i) = proto.field_slot(k, &inst.def) else { return pc };
                    load_item!(a, f = inst.fields.borrow(), f.get(i))
                }
                Value::Map(m) => {
                    let (name, hint) = (&proto.names[k as usize], &proto.map_hint[k as usize]);
                    load_item!(a, g = m.borrow(), g.get_hinted(name, hint))
                }
                _ => return pc,
            },
            Op::SetField(o, k, v) => {
                if !set_field_fast(regs, proto, o, k, v) {
                    return pc;
                }
            }
            Op::ForStep(c, e, body) => {
                let end = int!(e);
                if let Value::Int(i) = &mut regs[c as usize] {
                    *i += 1;
                    if *i < end {
                        pc = body as usize;
                        continue;
                    }
                } else {
                    return pc;
                }
            }
            Op::LoadInt(a, n) => set_int!(a, n as i64),
            Op::LoadNull(a) => put(&mut regs[a as usize], Value::Null),
            Op::LoadBool(a, b) => put(&mut regs[a as usize], Value::Bool(b)),
            Op::LoadConst(a, k) => copy_in!(&mut regs[a as usize], consts[k as usize]),
            Op::Move(a, b) => copy_in!(&mut regs[a as usize], regs[b as usize]),
            Op::Jump(t) => {
                pc = t as usize;
                continue;
            }
            Op::JumpIfFalse(a, t) => {
                if !regs[a as usize].truthy() {
                    pc = t as usize;
                    continue;
                }
            }
            Op::JumpIfTrue(a, t) => {
                if regs[a as usize].truthy() {
                    pc = t as usize;
                    continue;
                }
            }
            Op::Not(a, b) => {
                let t = regs[b as usize].truthy();
                put(&mut regs[a as usize], Value::Bool(!t));
            }
            Op::JumpIfNull(a, t) => {
                if matches!(regs[a as usize], Value::Null) {
                    pc = t as usize;
                    continue;
                }
            }
            Op::JumpIfNotNull(a, t) => {
                if !matches!(regs[a as usize], Value::Null) {
                    pc = t as usize;
                    continue;
                }
            }
            Op::LoadGlobal(a, g) => match closure.module.slots.borrow().get(g as usize) {
                Some(v) => copy_in!(&mut regs[a as usize], *v),
                None => put(&mut regs[a as usize], Value::Null),
            },
            Op::StoreGlobal(g, a) => {
                let v = dup(&regs[a as usize]);
                let mut slots = closure.module.slots.borrow_mut();
                let g = g as usize;
                if g >= slots.len() {
                    slots.resize(g + 1, Value::Null);
                }
                slots[g] = v;
            }
            Op::LoadUpval(a, u) => {
                copy_in!(&mut regs[a as usize], *closure.upvals[u as usize].borrow());
            }
            Op::StoreUpval(u, a) => {
                let v = regs[a as usize].clone();
                *closure.upvals[u as usize].borrow_mut() = v;
            }
            Op::LoadBox(a, b) => match &regs[b as usize] {
                Value::Boxed(x) => {
                    let x = x.clone();
                    copy_in!(&mut regs[a as usize], *x.borrow());
                }
                _ => copy_in!(&mut regs[a as usize], regs[b as usize]),
            },
            Op::StoreBox(b, a) => {
                let v = regs[a as usize].clone();
                match &regs[b as usize] {
                    Value::Boxed(x) => *x.borrow_mut() = v,
                    _ => regs[b as usize] = v,
                }
            }
            Op::ArrayPush(a, v) => {
                let v = regs[v as usize].clone();
                match &regs[a as usize] {
                    Value::Array(arr) => arr.borrow_mut().push(v),
                    _ => return pc,
                }
            }
            Op::IterNext(it, dst, two, exit) => {
                // Borrow the iterator register and the loop variable register(s)
                // separately, so the iterator is not cloned for every element.
                let (it, dst) = (it as usize, dst as usize);
                let last = dst + two as usize;
                if (dst..=last).contains(&it) || last >= regs.len() {
                    return pc;
                }
                let (iter_slot, out): (&Value, &mut [Value]) = if it < dst {
                    let (lo, hi) = regs.split_at_mut(dst);
                    (&lo[it], hi)
                } else {
                    let (lo, hi) = regs.split_at_mut(it);
                    (&hi[0], &mut lo[dst..])
                };
                let Value::Iter(state) = iter_slot else { return pc };
                let Ok(mut st) = state.try_borrow_mut() else { return pc };
                match &mut *st {
                    IterState::Array { arr, idx } => {
                        let items = arr.borrow();
                        let Some(item) = items.get(*idx) else {
                            pc = exit as usize;
                            continue;
                        };
                        if two {
                            put(&mut out[0], Value::Int(*idx as i64));
                            copy_in!(&mut out[1], *item);
                        } else {
                            copy_in!(&mut out[0], *item);
                        }
                        drop(items);
                        *idx += 1;
                    }
                    IterState::Range { i, end, n } => {
                        if *i < *end {
                            if two {
                                put(&mut out[0], Value::Int(*n));
                                put(&mut out[1], Value::Int(*i));
                            } else if let Value::Int(old) = &mut out[0] {
                                *old = *i;
                            } else {
                                put(&mut out[0], Value::Int(*i));
                            }
                            *i += 1;
                            *n += 1;
                        } else {
                            pc = exit as usize;
                            continue;
                        }
                    }
                    _ => return pc,
                }
            }
            _ => return pc,
        }
        pc += 1;
    }
}

/// `...value` into an array.
pub fn spread_into(out: &mut Vec<Value>, v: Value) -> R<()> {
    match v {
        Value::Array(a) => {
            let items = a.borrow().clone();
            out.extend(items);
        }
        Value::Range(r) => {
            let (a, b) = *r;
            if b.saturating_sub(a) > 50_000_000 {
                return Err(rt("ValueError", "Range is too large to spread"));
            }
            out.extend((a..b).map(Value::Int));
        }
        Value::Null => {}
        other => return Err(type_error(format!("Cannot spread {} into an array or call", other.type_name()))),
    }
    Ok(())
}

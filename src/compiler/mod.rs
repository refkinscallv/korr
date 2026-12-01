//! Compiles the resolved AST into register bytecode for the VM (`vm.rs`).
//!
//! Variables:
//! * locals of a function live in registers (`slot == register`),
//! * locals captured by an inner closure live in shared cells (boxed),
//! * module-level variables used by functions (or by the REPL) live in the
//!   module's global table; the rest stay in registers and are copied to the
//!   global table at the end of the module so they can be exported.

pub mod resolver;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::runtime::value::Value;
use crate::runtime::vm::*;
use crate::syntax::ast::*;

struct LoopCtx {
    breaks: Vec<usize>,
    continues: Vec<usize>,
    try_depth: usize,
}

struct TryCtx<'a> {
    /// handlers this `try` has pushed at the current point
    handlers: u8,
    finally: Option<&'a [Stmt]>,
}

struct FnState<'a> {
    name: Rc<str>,
    is_module: bool,
    /// struct field default thunks: not a resolver scope of their own
    transparent: bool,
    /// own slots kept in shared cells (functions) or in the global table (modules)
    captured: HashSet<u32>,
    next: u16,
    max: u16,
    line: u32,
    code: Vec<Op>,
    lines: Vec<u32>,
    consts: Vec<Value>,
    names: Vec<Rc<str>>,
    name_idx: HashMap<Rc<str>, u32>,
    name_lists: Vec<Vec<Rc<str>>>,
    children: Vec<Rc<Proto>>,
    upvals: Vec<UpvalDesc>,
    upval_map: HashMap<(usize, u32), u16>,
    checks: Vec<TypeCheckInfo>,
    structs: Vec<StructInfo>,
    enums: Vec<Rc<EnumDecl>>,
    impls: Vec<(Rc<str>, Vec<u32>)>,
    callee_names: Vec<(u32, Rc<str>)>,
    params: Vec<ParamInfo>,
    has_rest: bool,
    loops: Vec<LoopCtx>,
    tries: Vec<TryCtx<'a>>,
}

impl<'a> FnState<'a> {
    fn new(name: Rc<str>, nslots: u32, captured: HashSet<u32>, line: u32) -> Self {
        FnState {
            name,
            is_module: false,
            transparent: false,
            captured,
            next: nslots as u16,
            max: nslots as u16,
            line,
            code: Vec::new(),
            lines: Vec::new(),
            consts: Vec::new(),
            names: Vec::new(),
            name_idx: HashMap::new(),
            name_lists: Vec::new(),
            children: Vec::new(),
            upvals: Vec::new(),
            upval_map: HashMap::new(),
            checks: Vec::new(),
            structs: Vec::new(),
            enums: Vec::new(),
            impls: Vec::new(),
            callee_names: Vec::new(),
            params: Vec::new(),
            has_rest: false,
            loops: Vec::new(),
            tries: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
enum CmpRhs {
    Reg(u16),
    Imm(i32),
}

#[derive(Clone, Copy)]
enum Loc {
    Reg(u16),
    Boxed(u16),
    Upval(u16),
    Global(u32),
    Builtin(u32),
}

pub struct Compiler<'a> {
    fns: Vec<FnState<'a>>,
    repl: bool,
    file: Rc<str>,
    /// declared return type of the function being compiled
    current_ret_type: Option<TypeAnn>,
}

/// Compiles a module (a whole file, or one REPL entry).
/// With `return_last`, a trailing expression statement becomes the result.
pub fn compile_module(stmts: &[Stmt], num_slots: u32, file: Rc<str>, repl: bool, return_last: bool) -> Rc<Proto> {
    let globals = if repl { (0..num_slots).collect() } else { scan_captures(stmts, &[]) };
    let mut c = Compiler { fns: Vec::new(), repl, file: file.clone(), current_ret_type: None };
    let mut st = FnState::new(Rc::from("<module>"), num_slots, globals, 1);
    st.is_module = true;
    c.fns.push(st);
    let last_expr = match stmts.last() {
        Some(Stmt { kind: StmtKind::Expr(e), line }) if return_last => Some((e, *line)),
        _ => None,
    };
    let body = if last_expr.is_some() { &stmts[..stmts.len() - 1] } else { stmts };
    c.body(body, true);
    if !repl {
        for slot in 0..num_slots {
            if !c.f().captured.contains(&slot) {
                c.emit(Op::StoreGlobal(slot, slot as u16));
            }
        }
    }
    match last_expr {
        Some((e, line)) => {
            c.f().line = line;
            let t = c.tmp();
            c.expr(e, t);
            c.emit(Op::Return(t));
        }
        None => {
            c.emit(Op::ReturnNull);
        }
    }
    let st = c.fns.pop().unwrap();
    Rc::new(c.finish(st))
}

// ---------- capture analysis ----------

/// Slots of the function owning `stmts` that are used by nested closures
/// (and therefore must live in shared cells / the global table).
fn scan_captures(stmts: &[Stmt], params: &[Param]) -> HashSet<u32> {
    let mut s = Scan { k: 0, t: 0, out: HashSet::new() };
    for p in params {
        if let Some(d) = &p.default {
            s.expr(d);
        }
    }
    s.block(stmts);
    s.out
}

struct Scan {
    /// resolver function scopes entered since the analysed function
    k: usize,
    /// field-default thunks entered since the analysed function
    t: usize,
    out: HashSet<u32>,
}

impl Scan {
    fn var(&mut self, v: &Var) {
        match v.slot {
            Slot::Local(i) if self.k == 0 && self.t > 0 => {
                self.out.insert(i);
            }
            Slot::Up(d, i) if self.k > 0 && d as usize == self.k => {
                self.out.insert(i);
            }
            _ => {}
        }
    }
    fn block(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            self.stmt(s);
        }
    }
    fn function(&mut self, d: &FnDecl) {
        self.k += 1;
        for p in &d.params {
            self.var(&p.var);
            if let Some(def) = &p.default {
                self.expr(def);
            }
        }
        self.block(&d.body);
        self.k -= 1;
    }
    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Let(target, _, value, _) => {
                self.expr(value);
                match target {
                    LetTarget::Name(v) => self.var(v),
                    LetTarget::Array(vs, rest) => {
                        vs.iter().for_each(|v| self.var(v));
                        if let Some(r) = rest {
                            self.var(r);
                        }
                    }
                    LetTarget::Map(pairs) => pairs.iter().for_each(|(_, v)| self.var(v)),
                }
            }
            StmtKind::Assign(target, _, value, _) => {
                self.expr(target);
                self.expr(value);
            }
            StmtKind::Expr(e) | StmtKind::Throw(e) => self.expr(e),
            StmtKind::If(c, a, b) => {
                self.expr(c);
                self.block(a);
                if let Some(b) = b {
                    self.block(b);
                }
            }
            StmtKind::While(c, b) => {
                self.expr(c);
                self.block(b);
            }
            StmtKind::For(a, b, iter, body) => {
                self.var(a);
                if let Some(b) = b {
                    self.var(b);
                }
                self.expr(iter);
                self.block(body);
            }
            StmtKind::Return(v) => {
                if let Some(v) = v {
                    self.expr(v);
                }
            }
            StmtKind::Break | StmtKind::Continue => {}
            StmtKind::Fn(v, d) => {
                self.var(v);
                self.function(d);
            }
            StmtKind::Struct(v, d) => {
                self.var(v);
                self.t += 1;
                for f in &d.fields {
                    if let Some(def) = &f.default {
                        self.expr(def);
                    }
                }
                self.t -= 1;
            }
            StmtKind::Impl(v, methods) => {
                self.var(v);
                for m in methods {
                    self.function(m);
                }
            }
            StmtKind::Try(body, catch, finally) => {
                self.block(body);
                if let Some((v, c)) = catch {
                    if let Some(v) = v {
                        self.var(v);
                    }
                    self.block(c);
                }
                if let Some(f) = finally {
                    self.block(f);
                }
            }
            StmtKind::Import(_, v) => self.var(v),
            StmtKind::Enum(v, _) => self.var(v),
        }
    }
    fn pattern(&mut self, p: &Pattern) {
        match p {
            Pattern::Wildcard => {}
            Pattern::Lit(e) => self.expr(e),
            Pattern::Range(a, b, _) => {
                self.expr(a);
                self.expr(b);
            }
            Pattern::Bind(v) => self.var(v),
            Pattern::Or(ps) => ps.iter().for_each(|p| self.pattern(p)),
            Pattern::Array(ps, rest) => {
                ps.iter().for_each(|p| self.pattern(p));
                if let Some(Some(v)) = rest {
                    self.var(v);
                }
            }
            Pattern::Variant(_, _, args) => args.iter().flatten().for_each(|p| self.pattern(p)),
        }
    }
    fn args(&mut self, args: &[Arg]) {
        for a in args {
            match a {
                Arg::Pos(e) | Arg::Named(_, e) | Arg::Spread(e) => self.expr(e),
            }
        }
    }
    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Null | ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) => {}
            ExprKind::Var(v) => self.var(v),
            ExprKind::Template(parts, _) => {
                for p in parts {
                    if let TemplatePart::Expr(x) = p {
                        self.expr(x);
                    }
                }
            }
            ExprKind::Array(items) => {
                for it in items {
                    match it {
                        Item::One(x) | Item::Spread(x) => self.expr(x),
                    }
                }
            }
            ExprKind::Comprehension(c) => {
                self.expr(&c.iter);
                self.var(&c.first);
                if let Some(b) = &c.second {
                    self.var(b);
                }
                if let Some(cond) = &c.cond {
                    self.expr(cond);
                }
                self.expr(&c.expr);
            }
            ExprKind::Map(items) => {
                for it in items {
                    match it {
                        MapItem::Pair(k, v) => {
                            if let MapKey::Computed(k) = k {
                                self.expr(k);
                            }
                            self.expr(v);
                        }
                        MapItem::Spread(x) => self.expr(x),
                    }
                }
            }
            ExprKind::Unary(_, x) | ExprKind::Field(x, _, _) => self.expr(x),
            ExprKind::Binary(_, a, b)
            | ExprKind::And(a, b)
            | ExprKind::Or(a, b)
            | ExprKind::Coalesce(a, b)
            | ExprKind::Range(a, b, _)
            | ExprKind::Index(a, b, _) => {
                self.expr(a);
                self.expr(b);
            }
            ExprKind::Ternary(a, b, c) => {
                self.expr(a);
                self.expr(b);
                self.expr(c);
            }
            ExprKind::Call(f, args) => {
                self.expr(f);
                self.args(args);
            }
            ExprKind::Method(o, _, args, _) => {
                self.expr(o);
                self.args(args);
            }
            ExprKind::Lambda(d) => self.function(d),
            ExprKind::Match(m) => {
                self.expr(&m.subject);
                for arm in &m.arms {
                    self.pattern(&arm.pattern);
                    if let Some(g) = &arm.guard {
                        self.expr(g);
                    }
                    self.block(&arm.body);
                }
            }
        }
    }
}

/// Does `stmts` (excluding nested functions) assign to local `slot`?
fn assigns_slot(stmts: &[Stmt], slot: u32) -> bool {
    fn hit(e: &Expr, slot: u32) -> bool {
        matches!(&e.kind, ExprKind::Var(Var { slot: Slot::Local(i), .. }) if *i == slot)
    }
    stmts.iter().any(|s| match &s.kind {
        StmtKind::Assign(t, ..) => hit(t, slot),
        StmtKind::If(_, a, b) => assigns_slot(a, slot) || b.as_ref().is_some_and(|b| assigns_slot(b, slot)),
        StmtKind::While(_, b) | StmtKind::For(_, _, _, b) => assigns_slot(b, slot),
        StmtKind::Try(a, c, f) => {
            assigns_slot(a, slot)
                || c.as_ref().is_some_and(|(_, c)| assigns_slot(c, slot))
                || f.as_ref().is_some_and(|f| assigns_slot(f, slot))
        }
        // match arms may contain assignments too
        StmtKind::Expr(e) | StmtKind::Let(_, _, e, _) => expr_assigns(e, slot),
        _ => false,
    })
}

fn expr_assigns(e: &Expr, slot: u32) -> bool {
    match &e.kind {
        ExprKind::Match(m) => m.arms.iter().any(|a| assigns_slot(&a.body, slot)),
        _ => false,
    }
}

fn fits_i32(n: i64) -> Option<i32> {
    i32::try_from(n).ok()
}

fn is_compare(op: BinOp) -> bool {
    matches!(op, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne)
}

/// Expressions that only write their destination as the very last step, so a
/// variable can be compiled straight into its own register (`x = x + 1`).
fn writes_dst_last(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Array(items) => items.iter().all(|i| matches!(i, Item::One(_))),
        ExprKind::Null
        | ExprKind::Bool(_)
        | ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Var(_)
        | ExprKind::Template(..)
        | ExprKind::Unary(..)
        | ExprKind::Binary(..)
        | ExprKind::Range(..)
        | ExprKind::Call(..)
        | ExprKind::Lambda(_) => true,
        ExprKind::Field(_, _, opt) | ExprKind::Index(_, _, opt) | ExprKind::Method(_, _, _, opt) => !opt,
        _ => false,
    }
}

impl<'a> Compiler<'a> {
    fn f(&mut self) -> &mut FnState<'a> {
        self.fns.last_mut().unwrap()
    }

    fn emit(&mut self, op: Op) -> usize {
        let f = self.f();
        f.code.push(op);
        f.lines.push(f.line);
        f.code.len() - 1
    }

    fn here(&mut self) -> usize {
        self.f().code.len()
    }

    fn patch(&mut self, at: usize, target: usize) {
        let t = target as u32;
        let op = &mut self.f().code[at];
        *op = match *op {
            Op::Jump(_) => Op::Jump(t),
            Op::JumpIfFalse(a, _) => Op::JumpIfFalse(a, t),
            Op::JumpIfTrue(a, _) => Op::JumpIfTrue(a, t),
            Op::JumpIfNull(a, _) => Op::JumpIfNull(a, t),
            Op::JumpIfNotNull(a, _) => Op::JumpIfNotNull(a, t),
            Op::CmpJump(o, a, b, _) => Op::CmpJump(o, a, b, t),
            Op::CmpJumpI(o, a, k, _) => Op::CmpJumpI(o, a, k, t),
            Op::JLtRR(a, b, _) => Op::JLtRR(a, b, t),
            Op::JLeRR(a, b, _) => Op::JLeRR(a, b, t),
            Op::JGtRR(a, b, _) => Op::JGtRR(a, b, t),
            Op::JGeRR(a, b, _) => Op::JGeRR(a, b, t),
            Op::JEqRR(a, b, _) => Op::JEqRR(a, b, t),
            Op::JNeRR(a, b, _) => Op::JNeRR(a, b, t),
            Op::JLtRI(a, k, _) => Op::JLtRI(a, k, t),
            Op::JLeRI(a, k, _) => Op::JLeRI(a, k, t),
            Op::JGtRI(a, k, _) => Op::JGtRI(a, k, t),
            Op::JGeRI(a, k, _) => Op::JGeRI(a, k, t),
            Op::JEqRI(a, k, _) => Op::JEqRI(a, k, t),
            Op::JNeRI(a, k, _) => Op::JNeRI(a, k, t),
            Op::ForPrep(c, e, i, _) => Op::ForPrep(c, e, i, t),
            Op::IterNext(it, d, two, _) => Op::IterNext(it, d, two, t),
            Op::TryBegin(_, e) => Op::TryBegin(t, e),
            Op::VariantPat(s, k, _) => Op::VariantPat(s, k, t),
            Op::IfGiven(a, _) => Op::IfGiven(a, t),
            Op::RangeTest(s, l, h, i, _) => Op::RangeTest(s, l, h, i, t),
            Op::ArrayPat(s, n, r, _) => Op::ArrayPat(s, n, r, t),
            other => panic!("cannot patch {:?}", other),
        };
    }

    fn patch_all(&mut self, list: Vec<usize>, target: usize) {
        for at in list {
            self.patch(at, target);
        }
    }

    fn tmp(&mut self) -> u16 {
        let f = self.f();
        let r = f.next;
        f.next += 1;
        if f.next > f.max {
            f.max = f.next;
        }
        r
    }

    fn mark(&mut self) -> u16 {
        self.f().next
    }

    fn reset(&mut self, m: u16) {
        self.f().next = m;
    }

    fn konst(&mut self, v: Value) -> u32 {
        let f = self.f();
        f.consts.push(v);
        (f.consts.len() - 1) as u32
    }

    fn name(&mut self, s: &Rc<str>) -> u32 {
        let f = self.f();
        if let Some(&i) = f.name_idx.get(s) {
            return i;
        }
        f.names.push(s.clone());
        let i = (f.names.len() - 1) as u32;
        f.name_idx.insert(s.clone(), i);
        i
    }

    fn name_list(&mut self, list: Vec<Rc<str>>) -> u32 {
        let f = self.f();
        f.name_lists.push(list);
        (f.name_lists.len() - 1) as u32
    }

    fn finish(&self, st: FnState<'a>) -> Proto {
        let field_cache = (0..st.names.len()).map(|_| std::cell::Cell::new((0, 0))).collect();
        let map_hint = (0..st.names.len()).map(|_| std::cell::Cell::new(0)).collect();
        Proto {
            field_cache,
            map_hint,
            name: st.name,
            file: self.file.clone(),
            is_module: st.is_module,
            params: st.params,
            has_rest: st.has_rest,
            nregs: st.max as usize,
            code: st.code,
            lines: st.lines,
            consts: st.consts,
            names: st.names,
            name_lists: st.name_lists,
            children: st.children,
            upvals: st.upvals,
            checks: st.checks,
            structs: st.structs,
            enums: st.enums,
            impls: st.impls,
            callee_names: st.callee_names,
        }
    }

    fn add_child(&mut self, p: Proto) -> u32 {
        let f = self.f();
        f.children.push(Rc::new(p));
        (f.children.len() - 1) as u32
    }

    fn check(&mut self, reg: u16, ty: &TypeAnn, kind: CheckKind) {
        let f = self.f();
        f.checks.push(TypeCheckInfo { ty: ty.clone(), kind });
        let k = (f.checks.len() - 1) as u32;
        self.emit(Op::TypeCheck(reg, k));
    }

    // ---------- variables ----------

    fn loc(&mut self, v: &Var) -> Loc {
        let fi = self.fns.len() - 1;
        match v.slot {
            Slot::Builtin(i) => Loc::Builtin(i),
            Slot::Local(i) => self.slot_loc(fi, 0, i),
            Slot::Up(d, i) => self.slot_loc(fi, d as usize, i),
            Slot::Unresolved => panic!("unresolved variable '{}'", v.name),
        }
    }

    fn slot_loc(&mut self, fi: usize, depth: usize, slot: u32) -> Loc {
        // Map the resolver's scope depth onto compiler functions, skipping
        // transparent field-default thunks (they are not resolver scopes).
        let mut idx = fi;
        while self.fns[idx].transparent {
            idx -= 1;
        }
        for _ in 0..depth {
            idx -= 1;
            while self.fns[idx].transparent {
                idx -= 1;
            }
        }
        let target = &self.fns[idx];
        if target.is_module {
            if self.repl || target.captured.contains(&slot) {
                return Loc::Global(slot);
            }
            // only module code itself can see module registers
            return Loc::Reg(slot as u16);
        }
        if idx == fi {
            return if target.captured.contains(&slot) { Loc::Boxed(slot as u16) } else { Loc::Reg(slot as u16) };
        }
        Loc::Upval(self.upval(fi, idx, slot))
    }

    fn upval(&mut self, fi: usize, target: usize, slot: u32) -> u16 {
        if let Some(&u) = self.fns[fi].upval_map.get(&(target, slot)) {
            return u;
        }
        let desc = if fi - 1 == target {
            UpvalDesc::ParentReg(slot as u16)
        } else {
            UpvalDesc::ParentUpval(self.upval(fi - 1, target, slot))
        };
        let f = &mut self.fns[fi];
        f.upvals.push(desc);
        let u = (f.upvals.len() - 1) as u16;
        f.upval_map.insert((target, slot), u);
        u
    }

    fn load(&mut self, v: &Var, dst: u16) {
        match self.loc(v) {
            Loc::Reg(r) => {
                if r != dst {
                    self.emit(Op::Move(dst, r));
                }
            }
            Loc::Boxed(r) => {
                self.emit(Op::LoadBox(dst, r));
            }
            Loc::Upval(u) => {
                self.emit(Op::LoadUpval(dst, u));
            }
            Loc::Global(g) => {
                self.emit(Op::LoadGlobal(dst, g));
            }
            Loc::Builtin(i) => {
                self.emit(Op::LoadBuiltin(dst, i));
            }
        }
    }

    fn store(&mut self, v: &Var, src: u16) {
        match self.loc(v) {
            Loc::Reg(r) => {
                if r != src {
                    self.emit(Op::Move(r, src));
                }
            }
            Loc::Boxed(r) => {
                self.emit(Op::StoreBox(r, src));
            }
            Loc::Upval(u) => {
                self.emit(Op::StoreUpval(u, src));
            }
            Loc::Global(g) => {
                self.emit(Op::StoreGlobal(g, src));
            }
            Loc::Builtin(_) => {}
        }
    }

    /// Compiles `e` into the variable `v`, writing its register directly when safe.
    fn expr_into_var(&mut self, v: &Var, e: &'a Expr) {
        match self.loc(v) {
            Loc::Reg(r) if writes_dst_last(e) => self.expr(e, r),
            _ => {
                let t = self.tmp();
                self.expr(e, t);
                self.store(v, t);
            }
        }
    }

    /// A register holding the value of `e` (a variable's own register when possible).
    fn expr_reg(&mut self, e: &'a Expr) -> u16 {
        if let ExprKind::Var(v) = &e.kind {
            if let Loc::Reg(r) = self.loc(v) {
                return r;
            }
        }
        let t = self.tmp();
        self.expr(e, t);
        t
    }

    // ---------- statements ----------

    fn body(&mut self, stmts: &'a [Stmt], hoist: bool) {
        if !hoist {
            return self.block(stmts);
        }
        let is_decl = |s: &Stmt| matches!(s.kind, StmtKind::Fn(..) | StmtKind::Struct(..) | StmtKind::Enum(..));
        for s in stmts.iter().filter(|s| is_decl(s)) {
            self.stmt(s);
        }
        for s in stmts.iter().filter(|s| matches!(s.kind, StmtKind::Impl(..))) {
            self.stmt(s);
        }
        for s in stmts.iter().filter(|s| !is_decl(s) && !matches!(s.kind, StmtKind::Impl(..))) {
            self.stmt(s);
        }
    }

    fn block(&mut self, stmts: &'a [Stmt]) {
        for s in stmts {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &'a Stmt) {
        self.f().line = s.line;
        let m = self.mark();
        match &s.kind {
            StmtKind::Expr(e) => {
                let t = self.tmp();
                self.expr(e, t);
            }
            StmtKind::Let(target, ty, value, _) => self.let_stmt(target, ty.as_ref(), value),
            StmtKind::Assign(target, op, value, ty) => self.assign(target, *op, value, ty.as_ref()),
            StmtKind::If(cond, then, els) => {
                let jf = self.cond_false(cond);
                self.block(then);
                match els {
                    Some(e) => {
                        let j = self.emit(Op::Jump(0));
                        let h = self.here();
                        self.patch_all(jf, h);
                        self.block(e);
                        let h = self.here();
                        self.patch(j, h);
                    }
                    None => {
                        let h = self.here();
                        self.patch_all(jf, h);
                    }
                }
            }
            StmtKind::While(cond, body) => {
                let start = self.here();
                let jf = self.cond_false(cond);
                self.push_loop();
                self.block(body);
                self.emit(Op::Jump(start as u32));
                let end = self.here();
                self.patch_all(jf, end);
                self.pop_loop(end, start);
            }
            StmtKind::For(a, b, iter, body) => self.for_stmt(a, b.as_ref(), iter, body),
            StmtKind::Break | StmtKind::Continue => {
                let is_break = matches!(s.kind, StmtKind::Break);
                let depth = self.f().loops.last().map(|l| l.try_depth).unwrap_or(0);
                self.unwind_tries(depth);
                let j = self.emit(Op::Jump(0));
                let lp = self.f().loops.last_mut().expect("loop");
                if is_break { lp.breaks.push(j) } else { lp.continues.push(j) }
            }
            StmtKind::Return(v) => {
                let r = match v {
                    Some(e) => {
                        if self.f().tries.is_empty() {
                            self.expr_reg(e)
                        } else {
                            let t = self.tmp();
                            self.expr(e, t);
                            t
                        }
                    }
                    None => {
                        let t = self.tmp();
                        self.emit(Op::LoadNull(t));
                        t
                    }
                };
                self.unwind_tries(0);
                self.ret(r);
            }
            StmtKind::Fn(var, decl) => {
                let child = self.function(decl);
                match self.loc(var) {
                    Loc::Reg(r) => {
                        self.emit(Op::Closure(r, child));
                    }
                    _ => {
                        let t = self.tmp();
                        self.emit(Op::Closure(t, child));
                        self.store(var, t);
                    }
                }
            }
            StmtKind::Struct(var, decl) => {
                let mut defaults = Vec::new();
                for fd in &decl.fields {
                    defaults.push(fd.default.as_ref().map(|e| self.thunk(e, &decl.name, &fd.name)));
                }
                let f = self.f();
                f.structs.push(StructInfo { decl: decl.clone(), defaults });
                let k = (f.structs.len() - 1) as u32;
                let t = self.tmp();
                self.emit(Op::Struct(t, k));
                self.store(var, t);
            }
            StmtKind::Enum(var, decl) => {
                let f = self.f();
                f.enums.push(decl.clone());
                let k = (f.enums.len() - 1) as u32;
                let t = self.tmp();
                self.emit(Op::Enum(t, k));
                self.store(var, t);
            }
            StmtKind::Impl(var, methods) => {
                let mut kids = Vec::new();
                for m in methods {
                    kids.push(self.function(m));
                }
                let f = self.f();
                f.impls.push((var.name.clone(), kids));
                let k = (f.impls.len() - 1) as u32;
                let t = self.tmp();
                self.load(var, t);
                self.emit(Op::Impl(t, k));
            }
            StmtKind::Try(body, catch, finally) => self.try_stmt(body, catch.as_ref(), finally.as_deref()),
            StmtKind::Throw(e) => {
                let r = self.expr_reg(e);
                self.emit(Op::Throw(r));
            }
            StmtKind::Import(path, var) => {
                let k = self.name(path);
                let t = self.tmp();
                self.emit(Op::Import(t, k));
                self.store(var, t);
            }
        }
        self.reset(m);
    }

    fn ret(&mut self, r: u16) {
        // Return-type checks use the enclosing function's declaration.
        if let Some(ty) = self.current_ret_type.clone() {
            self.check(r, &ty, CheckKind::Return);
        }
        self.emit(Op::Return(r));
    }

    fn push_loop(&mut self) {
        let depth = self.f().tries.len();
        self.f().loops.push(LoopCtx { breaks: Vec::new(), continues: Vec::new(), try_depth: depth });
    }

    fn pop_loop(&mut self, break_target: usize, continue_target: usize) {
        let lp = self.f().loops.pop().expect("loop");
        self.patch_all(lp.breaks, break_target);
        self.patch_all(lp.continues, continue_target);
    }

    /// Before leaving try blocks early (break/continue/return): pop their
    /// handlers and run their `finally` code.
    fn unwind_tries(&mut self, depth: usize) {
        let n = self.f().tries.len();
        for i in (depth..n).rev() {
            let (handlers, finally) = {
                let t = &self.f().tries[i];
                (t.handlers, t.finally)
            };
            for _ in 0..handlers {
                self.emit(Op::TryEnd);
            }
            if let Some(fin) = finally {
                let saved = self.f().tries.split_off(i);
                self.block(fin);
                self.f().tries.extend(saved);
            }
        }
    }

    fn let_stmt(&mut self, target: &'a LetTarget, ty: Option<&TypeAnn>, value: &'a Expr) {
        match target {
            LetTarget::Name(v) => match ty {
                None => self.expr_into_var(v, value),
                Some(ty) => {
                    let t = self.tmp();
                    self.expr(value, t);
                    self.check(t, ty, CheckKind::Let(v.name.clone()));
                    self.store(v, t);
                }
            },
            LetTarget::Array(vars, rest) => {
                let src = self.expr_reg(value);
                let start = self.mark();
                for _ in 0..vars.len() + rest.is_some() as usize {
                    self.tmp();
                }
                self.emit(Op::Unpack(src, start, vars.len() as u16, rest.is_some()));
                for (i, v) in vars.iter().enumerate() {
                    self.store(v, start + i as u16);
                }
                if let Some(r) = rest {
                    self.store(r, start + vars.len() as u16);
                }
            }
            LetTarget::Map(pairs) => {
                let src = self.expr_reg(value);
                for (key, v) in pairs {
                    let k = self.name(key);
                    let t = self.tmp();
                    self.emit(Op::DestructField(t, src, k));
                    self.store(v, t);
                }
            }
        }
    }

    /// dst = lhs op rhs
    fn bin_into(&mut self, op: BinOp, dst: u16, lhs: u16, rhs: &'a Expr) {
        if let ExprKind::Int(n) = rhs.kind {
            if let (Some(k), false) = (fits_i32(n), matches!(op, BinOp::In | BinOp::NotIn)) {
                self.emit(match op {
                    BinOp::Add => Op::AddRI(dst, lhs, k),
                    BinOp::Sub => Op::SubRI(dst, lhs, k),
                    BinOp::Mul => Op::MulRI(dst, lhs, k),
                    _ => Op::BinI(op, dst, lhs, k),
                });
                return;
            }
        }
        let r = self.expr_reg(rhs);
        self.emit(match op {
            BinOp::Add => Op::AddRR(dst, lhs, r),
            BinOp::Sub => Op::SubRR(dst, lhs, r),
            BinOp::Mul => Op::MulRR(dst, lhs, r),
            _ => Op::Bin(op, dst, lhs, r),
        });
    }

    /// Jump unless `a op b` (op is a comparison).
    fn cmp_jump(&mut self, op: BinOp, a: u16, b: CmpRhs) -> usize {
        self.emit(match (op, b) {
            (BinOp::Lt, CmpRhs::Reg(b)) => Op::JLtRR(a, b, 0),
            (BinOp::Le, CmpRhs::Reg(b)) => Op::JLeRR(a, b, 0),
            (BinOp::Gt, CmpRhs::Reg(b)) => Op::JGtRR(a, b, 0),
            (BinOp::Ge, CmpRhs::Reg(b)) => Op::JGeRR(a, b, 0),
            (BinOp::Eq, CmpRhs::Reg(b)) => Op::JEqRR(a, b, 0),
            (BinOp::Ne, CmpRhs::Reg(b)) => Op::JNeRR(a, b, 0),
            (BinOp::Lt, CmpRhs::Imm(k)) => Op::JLtRI(a, k, 0),
            (BinOp::Le, CmpRhs::Imm(k)) => Op::JLeRI(a, k, 0),
            (BinOp::Gt, CmpRhs::Imm(k)) => Op::JGtRI(a, k, 0),
            (BinOp::Ge, CmpRhs::Imm(k)) => Op::JGeRI(a, k, 0),
            (BinOp::Eq, CmpRhs::Imm(k)) => Op::JEqRI(a, k, 0),
            (BinOp::Ne, CmpRhs::Imm(k)) => Op::JNeRI(a, k, 0),
            (op, CmpRhs::Reg(b)) => Op::CmpJump(op, a, b, 0),
            (op, CmpRhs::Imm(k)) => Op::CmpJumpI(op, a, k, 0),
        })
    }

    fn assign(&mut self, target: &'a Expr, op: Option<BinOp>, value: &'a Expr, ty: Option<&TypeAnn>) {
        match &target.kind {
            ExprKind::Var(v) => {
                let loc = self.loc(v);
                match (op, loc, ty) {
                    (None, _, None) => self.expr_into_var(v, value),
                    (Some(op), Loc::Reg(r), None) => self.bin_into(op, r, r, value),
                    _ => {
                        let t = self.tmp();
                        match op {
                            None => self.expr(value, t),
                            Some(op) => {
                                self.load(v, t);
                                self.bin_into(op, t, t, value);
                            }
                        }
                        if let Some(ty) = ty {
                            self.check(t, ty, CheckKind::Assign(v.name.clone()));
                        }
                        self.store(v, t);
                    }
                }
            }
            ExprKind::Index(obj, idx, _) => {
                let o = self.expr_reg(obj);
                let i = self.expr_reg(idx);
                let t = self.tmp();
                match op {
                    None => self.expr(value, t),
                    Some(op) => {
                        self.emit(Op::Index(t, o, i));
                        self.bin_into(op, t, t, value);
                    }
                }
                self.emit(Op::SetIndex(o, i, t));
            }
            ExprKind::Field(obj, name, _) => {
                let o = self.expr_reg(obj);
                let k = self.name(name);
                let t = self.tmp();
                match op {
                    None => self.expr(value, t),
                    Some(op) => {
                        self.emit(Op::Field(t, o, k));
                        self.bin_into(op, t, t, value);
                    }
                }
                self.emit(Op::SetField(o, k, t));
            }
            _ => {}
        }
    }

    fn for_stmt(&mut self, a: &'a Var, b: Option<&'a Var>, iter: &'a Expr, body: &'a [Stmt]) {
        if let (ExprKind::Range(lo, hi, inclusive), None) = (&iter.kind, b) {
            // Numeric loop: counter register + end register.
            let direct = match (self.loc(a), a.slot) {
                (Loc::Reg(r), Slot::Local(slot)) if !assigns_slot(body, slot) => Some(r),
                _ => None,
            };
            let counter = direct.unwrap_or_else(|| self.tmp());
            let end = self.tmp();
            self.expr(lo, counter);
            self.expr(hi, end);
            let prep = self.emit(Op::ForPrep(counter, end, *inclusive, 0));
            let body_start = self.here();
            if direct.is_none() {
                self.store(a, counter);
            }
            self.push_loop();
            self.block(body);
            let cont = self.here();
            self.emit(Op::ForStep(counter, end, body_start as u32));
            let exit = self.here();
            self.patch(prep, exit);
            self.pop_loop(exit, cont);
            return;
        }
        let src = self.expr_reg(iter);
        let it = self.tmp();
        self.emit(Op::IterInit(it, src));
        // One loop variable in a plain register: the iterator writes it directly
        // (assigning to it in the body cannot disturb the iteration, whose
        // position lives in the iterator).
        let direct = match (b, self.loc(a)) {
            (None, Loc::Reg(r)) => Some(r),
            _ => None,
        };
        let x = direct.unwrap_or_else(|| self.tmp());
        if b.is_some() {
            self.tmp();
        }
        let next = self.emit(Op::IterNext(it, x, b.is_some(), 0));
        if direct.is_none() {
            self.store(a, x);
        }
        if let Some(b) = b {
            self.store(b, x + 1);
        }
        self.push_loop();
        self.block(body);
        self.emit(Op::Jump(next as u32));
        let exit = self.here();
        self.patch(next, exit);
        self.pop_loop(exit, next);
    }

    fn try_stmt(&mut self, body: &'a [Stmt], catch: Option<&'a (Option<Var>, Vec<Stmt>)>, finally: Option<&'a [Stmt]>) {
        let fin = finally.map(|_| {
            let e = self.tmp();
            (self.emit(Op::TryBegin(0, e)), e)
        });
        let cat = catch.map(|_| {
            let e = self.tmp();
            (self.emit(Op::TryBegin(0, e)), e)
        });
        let handlers = fin.is_some() as u8 + cat.is_some() as u8;
        self.f().tries.push(TryCtx { handlers, finally });
        self.block(body);
        self.f().tries.pop();
        if let (Some((at, e)), Some((var, cbody))) = (cat, catch) {
            self.emit(Op::TryEnd);
            let j = self.emit(Op::Jump(0));
            let h = self.here();
            self.patch(at, h);
            if fin.is_some() {
                self.f().tries.push(TryCtx { handlers: 1, finally });
            }
            if let Some(v) = var {
                self.store(v, e);
            }
            self.block(cbody);
            if fin.is_some() {
                self.f().tries.pop();
            }
            let h = self.here();
            self.patch(j, h);
        }
        if let (Some((at, e)), Some(fbody)) = (fin, finally) {
            self.emit(Op::TryEnd);
            self.block(fbody);
            let j = self.emit(Op::Jump(0));
            let h = self.here();
            self.patch(at, h);
            self.block(fbody);
            self.emit(Op::Throw(e));
            let h = self.here();
            self.patch(j, h);
        }
    }

    // ---------- conditions ----------

    /// Emits jumps taken when `e` is falsy; returns them for patching.
    fn cond_false(&mut self, e: &'a Expr) -> Vec<usize> {
        let m = self.mark();
        let out = match &e.kind {
            ExprKind::Bool(true) => Vec::new(),
            ExprKind::Binary(op, a, b) if is_compare(*op) => {
                let ra = self.expr_reg(a);
                match b.kind {
                    ExprKind::Int(n) if fits_i32(n).is_some() => vec![self.cmp_jump(*op, ra, CmpRhs::Imm(n as i32))],
                    _ => {
                        let rb = self.expr_reg(b);
                        vec![self.cmp_jump(*op, ra, CmpRhs::Reg(rb))]
                    }
                }
            }
            ExprKind::Unary(UnOp::Not, x) => self.cond_true(x),
            ExprKind::And(a, b) => {
                let mut j = self.cond_false(a);
                j.extend(self.cond_false(b));
                j
            }
            ExprKind::Or(a, b) => {
                let jt = self.cond_true(a);
                let jf = self.cond_false(b);
                let h = self.here();
                self.patch_all(jt, h);
                jf
            }
            _ => {
                let r = self.expr_reg(e);
                vec![self.emit(Op::JumpIfFalse(r, 0))]
            }
        };
        self.reset(m);
        out
    }

    /// Emits jumps taken when `e` is truthy.
    fn cond_true(&mut self, e: &'a Expr) -> Vec<usize> {
        let m = self.mark();
        let out = match &e.kind {
            ExprKind::Unary(UnOp::Not, x) => self.cond_false(x),
            ExprKind::Or(a, b) => {
                let mut j = self.cond_true(a);
                j.extend(self.cond_true(b));
                j
            }
            ExprKind::And(a, b) => {
                let jf = self.cond_false(a);
                let jt = self.cond_true(b);
                let h = self.here();
                self.patch_all(jf, h);
                jt
            }
            _ => {
                let r = self.expr_reg(e);
                vec![self.emit(Op::JumpIfTrue(r, 0))]
            }
        };
        self.reset(m);
        out
    }

    // ---------- expressions ----------

    fn expr(&mut self, e: &'a Expr, dst: u16) {
        match &e.kind {
            ExprKind::Null => {
                self.emit(Op::LoadNull(dst));
            }
            ExprKind::Bool(b) => {
                self.emit(Op::LoadBool(dst, *b));
            }
            ExprKind::Int(n) => match fits_i32(*n) {
                Some(k) => {
                    self.emit(Op::LoadInt(dst, k));
                }
                None => {
                    let k = self.konst(Value::Int(*n));
                    self.emit(Op::LoadConst(dst, k));
                }
            },
            ExprKind::Float(f) => {
                let k = self.konst(Value::Float(*f));
                self.emit(Op::LoadConst(dst, k));
            }
            ExprKind::Str(s) => {
                let k = self.konst(Value::str(s));
                self.emit(Op::LoadConst(dst, k));
            }
            ExprKind::Var(v) => self.load(v, dst),
            ExprKind::Template(parts, html) => {
                let start = self.mark();
                for p in parts {
                    let t = self.tmp();
                    match p {
                        TemplatePart::Lit(s) => {
                            let v = if *html { Value::html(s.to_string()) } else { Value::str(s) };
                            let k = self.konst(v);
                            self.emit(Op::LoadConst(t, k));
                        }
                        TemplatePart::Expr(x) => self.expr(x, t),
                    }
                    self.reset(t + 1);
                }
                self.emit(Op::Template(dst, start, parts.len() as u16, *html));
            }
            ExprKind::Array(items) => {
                if items.iter().all(|i| matches!(i, Item::One(_))) {
                    let start = self.mark();
                    for it in items {
                        let Item::One(x) = it else { unreachable!() };
                        let t = self.tmp();
                        self.expr(x, t);
                        self.reset(t + 1);
                    }
                    self.emit(Op::NewArray(dst, start, items.len() as u16));
                } else {
                    let a = self.tmp();
                    self.emit(Op::NewArray(a, 0, 0));
                    for it in items {
                        let m = self.mark();
                        match it {
                            Item::One(x) => {
                                let r = self.expr_reg(x);
                                self.emit(Op::ArrayPush(a, r));
                            }
                            Item::Spread(x) => {
                                let r = self.expr_reg(x);
                                self.emit(Op::ArrayExtend(a, r));
                            }
                        }
                        self.reset(m);
                    }
                    self.emit(Op::Move(dst, a));
                }
            }
            ExprKind::Comprehension(c) => {
                let a = self.tmp();
                self.emit(Op::NewArray(a, 0, 0));
                let src = self.expr_reg(&c.iter);
                let it = self.tmp();
                self.emit(Op::IterInit(it, src));
                let x = self.tmp();
                if c.second.is_some() {
                    self.tmp();
                }
                let next = self.emit(Op::IterNext(it, x, c.second.is_some(), 0));
                self.store(&c.first, x);
                if let Some(b) = &c.second {
                    self.store(b, x + 1);
                }
                let m = self.mark();
                let skip = match &c.cond {
                    Some(cond) => self.cond_false(cond),
                    None => Vec::new(),
                };
                let v = self.tmp();
                self.expr(&c.expr, v);
                self.emit(Op::ArrayPush(a, v));
                self.reset(m);
                let h = self.here();
                self.patch_all(skip, h);
                self.emit(Op::Jump(next as u32));
                let exit = self.here();
                self.patch(next, exit);
                self.emit(Op::Move(dst, a));
            }
            ExprKind::Map(items) => {
                let mreg = self.tmp();
                self.emit(Op::NewMap(mreg));
                for it in items {
                    let m = self.mark();
                    match it {
                        MapItem::Pair(MapKey::Name(k), v) => {
                            let r = self.expr_reg(v);
                            let k = self.name(k);
                            self.emit(Op::MapSet(mreg, k, r));
                        }
                        MapItem::Pair(MapKey::Computed(k), v) => {
                            let kr = self.expr_reg(k);
                            let vr = self.expr_reg(v);
                            self.emit(Op::MapSetDyn(mreg, kr, vr));
                        }
                        MapItem::Spread(x) => {
                            let r = self.expr_reg(x);
                            self.emit(Op::MapSpread(mreg, r));
                        }
                    }
                    self.reset(m);
                }
                self.emit(Op::Move(dst, mreg));
            }
            ExprKind::Unary(op, x) => {
                let r = self.expr_reg(x);
                match op {
                    UnOp::Not => self.emit(Op::Not(dst, r)),
                    UnOp::Neg => self.emit(Op::Neg(dst, r)),
                };
            }
            ExprKind::Binary(op, a, b) => {
                let ra = self.expr_reg(a);
                self.bin_into(*op, dst, ra, b);
            }
            ExprKind::And(a, b) | ExprKind::Or(a, b) | ExprKind::Coalesce(a, b) => {
                self.expr(a, dst);
                let j = match &e.kind {
                    ExprKind::And(..) => self.emit(Op::JumpIfFalse(dst, 0)),
                    ExprKind::Or(..) => self.emit(Op::JumpIfTrue(dst, 0)),
                    _ => self.emit(Op::JumpIfNotNull(dst, 0)),
                };
                self.expr(b, dst);
                let h = self.here();
                self.patch(j, h);
            }
            ExprKind::Ternary(c, a, b) => {
                let jf = self.cond_false(c);
                self.expr(a, dst);
                let j = self.emit(Op::Jump(0));
                let h = self.here();
                self.patch_all(jf, h);
                self.expr(b, dst);
                let h = self.here();
                self.patch(j, h);
            }
            ExprKind::Range(a, b, inclusive) => {
                let ra = self.expr_reg(a);
                let rb = self.expr_reg(b);
                self.emit(Op::Range(dst, ra, rb, *inclusive));
            }
            ExprKind::Index(o, i, optional) => {
                let ro = self.expr_reg(o);
                let jn = optional.then(|| self.emit(Op::JumpIfNull(ro, 0)));
                let ri = self.expr_reg(i);
                self.emit(Op::Index(dst, ro, ri));
                self.optional_end(jn, dst);
            }
            ExprKind::Field(o, name, optional) => {
                let ro = self.expr_reg(o);
                let jn = optional.then(|| self.emit(Op::JumpIfNull(ro, 0)));
                let k = self.name(name);
                self.emit(Op::Field(dst, ro, k));
                self.optional_end(jn, dst);
            }
            ExprKind::Call(callee, args) => {
                // Calling a module-level function: fuse the load into the call.
                let global = match &callee.kind {
                    ExprKind::Var(v) => match self.loc(v) {
                        Loc::Global(g) if args.iter().all(|a| matches!(a, Arg::Pos(_))) => Some(g),
                        _ => None,
                    },
                    _ => None,
                };
                let at = match global {
                    Some(g) => self.call_args(
                        args,
                        |c, start, n| c.emit(Op::CallGlobal(dst, g, start, n)),
                        |_, _, _| unreachable!(),
                    ),
                    None => {
                        let f = self.expr_reg(callee);
                        let spread = args.iter().any(|a| matches!(a, Arg::Spread(_)));
                        let named = args.iter().any(|a| matches!(a, Arg::Named(..)));
                        if named && !spread {
                            // Named arguments without spreads: positional values, then
                            // named values, in consecutive registers (no argument array).
                            let start = self.mark();
                            let mut npos = 0u16;
                            for a in args {
                                if let Arg::Pos(x) = a {
                                    let t = self.tmp();
                                    self.expr(x, t);
                                    self.reset(t + 1);
                                    npos += 1;
                                }
                            }
                            let mut list = Vec::new();
                            for a in args {
                                if let Arg::Named(n, x) = a {
                                    let t = self.tmp();
                                    self.expr(x, t);
                                    self.reset(t + 1);
                                    list.push(n.clone());
                                }
                            }
                            let names = self.name_list(list);
                            self.emit(Op::CallNamed(dst, f, start, npos, names))
                        } else {
                            self.call_args(
                                args,
                                |c, start, n| c.emit(Op::Call(dst, f, start, n)),
                                |c, arr, names| c.emit(Op::CallArr(dst, f, arr, names)),
                            )
                        }
                    }
                };
                if let ExprKind::Var(v) = &callee.kind {
                    let name = v.name.clone();
                    self.f().callee_names.push((at as u32, name));
                }
            }
            ExprKind::Method(o, name, args, optional) => {
                let ro = self.expr_reg(o);
                let jn = optional.then(|| self.emit(Op::JumpIfNull(ro, 0)));
                let k = self.name(name);
                self.call_args(
                    args,
                    |c, start, n| c.emit(Op::Method(dst, ro, k, start, n)),
                    |c, arr, names| c.emit(Op::MethodArr(dst, ro, k, arr, names)),
                );
                self.optional_end(jn, dst);
            }
            ExprKind::Lambda(decl) => {
                let child = self.function(decl);
                self.emit(Op::Closure(dst, child));
            }
            ExprKind::Match(m) => self.match_expr(m, dst),
        }
    }

    fn optional_end(&mut self, jump_null: Option<usize>, dst: u16) {
        if let Some(jn) = jump_null {
            let j = self.emit(Op::Jump(0));
            let h = self.here();
            self.patch(jn, h);
            self.emit(Op::LoadNull(dst));
            let h = self.here();
            self.patch(j, h);
        }
    }

    /// Lays out call arguments. Plain positional arguments go to consecutive
    /// registers (`simple`); calls with spreads or named arguments build an
    /// argument array followed by the named values (`complex`).
    /// Returns the pc of the call instruction.
    fn call_args(
        &mut self,
        args: &'a [Arg],
        simple: impl FnOnce(&mut Self, u16, u16) -> usize,
        complex: impl FnOnce(&mut Self, u16, u32) -> usize,
    ) -> usize {
        let has_spread = args.iter().any(|a| matches!(a, Arg::Spread(_)));
        let named: Vec<&'a Arg> = args.iter().filter(|a| matches!(a, Arg::Named(..))).collect();
        if !has_spread && named.is_empty() {
            let start = self.mark();
            for a in args {
                let Arg::Pos(x) = a else { unreachable!() };
                let t = self.tmp();
                self.expr(x, t);
                self.reset(t + 1);
            }
            return simple(self, start, args.len() as u16);
        }
        let arr = self.tmp();
        self.emit(Op::NewArray(arr, 0, 0));
        for a in args {
            let m = self.mark();
            match a {
                Arg::Pos(x) => {
                    let r = self.expr_reg(x);
                    self.emit(Op::ArrayPush(arr, r));
                }
                Arg::Spread(x) => {
                    let r = self.expr_reg(x);
                    self.emit(Op::ArrayExtend(arr, r));
                }
                Arg::Named(..) => {}
            }
            self.reset(m);
        }
        let names = if named.is_empty() {
            NO_NAMES
        } else {
            let mut list = Vec::new();
            for a in &named {
                let Arg::Named(n, x) = a else { unreachable!() };
                let t = self.tmp();
                self.expr(x, t);
                self.reset(t + 1);
                list.push(n.clone());
            }
            self.name_list(list)
        };
        complex(self, arr, names)
    }

    fn match_expr(&mut self, m: &'a MatchExpr, dst: u16) {
        let s = self.expr_reg(&m.subject);
        let mut ends = Vec::new();
        for arm in &m.arms {
            let mark = self.mark();
            let mut fails = Vec::new();
            self.pattern(&arm.pattern, s, &mut fails);
            if let Some(g) = &arm.guard {
                fails.extend(self.cond_false(g));
            }
            match arm.body.split_last() {
                Some((last, rest)) => {
                    self.block(rest);
                    if let StmtKind::Expr(e) = &last.kind {
                        self.f().line = last.line;
                        self.expr(e, dst);
                    } else {
                        self.stmt(last);
                        self.emit(Op::LoadNull(dst));
                    }
                }
                None => {
                    self.emit(Op::LoadNull(dst));
                }
            }
            ends.push(self.emit(Op::Jump(0)));
            let h = self.here();
            self.patch_all(fails, h);
            self.reset(mark);
        }
        self.emit(Op::MatchFail(s));
        let h = self.here();
        self.patch_all(ends, h);
    }

    fn pattern(&mut self, p: &'a Pattern, s: u16, fails: &mut Vec<usize>) {
        match p {
            Pattern::Wildcard => {}
            Pattern::Lit(e) => match e.kind {
                ExprKind::Int(n) if fits_i32(n).is_some() => {
                    fails.push(self.cmp_jump(BinOp::Eq, s, CmpRhs::Imm(n as i32)))
                }
                _ => {
                    let t = self.expr_reg(e);
                    fails.push(self.cmp_jump(BinOp::Eq, s, CmpRhs::Reg(t)));
                }
            },
            Pattern::Range(lo, hi, inclusive) => {
                let l = self.expr_reg(lo);
                let h = self.expr_reg(hi);
                fails.push(self.emit(Op::RangeTest(s, l, h, *inclusive, 0)));
            }
            Pattern::Bind(v) => self.store(v, s),
            Pattern::Or(ps) => {
                let mut oks = Vec::new();
                for (i, p) in ps.iter().enumerate() {
                    let mut f = Vec::new();
                    self.pattern(p, s, &mut f);
                    if i + 1 < ps.len() {
                        oks.push(self.emit(Op::Jump(0)));
                        let h = self.here();
                        self.patch_all(f, h);
                    } else {
                        fails.extend(f);
                    }
                }
                let h = self.here();
                self.patch_all(oks, h);
            }
            Pattern::Array(ps, rest) => {
                fails.push(self.emit(Op::ArrayPat(s, ps.len() as u16, rest.is_some(), 0)));
                for (i, p) in ps.iter().enumerate() {
                    let t = self.tmp();
                    self.emit(Op::IndexConst(t, s, i as u16));
                    self.pattern(p, t, fails);
                }
                if let Some(Some(v)) = rest {
                    let t = self.tmp();
                    self.emit(Op::SliceFrom(t, s, ps.len() as u16));
                    self.store(v, t);
                }
            }
            Pattern::Variant(enum_name, variant, args) => {
                let k = self.name(&Rc::from(format!("{enum_name}.{variant}").as_str()));
                fails.push(self.emit(Op::VariantPat(s, k, 0)));
                for (i, p) in args.iter().flatten().enumerate() {
                    let t = self.tmp();
                    self.emit(Op::FieldAt(t, s, i as u16));
                    self.pattern(p, t, fails);
                }
            }
        }
    }

    // ---------- functions ----------

    fn function(&mut self, d: &'a Rc<FnDecl>) -> u32 {
        let captured = scan_captures(&d.body, &d.params);
        let mut st = FnState::new(d.name.clone(), d.num_slots, captured, d.line);
        st.params =
            d.params.iter().map(|p| ParamInfo { name: p.var.name.clone(), has_default: p.default.is_some() }).collect();
        st.has_rest = d.params.last().is_some_and(|p| p.rest);
        self.fns.push(st);
        let saved_ret = std::mem::replace(&mut self.current_ret_type, d.ret.clone());
        // prologue: defaults, parameter types, shared cells
        for (i, p) in d.params.iter().enumerate() {
            let r = i as u16;
            if let Some(def) = &p.default {
                let j = self.emit(Op::IfGiven(r, 0));
                self.expr(def, r);
                let h = self.here();
                self.patch(j, h);
            }
            if let Some(ty) = &p.ty {
                self.check(r, ty, CheckKind::Param(p.var.name.clone()));
            }
        }
        let mut boxed: Vec<u32> = self.f().captured.iter().copied().collect();
        boxed.sort();
        for slot in boxed {
            if (slot as usize) < d.params.len() {
                self.emit(Op::BoxWrap(slot as u16));
            } else {
                self.emit(Op::BoxNew(slot as u16));
            }
        }
        self.body(&d.body, true);
        // implicit `return null`
        if !matches!(d.body.last().map(|s| &s.kind), Some(StmtKind::Return(_))) || self.f().code.is_empty() {
            match &self.current_ret_type {
                Some(ty) => {
                    let ty = ty.clone();
                    let t = self.tmp();
                    self.emit(Op::LoadNull(t));
                    self.check(t, &ty, CheckKind::Return);
                    self.emit(Op::Return(t));
                }
                None => {
                    self.emit(Op::ReturnNull);
                }
            }
        }
        self.current_ret_type = saved_ret;
        let st = self.fns.pop().unwrap();
        let proto = self.finish(st);
        self.add_child(proto)
    }

    /// A struct field default, compiled as a zero-argument closure that sees
    /// the variables of the scope declaring the struct.
    fn thunk(&mut self, e: &'a Expr, struct_name: &str, field: &str) -> u32 {
        let mut st = FnState::new(
            Rc::from(format!("{}.{} default", struct_name, field).as_str()),
            0,
            HashSet::new(),
            self.f().line,
        );
        st.transparent = true;
        self.fns.push(st);
        let saved_ret = self.current_ret_type.take();
        let t = self.tmp();
        self.expr(e, t);
        self.emit(Op::Return(t));
        self.current_ret_type = saved_ret;
        let st = self.fns.pop().unwrap();
        let proto = self.finish(st);
        self.add_child(proto)
    }
}

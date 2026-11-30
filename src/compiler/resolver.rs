//! Static name resolution.
//!
//! Runs after parsing and before execution. It:
//! * maps every variable to a numbered slot (no hash lookups at runtime),
//! * reports undefined variables *before* the program runs (with "did you mean"),
//! * forbids re-assigning `const` values and redeclaring names in one scope,
//! * checks `break`/`continue`/`return` are used in valid places,
//! * hoists `fn` and `struct` declarations so they can be used before
//!   the line where they are written.

use std::collections::HashMap;
use std::rc::Rc;

use crate::error::{CResult, KorrError, suggest};
use crate::syntax::ast::*;

#[derive(Clone)]
struct Binding {
    slot: u32,
    is_const: bool,
    ty: Option<TypeAnn>,
}

struct FnScope {
    blocks: Vec<HashMap<Rc<str>, Binding>>,
    next: u32,
    loop_depth: u32,
    in_fn: bool,
}

impl FnScope {
    fn new(in_fn: bool) -> Self {
        FnScope { blocks: vec![HashMap::new()], next: 0, loop_depth: 0, in_fn }
    }
}

pub struct Resolver {
    fns: Vec<FnScope>,
    builtins: Rc<HashMap<String, u32>>,
    /// REPL mode allows redeclaring top-level names.
    pub repl: bool,
    /// Absolute directory and path of the file being compiled (`__dir__`, `__file__`).
    pub dir: Rc<str>,
    pub file: Rc<str>,
    /// Enums declared in this module: variant names with their field counts,
    /// and the functions added with `impl` (for compile-time checks).
    enums: HashMap<String, Vec<(Rc<str>, usize)>>,
    enum_fns: HashMap<String, Vec<Rc<str>>>,
}

pub struct ProgramInfo {
    pub num_slots: u32,
    pub exports: Vec<(Rc<str>, u32)>,
}

fn name_err(msg: impl Into<String>, line: u32) -> KorrError {
    KorrError::new("NameError", msg, line)
}

impl Resolver {
    pub fn new(builtins: Rc<HashMap<String, u32>>) -> Self {
        Resolver {
            fns: vec![FnScope::new(false)],
            builtins,
            repl: false,
            dir: Rc::from("."),
            file: Rc::from("<input>"),
            enums: HashMap::new(),
            enum_fns: HashMap::new(),
        }
    }

    /// Restores a clean top-level state after a failed REPL line.
    pub fn recover(&mut self) {
        self.fns.truncate(1);
        let top = &mut self.fns[0];
        top.blocks.truncate(1);
        top.loop_depth = 0;
    }

    pub fn resolve_program(&mut self, stmts: &mut [Stmt]) -> CResult<ProgramInfo> {
        self.hoist(stmts)?;
        for s in stmts.iter_mut() {
            self.stmt(s)?;
        }
        let top = &self.fns[0];
        let mut exports: Vec<(Rc<str>, u32)> =
            top.blocks[0].iter().filter(|(k, _)| !k.starts_with('_')).map(|(k, b)| (k.clone(), b.slot)).collect();
        exports.sort_by_key(|(_, s)| *s);
        Ok(ProgramInfo { num_slots: top.next, exports })
    }

    fn declare(&mut self, var: &mut Var, is_const: bool, ty: Option<TypeAnn>, line: u32) -> CResult<()> {
        let repl_top = self.repl && self.fns.len() == 1 && self.fns[0].blocks.len() == 1;
        let f = self.fns.last_mut().unwrap();
        let block = f.blocks.last_mut().unwrap();
        if let Some(b) = block.get_mut(&var.name) {
            if repl_top {
                b.is_const = is_const;
                b.ty = ty;
                var.slot = Slot::Local(b.slot);
                return Ok(());
            }
            return Err(name_err(format!("'{}' is already declared in this scope", var.name), line).hint(format!(
                "to change its value write `{} = ...` without 'let', or choose another name",
                var.name
            )));
        }
        let slot = f.next;
        f.next += 1;
        block.insert(var.name.clone(), Binding { slot, is_const, ty });
        var.slot = Slot::Local(slot);
        Ok(())
    }

    fn lookup(&self, name: &str) -> Option<(u32, Binding)> {
        for (depth, f) in self.fns.iter().rev().enumerate() {
            for b in f.blocks.iter().rev() {
                if let Some(x) = b.get(name) {
                    return Some((depth as u32, x.clone()));
                }
            }
        }
        None
    }

    fn resolve_var(&self, var: &mut Var, line: u32) -> CResult<Option<Binding>> {
        if let Some((depth, b)) = self.lookup(&var.name) {
            var.slot = if depth == 0 { Slot::Local(b.slot) } else { Slot::Up(depth, b.slot) };
            return Ok(Some(b));
        }
        if let Some(&i) = self.builtins.get(&*var.name) {
            var.slot = Slot::Builtin(i);
            return Ok(None);
        }
        let visible: Vec<String> = self
            .fns
            .iter()
            .flat_map(|f| f.blocks.iter().flat_map(|b| b.keys().map(|k| k.to_string())))
            .chain(self.builtins.keys().cloned())
            .collect();
        let mut err = name_err(format!("Undefined variable '{}'", var.name), line);
        err = match suggest(&var.name, visible.iter().map(|s| s.as_str())) {
            Some(s) => err.hint(format!("did you mean '{}'?", s)),
            None => err.hint(format!("declare it first: let {} = ...", var.name)),
        };
        Err(err)
    }

    fn hoist(&mut self, stmts: &mut [Stmt]) -> CResult<()> {
        for s in stmts.iter_mut() {
            let line = s.line;
            match &mut s.kind {
                StmtKind::Fn(var, _) | StmtKind::Struct(var, _) => self.declare(var, true, None, line)?,
                StmtKind::Enum(var, decl) => {
                    self.declare(var, true, None, line)?;
                    self.enums.insert(
                        decl.name.to_string(),
                        decl.variants.iter().map(|v| (v.name.clone(), v.fields.len())).collect(),
                    );
                }
                _ => {}
            }
        }
        for s in stmts.iter() {
            if let StmtKind::Impl(var, methods) = &s.kind {
                if self.enums.contains_key(&*var.name) {
                    let list = self.enum_fns.entry(var.name.to_string()).or_default();
                    list.extend(methods.iter().map(|m| m.name.clone()));
                }
            }
        }
        Ok(())
    }

    /// `Enum.name` where Enum is an enum of this module: name must be a variant
    /// or a function from `impl Enum`.
    fn check_enum_member(&self, object: &Expr, name: &str, line: u32) -> CResult<()> {
        let ExprKind::Var(v) = &object.kind else { return Ok(()) };
        let Some(variants) = self.enums.get(&*v.name) else { return Ok(()) };
        let fns = self.enum_fns.get(&*v.name);
        if variants.iter().any(|(n, _)| &**n == name) || fns.is_some_and(|f| f.iter().any(|n| &**n == name)) {
            return Ok(());
        }
        let candidates: Vec<&str> =
            variants.iter().map(|(n, _)| &**n).chain(fns.into_iter().flatten().map(|n| &**n)).collect();
        let mut e = name_err(format!("Enum {} has no variant '{}'", v.name, name), line);
        e = match suggest(name, candidates.iter().copied()) {
            Some(s) => e.hint(format!("did you mean '{}'?", s)),
            None => e.hint(format!("the variants are: {}", candidates.join(", "))),
        };
        Err(e)
    }

    fn block(&mut self, stmts: &mut [Stmt]) -> CResult<()> {
        self.fns.last_mut().unwrap().blocks.push(HashMap::new());
        for s in stmts.iter_mut() {
            self.stmt(s)?;
        }
        self.fns.last_mut().unwrap().blocks.pop();
        Ok(())
    }

    fn loop_body(&mut self, stmts: &mut [Stmt]) -> CResult<()> {
        self.fns.last_mut().unwrap().loop_depth += 1;
        self.block(stmts)?;
        self.fns.last_mut().unwrap().loop_depth -= 1;
        Ok(())
    }

    fn stmt(&mut self, s: &mut Stmt) -> CResult<()> {
        let line = s.line;
        match &mut s.kind {
            StmtKind::Let(target, ty, value, is_const) => {
                self.expr(value)?;
                match target {
                    LetTarget::Name(v) => self.declare(v, *is_const, ty.clone(), line)?,
                    LetTarget::Array(vars, rest) => {
                        for v in vars.iter_mut() {
                            self.declare(v, false, None, line)?;
                        }
                        if let Some(r) = rest {
                            self.declare(r, false, None, line)?;
                        }
                    }
                    LetTarget::Map(pairs) => {
                        for (_, v) in pairs.iter_mut() {
                            self.declare(v, false, None, line)?;
                        }
                    }
                }
            }
            StmtKind::Assign(target, _, value, check) => {
                self.expr(value)?;
                if let ExprKind::Var(v) = &mut target.kind {
                    match self.resolve_var(v, line)? {
                        Some(b) if b.is_const => {
                            return Err(name_err(format!("Cannot reassign constant '{}'", v.name), line)
                                .hint("declare it with 'let' instead of 'const' if it needs to change"));
                        }
                        Some(b) => *check = b.ty,
                        None => {
                            return Err(name_err(format!("Cannot assign to built-in '{}'", v.name), line)
                                .hint(format!("declare your own variable: let {} = ...", v.name)));
                        }
                    }
                } else {
                    self.expr(target)?;
                }
            }
            StmtKind::Expr(e) => self.expr(e)?,
            StmtKind::If(cond, then, els) => {
                self.expr(cond)?;
                self.block(then)?;
                if let Some(e) = els {
                    self.block(e)?;
                }
            }
            StmtKind::While(cond, body) => {
                self.expr(cond)?;
                self.loop_body(body)?;
            }
            StmtKind::For(a, b, iter, body) => {
                self.expr(iter)?;
                self.fns.last_mut().unwrap().blocks.push(HashMap::new());
                self.declare(a, false, None, line)?;
                if let Some(b) = b {
                    self.declare(b, false, None, line)?;
                }
                self.loop_body(body)?;
                self.fns.last_mut().unwrap().blocks.pop();
            }
            StmtKind::Break | StmtKind::Continue => {
                if self.fns.last().unwrap().loop_depth == 0 {
                    let kw = if matches!(s.kind, StmtKind::Break) { "break" } else { "continue" };
                    return Err(KorrError::new("SyntaxError", format!("'{}' used outside of a loop", kw), line));
                }
            }
            StmtKind::Return(value) => {
                if !self.fns.last().unwrap().in_fn {
                    return Err(KorrError::new("SyntaxError", "'return' used outside of a function", line)
                        .hint("use os.exit(code) to stop a script early"));
                }
                if let Some(v) = value {
                    self.expr(v)?;
                }
            }
            StmtKind::Fn(var, decl) => {
                if var.slot == Slot::Unresolved {
                    self.declare(var, true, None, line)?;
                }
                self.function(decl)?;
            }
            StmtKind::Struct(var, decl) => {
                if var.slot == Slot::Unresolved {
                    self.declare(var, true, None, line)?;
                }
                let d = Rc::get_mut(decl).expect("struct declaration is uniquely owned during resolution");
                let mut seen = std::collections::HashSet::new();
                for f in d.fields.iter_mut() {
                    if !seen.insert(f.name.clone()) {
                        return Err(name_err(
                            format!("Field '{}' is declared twice in struct {}", f.name, d.name),
                            line,
                        ));
                    }
                    if let Some(def) = &mut f.default {
                        self.expr(def)?;
                    }
                }
            }
            StmtKind::Enum(var, _) => {
                if var.slot == Slot::Unresolved {
                    self.declare(var, true, None, line)?;
                }
            }
            StmtKind::Impl(var, methods) => {
                self.resolve_var(var, line)?;
                for m in methods.iter_mut() {
                    self.function(m)?;
                }
            }
            StmtKind::Try(body, catch, finally) => {
                self.block(body)?;
                if let Some((var, cbody)) = catch {
                    self.fns.last_mut().unwrap().blocks.push(HashMap::new());
                    if let Some(v) = var {
                        self.declare(v, false, None, line)?;
                    }
                    for s in cbody.iter_mut() {
                        self.stmt(s)?;
                    }
                    self.fns.last_mut().unwrap().blocks.pop();
                }
                if let Some(f) = finally {
                    self.block(f)?;
                }
            }
            StmtKind::Throw(e) => self.expr(e)?,
            StmtKind::Import(_, var) => self.declare(var, true, None, line)?,
        }
        Ok(())
    }

    fn function(&mut self, decl: &mut Rc<FnDecl>) -> CResult<()> {
        let d = Rc::get_mut(decl).expect("function declaration is uniquely owned during resolution");
        self.fns.push(FnScope::new(true));
        let line = d.line;
        for p in d.params.iter_mut() {
            self.declare(&mut p.var, false, p.ty.clone(), line)?;
        }
        for p in d.params.iter_mut() {
            if let Some(def) = &mut p.default {
                self.expr(def)?;
            }
        }
        self.hoist(&mut d.body)?;
        for s in d.body.iter_mut() {
            self.stmt(s)?;
        }
        d.num_slots = self.fns.last().unwrap().next;
        self.fns.pop();
        Ok(())
    }

    fn args(&mut self, args: &mut [Arg]) -> CResult<()> {
        for a in args.iter_mut() {
            match a {
                Arg::Pos(e) | Arg::Named(_, e) | Arg::Spread(e) => self.expr(e)?,
            }
        }
        Ok(())
    }

    fn expr(&mut self, e: &mut Expr) -> CResult<()> {
        let line = e.line;
        match &mut e.kind {
            ExprKind::Null | ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) => {}
            ExprKind::Template(parts, _) => {
                for p in parts.iter_mut() {
                    if let TemplatePart::Expr(x) = p {
                        self.expr(x)?;
                    }
                }
            }
            ExprKind::Var(v) if (&*v.name == "__dir__" || &*v.name == "__file__") && self.lookup(&v.name).is_none() => {
                let value = if &*v.name == "__dir__" { self.dir.clone() } else { self.file.clone() };
                e.kind = ExprKind::Str(value);
            }
            ExprKind::Var(v) => {
                self.resolve_var(v, line)?;
            }
            ExprKind::Array(items) => {
                for it in items.iter_mut() {
                    match it {
                        Item::One(x) | Item::Spread(x) => self.expr(x)?,
                    }
                }
            }
            ExprKind::Comprehension(c) => {
                self.expr(&mut c.iter)?;
                self.fns.last_mut().unwrap().blocks.push(HashMap::new());
                self.declare(&mut c.first, false, None, line)?;
                if let Some(b) = &mut c.second {
                    self.declare(b, false, None, line)?;
                }
                if let Some(cond) = &mut c.cond {
                    self.expr(cond)?;
                }
                self.expr(&mut c.expr)?;
                self.fns.last_mut().unwrap().blocks.pop();
            }
            ExprKind::Map(items) => {
                for it in items.iter_mut() {
                    match it {
                        MapItem::Pair(k, v) => {
                            if let MapKey::Computed(k) = k {
                                self.expr(k)?;
                            }
                            self.expr(v)?;
                        }
                        MapItem::Spread(x) => self.expr(x)?,
                    }
                }
            }
            ExprKind::Unary(_, x) => self.expr(x)?,
            ExprKind::Binary(_, a, b)
            | ExprKind::And(a, b)
            | ExprKind::Or(a, b)
            | ExprKind::Coalesce(a, b)
            | ExprKind::Range(a, b, _)
            | ExprKind::Index(a, b, _) => {
                self.expr(a)?;
                self.expr(b)?;
            }
            ExprKind::Ternary(a, b, c) => {
                self.expr(a)?;
                self.expr(b)?;
                self.expr(c)?;
            }
            ExprKind::Field(o, name, _) => {
                self.check_enum_member(o, name, line)?;
                self.expr(o)?
            }
            ExprKind::Call(f, args) => {
                self.expr(f)?;
                self.args(args)?;
            }
            ExprKind::Method(o, name, args, _) => {
                self.check_enum_member(o, name, line)?;
                self.expr(o)?;
                self.args(args)?;
            }
            ExprKind::Lambda(decl) => self.function(decl)?,
            ExprKind::Match(m) => {
                self.expr(&mut m.subject)?;
                for arm in m.arms.iter_mut() {
                    self.fns.last_mut().unwrap().blocks.push(HashMap::new());
                    self.pattern(&mut arm.pattern, line, false)?;
                    if let Some(g) = &mut arm.guard {
                        self.expr(g)?;
                    }
                    for s in arm.body.iter_mut() {
                        self.stmt(s)?;
                    }
                    self.fns.last_mut().unwrap().blocks.pop();
                }
                self.check_exhaustive(m, line)?;
            }
        }
        Ok(())
    }

    /// A `match` whose arms are all variants of one enum of this module, with
    /// no catch-all arm, must handle every variant.
    fn check_exhaustive(&self, m: &MatchExpr, line: u32) -> CResult<()> {
        fn irrefutable(p: &Pattern) -> bool {
            matches!(p, Pattern::Wildcard | Pattern::Bind(_))
        }
        let mut enum_name: Option<Rc<str>> = None;
        let mut covered: Vec<Rc<str>> = Vec::new();
        for arm in &m.arms {
            let alts: Vec<&Pattern> = match &arm.pattern {
                Pattern::Or(ps) => ps.iter().collect(),
                p => vec![p],
            };
            for p in alts {
                match p {
                    Pattern::Variant(e, v, args) => {
                        if enum_name.as_ref().is_some_and(|n| n != e) {
                            return Ok(()); // several enums: no check
                        }
                        enum_name = Some(e.clone());
                        if arm.guard.is_none() && args.iter().flatten().all(irrefutable) {
                            covered.push(v.clone());
                        }
                    }
                    p if irrefutable(p) && arm.guard.is_none() => return Ok(()),
                    _ => return Ok(()),
                }
            }
        }
        let Some(e) = enum_name else { return Ok(()) };
        let Some(variants) = self.enums.get(&*e) else { return Ok(()) };
        let missing: Vec<String> =
            variants.iter().filter(|(v, _)| !covered.contains(v)).map(|(v, _)| format!("{}.{}", e, v)).collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(KorrError::new("MatchError", format!("This match does not handle {}", missing.join(", ")), line).hint(
            format!("add an arm for {}, or a catch-all arm: _ => ...", if missing.len() == 1 { "it" } else { "each" }),
        ))
    }

    fn pattern(&mut self, p: &mut Pattern, line: u32, in_or: bool) -> CResult<()> {
        match p {
            Pattern::Variant(e, v, args) => {
                if let Some(variants) = self.enums.get(&**e) {
                    match variants.iter().find(|(n, _)| n == v) {
                        None => {
                            let mut err = name_err(format!("Enum {} has no variant '{}'", e, v), line);
                            if let Some(s) = suggest(v, variants.iter().map(|(n, _)| &**n)) {
                                err = err.hint(format!("did you mean '{}'?", s));
                            }
                            return Err(err);
                        }
                        Some((_, count)) => {
                            if let Some(a) = args {
                                if a.len() != *count {
                                    return Err(KorrError::new(
                                        "SyntaxError",
                                        format!("{}.{} has {} field(s), but the pattern has {}", e, v, count, a.len()),
                                        line,
                                    )
                                    .hint(format!("write {}.{} without parentheses to match any value of it", e, v)));
                                }
                            }
                        }
                    }
                }
                if let Some(a) = args {
                    for p in a.iter_mut() {
                        self.pattern(p, line, in_or)?;
                    }
                }
            }
            Pattern::Wildcard => {}
            Pattern::Lit(e) => self.expr(e)?,
            Pattern::Range(a, b, _) => {
                self.expr(a)?;
                self.expr(b)?;
            }
            Pattern::Bind(v) => {
                if in_or {
                    return Err(KorrError::new(
                        "SyntaxError",
                        format!("Cannot bind the name '{}' inside a '|' pattern", v.name),
                        line,
                    ));
                }
                self.declare(v, false, None, line)?;
            }
            Pattern::Or(ps) => {
                for p in ps.iter_mut() {
                    self.pattern(p, line, true)?;
                }
            }
            Pattern::Array(ps, rest) => {
                for p in ps.iter_mut() {
                    self.pattern(p, line, in_or)?;
                }
                if let Some(Some(v)) = rest {
                    self.declare(v, false, None, line)?;
                }
            }
        }
        Ok(())
    }
}

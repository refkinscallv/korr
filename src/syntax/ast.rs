//! Abstract syntax tree. Variables carry a `Slot` that the resolver fills in
//! before execution, so the interpreter never looks names up in hash maps.

use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Slot {
    Unresolved,
    /// Slot in the current function frame.
    Local(u32),
    /// Slot in an enclosing function frame, `depth` levels up.
    Up(u32, u32),
    /// Built-in global (print, math, http, ...).
    Builtin(u32),
}

#[derive(Debug, Clone)]
pub struct Var {
    pub name: Rc<str>,
    pub slot: Slot,
}

impl Var {
    pub fn new(name: &str) -> Self {
        Var { name: Rc::from(name), slot: Slot::Unresolved }
    }
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    NotIn,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "%",
            BinOp::Pow => "**",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::In => "in",
            BinOp::NotIn => "not in",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Rc<str>),
    Template(Vec<TemplatePart>, bool),
    Var(Var),
    Array(Vec<Item>),
    Comprehension(Box<Comprehension>),
    Map(Vec<MapItem>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Coalesce(Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Range(Box<Expr>, Box<Expr>, bool),
    Index(Box<Expr>, Box<Expr>, bool),
    Field(Box<Expr>, Rc<str>, bool),
    Call(Box<Expr>, Vec<Arg>),
    Method(Box<Expr>, Rc<str>, Vec<Arg>, bool),
    Lambda(Rc<FnDecl>),
    Match(Box<MatchExpr>),
}

#[derive(Debug, Clone)]
pub enum TemplatePart {
    Lit(Rc<str>),
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub enum Item {
    One(Expr),
    Spread(Expr),
}

#[derive(Debug, Clone)]
pub enum MapKey {
    Name(Rc<str>),
    Computed(Expr),
}

#[derive(Debug, Clone)]
pub enum MapItem {
    Pair(MapKey, Expr),
    Spread(Expr),
}

#[derive(Debug, Clone)]
pub enum Arg {
    Pos(Expr),
    Named(Rc<str>, Expr),
    Spread(Expr),
}

#[derive(Debug, Clone)]
pub struct Comprehension {
    pub expr: Expr,
    pub first: Var,
    pub second: Option<Var>,
    pub iter: Expr,
    pub cond: Option<Expr>,
}

#[derive(Debug, Clone)]
pub struct MatchExpr {
    pub subject: Expr,
    pub arms: Vec<Arm>,
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Wildcard,
    Lit(Expr),
    Range(Expr, Expr, bool),
    Bind(Var),
    Or(Vec<Pattern>),
    /// `[a, b, ...rest]`
    Array(Vec<Pattern>, Option<Option<Var>>),
    /// `Shape.Circle(r)` or `Shape.Empty`: enum name, variant name, field patterns
    Variant(Rc<str>, Rc<str>, Option<Vec<Pattern>>),
}

#[derive(Debug, Clone)]
pub enum TypeAnn {
    Any,
    Int,
    Float,
    Num,
    Str,
    Bool,
    Array,
    Map,
    Fn,
    Null,
    Named(Rc<str>),
    Nullable(Box<TypeAnn>),
}

impl TypeAnn {
    pub fn name(&self) -> String {
        match self {
            TypeAnn::Any => "any".into(),
            TypeAnn::Int => "int".into(),
            TypeAnn::Float => "float".into(),
            TypeAnn::Num => "num".into(),
            TypeAnn::Str => "str".into(),
            TypeAnn::Bool => "bool".into(),
            TypeAnn::Array => "array".into(),
            TypeAnn::Map => "map".into(),
            TypeAnn::Fn => "fn".into(),
            TypeAnn::Null => "null".into(),
            TypeAnn::Named(n) => n.to_string(),
            TypeAnn::Nullable(t) => format!("?{}", t.name()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub enum LetTarget {
    Name(Var),
    Array(Vec<Var>, Option<Var>),
    Map(Vec<(Rc<str>, Var)>),
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    /// target, declared type, value, is_const
    Let(LetTarget, Option<TypeAnn>, Expr, bool),
    /// target, compound operator, value, declared type of the target variable
    Assign(Expr, Option<BinOp>, Expr, Option<TypeAnn>),
    Expr(Expr),
    If(Expr, Vec<Stmt>, Option<Vec<Stmt>>),
    While(Expr, Vec<Stmt>),
    For(Var, Option<Var>, Expr, Vec<Stmt>),
    Break,
    Continue,
    Return(Option<Expr>),
    Fn(Var, Rc<FnDecl>),
    Struct(Var, Rc<StructDecl>),
    Enum(Var, Rc<EnumDecl>),
    Impl(Var, Vec<Rc<FnDecl>>),
    Try(Vec<Stmt>, Option<(Option<Var>, Vec<Stmt>)>, Option<Vec<Stmt>>),
    Throw(Expr),
    Import(Rc<str>, Var),
}

#[derive(Debug, Clone)]
pub struct Param {
    pub var: Var,
    pub ty: Option<TypeAnn>,
    pub default: Option<Expr>,
    pub rest: bool,
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    pub name: Rc<str>,
    pub params: Vec<Param>,
    pub ret: Option<TypeAnn>,
    pub body: Vec<Stmt>,
    pub num_slots: u32,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub struct FieldDecl {
    pub name: Rc<str>,
    pub ty: Option<TypeAnn>,
    pub default: Option<Expr>,
}

#[derive(Debug, Clone)]
pub struct StructDecl {
    pub name: Rc<str>,
    pub fields: Vec<FieldDecl>,
    /// For a variant of an enum: the enum's name (`Shape` for `Shape.Circle`).
    pub variant_of: Option<Rc<str>>,
}

/// `enum Shape` with its variants; each variant is a struct-like declaration.
#[derive(Debug, Clone)]
pub struct EnumDecl {
    pub name: Rc<str>,
    pub variants: Vec<Rc<StructDecl>>,
}

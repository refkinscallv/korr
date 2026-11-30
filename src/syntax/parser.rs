//! Recursive-descent parser producing the AST in `ast.rs`.

use std::rc::Rc;

use crate::error::{CResult, KorrError};
use crate::syntax::ast::*;
use crate::syntax::lexer::{TPart, Tok, Token, tokenize_expr};

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
}

pub fn parse(tokens: Vec<Token>) -> CResult<Vec<Stmt>> {
    Parser { toks: tokens, pos: 0 }.program()
}

/// Names that may appear after `.` or as map keys even though they are keywords.
fn name_like(t: &Tok) -> Option<String> {
    match t {
        Tok::Ident(s) => Some(s.clone()),
        Tok::Str(_) | Tok::Template(..) | Tok::Int(_) | Tok::Float(_) => None,
        Tok::Let
        | Tok::Const
        | Tok::Fn
        | Tok::Return
        | Tok::If
        | Tok::Else
        | Tok::While
        | Tok::For
        | Tok::In
        | Tok::Break
        | Tok::Continue
        | Tok::Match
        | Tok::Struct
        | Tok::Impl
        | Tok::Enum
        | Tok::Try
        | Tok::Catch
        | Tok::Finally
        | Tok::Throw
        | Tok::Import
        | Tok::As
        | Tok::True
        | Tok::False
        | Tok::Null
        | Tok::And
        | Tok::Or
        | Tok::Not => Some(t.symbol().to_string()),
        _ => None,
    }
}

impl Parser {
    // ---------- token helpers ----------
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }
    fn peek_n(&self, n: usize) -> &Tok {
        let i = (self.pos + n).min(self.toks.len() - 1);
        &self.toks[i].tok
    }
    fn line(&self) -> u32 {
        self.toks[self.pos].line
    }
    fn advance(&mut self) -> Tok {
        let t = self.toks[self.pos].tok.clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn check(&self, t: &Tok) -> bool {
        self.peek() == t
    }
    fn eat(&mut self, t: &Tok) -> bool {
        if self.check(t) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn err(&self, msg: impl Into<String>) -> KorrError {
        KorrError::new("SyntaxError", msg, self.line())
    }
    fn expect(&mut self, t: Tok, ctx: &str) -> CResult<()> {
        if self.eat(&t) {
            Ok(())
        } else {
            Err(self.err(format!("Expected '{}' {}, found {}", t.symbol(), ctx, self.peek().describe())))
        }
    }
    fn ident(&mut self, what: &str) -> CResult<String> {
        match self.peek().clone() {
            Tok::Ident(s) => {
                self.advance();
                Ok(s)
            }
            t => Err(self.err(format!("Expected {}, found {}", what, t.describe()))),
        }
    }
    fn skip_newlines(&mut self) {
        while self.check(&Tok::Newline) {
            self.advance();
        }
    }
    fn end_stmt(&mut self) -> CResult<()> {
        match self.peek() {
            Tok::Newline => {
                self.advance();
                Ok(())
            }
            Tok::Dedent | Tok::Eof => Ok(()),
            _ if self.pos > 0 && self.toks[self.pos - 1].tok == Tok::Dedent => Ok(()),
            t => Err(self
                .err(format!("Expected end of line, found {}", t.describe()))
                .hint("put each statement on its own line")),
        }
    }
    fn mk(&self, kind: ExprKind, line: u32) -> Expr {
        Expr { kind, line }
    }

    // ---------- statements ----------
    fn program(&mut self) -> CResult<Vec<Stmt>> {
        let mut out = Vec::new();
        self.skip_newlines();
        while !self.check(&Tok::Eof) {
            if self.check(&Tok::Indent) {
                return Err(self.err("Unexpected indentation").hint("top-level code must start at column 0"));
            }
            out.push(self.stmt()?);
            self.skip_newlines();
        }
        Ok(out)
    }

    fn block(&mut self, ctx: &str) -> CResult<Vec<Stmt>> {
        if !self.eat(&Tok::Newline) {
            let hint = if self.check(&Tok::Assign) {
                "use '==' to compare values ('=' assigns)"
            } else {
                "the body of a block goes on the next lines, indented by 4 spaces"
            };
            return Err(self
                .err(format!("Expected a new line after {}, found {}", ctx, self.peek().describe()))
                .hint(hint));
        }
        if !self.eat(&Tok::Indent) {
            return Err(self
                .err(format!("Expected an indented block after {}", ctx))
                .hint("indent the body of the block by 4 spaces"));
        }
        let mut body = Vec::new();
        self.skip_newlines();
        while !matches!(self.peek(), Tok::Dedent | Tok::Eof) {
            body.push(self.stmt()?);
            self.skip_newlines();
        }
        self.eat(&Tok::Dedent);
        Ok(body)
    }

    fn stmt(&mut self) -> CResult<Stmt> {
        let line = self.line();
        let kind = match self.peek().clone() {
            Tok::Let | Tok::Const => self.let_stmt()?,
            Tok::Fn if matches!(self.peek_n(1), Tok::Ident(_)) => {
                self.advance();
                let name = self.ident("function name")?;
                let (decl, arrow) = self.fn_rest(&name, line)?;
                if arrow {
                    self.end_stmt()?;
                }
                StmtKind::Fn(Var::new(&name), Rc::new(decl))
            }
            Tok::Return => {
                self.advance();
                let value = if matches!(self.peek(), Tok::Newline | Tok::Dedent | Tok::Eof) {
                    None
                } else {
                    Some(self.expr()?)
                };
                self.end_stmt()?;
                StmtKind::Return(value)
            }
            Tok::If => self.if_stmt()?,
            Tok::While => {
                self.advance();
                let cond = self.expr()?;
                let body = self.block("'while' condition")?;
                StmtKind::While(cond, body)
            }
            Tok::For => {
                self.advance();
                let first = Var::new(&self.ident("loop variable after 'for'")?);
                let second =
                    if self.eat(&Tok::Comma) { Some(Var::new(&self.ident("second loop variable")?)) } else { None };
                self.expect(Tok::In, "after the loop variable")?;
                let iter = self.expr()?;
                let body = self.block("'for' header")?;
                StmtKind::For(first, second, iter, body)
            }
            Tok::Break => {
                self.advance();
                self.end_stmt()?;
                StmtKind::Break
            }
            Tok::Continue => {
                self.advance();
                self.end_stmt()?;
                StmtKind::Continue
            }
            Tok::Struct => self.struct_stmt()?,
            Tok::Enum => self.enum_stmt()?,
            Tok::Impl => {
                self.advance();
                let name = self.ident("struct name after 'impl'")?;
                if !self.eat(&Tok::Newline) || !self.eat(&Tok::Indent) {
                    return Err(self.err("Expected an indented list of methods after 'impl'"));
                }
                let mut methods = Vec::new();
                self.skip_newlines();
                while !matches!(self.peek(), Tok::Dedent | Tok::Eof) {
                    let mline = self.line();
                    self.expect(Tok::Fn, "to start a method inside 'impl'")?;
                    let mname = self.ident("method name")?;
                    let (decl, arrow) = self.fn_rest(&mname, mline)?;
                    if arrow {
                        self.end_stmt()?;
                    }
                    methods.push(Rc::new(decl));
                    self.skip_newlines();
                }
                self.eat(&Tok::Dedent);
                StmtKind::Impl(Var::new(&name), methods)
            }
            Tok::Try => {
                self.advance();
                let body = self.block("'try'")?;
                let catch = if self.eat(&Tok::Catch) {
                    let var = if let Tok::Ident(n) = self.peek().clone() {
                        self.advance();
                        Some(Var::new(&n))
                    } else {
                        None
                    };
                    Some((var, self.block("'catch'")?))
                } else {
                    None
                };
                let finally = if self.eat(&Tok::Finally) { Some(self.block("'finally'")?) } else { None };
                if catch.is_none() && finally.is_none() {
                    return Err(self.err("'try' needs a 'catch' or 'finally' block"));
                }
                StmtKind::Try(body, catch, finally)
            }
            Tok::Throw => {
                self.advance();
                let e = self.expr()?;
                self.end_stmt()?;
                StmtKind::Throw(e)
            }
            Tok::Import => {
                self.advance();
                let path = match self.advance() {
                    Tok::Str(s) => s,
                    t => {
                        return Err(
                            self.err(format!("Expected a file path string after 'import', found {}", t.describe()))
                        );
                    }
                };
                let alias = if self.eat(&Tok::As) {
                    self.ident("module alias after 'as'")?
                } else {
                    std::path::Path::new(&path)
                        .file_stem()
                        .map(|s| s.to_string_lossy().replace('-', "_"))
                        .filter(|s| s.chars().all(|c| c.is_alphanumeric() || c == '_'))
                        .ok_or_else(|| {
                            self.err("Cannot derive a module name from this path")
                                .hint("write: import \"./file.krr\" as name")
                        })?
                };
                self.end_stmt()?;
                StmtKind::Import(Rc::from(path.as_str()), Var::new(&alias))
            }
            Tok::Else => {
                return Err(self
                    .err("'else' without a matching 'if'")
                    .hint("'else' must be at the same indentation as its 'if'"));
            }
            Tok::Catch | Tok::Finally => return Err(self.err("'catch'/'finally' without a matching 'try'")),
            _ => {
                let target = self.expr()?;
                let op = match self.peek() {
                    Tok::Assign => None,
                    Tok::PlusEq => Some(BinOp::Add),
                    Tok::MinusEq => Some(BinOp::Sub),
                    Tok::StarEq => Some(BinOp::Mul),
                    Tok::SlashEq => Some(BinOp::Div),
                    Tok::PercentEq => Some(BinOp::Mod),
                    _ => {
                        self.end_stmt()?;
                        return Ok(Stmt { kind: StmtKind::Expr(target), line });
                    }
                };
                let valid = matches!(
                    target.kind,
                    ExprKind::Var(_) | ExprKind::Index(_, _, false) | ExprKind::Field(_, _, false)
                );
                if !valid {
                    return Err(self
                        .err("Cannot assign to this expression")
                        .hint("you can assign to a variable, x[i] or x.field"));
                }
                self.advance();
                let value = self.expr()?;
                self.end_stmt()?;
                StmtKind::Assign(target, op, value, None)
            }
        };
        Ok(Stmt { kind, line })
    }

    fn let_stmt(&mut self) -> CResult<StmtKind> {
        let is_const = self.advance() == Tok::Const;
        let kw = if is_const { "const" } else { "let" };
        let target = match self.peek().clone() {
            Tok::Ident(n) => {
                self.advance();
                LetTarget::Name(Var::new(&n))
            }
            Tok::LBracket if !is_const => {
                self.advance();
                let mut names = Vec::new();
                let mut rest = None;
                while !self.check(&Tok::RBracket) {
                    if self.eat(&Tok::Ellipsis) {
                        rest = Some(Var::new(&self.ident("name after '...'")?));
                        self.eat(&Tok::Comma);
                        break;
                    }
                    names.push(Var::new(&self.ident("name in destructuring")?));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RBracket, "to close the destructuring pattern")?;
                LetTarget::Array(names, rest)
            }
            Tok::LBrace if !is_const => {
                self.advance();
                let mut pairs = Vec::new();
                while !self.check(&Tok::RBrace) {
                    let key = name_like(self.peek()).ok_or_else(|| self.err("Expected a key name in destructuring"))?;
                    self.advance();
                    let alias =
                        if self.eat(&Tok::Colon) { self.ident("variable name after ':'")? } else { key.clone() };
                    pairs.push((Rc::from(key.as_str()), Var::new(&alias)));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RBrace, "to close the destructuring pattern")?;
                LetTarget::Map(pairs)
            }
            t => return Err(self.err(format!("Expected a variable name after '{}', found {}", kw, t.describe()))),
        };
        let ty = if self.eat(&Tok::Colon) { Some(self.type_ann()?) } else { None };
        if !self.eat(&Tok::Assign) {
            return Err(self
                .err(format!("Expected '=' after the variable name, found {}", self.peek().describe()))
                .hint(format!("variables must be initialised: {} x = null", kw)));
        }
        let value = self.expr()?;
        self.end_stmt()?;
        Ok(StmtKind::Let(target, ty, value, is_const))
    }

    fn if_stmt(&mut self) -> CResult<StmtKind> {
        self.advance();
        let cond = self.expr()?;
        let then = self.block("'if' condition")?;
        let els = if self.check(&Tok::Else) {
            self.advance();
            if self.check(&Tok::If) {
                let line = self.line();
                let kind = self.if_stmt()?;
                Some(vec![Stmt { kind, line }])
            } else {
                Some(self.block("'else'")?)
            }
        } else {
            None
        };
        Ok(StmtKind::If(cond, then, els))
    }

    /// `enum Name` followed by indented variants: `Variant` or `Variant(field: type, ...)`.
    fn enum_stmt(&mut self) -> CResult<StmtKind> {
        self.advance();
        let name = self.ident("enum name")?;
        if !self.eat(&Tok::Newline) || !self.eat(&Tok::Indent) {
            return Err(self
                .err("Expected an indented list of variants after 'enum'")
                .hint("enum Shape\n    Circle(r: float)\n    Empty"));
        }
        let enum_name: Rc<str> = Rc::from(name.as_str());
        let mut variants: Vec<Rc<StructDecl>> = Vec::new();
        self.skip_newlines();
        while !matches!(self.peek(), Tok::Dedent | Tok::Eof) {
            let vname = self.ident("variant name")?;
            if !vname.starts_with(|c: char| c.is_ascii_uppercase()) {
                return Err(self
                    .err(format!("Enum variant '{}' must start with an upper-case letter", vname))
                    .hint("enum Status\n    Active\n    Banned(reason: str)"));
            }
            if variants.iter().any(|v| *v.name == *vname) {
                return Err(self.err(format!("Variant '{}' is declared twice in enum {}", vname, name)));
            }
            let mut fields = Vec::new();
            if self.eat(&Tok::LParen) {
                while !self.check(&Tok::RParen) {
                    let fname = self.ident("field name")?;
                    if fields.iter().any(|f: &FieldDecl| *f.name == *fname) {
                        return Err(self.err(format!("Field '{}' is declared twice in {}.{}", fname, name, vname)));
                    }
                    let ty = if self.eat(&Tok::Colon) { Some(self.type_ann()?) } else { None };
                    fields.push(FieldDecl { name: Rc::from(fname.as_str()), ty, default: None });
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RParen, "to close the variant's fields")?;
            }
            self.end_stmt()?;
            variants.push(Rc::new(StructDecl {
                name: Rc::from(vname.as_str()),
                fields,
                variant_of: Some(enum_name.clone()),
            }));
            self.skip_newlines();
        }
        self.eat(&Tok::Dedent);
        if variants.is_empty() {
            return Err(self.err(format!("Enum {} has no variants", name)));
        }
        Ok(StmtKind::Enum(Var::new(&name), Rc::new(EnumDecl { name: enum_name, variants })))
    }

    fn struct_stmt(&mut self) -> CResult<StmtKind> {
        self.advance();
        let name = self.ident("struct name")?;
        if !self.eat(&Tok::Newline) || !self.eat(&Tok::Indent) {
            return Err(self
                .err("Expected an indented list of fields after 'struct'")
                .hint("struct User\n    name: str\n    age: int = 0"));
        }
        let mut fields = Vec::new();
        self.skip_newlines();
        while !matches!(self.peek(), Tok::Dedent | Tok::Eof) {
            let fname = self.ident("field name")?;
            let ty = if self.eat(&Tok::Colon) { Some(self.type_ann()?) } else { None };
            let default = if self.eat(&Tok::Assign) { Some(self.expr()?) } else { None };
            self.end_stmt()?;
            fields.push(FieldDecl { name: Rc::from(fname.as_str()), ty, default });
            self.skip_newlines();
        }
        self.eat(&Tok::Dedent);
        Ok(StmtKind::Struct(
            Var::new(&name),
            Rc::new(StructDecl { name: Rc::from(name.as_str()), fields, variant_of: None }),
        ))
    }

    fn type_ann(&mut self) -> CResult<TypeAnn> {
        if self.eat(&Tok::Question) {
            return Ok(TypeAnn::Nullable(Box::new(self.type_ann()?)));
        }
        let t = match self.advance() {
            Tok::Null => TypeAnn::Null,
            Tok::Fn => TypeAnn::Fn,
            Tok::Ident(n) => match n.as_str() {
                "any" => TypeAnn::Any,
                "int" => TypeAnn::Int,
                "float" => TypeAnn::Float,
                "num" => TypeAnn::Num,
                "str" => TypeAnn::Str,
                "bool" => TypeAnn::Bool,
                "array" => TypeAnn::Array,
                "map" => TypeAnn::Map,
                _ => TypeAnn::Named(Rc::from(n.as_str())),
            },
            t => {
                return Err(self
                    .err(format!("Expected a type name, found {}", t.describe()))
                    .hint("types: int float num str bool array map fn null any, a struct name, or ?type"));
            }
        };
        Ok(t)
    }

    /// Parses `(params) [-> type]` followed by `=> expr` or an indented block.
    /// Returns the declaration and whether the arrow form was used.
    fn fn_rest(&mut self, name: &str, line: u32) -> CResult<(FnDecl, bool)> {
        self.expect(Tok::LParen, "to start the parameter list")?;
        let mut params: Vec<Param> = Vec::new();
        while !self.check(&Tok::RParen) {
            let rest = self.eat(&Tok::Ellipsis);
            let pname = self.ident("parameter name")?;
            let ty = if self.eat(&Tok::Colon) { Some(self.type_ann()?) } else { None };
            let default = if self.eat(&Tok::Assign) { Some(self.expr()?) } else { None };
            if params.last().is_some_and(|p| p.rest) {
                return Err(self.err("The '...rest' parameter must be the last parameter"));
            }
            if default.is_none() && !rest && params.iter().any(|p| p.default.is_some()) {
                return Err(
                    self.err(format!("Parameter '{}' without a default cannot follow parameters with defaults", pname))
                );
            }
            params.push(Param { var: Var::new(&pname), ty, default, rest });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::RParen, "to close the parameter list")?;
        let ret = if self.eat(&Tok::Arrow) { Some(self.type_ann()?) } else { None };
        let (body, arrow) = if self.eat(&Tok::FatArrow) {
            let eline = self.line();
            let e = self.expr()?;
            (vec![Stmt { kind: StmtKind::Return(Some(e)), line: eline }], true)
        } else if self.check(&Tok::Newline) {
            (self.block("the function signature")?, false)
        } else {
            return Err(self
                .err(format!("Expected '=>' or a new line after the parameters, found {}", self.peek().describe()))
                .hint("inside ( ) or [ ] use the short form: fn(x) => x * 2"));
        };
        Ok((FnDecl { name: Rc::from(name), params, ret, body, num_slots: 0, line }, arrow))
    }

    // ---------- expressions ----------
    pub fn expr(&mut self) -> CResult<Expr> {
        let line = self.line();
        let cond = self.pipe()?;
        if self.eat(&Tok::Question) {
            let a = self.expr()?;
            self.expect(Tok::Colon, "in the ternary expression (cond ? a : b)")?;
            let b = self.expr()?;
            return Ok(self.mk(ExprKind::Ternary(Box::new(cond), Box::new(a), Box::new(b)), line));
        }
        Ok(cond)
    }

    fn pipe(&mut self) -> CResult<Expr> {
        let mut left = self.coalesce()?;
        while self.check(&Tok::Pipe) {
            let line = self.line();
            self.advance();
            let right = self.postfix()?;
            let kind = match right.kind {
                ExprKind::Call(callee, mut args) => {
                    args.insert(0, Arg::Pos(left));
                    ExprKind::Call(callee, args)
                }
                ExprKind::Method(obj, name, mut args, opt) => {
                    args.insert(0, Arg::Pos(left));
                    ExprKind::Method(obj, name, args, opt)
                }
                other => ExprKind::Call(Box::new(Expr { kind: other, line: right.line }), vec![Arg::Pos(left)]),
            };
            left = self.mk(kind, line);
        }
        Ok(left)
    }

    fn coalesce(&mut self) -> CResult<Expr> {
        let mut left = self.or()?;
        while self.check(&Tok::QQ) {
            let line = self.line();
            self.advance();
            let right = self.or()?;
            left = self.mk(ExprKind::Coalesce(Box::new(left), Box::new(right)), line);
        }
        Ok(left)
    }

    fn or(&mut self) -> CResult<Expr> {
        let mut left = self.and()?;
        while self.check(&Tok::Or) {
            let line = self.line();
            self.advance();
            let right = self.and()?;
            left = self.mk(ExprKind::Or(Box::new(left), Box::new(right)), line);
        }
        Ok(left)
    }

    fn and(&mut self) -> CResult<Expr> {
        let mut left = self.not()?;
        while self.check(&Tok::And) {
            let line = self.line();
            self.advance();
            let right = self.not()?;
            left = self.mk(ExprKind::And(Box::new(left), Box::new(right)), line);
        }
        Ok(left)
    }

    fn not(&mut self) -> CResult<Expr> {
        if self.check(&Tok::Not) {
            let line = self.line();
            self.advance();
            let e = self.not()?;
            return Ok(self.mk(ExprKind::Unary(UnOp::Not, Box::new(e)), line));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> CResult<Expr> {
        let mut left = self.range()?;
        loop {
            let line = self.line();
            let op = match self.peek() {
                Tok::EqEq => BinOp::Eq,
                Tok::NotEq => BinOp::Ne,
                Tok::Lt => BinOp::Lt,
                Tok::LtEq => BinOp::Le,
                Tok::Gt => BinOp::Gt,
                Tok::GtEq => BinOp::Ge,
                Tok::In => BinOp::In,
                Tok::Not if *self.peek_n(1) == Tok::In => {
                    self.advance();
                    BinOp::NotIn
                }
                _ => break,
            };
            self.advance();
            let right = self.range()?;
            left = self.mk(ExprKind::Binary(op, Box::new(left), Box::new(right)), line);
        }
        Ok(left)
    }

    fn range(&mut self) -> CResult<Expr> {
        let left = self.additive()?;
        let inclusive = match self.peek() {
            Tok::DotDot => false,
            Tok::DotDotEq => true,
            _ => return Ok(left),
        };
        let line = self.line();
        self.advance();
        // Open-ended range `a..` (used for slicing: items[2..])
        if !inclusive && matches!(self.peek(), Tok::RBracket | Tok::RParen | Tok::Comma | Tok::Newline | Tok::Eof) {
            let end = self.mk(ExprKind::Int(i64::MAX), line);
            return Ok(self.mk(ExprKind::Range(Box::new(left), Box::new(end), false), line));
        }
        let right = self.additive()?;
        Ok(self.mk(ExprKind::Range(Box::new(left), Box::new(right), inclusive), line))
    }

    fn additive(&mut self) -> CResult<Expr> {
        let mut left = self.multiplicative()?;
        loop {
            let op = match self.peek() {
                Tok::Plus => BinOp::Add,
                Tok::Minus => BinOp::Sub,
                _ => break,
            };
            let line = self.line();
            self.advance();
            let right = self.multiplicative()?;
            left = self.mk(ExprKind::Binary(op, Box::new(left), Box::new(right)), line);
        }
        Ok(left)
    }

    fn multiplicative(&mut self) -> CResult<Expr> {
        let mut left = self.unary()?;
        loop {
            let op = match self.peek() {
                Tok::Star => BinOp::Mul,
                Tok::Slash => BinOp::Div,
                Tok::Percent => BinOp::Mod,
                _ => break,
            };
            let line = self.line();
            self.advance();
            let right = self.unary()?;
            left = self.mk(ExprKind::Binary(op, Box::new(left), Box::new(right)), line);
        }
        Ok(left)
    }

    fn unary(&mut self) -> CResult<Expr> {
        if self.check(&Tok::Minus) {
            let line = self.line();
            self.advance();
            let e = self.unary()?;
            let kind = match e.kind {
                ExprKind::Int(n) => ExprKind::Int(-n),
                ExprKind::Float(f) => ExprKind::Float(-f),
                other => ExprKind::Unary(UnOp::Neg, Box::new(Expr { kind: other, line: e.line })),
            };
            return Ok(self.mk(kind, line));
        }
        self.power()
    }

    fn power(&mut self) -> CResult<Expr> {
        let base = self.postfix()?;
        if self.check(&Tok::StarStar) {
            let line = self.line();
            self.advance();
            let exp = self.unary()?;
            return Ok(self.mk(ExprKind::Binary(BinOp::Pow, Box::new(base), Box::new(exp)), line));
        }
        Ok(base)
    }

    fn postfix(&mut self) -> CResult<Expr> {
        let mut e = self.primary()?;
        loop {
            let line = self.line();
            match self.peek() {
                Tok::LParen => {
                    self.advance();
                    let args = self.args()?;
                    e = self.mk(ExprKind::Call(Box::new(e), args), line);
                }
                Tok::Dot | Tok::QDot => {
                    let optional = self.advance() == Tok::QDot;
                    if optional && self.check(&Tok::LBracket) {
                        self.advance();
                        let idx = self.expr()?;
                        self.expect(Tok::RBracket, "to close the index")?;
                        e = self.mk(ExprKind::Index(Box::new(e), Box::new(idx), true), line);
                        continue;
                    }
                    let name = name_like(self.peek()).ok_or_else(|| {
                        self.err(format!("Expected a field or method name after '.', found {}", self.peek().describe()))
                    })?;
                    self.advance();
                    if self.check(&Tok::LParen) {
                        self.advance();
                        let args = self.args()?;
                        e = self.mk(ExprKind::Method(Box::new(e), Rc::from(name.as_str()), args, optional), line);
                    } else {
                        e = self.mk(ExprKind::Field(Box::new(e), Rc::from(name.as_str()), optional), line);
                    }
                }
                Tok::LBracket => {
                    self.advance();
                    let idx = if matches!(self.peek(), Tok::DotDot | Tok::DotDotEq) {
                        // `items[..3]`: slice from the start
                        let inclusive = self.advance() == Tok::DotDotEq;
                        let zero = self.mk(ExprKind::Int(0), line);
                        let end = self.additive()?;
                        self.mk(ExprKind::Range(Box::new(zero), Box::new(end), inclusive), line)
                    } else {
                        self.expr()?
                    };
                    self.expect(Tok::RBracket, "to close the index")?;
                    e = self.mk(ExprKind::Index(Box::new(e), Box::new(idx), false), line);
                }
                _ => break,
            }
        }
        Ok(e)
    }

    fn args(&mut self) -> CResult<Vec<Arg>> {
        let mut args = Vec::new();
        while !self.check(&Tok::RParen) {
            if self.eat(&Tok::Ellipsis) {
                args.push(Arg::Spread(self.expr()?));
            } else if *self.peek_n(1) == Tok::Colon && name_like(self.peek()).is_some() {
                let name = name_like(self.peek()).unwrap();
                self.advance();
                self.advance();
                args.push(Arg::Named(Rc::from(name.as_str()), self.expr()?));
            } else {
                if args.iter().any(|a| matches!(a, Arg::Named(..))) {
                    return Err(self.err("Positional arguments must come before named arguments"));
                }
                args.push(Arg::Pos(self.expr()?));
            }
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::RParen, "to close the argument list")?;
        Ok(args)
    }

    fn primary(&mut self) -> CResult<Expr> {
        let line = self.line();
        let kind = match self.advance() {
            Tok::Int(n) => ExprKind::Int(n),
            Tok::Float(f) => ExprKind::Float(f),
            Tok::Str(s) => ExprKind::Str(Rc::from(s.as_str())),
            Tok::Template(parts, html) => {
                let mut out = Vec::new();
                for p in parts {
                    match p {
                        TPart::Lit(s) => out.push(TemplatePart::Lit(Rc::from(s.as_str()))),
                        TPart::Code(src, l) => {
                            let hint = |mut e: KorrError| {
                                e.message = format!("In string interpolation {{{}}}: {}", src, e.message);
                                if e.hint.is_none() {
                                    e.hint = Some(
                                        "for a literal '{' write {{, or use a 'single-quoted' string (e.g. for JSON)"
                                            .into(),
                                    );
                                }
                                e
                            };
                            let toks = tokenize_expr(&src, l).map_err(hint)?;
                            let mut sub = Parser { toks, pos: 0 };
                            let e = sub.expr().map_err(hint)?;
                            if !matches!(sub.peek(), Tok::Eof | Tok::Newline | Tok::Dedent) {
                                return Err(hint(sub.err(format!("Unexpected {}", sub.peek().describe()))));
                            }
                            out.push(TemplatePart::Expr(e));
                        }
                    }
                }
                ExprKind::Template(out, html)
            }
            Tok::True => ExprKind::Bool(true),
            Tok::False => ExprKind::Bool(false),
            Tok::Null => ExprKind::Null,
            Tok::Ident(n) => ExprKind::Var(Var::new(&n)),
            Tok::LParen => {
                let e = self.expr()?;
                self.expect(Tok::RParen, "to close the parenthesis")?;
                return Ok(e);
            }
            Tok::LBracket => return self.array(line),
            Tok::LBrace => return self.map(line),
            Tok::Fn => {
                let (decl, _) = self.fn_rest("<lambda>", line)?;
                ExprKind::Lambda(Rc::new(decl))
            }
            Tok::Match => return self.match_expr(line),
            t => {
                self.pos = self.pos.saturating_sub(1);
                let mut e = self.err(format!("Expected an expression, found {}", t.describe()));
                if t == Tok::Dedent || t == Tok::Indent {
                    e = e.hint("check the indentation of this line");
                }
                return Err(e);
            }
        };
        Ok(self.mk(kind, line))
    }

    fn array(&mut self, line: u32) -> CResult<Expr> {
        let mut items = Vec::new();
        if self.eat(&Tok::RBracket) {
            return Ok(self.mk(ExprKind::Array(items), line));
        }
        // first element: may start a comprehension
        if self.eat(&Tok::Ellipsis) {
            items.push(Item::Spread(self.expr()?));
        } else {
            let first = self.expr()?;
            if self.eat(&Tok::For) {
                let a = Var::new(&self.ident("loop variable in comprehension")?);
                let b = if self.eat(&Tok::Comma) { Some(Var::new(&self.ident("second loop variable")?)) } else { None };
                self.expect(Tok::In, "in the comprehension")?;
                let iter = self.expr()?;
                let cond = if self.eat(&Tok::If) { Some(self.expr()?) } else { None };
                self.expect(Tok::RBracket, "to close the comprehension")?;
                let c = Comprehension { expr: first, first: a, second: b, iter, cond };
                return Ok(self.mk(ExprKind::Comprehension(Box::new(c)), line));
            }
            items.push(Item::One(first));
        }
        while self.eat(&Tok::Comma) {
            if self.check(&Tok::RBracket) {
                break;
            }
            if self.eat(&Tok::Ellipsis) {
                items.push(Item::Spread(self.expr()?));
            } else {
                items.push(Item::One(self.expr()?));
            }
        }
        self.expect(Tok::RBracket, "to close the array")?;
        Ok(self.mk(ExprKind::Array(items), line))
    }

    fn map(&mut self, line: u32) -> CResult<Expr> {
        let mut items = Vec::new();
        while !self.check(&Tok::RBrace) {
            if self.eat(&Tok::Ellipsis) {
                items.push(MapItem::Spread(self.expr()?));
            } else if self.check(&Tok::LBracket) {
                self.advance();
                let k = self.expr()?;
                self.expect(Tok::RBracket, "to close the computed key")?;
                self.expect(Tok::Colon, "after the map key")?;
                items.push(MapItem::Pair(MapKey::Computed(k), self.expr()?));
            } else if let Tok::Str(s) = self.peek().clone() {
                self.advance();
                self.expect(Tok::Colon, "after the map key")?;
                items.push(MapItem::Pair(MapKey::Name(Rc::from(s.as_str())), self.expr()?));
            } else if let Some(name) = name_like(self.peek()) {
                let kline = self.line();
                self.advance();
                if self.eat(&Tok::Colon) {
                    items.push(MapItem::Pair(MapKey::Name(Rc::from(name.as_str())), self.expr()?));
                } else {
                    // shorthand {name} == {name: name}
                    let v = self.mk(ExprKind::Var(Var::new(&name)), kline);
                    items.push(MapItem::Pair(MapKey::Name(Rc::from(name.as_str())), v));
                }
            } else {
                return Err(self.err(format!("Expected a map key, found {}", self.peek().describe())));
            }
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::RBrace, "to close the map")?;
        Ok(self.mk(ExprKind::Map(items), line))
    }

    fn match_expr(&mut self, line: u32) -> CResult<Expr> {
        let subject = self.expr()?;
        if !self.eat(&Tok::Newline) || !self.eat(&Tok::Indent) {
            return Err(self
                .err("Expected an indented list of arms after 'match'")
                .hint("match x\n    1 => \"one\"\n    _ => \"other\""));
        }
        let mut arms = Vec::new();
        self.skip_newlines();
        while !matches!(self.peek(), Tok::Dedent | Tok::Eof) {
            let pattern = self.pattern()?;
            let guard = if self.eat(&Tok::If) { Some(self.expr()?) } else { None };
            self.expect(Tok::FatArrow, "after the match pattern")?;
            let body = if self.check(&Tok::Newline) { self.block("'=>'")? } else { vec![self.stmt()?] };
            arms.push(Arm { pattern, guard, body });
            self.skip_newlines();
        }
        self.eat(&Tok::Dedent);
        Ok(self.mk(ExprKind::Match(Box::new(MatchExpr { subject, arms })), line))
    }

    fn pattern(&mut self) -> CResult<Pattern> {
        let first = self.pattern_atom()?;
        if !self.check(&Tok::Bar) {
            return Ok(first);
        }
        let mut alts = vec![first];
        while self.eat(&Tok::Bar) {
            alts.push(self.pattern_atom()?);
        }
        Ok(Pattern::Or(alts))
    }

    fn pattern_atom(&mut self) -> CResult<Pattern> {
        let line = self.line();
        match self.peek().clone() {
            Tok::Ident(n) if n == "_" => {
                self.advance();
                Ok(Pattern::Wildcard)
            }
            Tok::Ident(n) if n.starts_with(|c: char| c.is_ascii_uppercase()) && self.peek_n(1) == &Tok::Dot => {
                // Enum.Variant or Enum.Variant(patterns)
                self.advance();
                self.advance();
                let variant = self.ident("variant name after '.'")?;
                let args = if self.eat(&Tok::LParen) {
                    let mut ps = Vec::new();
                    while !self.check(&Tok::RParen) {
                        ps.push(self.pattern()?);
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(Tok::RParen, "to close the variant pattern")?;
                    Some(ps)
                } else {
                    None
                };
                Ok(Pattern::Variant(Rc::from(n.as_str()), Rc::from(variant.as_str()), args))
            }
            Tok::Ident(n) => {
                self.advance();
                Ok(Pattern::Bind(Var::new(&n)))
            }
            Tok::LBracket => {
                self.advance();
                let mut items = Vec::new();
                let mut rest = None;
                while !self.check(&Tok::RBracket) {
                    if self.eat(&Tok::Ellipsis) {
                        let name = self.ident("name after '...'")?;
                        rest = Some(if name == "_" { None } else { Some(Var::new(&name)) });
                        self.eat(&Tok::Comma);
                        break;
                    }
                    items.push(self.pattern()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RBracket, "to close the array pattern")?;
                Ok(Pattern::Array(items, rest))
            }
            _ => {
                let lit = self.pattern_literal()?;
                let inclusive = match self.peek() {
                    Tok::DotDot => false,
                    Tok::DotDotEq => true,
                    _ => return Ok(Pattern::Lit(lit)),
                };
                self.advance();
                let hi = self.pattern_literal()?;
                let _ = line;
                Ok(Pattern::Range(lit, hi, inclusive))
            }
        }
    }

    fn pattern_literal(&mut self) -> CResult<Expr> {
        let line = self.line();
        let neg = self.eat(&Tok::Minus);
        let kind = match self.advance() {
            Tok::Int(n) => ExprKind::Int(if neg { -n } else { n }),
            Tok::Float(f) => ExprKind::Float(if neg { -f } else { f }),
            Tok::Str(s) if !neg => ExprKind::Str(Rc::from(s.as_str())),
            Tok::True if !neg => ExprKind::Bool(true),
            Tok::False if !neg => ExprKind::Bool(false),
            Tok::Null if !neg => ExprKind::Null,
            t => {
                return Err(KorrError::new("SyntaxError", format!("Expected a pattern, found {}", t.describe()), line)
                    .hint("patterns: literals (1, \"a\", true, null), ranges (1..10), _, a name, [a, ...rest], or alternatives a | b"))
            }
        };
        Ok(self.mk(kind, line))
    }
}

//! Off-side rule lexer: turns source text into tokens, emitting
//! `Indent` / `Dedent` / `Newline` so blocks are defined by indentation.

use crate::error::{CResult, KorrError};

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    // keywords
    Let,
    Const,
    Fn,
    Return,
    If,
    Else,
    While,
    For,
    In,
    Break,
    Continue,
    Match,
    Struct,
    Impl,
    Enum,
    Try,
    Catch,
    Finally,
    Throw,
    Import,
    As,
    True,
    False,
    Null,
    And,
    Or,
    Not,
    // literals
    Ident(String),
    Int(i64),
    Float(f64),
    Str(String),
    /// Interpolated string. `bool` = auto-escape HTML (`html"..."`).
    Template(Vec<TPart>, bool),
    // operators
    Assign,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    Plus,
    Minus,
    Star,
    StarStar,
    Slash,
    Percent,
    EqEq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    DotDot,
    DotDotEq,
    Ellipsis,
    Dot,
    QDot,
    QQ,
    Question,
    Colon,
    Arrow,
    FatArrow,
    Pipe,
    Bar,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    // layout
    Newline,
    Indent,
    Dedent,
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TPart {
    Lit(String),
    Code(String, u32),
}

impl Tok {
    /// Human-readable description for error messages.
    pub fn describe(&self) -> String {
        match self {
            Tok::Ident(s) => format!("name '{}'", s),
            Tok::Int(n) => format!("number {}", n),
            Tok::Float(n) => format!("number {}", n),
            Tok::Str(_) | Tok::Template(..) => "a string".into(),
            Tok::Newline => "end of line".into(),
            Tok::Indent => "an indented block".into(),
            Tok::Dedent => "end of block".into(),
            Tok::Eof => "end of file".into(),
            other => format!("'{}'", other.symbol()),
        }
    }

    pub fn symbol(&self) -> &'static str {
        match self {
            Tok::Let => "let",
            Tok::Const => "const",
            Tok::Fn => "fn",
            Tok::Return => "return",
            Tok::If => "if",
            Tok::Else => "else",
            Tok::While => "while",
            Tok::For => "for",
            Tok::In => "in",
            Tok::Break => "break",
            Tok::Continue => "continue",
            Tok::Match => "match",
            Tok::Struct => "struct",
            Tok::Impl => "impl",
            Tok::Enum => "enum",
            Tok::Try => "try",
            Tok::Catch => "catch",
            Tok::Finally => "finally",
            Tok::Throw => "throw",
            Tok::Import => "import",
            Tok::As => "as",
            Tok::True => "true",
            Tok::False => "false",
            Tok::Null => "null",
            Tok::And => "and",
            Tok::Or => "or",
            Tok::Not => "not",
            Tok::Assign => "=",
            Tok::PlusEq => "+=",
            Tok::MinusEq => "-=",
            Tok::StarEq => "*=",
            Tok::SlashEq => "/=",
            Tok::PercentEq => "%=",
            Tok::Plus => "+",
            Tok::Minus => "-",
            Tok::Star => "*",
            Tok::StarStar => "**",
            Tok::Slash => "/",
            Tok::Percent => "%",
            Tok::EqEq => "==",
            Tok::NotEq => "!=",
            Tok::Lt => "<",
            Tok::LtEq => "<=",
            Tok::Gt => ">",
            Tok::GtEq => ">=",
            Tok::DotDot => "..",
            Tok::DotDotEq => "..=",
            Tok::Ellipsis => "...",
            Tok::Dot => ".",
            Tok::QDot => "?.",
            Tok::QQ => "??",
            Tok::Question => "?",
            Tok::Colon => ":",
            Tok::Arrow => "->",
            Tok::FatArrow => "=>",
            Tok::Pipe => "|>",
            Tok::Bar => "|",
            Tok::LParen => "(",
            Tok::RParen => ")",
            Tok::LBracket => "[",
            Tok::RBracket => "]",
            Tok::LBrace => "{",
            Tok::RBrace => "}",
            Tok::Comma => ",",
            _ => "?",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

fn keyword(word: &str) -> Option<Tok> {
    Some(match word {
        "let" => Tok::Let,
        "const" => Tok::Const,
        "fn" => Tok::Fn,
        "return" => Tok::Return,
        "if" => Tok::If,
        "else" => Tok::Else,
        "while" => Tok::While,
        "for" => Tok::For,
        "in" => Tok::In,
        "break" => Tok::Break,
        "continue" => Tok::Continue,
        "match" => Tok::Match,
        "struct" => Tok::Struct,
        "impl" => Tok::Impl,
        "enum" => Tok::Enum,
        "try" => Tok::Try,
        "catch" => Tok::Catch,
        "finally" => Tok::Finally,
        "throw" => Tok::Throw,
        "import" => Tok::Import,
        "as" => Tok::As,
        "true" => Tok::True,
        "false" => Tok::False,
        "null" => Tok::Null,
        "and" => Tok::And,
        "or" => Tok::Or,
        "not" => Tok::Not,
        _ => return None,
    })
}

struct Lexer {
    chars: Vec<char>,
    i: usize,
    line: u32,
    depth: usize,
    indents: Vec<usize>,
    out: Vec<Token>,
    /// Indentation of the current physical line.
    line_indent: usize,
    /// Multi-line lambdas inside brackets: (saved bracket depth, indents.len() before the base level).
    blocks: Vec<(usize, usize)>,
}

pub fn tokenize(src: &str) -> CResult<Vec<Token>> {
    let mut lx = Lexer {
        chars: src.chars().collect(),
        i: 0,
        line: 1,
        depth: 0,
        indents: vec![0],
        out: Vec::new(),
        line_indent: 0,
        blocks: Vec::new(),
    };
    lx.run()?;
    Ok(lx.out)
}

/// Tokenize the code inside a `{...}` string interpolation.
pub fn tokenize_expr(src: &str, line: u32) -> CResult<Vec<Token>> {
    let mut lx = Lexer {
        chars: src.chars().collect(),
        i: 0,
        line,
        depth: 1,
        indents: vec![0],
        out: Vec::new(),
        line_indent: 0,
        blocks: Vec::new(),
    };
    lx.run()?;
    lx.out.retain(|t| !matches!(t.tok, Tok::Newline));
    Ok(lx.out)
}

impl Lexer {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.i).copied()
    }
    fn peek_at(&self, n: usize) -> Option<char> {
        self.chars.get(self.i + n).copied()
    }
    fn err(&self, msg: impl Into<String>) -> KorrError {
        KorrError::new("SyntaxError", msg, self.line)
    }
    fn push(&mut self, tok: Tok) {
        self.out.push(Token { tok, line: self.line });
    }
    fn last_is_layout(&self) -> bool {
        matches!(self.out.last().map(|t| &t.tok), None | Some(Tok::Newline) | Some(Tok::Indent) | Some(Tok::Dedent))
    }

    fn run(&mut self) -> CResult<()> {
        let mut at_line_start = true;
        loop {
            if at_line_start {
                at_line_start = false;
                if self.depth == 0 {
                    if !self.handle_indent()? {
                        at_line_start = true;
                        if self.peek().is_none() {
                            break;
                        }
                        continue;
                    }
                } else {
                    let mut spaces = 0;
                    while let Some(c) = self.peek() {
                        match c {
                            ' ' => spaces += 1,
                            '\t' => spaces += 4,
                            _ => break,
                        }
                        self.i += 1;
                    }
                    if !matches!(self.peek(), Some('\n') | Some('\r') | None) {
                        self.line_indent = spaces;
                    }
                }
            }
            let Some(c) = self.peek() else { break };
            match c {
                '\n' => {
                    self.i += 1;
                    if self.depth == 0 && !self.last_is_layout() {
                        self.push(Tok::Newline);
                    } else if self.depth > 0 && self.lambda_header_ends_here() {
                        // `fn(x)` at the end of a line inside ( [ {: the lambda body
                        // follows as an indented block.
                        self.blocks.push((self.depth, self.indents.len()));
                        self.indents.push(self.line_indent);
                        self.depth = 0;
                        self.push(Tok::Newline);
                    }
                    self.line += 1;
                    at_line_start = true;
                }
                ' ' | '\t' | '\r' => self.i += 1,
                '/' if self.peek_at(1) == Some('/') => self.skip_line_comment(),
                '/' if self.peek_at(1) == Some('*') => self.skip_block_comment()?,
                '"' | '\'' => {
                    let tok = self.lex_string(c, false)?;
                    self.out.push(tok);
                }
                c if c.is_ascii_digit() => self.lex_number()?,
                c if c.is_alphabetic() || c == '_' => {
                    let start = self.i;
                    while let Some(ch) = self.peek() {
                        if ch.is_alphanumeric() || ch == '_' { self.i += 1 } else { break }
                    }
                    let word: String = self.chars[start..self.i].iter().collect();
                    if word == "html" && self.peek() == Some('"') {
                        let tok = self.lex_string('"', true)?;
                        self.out.push(tok);
                    } else {
                        let tok = keyword(&word).unwrap_or(Tok::Ident(word));
                        self.push(tok);
                    }
                }
                _ => self.lex_operator(c)?,
            }
        }
        while !self.blocks.is_empty() {
            self.close_block();
        }
        if !self.last_is_layout() {
            self.push(Tok::Newline);
        }
        while self.indents.len() > 1 {
            self.indents.pop();
            self.push(Tok::Dedent);
        }
        self.push(Tok::Eof);
        Ok(())
    }

    /// Measures indentation at the start of a line. Returns `false` when the
    /// line is blank / comment-only (nothing to lex on it).
    fn handle_indent(&mut self) -> CResult<bool> {
        let mut spaces = 0;
        while let Some(c) = self.peek() {
            match c {
                ' ' => spaces += 1,
                '\t' => spaces += 4,
                _ => break,
            }
            self.i += 1;
        }
        match self.peek() {
            None => return Ok(false),
            Some('\n') => {
                self.i += 1;
                self.line += 1;
                return Ok(false);
            }
            Some('\r') => {
                self.i += 1;
                return Ok(false);
            }
            Some('/') if self.peek_at(1) == Some('/') => {
                self.skip_line_comment();
                return Ok(false);
            }
            Some('/') if self.peek_at(1) == Some('*') => {
                self.skip_block_comment()?;
                return Ok(false);
            }
            // Continuation lines: `.method()` or `|> fn` at the start of a line
            // continue the previous expression (fluent / pipeline style).
            Some('.') if self.peek_at(1).is_some_and(|c| c.is_alphabetic() || c == '_') => {
                if matches!(self.out.last().map(|t| &t.tok), Some(Tok::Newline)) {
                    self.out.pop();
                }
                return Ok(true);
            }
            Some('|') if self.peek_at(1) == Some('>') => {
                if matches!(self.out.last().map(|t| &t.tok), Some(Tok::Newline)) {
                    self.out.pop();
                }
                return Ok(true);
            }
            _ => {}
        }
        self.line_indent = spaces;
        // A line indented at or left of a bracketed lambda's header ends that lambda.
        if let Some(&(_, base_len)) = self.blocks.last() {
            if spaces <= self.indents[base_len] {
                self.close_block();
                return Ok(true);
            }
        }
        let current = *self.indents.last().unwrap();
        if spaces > current {
            self.indents.push(spaces);
            self.push(Tok::Indent);
        } else if spaces < current {
            while spaces < *self.indents.last().unwrap() {
                self.indents.pop();
                self.push(Tok::Dedent);
            }
            if *self.indents.last().unwrap() != spaces {
                return Err(self
                    .err(format!("Inconsistent indentation ({} spaces does not match any outer block)", spaces))
                    .hint("use the same number of spaces (4 recommended) for every line in a block"));
            }
        }
        Ok(true)
    }

    /// Does the token stream end with a lambda header `fn(...)` (optionally `-> T`)?
    fn lambda_header_ends_here(&self) -> bool {
        let t = &self.out;
        let mut j = t.len();
        if j >= 3 && matches!(t[j - 1].tok, Tok::Ident(_) | Tok::Null | Tok::Fn) {
            let mut k = j - 1;
            if k >= 1 && t[k - 1].tok == Tok::Question {
                k -= 1;
            }
            if k >= 1 && t[k - 1].tok == Tok::Arrow {
                j = k - 1;
            }
        }
        if j == 0 || t[j - 1].tok != Tok::RParen {
            return false;
        }
        let mut depth = 0i32;
        let mut idx = j - 1;
        loop {
            match t[idx].tok {
                Tok::RParen => depth += 1,
                Tok::LParen => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            if idx == 0 {
                return false;
            }
            idx -= 1;
        }
        idx >= 1 && t[idx - 1].tok == Tok::Fn
    }

    /// Ends the innermost bracketed lambda block and returns to bracket mode.
    fn close_block(&mut self) {
        let (saved_depth, base_len) = self.blocks.pop().expect("open lambda block");
        if !self.last_is_layout() {
            self.push(Tok::Newline);
        }
        while self.indents.len() > base_len + 1 {
            self.indents.pop();
            self.push(Tok::Dedent);
        }
        self.indents.pop();
        self.depth = saved_depth;
    }

    fn skip_line_comment(&mut self) {
        while let Some(c) = self.peek() {
            if c == '\n' {
                break;
            }
            self.i += 1;
        }
    }

    fn skip_block_comment(&mut self) -> CResult<()> {
        let start = self.line;
        self.i += 2;
        loop {
            match self.peek() {
                None => return Err(KorrError::new("SyntaxError", "Unterminated block comment '/*'", start)),
                Some('*') if self.peek_at(1) == Some('/') => {
                    self.i += 2;
                    return Ok(());
                }
                Some('\n') => {
                    self.line += 1;
                    self.i += 1;
                }
                _ => self.i += 1,
            }
        }
    }

    fn lex_number(&mut self) -> CResult<()> {
        let start = self.i;
        if self.peek() == Some('0') {
            let radix = match self.peek_at(1) {
                Some('x') | Some('X') => 16,
                Some('b') | Some('B') => 2,
                Some('o') | Some('O') => 8,
                _ => 10,
            };
            if radix != 10 {
                self.i += 2;
                let ds = self.i;
                while let Some(c) = self.peek() {
                    if c.is_digit(radix) || c == '_' { self.i += 1 } else { break }
                }
                let digits: String = self.chars[ds..self.i].iter().filter(|c| **c != '_').collect();
                let n = i64::from_str_radix(&digits, radix).map_err(|_| self.err("Invalid number literal"))?;
                self.push(Tok::Int(n));
                return Ok(());
            }
        }
        let mut is_float = false;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '_' {
                self.i += 1;
            } else if c == '.' && !is_float && self.peek_at(1).is_some_and(|d| d.is_ascii_digit()) {
                is_float = true;
                self.i += 1;
            } else if (c == 'e' || c == 'E')
                && (self.peek_at(1).is_some_and(|d| d.is_ascii_digit())
                    || (matches!(self.peek_at(1), Some('+') | Some('-'))
                        && self.peek_at(2).is_some_and(|d| d.is_ascii_digit())))
            {
                is_float = true;
                self.i += 2;
            } else {
                break;
            }
        }
        let raw: String = self.chars[start..self.i].iter().filter(|c| **c != '_').collect();
        if is_float {
            let f: f64 = raw.parse().map_err(|_| self.err("Invalid float literal"))?;
            self.push(Tok::Float(f));
        } else {
            let n: i64 = raw
                .parse()
                .map_err(|_| self.err(format!("Integer literal '{}' is too large (max 9223372036854775807)", raw)))?;
            self.push(Tok::Int(n));
        }
        Ok(())
    }

    fn lex_operator(&mut self, c: char) -> CResult<()> {
        let n1 = self.peek_at(1);
        let n2 = self.peek_at(2);
        let (tok, len) = match (c, n1) {
            ('+', Some('=')) => (Tok::PlusEq, 2),
            ('+', _) => (Tok::Plus, 1),
            ('-', Some('=')) => (Tok::MinusEq, 2),
            ('-', Some('>')) => (Tok::Arrow, 2),
            ('-', _) => (Tok::Minus, 1),
            ('*', Some('*')) => (Tok::StarStar, 2),
            ('*', Some('=')) => (Tok::StarEq, 2),
            ('*', _) => (Tok::Star, 1),
            ('/', Some('=')) => (Tok::SlashEq, 2),
            ('/', _) => (Tok::Slash, 1),
            ('%', Some('=')) => (Tok::PercentEq, 2),
            ('%', _) => (Tok::Percent, 1),
            ('=', Some('=')) => (Tok::EqEq, 2),
            ('=', Some('>')) => (Tok::FatArrow, 2),
            ('=', _) => (Tok::Assign, 1),
            ('!', Some('=')) => (Tok::NotEq, 2),
            ('!', _) => return Err(self.err("Unexpected '!'").hint("Korr uses the word 'not' instead of '!'")),
            ('<', Some('=')) => (Tok::LtEq, 2),
            ('<', _) => (Tok::Lt, 1),
            ('>', Some('=')) => (Tok::GtEq, 2),
            ('>', _) => (Tok::Gt, 1),
            ('&', _) => return Err(self.err("Unexpected '&'").hint("Korr uses the word 'and' instead of '&&'")),
            ('|', Some('>')) => (Tok::Pipe, 2),
            ('|', Some('|')) => {
                return Err(self.err("Unexpected '||'").hint("Korr uses the word 'or' instead of '||'"));
            }
            ('|', _) => (Tok::Bar, 1),
            ('.', Some('.')) if n2 == Some('.') => (Tok::Ellipsis, 3),
            ('.', Some('.')) if n2 == Some('=') => (Tok::DotDotEq, 3),
            ('.', Some('.')) => (Tok::DotDot, 2),
            ('.', _) => (Tok::Dot, 1),
            ('?', Some('.')) => (Tok::QDot, 2),
            ('?', Some('?')) => (Tok::QQ, 2),
            ('?', _) => (Tok::Question, 1),
            (':', _) => (Tok::Colon, 1),
            (',', _) => (Tok::Comma, 1),
            ('(', _) => {
                self.depth += 1;
                (Tok::LParen, 1)
            }
            ('[', _) => {
                self.depth += 1;
                (Tok::LBracket, 1)
            }
            ('{', _) => {
                self.depth += 1;
                (Tok::LBrace, 1)
            }
            (')', _) | (']', _) | ('}', _) => {
                if self.depth == 0 && !self.blocks.is_empty() {
                    self.close_block();
                }
                self.depth = self.depth.saturating_sub(1);
                (
                    match c {
                        ')' => Tok::RParen,
                        ']' => Tok::RBracket,
                        _ => Tok::RBrace,
                    },
                    1,
                )
            }
            (';', _) => {
                return Err(self
                    .err("Unexpected ';'")
                    .hint("Korr does not use semicolons: put one statement per line"));
            }
            (other, _) => return Err(self.err(format!("Unexpected character '{}'", other))),
        };
        self.push(tok);
        self.i += len;
        Ok(())
    }

    /// Lexes `"..."`, `'...'`, `"""..."""`, `'''...'''` and `html"..."`.
    /// Double quotes interpolate `{expr}`; single quotes are literal.
    /// Triple-quoted strings are automatically de-indented.
    fn lex_string(&mut self, quote: char, html: bool) -> CResult<Token> {
        let start_line = self.line;
        let triple = self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote);
        self.i += if triple { 3 } else { 1 };
        let mut raw = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(KorrError::new("SyntaxError", "Unterminated string literal", start_line).hint(format!(
                    "close the string with {}",
                    if triple { format!("{q}{q}{q}", q = quote) } else { quote.to_string() }
                )));
            };
            if c == '\\' {
                raw.push(c);
                self.i += 1;
                if let Some(n) = self.peek() {
                    raw.push(n);
                    if n == '\n' {
                        self.line += 1
                    }
                    self.i += 1;
                }
                continue;
            }
            if c == quote {
                if !triple {
                    self.i += 1;
                    break;
                }
                if self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote) {
                    self.i += 3;
                    break;
                }
            }
            if quote == '"' && c == '{' {
                if self.peek_at(1) == Some('{') {
                    raw.push_str("{{");
                    self.i += 2;
                } else {
                    self.scan_braced(&mut raw)?;
                }
                continue;
            }
            if c == '\n' {
                if !triple {
                    return Err(KorrError::new(
                        "SyntaxError",
                        "Unterminated string literal (strings cannot span lines)",
                        start_line,
                    )
                    .hint("use triple quotes \"\"\"...\"\"\" for multi-line text"));
                }
                self.line += 1;
            }
            raw.push(c);
            self.i += 1;
        }
        if triple {
            raw = dedent(&raw);
        }
        // Single-quoted strings are raw: no interpolation and no escapes except \'
        // (handy for regex '\d{4}', JSON '{"a": 1}' and Windows paths).
        let parts = if quote == '\'' {
            vec![TPart::Lit(raw.replace("\\'", "'"))]
        } else {
            process_string(&raw, true, start_line)?
        };
        let tok = if !html && parts.iter().all(|p| matches!(p, TPart::Lit(_))) {
            let s: String = parts.into_iter().map(|p| if let TPart::Lit(s) = p { s } else { String::new() }).collect();
            Tok::Str(s)
        } else {
            Tok::Template(parts, html)
        };
        Ok(Token { tok, line: start_line })
    }
}

impl Lexer {
    /// Copies an interpolation `{ ... }` verbatim into `raw`, skipping over
    /// nested string literals so their quotes do not end the outer string.
    fn scan_braced(&mut self, raw: &mut String) -> CResult<()> {
        let start = self.line;
        let mut depth = 0;
        loop {
            let Some(c) = self.peek() else {
                return Err(KorrError::new("SyntaxError", "Unclosed '{' in string interpolation", start)
                    .hint("write {{ for a literal '{' character"));
            };
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                '\\' => {
                    raw.push(c);
                    self.i += 1;
                    if let Some(n) = self.peek() {
                        raw.push(n);
                        self.i += 1;
                    }
                    continue;
                }
                '"' | '\'' => {
                    self.scan_nested_string(raw)?;
                    continue;
                }
                '\n' => self.line += 1,
                _ => {}
            }
            raw.push(c);
            self.i += 1;
            if depth == 0 {
                return Ok(());
            }
        }
    }

    fn scan_nested_string(&mut self, raw: &mut String) -> CResult<()> {
        let q = self.peek().unwrap();
        raw.push(q);
        self.i += 1;
        loop {
            let Some(c) = self.peek() else {
                return Err(self.err("Unterminated string inside interpolation"));
            };
            if c == '\\' {
                raw.push(c);
                self.i += 1;
                if let Some(n) = self.peek() {
                    raw.push(n);
                    self.i += 1;
                }
                continue;
            }
            if c == q {
                raw.push(c);
                self.i += 1;
                return Ok(());
            }
            if q == '"' && c == '{' && self.peek_at(1) != Some('{') {
                self.scan_braced(raw)?;
                continue;
            }
            if c == '\n' {
                return Err(self.err("Unterminated string inside interpolation"));
            }
            raw.push(c);
            self.i += 1;
        }
    }
}

/// Removes the common leading indentation of a multi-line string, plus the
/// first newline and a whitespace-only last line.
fn dedent(raw: &str) -> String {
    let body = raw.strip_prefix("\r\n").or_else(|| raw.strip_prefix('\n')).unwrap_or(raw);
    let mut lines: Vec<&str> = body.split('\n').collect();
    if lines.len() > 1 && lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.chars().take_while(|c| *c == ' ' || *c == '\t').count())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| {
            if l.trim().is_empty() { "" } else { &l[l.char_indices().nth(indent).map(|(i, _)| i).unwrap_or(l.len())..] }
        })
        .map(|l| l.trim_end_matches('\r'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Given `chars[open] == '{'`, returns the index of the matching `}`
/// (or `chars.len()` if unclosed), skipping nested string literals.
fn match_brace(chars: &[char], open: usize) -> usize {
    let mut depth = 0;
    let mut j = open;
    while j < chars.len() {
        match chars[j] {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return j;
                }
            }
            '\\' => j += 1,
            '"' | '\'' => {
                j = skip_string(chars, j);
                continue;
            }
            _ => {}
        }
        j += 1;
    }
    chars.len()
}

/// Given `chars[start]` is a quote, returns the index just after the closing quote.
fn skip_string(chars: &[char], start: usize) -> usize {
    let q = chars[start];
    let mut j = start + 1;
    while j < chars.len() {
        match chars[j] {
            '\\' => j += 1,
            c if c == q => return j + 1,
            '{' if q == '"' && chars.get(j + 1) != Some(&'{') => {
                j = match_brace(chars, j);
            }
            '{' if q == '"' => j += 1,
            _ => {}
        }
        j += 1;
    }
    chars.len()
}

fn process_string(raw: &str, interpolate: bool, line: u32) -> CResult<Vec<TPart>> {
    let chars: Vec<char> = raw.chars().collect();
    let mut parts = Vec::new();
    let mut buf = String::new();
    let mut i = 0;
    let mut cur_line = line;
    let err = |m: String, l: u32| KorrError::new("SyntaxError", m, l);
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            cur_line += 1;
        }
        if c == '\\' && i + 1 < chars.len() {
            i += 1;
            match chars[i] {
                'n' => buf.push('\n'),
                't' => buf.push('\t'),
                'r' => buf.push('\r'),
                '0' => buf.push('\0'),
                '\\' => buf.push('\\'),
                '"' => buf.push('"'),
                '\'' => buf.push('\''),
                '{' => buf.push('{'),
                '}' => buf.push('}'),
                '\n' => { cur_line += 1; }
                'u' if chars.get(i + 1) == Some(&'{') => {
                    let close = chars[i..].iter().position(|c| *c == '}').ok_or_else(|| err("Invalid unicode escape".into(), cur_line))?;
                    let hex: String = chars[i + 2..i + close].iter().collect();
                    let code = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                        .ok_or_else(|| err(format!("Invalid unicode escape '\\u{{{}}}'", hex), cur_line))?;
                    buf.push(code);
                    i += close;
                }
                other => return Err(err(format!("Unknown escape sequence '\\{}'", other), cur_line)
                    .hint("valid escapes: \\n \\t \\r \\0 \\\\ \\\" \\' \\{ \\} \\u{1F600}; for regex or Windows paths use a raw 'single-quoted' string")),
            }
            i += 1;
            continue;
        }
        if interpolate && c == '{' {
            if chars.get(i + 1) == Some(&'{') {
                buf.push('{');
                i += 2;
                continue;
            }
            let j = match_brace(&chars, i);
            if j >= chars.len() {
                return Err(err("Unclosed '{' in string interpolation".into(), cur_line)
                    .hint("write {{ for a literal '{' character"));
            }
            let code: String = chars[i + 1..j].iter().collect();
            if code.trim().is_empty() {
                return Err(err("Empty interpolation '{}' in string".into(), cur_line));
            }
            if !buf.is_empty() {
                parts.push(TPart::Lit(std::mem::take(&mut buf)));
            }
            parts.push(TPart::Code(code, cur_line));
            i = j + 1;
            continue;
        }
        if interpolate && c == '}' {
            if chars.get(i + 1) == Some(&'}') {
                buf.push('}');
                i += 2;
                continue;
            }
            return Err(err("Single '}' in string".into(), cur_line)
                .hint("write }} for a literal '}' character, or use a 'single-quoted' string"));
        }
        buf.push(c);
        i += 1;
    }
    if !buf.is_empty() || parts.is_empty() {
        parts.push(TPart::Lit(buf));
    }
    Ok(parts)
}

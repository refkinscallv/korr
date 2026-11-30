//! Error reporting shared by every stage (lexer, parser, resolver, runtime).
//!
//! Korr errors are designed to be read by beginners: every error carries a
//! kind, a line number, an optional hint, and is printed together with the
//! offending source line.

use std::io::IsTerminal;

#[derive(Debug, Clone)]
pub struct KorrError {
    pub kind: String,
    pub message: String,
    pub line: u32,
    pub file: Option<String>,
    pub hint: Option<String>,
    pub trace: Vec<String>,
}

impl KorrError {
    pub fn new(kind: &str, message: impl Into<String>, line: u32) -> Self {
        Self {
            kind: kind.to_string(),
            message: message.into(),
            line,
            file: None,
            hint: None,
            trace: Vec::new(),
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Pretty, Rust-style report:
    ///
    /// ```text
    /// error[TypeError]: Cannot add str and int
    ///   --> app.krr:3
    ///    |
    ///  3 |     let total = "a" + 1
    ///    |
    ///    = tip: use interpolation "...{x}" or str(x)
    /// ```
    pub fn render(&self, source: Option<&str>) -> String {
        let color = std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        let (red, blue, bold, dim, reset) = if color {
            ("\x1b[31;1m", "\x1b[34;1m", "\x1b[1m", "\x1b[2m", "\x1b[0m")
        } else {
            ("", "", "", "", "")
        };
        let mut out = format!("{red}error[{}]{reset}{bold}: {}{reset}\n", self.kind, self.message);
        let file = self.file.as_deref().unwrap_or("<input>");
        if self.line > 0 {
            out.push_str(&format!("  {blue}-->{reset} {}:{}\n", file, self.line));
            if let Some(src) = source {
                if let Some(text) = src.lines().nth(self.line as usize - 1) {
                    let num = self.line.to_string();
                    let pad = " ".repeat(num.len());
                    out.push_str(&format!(" {pad} {blue}|{reset}\n"));
                    out.push_str(&format!(" {blue}{num} |{reset} {}\n", text));
                    out.push_str(&format!(" {pad} {blue}|{reset}\n"));
                }
            }
        }
        for t in &self.trace {
            out.push_str(&format!("   {dim}= {}{reset}\n", t));
        }
        if let Some(h) = &self.hint {
            out.push_str(&format!("   {blue}= tip:{reset} {}\n", h));
        }
        out
    }
}

pub type CResult<T> = Result<T, KorrError>;

/// Levenshtein distance, used for "did you mean ...?" suggestions.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

pub fn suggest<'a>(name: &str, candidates: impl Iterator<Item = &'a str>) -> Option<String> {
    let max = if name.len() <= 3 { 1 } else { 2 };
    candidates
        .filter(|c| *c != name && !c.starts_with("__"))
        .map(|c| (edit_distance(name, c), c))
        .filter(|(d, _)| *d <= max)
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c.to_string())
}

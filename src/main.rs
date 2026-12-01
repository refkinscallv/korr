//! Korr: a programming language for web backends, full-stack websites and
//! command-line tools.
//!
//! Source layout (see docs/internals for the full tour):
//!
//! * `syntax`   source text to tokens to a syntax tree
//! * `compiler` name resolution, then the syntax tree to bytecode
//! * `runtime`  the virtual machine, values and runtime services
//! * `stdlib`   built-in functions and modules
//! * `tools`    the package manager and `korr setup`
//! * `cli`      the `korr` command

// mimalloc instead of the system allocator (see `fast-alloc` in Cargo.toml).
#[cfg(feature = "fast-alloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod cli;
mod compiler;
mod error;
mod runtime;
mod stdlib;
mod syntax;
mod tools;

use std::io::Write;

fn main() {
    // Run on a thread with a large stack so deep (but bounded) recursion in
    // Korr programs never overflows the native stack.
    let child = std::thread::Builder::new()
        .name("korr".into())
        .stack_size(512 * 1024 * 1024)
        .spawn(cli::run)
        .expect("failed to start interpreter thread");
    let code = child.join().unwrap_or(101);
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}

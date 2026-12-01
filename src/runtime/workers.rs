//! Server workers: `app.listen(port, { workers: n })` serves requests on `n`
//! threads at once.
//!
//! Korr values use `Rc` and `RefCell`, which are not thread-safe, and the Rust
//! compiler refuses to send them to another thread. So workers share nothing:
//! each one is a thread with its own interpreter that runs the whole program
//! again (functions, routes, database connections), like gunicorn or Node.js
//! cluster workers. Only two things cross threads, both plain data: the
//! program's source text (`ProgramSpec`) and a handle to the listening socket.
//! There is no shared mutable state, so there can be no data races.
//!
//! The main thread runs the program first, up to `app.listen`, and only then
//! starts the other workers. One-time setup before `listen` (migrations, for
//! example) has therefore finished before any worker starts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Arc;

use crate::runtime::interp::Interp;

/// Everything needed to run the same program again on another thread.
pub struct ProgramSpec {
    pub src: String,
    pub file: String,
    pub args: Vec<String>,
    /// The files of a `korr build` bundle, when running from one.
    pub bundle: Option<HashMap<String, String>>,
}

struct WorkerCtx {
    id: usize,
    /// The shared socket, taken by the worker's `app.listen`.
    listener: Option<TcpListener>,
}

thread_local! {
    static WORKER: RefCell<Option<WorkerCtx>> = const { RefCell::new(None) };
}

/// Upper limit for `workers`, so a typo cannot start thousands of threads.
pub const MAX_WORKERS: usize = 256;

/// 0 on the main thread, 1, 2, ... on the other workers.
pub fn worker_id() -> usize {
    WORKER.with(|w| w.borrow().as_ref().map_or(0, |c| c.id))
}

/// The shared socket, if this thread is a worker whose `app.listen` has not
/// run yet.
pub fn take_listener() -> Option<TcpListener> {
    WORKER.with(|w| w.borrow_mut().as_mut().and_then(|c| c.listener.take()))
}

/// The number of CPU threads, for `workers: "auto"`.
pub fn auto_workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(MAX_WORKERS)
}

/// Starts worker `id`: a new thread that runs the program again and serves
/// requests from `listener` when it reaches `app.listen`.
pub fn spawn(spec: Arc<ProgramSpec>, id: usize, listener: TcpListener) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name(format!("korr-worker-{id}"))
        // Like the main thread: room for deep (but bounded) recursion.
        .stack_size(256 * 1024 * 1024)
        .spawn(move || {
            WORKER.with(|w| *w.borrow_mut() = Some(WorkerCtx { id, listener: Some(listener) }));
            let mut it = Interp::new(spec.args.clone());
            if let Some(files) = &spec.bundle {
                it.bundle = Some(Rc::new(files.clone()));
            }
            it.program = Some(spec.clone());
            match it.run_main(&spec.src, &spec.file) {
                Ok(_) => {
                    if take_listener().is_some() {
                        eprintln!("korr: worker {id} finished without reaching app.listen; it serves no requests");
                    }
                }
                Err(e) => {
                    eprintln!("korr: worker {id} stopped because of an error:");
                    crate::cli::report(&it, &e);
                }
            }
        })
        .map(|_| ())
}

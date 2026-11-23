//! Where background work runs.
//!
//! Provider calls are spawned as abortable tasks. Inside an async shell
//! (Tauri) there is already a Tokio runtime and tasks go onto it. A shell
//! with its own event loop has none, so the first call from outside a
//! runtime starts a small one that lives for the rest of the process.

use std::future::Future;
use std::sync::OnceLock;

pub use tokio::task::JoinHandle;

fn fallback() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("byron-app")
            .build()
            .expect("failed to start the byron-app runtime")
    })
}

/// A handle to the runtime in scope, or to the process-wide fallback.
pub fn handle() -> tokio::runtime::Handle {
    tokio::runtime::Handle::try_current().unwrap_or_else(|_| fallback().handle().clone())
}

/// Spawn an abortable task.
pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    handle().spawn(future)
}

/// Run a future to completion from a thread that is not inside a runtime
/// (a native shell's worker thread). Panics if called from async code.
pub fn block_on<F: Future>(future: F) -> F::Output {
    fallback().block_on(future)
}

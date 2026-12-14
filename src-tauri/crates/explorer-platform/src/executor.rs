//! The executor that runs platform blocking work (#2024).
//!
//! Filesystem workers (`files::worker`, `files::batch`) and other blocking
//! services hand their jobs to one process-wide Tokio runtime's blocking pool,
//! never to whichever runtime the caller happens to be inside: a worker owns
//! its captures until it finishes, so a caller that drops (or shuts down) its
//! own runtime must not be able to wait on, or cut short, platform work.
//!
//! A shell names that runtime once with [`install`], before any platform
//! work. The resolver is called lazily, on the first job, so installing does
//! not start any runtime threads. The Tauri app installs Tauri's global
//! runtime, keeping exactly the pool `tauri::async_runtime::spawn_blocking`
//! used before these workers moved here. Without an installed resolver (tests,
//! or a shell without a Tokio runtime of its own) the platform creates its own
//! runtime on first use, as `tauri::async_runtime` does for itself.
use std::sync::OnceLock;
use tokio::{
    runtime::{Handle, Runtime},
    task::JoinHandle,
};

static RESOLVER: OnceLock<fn() -> Handle> = OnceLock::new();
static RESOLVED: OnceLock<Handle> = OnceLock::new();
static OWNED: OnceLock<Runtime> = OnceLock::new();

/// Route platform blocking work onto the runtime `resolve` returns, called
/// once on first use. Only the first call takes effect; returns whether this
/// call installed the resolver.
pub fn install(resolve: fn() -> Handle) -> bool {
    RESOLVER.set(resolve).is_ok()
}

pub(crate) fn handle() -> Handle {
    RESOLVED
        .get_or_init(|| match RESOLVER.get() {
            Some(resolve) => resolve(),
            None => owned().handle().clone(),
        })
        .clone()
}

fn owned() -> &'static Runtime {
    OWNED.get_or_init(|| Runtime::new().expect("create the platform blocking runtime"))
}

/// Run `work` on the blocking pool. Awaiting the handle yields its result, or a
/// `JoinError` when the job panicked or its runtime shut down.
pub fn spawn_blocking<F, R>(work: F) -> JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    handle().spawn_blocking(work)
}

/// Run `future` on the same runtime (Tauri's, once installed), as
/// `tauri::async_runtime::spawn` did for work that moved here (#2036).
pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    handle().spawn(future)
}

/// Drive `future` to completion from synchronous test code on the platform
/// runtime (never from inside another runtime's worker).
#[cfg(any(test, feature = "test-support"))]
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    handle().block_on(future)
}

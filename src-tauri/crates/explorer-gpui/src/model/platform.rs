//! The shell's runtime for `explorer-platform` work (#2022, #2028).
//!
//! The platform's async services (trash, delete, restore, the Recycle Bin
//! listing, drives and the Linux volume monitor) run on Tokio, and its
//! blocking jobs go through `explorer_platform::executor::spawn_blocking`.
//! This module owns the one multi-thread runtime both use: [`install`]
//! names it to the platform executor, and the futures returned here resolve
//! on any executor, GPUI's included.
//!
//! Blocking filesystem work (listings, existence probes) belongs on this
//! runtime's blocking pool rather than GPUI's background executor: GPUI's
//! pool has a fixed thread count, so a listing stuck on a hung NFS or sshfs
//! mount would hold one of its threads for good. Tokio's blocking pool grows
//! instead (`docs/lessons/2022-gpui-watcher-refresh-cadence.md`).

use std::future::Future;
use std::sync::LazyLock;

use tokio::runtime::{Builder, Handle, Runtime};
use tokio::task::JoinHandle;

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("explorer-platform")
        .enable_all()
        .build()
        .expect("create the platform runtime")
});

fn handle() -> Handle {
    RUNTIME.handle().clone()
}

/// Routes the platform's blocking work onto this runtime. Call once, before
/// any platform work (the app does it at startup; every entry point here
/// calls it too, so the order cannot go wrong).
pub fn install() {
    let _ = explorer_platform::executor::install(handle);
}

/// Runs `future` on the platform runtime. The returned future can be awaited
/// from any executor and yields the output (a panic resumes in the caller).
pub fn spawn<F>(future: F) -> impl Future<Output = F::Output> + Send + 'static
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    install();
    join(RUNTIME.spawn(future))
}

/// Runs `future` on the platform runtime as its own task and reports a panic
/// as an error instead of resuming it: a file mutation whose worker panicked
/// must still settle its history reservation (`model::mutations`).
pub fn spawn_supervised<F>(future: F) -> impl Future<Output = Result<F::Output, String>> + Send
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    install();
    let task = RUNTIME.spawn(future);
    async move { task.await.map_err(|error| error.to_string()) }
}

/// Runs `future` on the platform runtime without waiting for it (the Linux
/// volume monitor's registrations).
pub fn spawn_detached(future: std::pin::Pin<Box<dyn Future<Output = ()> + Send>>) {
    install();
    drop(RUNTIME.spawn(future));
}

/// Runs `work` on the platform's blocking pool.
pub fn spawn_blocking<R, F>(work: F) -> impl Future<Output = R> + Send + 'static
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    install();
    join(explorer_platform::executor::spawn_blocking(work))
}

async fn join<T>(task: JoinHandle<T>) -> T {
    match task.await {
        Ok(value) => value,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => panic!("platform runtime stopped: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// A probe stuck on a hung mount must not stop the next one: more jobs
    /// than GPUI's background pool has threads stay blocked, and a later
    /// job still runs.
    #[test]
    fn blocked_jobs_never_starve_later_ones() {
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = std::sync::Arc::new(std::sync::Mutex::new(release_rx));
        let stuck = std::thread::available_parallelism().map_or(8, |n| n.get()) * 2 + 4;
        let blocked: Vec<_> = (0..stuck)
            .map(|_| {
                let release = release_rx.clone();
                spawn_blocking(move || {
                    let _ = release
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(20));
                })
            })
            .collect();
        let (done_tx, done_rx) = mpsc::channel();
        let later = spawn_blocking(move || done_tx.send(()).unwrap());
        std::thread::spawn(move || futures::executor::block_on(later));
        assert!(
            done_rx.recv_timeout(Duration::from_secs(10)).is_ok(),
            "a later job ran while {stuck} earlier ones were blocked"
        );
        drop(release_tx);
        for job in blocked {
            futures::executor::block_on(job);
        }
    }

    #[test]
    fn spawned_futures_run_with_a_tokio_context_and_return_their_output() {
        let value = futures::executor::block_on(spawn(async {
            tokio::time::sleep(Duration::from_millis(1)).await;
            7
        }));
        assert_eq!(value, 7);
    }
}

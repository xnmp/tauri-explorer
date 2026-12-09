//! Git network operations (fetch, pull, remote-branch delete) over the shared
//! `explorer_platform::git_actions`, which runs them cancellably under a
//! caller-chosen id (#528, ADR 0006, #2089).
//!
//! Ids come from one shell-wide counter and are never reused: the platform's
//! registry cannot tell a cancel that arrives after its operation ended from
//! one that arrives before the next operation registers, so a reused id
//! could cancel an unrelated operation.

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};

use explorer_platform::git_actions;
pub use explorer_platform::git_actions::GitNetworkPhaseEvent;

use crate::model::git_graph_ops::GitUndoAction;
use crate::model::platform;

static NEXT_TASK_ID: AtomicU64 = AtomicU64::new(1);

/// A cancellation id no earlier operation of this process used.
pub fn next_task_id() -> u64 {
    NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed)
}

/// Fetches every remote of `root`, pruning (`git_actions::git_fetch`).
pub fn fetch(root: String, task_id: u64) -> impl Future<Output = Result<(), String>> {
    let work = platform::spawn(git_actions::git_fetch(root, task_id));
    async move { work.await.map_err(|e| e.to_string()) }
}

/// Fast-forward pull of the checked-out branch (`git_actions::git_pull`).
/// `on_phase` hears the non-cancellable fast-forward phase from the worker
/// thread; when it returns an error the pull stops before HEAD moves.
pub fn pull<F>(
    root: String,
    task_id: u64,
    on_phase: F,
) -> impl Future<Output = Result<Option<GitUndoAction>, String>>
where
    F: FnOnce(GitNetworkPhaseEvent) -> Result<(), String> + Send + 'static,
{
    let work = platform::spawn(git_actions::git_pull(root, task_id, on_phase));
    async move { work.await.map_err(|e| e.to_string()) }
}

/// Deletes `branch` on `remote` (`git push <remote> --delete <branch>`).
pub fn delete_remote_branch(
    root: String,
    remote: String,
    branch: String,
    task_id: u64,
) -> impl Future<Output = Result<(), String>> {
    let work = platform::spawn(git_actions::git_delete_remote_branch(
        root, remote, branch, task_id,
    ));
    async move { work.await.map_err(|e| e.to_string()) }
}

/// Asks the operation registered under `task_id` to stop.
pub fn cancel(task_id: u64) -> impl Future<Output = ()> {
    let work = platform::spawn(git_actions::cancel_git_network_operation(task_id));
    async move {
        let _ = work.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_ids_are_never_reused_across_threads() {
        let ids: Vec<u64> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| s.spawn(|| (0..200).map(|_| next_task_id()).collect::<Vec<_>>()))
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().unwrap())
                .collect()
        });
        let unique: std::collections::HashSet<_> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len());
        assert!(!unique.contains(&0), "0 is never handed out");
    }
}

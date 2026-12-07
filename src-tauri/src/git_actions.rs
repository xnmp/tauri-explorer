//! Git *mutating* action commands for the commit-graph tab (checkout, branch
//! and tag edits, cherry-pick, revert, merge, rebase, reset, stash, undo,
//! fetch/pull/remote delete, local-branch sync).
//!
//! The operations, their cancellable network registry and the pull phase
//! boundary live in the platform crate (`explorer_platform::git_actions`,
//! #2042). These Tauri commands forward to the platform functions of the same
//! name; `git_pull` adapts its IPC phase channel to the platform's phase sink.

use tauri::ipc::Channel;

use crate::error::AppError;
use explorer_platform::git_actions as platform;
pub use platform::{
    GitNetworkPhaseEvent, GitUndoAction, HeadMoveOperation, SyncLocalBranchesResult,
};

#[tauri::command]
pub async fn cancel_git_network_operation(task_id: u64) -> Result<(), AppError> {
    platform::cancel_git_network_operation(task_id).await
}

/// Checkout a branch (attached HEAD) or a commit OID (detached HEAD).
#[tauri::command]
pub async fn git_checkout(repo_path: String, target: String) -> Result<(), AppError> {
    platform::git_checkout(repo_path, target).await
}

/// Create a branch `name` at `oid`. When `checkout` is true, switch to it.
#[tauri::command]
pub async fn git_create_branch(
    repo_path: String,
    name: String,
    oid: String,
    checkout: bool,
) -> Result<(), AppError> {
    platform::git_create_branch(repo_path, name, oid, checkout).await
}

/// Create a lightweight tag `name` at `oid`.
#[tauri::command]
pub async fn git_create_tag(repo_path: String, name: String, oid: String) -> Result<(), AppError> {
    platform::git_create_tag(repo_path, name, oid).await
}

/// Cherry-pick `oid` onto the current branch.
#[tauri::command]
pub async fn git_cherry_pick(repo_path: String, oid: String) -> Result<(), AppError> {
    platform::git_cherry_pick(repo_path, oid).await
}

/// Revert `oid` on the current branch (no editor).
#[tauri::command]
pub async fn git_revert(repo_path: String, oid: String) -> Result<(), AppError> {
    platform::git_revert(repo_path, oid).await
}

/// Merge `target` (branch or OID) into the current branch (no editor).
#[tauri::command]
pub async fn git_merge(
    repo_path: String,
    target: String,
) -> Result<Option<GitUndoAction>, AppError> {
    platform::git_merge(repo_path, target).await
}

/// Rebase the current branch onto `oid`.
#[tauri::command]
pub async fn git_rebase(repo_path: String, oid: String) -> Result<(), AppError> {
    platform::git_rebase(repo_path, oid).await
}

/// Apply a named stash without dropping it from the stash list.
#[tauri::command]
pub async fn git_stash_apply(repo_path: String, stash: String) -> Result<(), AppError> {
    platform::git_stash_apply(repo_path, stash).await
}

/// Apply a named stash and remove it only after a successful apply.
#[tauri::command]
pub async fn git_stash_pop(repo_path: String, stash: String) -> Result<(), AppError> {
    platform::git_stash_pop(repo_path, stash).await
}

/// Reset the current branch to `oid`. `mode` is `soft` | `mixed` | `hard`.
#[tauri::command]
pub async fn git_reset(repo_path: String, oid: String, mode: String) -> Result<(), AppError> {
    platform::git_reset(repo_path, oid, mode).await
}

/// Abort an in-progress merge, restoring the pre-merge working tree/index.
#[tauri::command]
pub async fn git_merge_abort(repo_path: String) -> Result<(), AppError> {
    platform::git_merge_abort(repo_path).await
}

/// Abort an in-progress rebase, returning to the original branch state.
#[tauri::command]
pub async fn git_rebase_abort(repo_path: String) -> Result<(), AppError> {
    platform::git_rebase_abort(repo_path).await
}

/// Continue an in-progress rebase after conflicts have been resolved and
/// staged, without opening an editor.
#[tauri::command]
pub async fn git_rebase_continue(repo_path: String) -> Result<(), AppError> {
    platform::git_rebase_continue(repo_path).await
}

/// Abort an in-progress cherry-pick sequence.
#[tauri::command]
pub async fn git_cherry_pick_abort(repo_path: String) -> Result<(), AppError> {
    platform::git_cherry_pick_abort(repo_path).await
}

/// Abort an in-progress revert sequence.
#[tauri::command]
pub async fn git_revert_abort(repo_path: String) -> Result<(), AppError> {
    platform::git_revert_abort(repo_path).await
}

/// Fetch from every eligible remote, pruning deleted remote branches (#370).
#[tauri::command]
pub async fn git_fetch(repo_path: String, task_id: u64) -> Result<(), AppError> {
    platform::git_fetch(repo_path, task_id).await
}

/// Fast-forward pull on the current branch (#377). `on_phase` receives the
/// transition out of the cancellable network phase before HEAD can move.
#[tauri::command]
pub async fn git_pull(
    repo_path: String,
    task_id: u64,
    on_phase: Channel<GitNetworkPhaseEvent>,
) -> Result<Option<GitUndoAction>, AppError> {
    platform::git_pull(repo_path, task_id, phase_sink(on_phase)).await
}

/// The platform's pull phase sink over an IPC channel: a delivery failure is
/// returned as the channel's own error text, which the platform reports
/// before refusing to fast-forward.
fn phase_sink(
    channel: Channel<GitNetworkPhaseEvent>,
) -> impl FnOnce(GitNetworkPhaseEvent) -> Result<(), String> + Send + 'static {
    move |event| channel.send(event).map_err(|error| error.to_string())
}

/// How many commits `name`'s upstream has that the local branch lacks
/// (#377): 0 = up to date or ahead; None = no upstream configured.
#[tauri::command]
pub async fn git_branch_behind_upstream(
    repo_path: String,
    name: String,
) -> Result<Option<usize>, AppError> {
    platform::git_branch_behind_upstream(repo_path, name).await
}

/// Delete a local branch (#371); `force` uses `-D`.
#[tauri::command]
pub async fn git_delete_branch(
    repo_path: String,
    name: String,
    force: bool,
) -> Result<GitUndoAction, AppError> {
    platform::git_delete_branch(repo_path, name, force).await
}

/// Delete a local tag and return the exact commit needed to recreate it.
#[tauri::command]
pub async fn git_delete_tag(repo_path: String, name: String) -> Result<GitUndoAction, AppError> {
    platform::git_delete_tag(repo_path, name).await
}

/// Rename a local branch and capture the ref state required to rename it back.
#[tauri::command]
pub async fn git_rename_branch(
    repo_path: String,
    old_name: String,
    new_name: String,
) -> Result<GitUndoAction, AppError> {
    platform::git_rename_branch(repo_path, old_name, new_name).await
}

/// Re-verify a recorded mutation and apply its inverse as one backend action.
#[tauri::command]
pub async fn git_undo(repo_path: String, action: GitUndoAction) -> Result<(), AppError> {
    platform::git_undo(repo_path, action).await
}

/// Delete a branch on a remote (#371): `git push <remote> --delete <name>`.
#[tauri::command]
pub async fn git_delete_remote_branch(
    repo_path: String,
    remote: String,
    name: String,
    task_id: u64,
) -> Result<(), AppError> {
    platform::git_delete_remote_branch(repo_path, remote, name, task_id).await
}

/// Checkout a remote-tracking branch as a local one (#432).
#[tauri::command]
pub async fn git_checkout_tracking(
    repo_path: String,
    remote: String,
    name: String,
) -> Result<(), AppError> {
    platform::git_checkout_tracking(repo_path, remote, name).await
}

/// Fast-forward every local branch strictly behind its upstream (#432).
#[tauri::command]
pub async fn git_sync_local_branches(
    repo_path: String,
) -> Result<SyncLocalBranchesResult, AppError> {
    platform::git_sync_local_branches(repo_path).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn phase(task_id: u64) -> GitNetworkPhaseEvent {
        GitNetworkPhaseEvent {
            task_id,
            cancellable: false,
        }
    }

    /// A channel that cannot deliver makes the sink fail, so the platform
    /// refuses to fast-forward (`git_actions::tests` covers that refusal).
    #[test]
    fn pull_phase_sink_reports_an_undeliverable_channel() {
        let broken: Channel<GitNetworkPhaseEvent> = Channel::new(|_| {
            Err(
                std::io::Error::new(std::io::ErrorKind::BrokenPipe, "phase receiver unavailable")
                    .into(),
            )
        });
        let error = phase_sink(broken)(phase(528_002)).unwrap_err();
        assert!(error.contains("phase receiver unavailable"), "{error}");
    }

    #[test]
    fn pull_phase_sink_delivers_the_phase_event() {
        let received: Arc<Mutex<Option<GitNetworkPhaseEvent>>> = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&received);
        let channel: Channel<GitNetworkPhaseEvent> = Channel::new(move |body| {
            *slot.lock().unwrap() = Some(body.deserialize()?);
            Ok(())
        });
        phase_sink(channel)(phase(528_003)).unwrap();
        let delivered = received.lock().unwrap().clone().unwrap();
        assert_eq!(delivered.task_id, 528_003);
        assert!(!delivered.cancellable);
    }
}

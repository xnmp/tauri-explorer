//! Git *history* commands for the commit-graph tab (#57).
//!
//! The history reads live in `explorer_platform::git_history` and their
//! cancellable async service in `explorer_platform::git_log` (#2022, #2042);
//! these Tauri commands forward to the platform functions of the same name.

use crate::error::AppError;
use explorer_platform::git_log as platform;
pub use platform::*;

/// Branch → creator map for the branch-filter popover's author filter (#376),
/// cached per repo and invalidated when any branch tip moves (#431).
#[tauri::command]
pub async fn git_branch_authors(repo_path: String) -> Result<Vec<BranchAuthor>, AppError> {
    platform::git_branch_authors(repo_path).await
}

/// Return a page of commit history in topological order, with refs decoration.
#[tauri::command]
pub async fn git_log(
    repo_path: String,
    options: Option<GitLogOptions>,
) -> Result<GitLogPage, AppError> {
    platform::git_log(repo_path, options).await
}

/// Return all branches (local + remote), tags, and HEAD for a repo.
#[tauri::command]
pub async fn git_refs(repo_path: String) -> Result<GitRefs, AppError> {
    platform::git_refs(repo_path).await
}

/// Read the common ancestor from full repository history, never a loaded page.
#[tauri::command]
pub async fn git_merge_base(
    repo_path: String,
    first_ref: String,
    second_ref: String,
) -> Result<Option<String>, AppError> {
    platform::git_merge_base(repo_path, first_ref, second_ref).await
}

/// Files changed by `oid` relative to its first parent (root commits diff
/// against the empty tree). Powers the graph's commit-detail panel (#58).
#[tauri::command]
pub async fn git_commit_files(repo_path: String, oid: String) -> Result<Vec<CommitFile>, AppError> {
    platform::git_commit_files(repo_path, oid).await
}

/// Unified diff of a single file in `oid` relative to its first parent (#221).
#[tauri::command]
pub async fn git_commit_file_diff(
    repo_path: String,
    oid: String,
    file_path: String,
) -> Result<String, AppError> {
    platform::git_commit_file_diff(repo_path, oid, file_path).await
}

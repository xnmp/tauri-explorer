//! GitHub PR badges, failed-check logs and PR mutations for the git graph.
//!
//! The PR reads, the `gh` mutations, their caches and admission live in the
//! platform crate (`explorer_platform::github`, #2089). These Tauri commands
//! forward to the platform functions of the same name.

use crate::error::AppError;
use explorer_platform::github as platform;
use platform::{FailedCiCheck, FailedCiCheckLog, PrAction, PrContext, PrInfo};

/// List failed GitHub Actions checks on an open PR with `gh`.
#[tauri::command]
pub async fn git_failed_ci_checks(
    repo_root: String,
    pr_number: u64,
) -> Result<Vec<FailedCiCheck>, AppError> {
    platform::git_failed_ci_checks(repo_root, pr_number).await
}

/// Return the failed output for one Actions job via the GitHub CLI.
#[tauri::command]
pub async fn git_failed_ci_check_log(
    repo_root: String,
    check: FailedCiCheck,
) -> Result<FailedCiCheckLog, AppError> {
    platform::git_failed_ci_check_log(repo_root, check).await
}

#[tauri::command]
pub async fn git_issues_url(repo_root: String) -> Result<Option<String>, AppError> {
    platform::git_issues_url(repo_root).await
}

/// Open PRs for the repo at `repo_root`; degrades to an empty list.
#[tauri::command]
pub async fn git_open_prs(repo_root: String) -> Result<Vec<PrInfo>, AppError> {
    platform::git_open_prs(repo_root).await
}

/// Run a confirmed GitHub PR mutation through `gh` (ADR 0005, ADR 0006).
#[tauri::command]
pub async fn git_pr_action(repo_root: String, request: PrAction) -> Result<String, AppError> {
    platform::git_pr_action(repo_root, request).await
}

/// Repository identity the create dialog displays and the backend rechecks.
#[tauri::command]
pub async fn git_pr_context(repo_root: String) -> Result<PrContext, AppError> {
    platform::git_pr_context(repo_root).await
}

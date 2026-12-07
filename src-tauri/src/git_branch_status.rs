//! The commit graph's trunk-aware branch badges (#1081). Classification, its
//! bounds and the per-repository cache live in
//! `explorer_platform::git_branch_status` (#2042); this Tauri command forwards
//! to the platform function of the same name.

use crate::error::AppError;
use explorer_platform::git_branch_status as platform;
pub use platform::{
    classify_branches, BranchStatus, BranchStatusEntry, BranchStatuses, ClassifyLimits,
    DEFAULT_LIMITS,
};

/// Merged / squash-merged / stale status per branch for the graph's badges.
#[tauri::command]
pub async fn git_branch_statuses(repo_path: String) -> Result<BranchStatuses, AppError> {
    platform::git_branch_statuses(repo_path).await
}

//! OS-owned "last opened" records (#1526) for the Details "Date opened"
//! column. The sources and their merge are the platform crate's
//! (`explorer_platform::os_recent`).
use crate::error::AppError;
use std::collections::HashMap;

/// When the OS last saw each path opened (epoch ms), keyed by the requested
/// path string. Paths with no OS record are omitted. The frontend skips this
/// call entirely when the user disables OS sources.
#[tauri::command]
pub async fn os_opened_times(paths: Vec<String>) -> Result<HashMap<String, i64>, AppError> {
    explorer_platform::os_recent::opened_times(paths).await
}

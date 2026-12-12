//! Tauri commands for the config files, user themes and layouts. The
//! persistence itself lives in `explorer_platform::config` (#2044).

use crate::error::AppError;
use explorer_platform::config as platform;
pub(crate) use explorer_platform::config::{config_dir, list_user_themes_in, UserLayoutFile};

/// Read a JSON config file. Returns the raw JSON string.
/// Returns empty string if file doesn't exist (not an error).
#[tauri::command]
pub async fn read_config_file(filename: String) -> Result<String, AppError> {
    platform::read_config_file(filename).await
}

/// Write a user theme CSS file into `<config>/themes/` atomically (#203).
#[tauri::command]
pub async fn write_theme_file(filename: String, data: String) -> Result<(), AppError> {
    platform::write_theme_file(filename, data).await
}

/// Write a JSON config file. Creates or overwrites the file atomically.
#[tauri::command]
pub async fn write_config_file(filename: String, data: String) -> Result<(), AppError> {
    platform::write_config_file(filename, data).await
}

/// Apply only the keys a window changed to a JSON config object, re-reading
/// the file first, and return the file's resulting text (#2093).
#[tauri::command]
pub async fn merge_config_file(
    filename: String,
    changes: explorer_platform::config_merge::ConfigChanges,
) -> Result<String, AppError> {
    platform::merge_config_file(filename, changes).await
}

/// List user layout CSS files from `<config>/layouts/` (#1306). Returns an
/// empty list when the folder does not exist.
#[tauri::command]
pub async fn list_user_layouts() -> Result<Vec<UserLayoutFile>, AppError> {
    platform::list_user_layouts().await
}

/// Create `<config>/layouts/` if needed and return its absolute path, for
/// the "Open layouts folder" action (#1306).
#[tauri::command]
pub async fn ensure_layouts_dir() -> Result<String, AppError> {
    platform::ensure_layouts_dir().await
}

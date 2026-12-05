//! External application launching commands. Default-application resolution
//! (including Linux's extension-based handler lookup that avoids xdg-open's
//! content sniffing), editors, image viewers and terminals are the platform
//! crate's (`explorer_platform::files::external_apps`).
use crate::error::AppError;
use explorer_platform::files::external_apps as platform;

/// Open a file at a specific line number using the default app if it supports
/// line numbers, otherwise fall back to a plain open.
#[tauri::command]
pub async fn open_file_at_line(path: String, line: u32) -> Result<(), AppError> {
    platform::open_file_at_line(path, line).await
}

/// Open a file with the system's default application.
#[tauri::command]
pub async fn open_file(path: String) -> Result<(), AppError> {
    platform::open_file(path).await
}

/// Open a file with a specified application.
#[tauri::command]
pub async fn open_file_with(path: String, app: String) -> Result<(), AppError> {
    platform::open_file_with(path, app).await
}

/// Open an image file, passing all sibling images in the same directory
/// so that viewers like imv can navigate between them with arrow keys.
#[tauri::command]
pub async fn open_image_with_siblings(path: String) -> Result<(), AppError> {
    platform::open_image_with_siblings(path).await
}

/// Open a terminal at a directory path.
/// If `terminal` is non-empty, use that command; otherwise auto-detect.
#[tauri::command]
pub async fn open_in_terminal(path: String, terminal: Option<String>) -> Result<(), AppError> {
    platform::open_in_terminal(path, terminal).await
}

/// The installed subset of known terminal emulators, for the settings UI.
#[tauri::command]
pub async fn list_installed_terminals() -> Result<Vec<String>, AppError> {
    platform::list_installed_terminals().await
}

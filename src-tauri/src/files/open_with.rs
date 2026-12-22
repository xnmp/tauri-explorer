//! "Open with" commands. Application discovery and launching are the platform
//! crate's (`explorer_platform::files::open_with`).
use crate::error::AppError;
use explorer_platform::files::open_with as platform;
pub use platform::OpenWithApplication;

#[tauri::command]
pub async fn list_open_with_applications(
    path: String,
) -> Result<Vec<OpenWithApplication>, AppError> {
    platform::list_open_with_applications(path).await
}

/// Windows' own chooser, modal to the calling window.
#[tauri::command]
pub async fn show_open_with_dialog(window: tauri::Window, path: String) -> Result<(), AppError> {
    #[cfg(target_os = "windows")]
    let owner = window
        .hwnd()
        .map_err(|error| AppError::Other(error.to_string()))?
        .0 as isize;
    #[cfg(not(target_os = "windows"))]
    let owner = {
        let _ = window;
        0
    };
    platform::show_open_with_dialog(path, owner).await
}

#[tauri::command]
pub async fn open_file_with_application(
    path: String,
    application_id: String,
) -> Result<(), AppError> {
    platform::open_file_with_application(path, application_id).await
}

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

#[tauri::command]
pub async fn open_file_with_application(
    path: String,
    application_id: String,
) -> Result<(), AppError> {
    platform::open_file_with_application(path, application_id).await
}

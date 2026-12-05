//! Drive and volume commands. Discovery, classification and Linux mounting are
//! the platform crate's (`explorer_platform::files::drives`).
pub use explorer_platform::files::drives::*;

use crate::error::AppError;

#[tauri::command]
pub async fn list_drives() -> Result<Vec<Drive>, AppError> {
    list().await
}

/// Whether drive changes are pushed as `drives-changed` events right now. The
/// frontend polls `list_drives` only as a slow backstop while this is true.
/// Only Linux has a push source (the UDisks2 subscription); elsewhere, and on
/// Linux without a system bus or UDisks, discovery relies on polling.
#[tauri::command]
pub async fn drive_updates_live() -> Result<bool, AppError> {
    Ok(updates_live())
}

#[tauri::command]
pub async fn mount_drive(device_id: String) -> Result<String, AppError> {
    mount(device_id).await
}

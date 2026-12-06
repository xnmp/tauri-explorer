//! App-owned file open history (#1525) backing the Details "Date opened"
//! column. The store lives in `explorer_platform::open_history` (#2040).

use crate::error::AppError;
use explorer_platform::open_history as platform;

#[tauri::command]
pub async fn read_open_history() -> Result<String, AppError> {
    platform::read_open_history().await
}

#[tauri::command]
pub async fn write_open_history(data: String) -> Result<(), AppError> {
    platform::write_open_history(data).await
}

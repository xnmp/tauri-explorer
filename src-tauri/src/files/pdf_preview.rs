//! PDF preview commands. The bounded byte transport and the link check live in
//! the platform crate (`explorer_platform::files::pdf_preview`, #2046), shared
//! with the native shell; rendering stays in the WebView worker.
use crate::error::AppError;
use explorer_platform::files::pdf_preview as platform;

#[tauri::command]
pub async fn open_pdf_link(url: String) -> Result<(), AppError> {
    platform::open_pdf_link(url).await
}

/// Raw bytes over IPC (no JSON array), as before the move.
#[tauri::command]
pub async fn read_pdf_bytes(path: String) -> Result<tauri::ipc::Response, AppError> {
    platform::read_pdf_bytes(path)
        .await
        .map(tauri::ipc::Response::new)
}

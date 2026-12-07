//! Tauri command for immutable image crop capture; source verification,
//! capture and [`SavePlan`] execution live in
//! `explorer_platform::files::image_crop` (#2043, #2079).
use crate::error::AppError;
pub(crate) use explorer_platform::files::image_crop::{
    capture, execute, Capture, SavePlan, SaveRequest,
};
use std::path::PathBuf;

#[tauri::command]
pub(crate) async fn capture_image_crop(
    window: tauri::Window,
    session_id: String,
    path: String,
) -> Result<Capture, AppError> {
    let path = crate::wire_path::native_text(&path)?.into_owned();
    let owner = crate::renderer_owner::acquire_owner(&window, &session_id)?;
    super::worker::run_blocking_owned(owner, move || capture(PathBuf::from(path))).await
}

//! Video codec probing and save-a-copy commands. The cores live in the
//! platform crate (`explorer_platform::files::video_info`, #2046), shared with
//! the native shell; these are the thin Tauri wrappers.
use crate::error::AppError;
use explorer_platform::files::video_info as platform;
pub use platform::VideoCodecInfo;

#[tauri::command]
pub async fn probe_video_codec(path: String) -> VideoCodecInfo {
    platform::probe_video_codec(path).await
}

/// See `explorer_platform::files::video_info::save_file_copy` (#1588): the
/// source is never modified, whatever spelling the destination uses.
#[tauri::command]
pub async fn save_file_copy(source: String, destination: String) -> Result<(), AppError> {
    platform::save_file_copy(source, destination).await
}

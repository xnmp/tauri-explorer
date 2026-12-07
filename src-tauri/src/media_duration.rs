//! Video playback length for the Details view's Length column (#995). The
//! container parsers and the ffmpeg fallback live in
//! `explorer_platform::media_duration` (#2040).

use crate::error::AppError;
use explorer_platform::media_duration as platform;

/// Playback length in seconds for each path, in order (`null` when unreadable).
#[tauri::command]
pub async fn get_media_durations(paths: Vec<String>) -> Result<Vec<Option<f64>>, AppError> {
    platform::get_media_durations(paths).await
}

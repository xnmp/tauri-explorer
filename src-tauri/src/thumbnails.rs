//! Thumbnail commands. Generation, caching, the decode gate and ffmpeg
//! discovery live in the platform crate (`explorer_platform::thumbnails`).
use crate::error::AppError;
use explorer_platform::thumbnails as platform;
pub use platform::FolderPreview;
pub(crate) use platform::{check_image_file_size, decode_limits, ffmpeg_path, is_supported_video};

pub(crate) mod preview_rendition;

/// Get thumbnail as base64-encoded data URI.
/// More efficient for small thumbnails as it avoids file I/O.
#[tauri::command]
pub async fn get_thumbnail_data(
    path: String,
    size: Option<u32>,
    quality: Option<u8>,
) -> Result<String, AppError> {
    platform::get_thumbnail_data(path, size, quality).await
}

/// Get a tiny 16x16 micro thumbnail for progressive loading.
/// Also pre-warms the full thumbnail cache as a side effect.
#[tauri::command]
pub async fn get_micro_thumbnail(
    path: String,
    prewarm_size: Option<u32>,
    prewarm_quality: Option<u8>,
) -> Result<String, AppError> {
    platform::get_micro_thumbnail(path, prewarm_size, prewarm_quality).await
}

/// Get a video thumbnail (extracted frame) as a base64 data URI.
/// Requires ffmpeg on PATH; returns an error otherwise so the UI can fall back
/// to the file-type icon.
#[tauri::command]
pub async fn get_video_thumbnail_data(
    path: String,
    size: Option<u32>,
    quality: Option<u8>,
) -> Result<String, AppError> {
    platform::get_video_thumbnail_data(path, size, quality).await
}

/// Configure an explicit ffmpeg binary path (from Settings). Pass an empty
/// string to clear it and fall back to auto-detection.
#[tauri::command]
pub async fn set_ffmpeg_path(path: String) {
    platform::set_ffmpeg_path(path).await
}

/// Pick up to FOLDER_PREVIEW_MAX_IMAGES representative images for a folder
/// tile, plus a change fingerprint. Empty `image_paths` (not an error) means
/// the folder has no eligible images and the UI shows the plain folder icon.
#[tauri::command]
pub async fn get_folder_preview(path: String) -> Result<FolderPreview, AppError> {
    platform::get_folder_preview(path).await
}

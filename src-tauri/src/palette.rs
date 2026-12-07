//! Dominant-color extraction for theme generation (#203). The median-cut core
//! lives in the platform crate (`explorer_platform::palette`, #2068).
use crate::error::AppError;

/// Extract the `count` dominant colors of the image at `path` as hex strings,
/// dominant first.
#[tauri::command]
pub async fn extract_palette(path: String, count: u8) -> Result<Vec<String>, AppError> {
    explorer_platform::palette::extract_palette(path, count).await
}

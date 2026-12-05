//! Set as Wallpaper command. The desktop backends live in the platform crate
//! (`explorer_platform::wallpaper`).
use crate::error::AppError;
use explorer_platform::wallpaper as platform;
pub use platform::WallpaperOutcome;

/// Set the given image as desktop wallpaper.
#[tauri::command]
pub async fn set_as_wallpaper(path: String) -> Result<WallpaperOutcome, AppError> {
    platform::set_as_wallpaper(path).await
}

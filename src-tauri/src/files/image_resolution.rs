//! Lazy intrinsic image metadata, independent of thumbnail decoding. The
//! bounded header read lives in `explorer_platform::files::image_resolution`
//! (#2040).

use explorer_platform::files::image_resolution as platform;
pub use platform::ImageResolution;

#[tauri::command]
pub async fn get_image_resolution(path: String) -> Option<ImageResolution> {
    platform::get_image_resolution(path).await
}

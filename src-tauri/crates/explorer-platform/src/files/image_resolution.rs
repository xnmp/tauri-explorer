//! Lazy intrinsic image metadata, independent of thumbnail decoding. The Tauri
//! command is a thin wrapper in `src-tauri/src/files/image_resolution.rs`
//! (#2040).
use serde::Serialize;
use std::{
    fs::File,
    io::{Cursor, Read},
    sync::{Arc, LazyLock},
};
use tokio::sync::Semaphore;

#[derive(Debug, Serialize, PartialEq)]
pub struct ImageResolution {
    pub width: u32,
    pub height: u32,
}

// Bound metadata IO across all windows, and bound malformed/huge header input.
static READ_SLOTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(4)));
const MAX_HEADER_BYTES: u64 = 1024 * 1024;

/// The width and height an image file's header declares, or `None` when the
/// path is not a readable PNG, JPEG, GIF, WebP or BMP file.
pub async fn get_image_resolution(path: String) -> Option<ImageResolution> {
    let permit = Arc::clone(&READ_SLOTS).acquire_owned().await.ok()?;
    crate::executor::spawn_blocking(move || {
        // The worker owns admission even if its async caller disappears.
        let _permit = permit;
        let path = crate::wire_path::decode(&path).ok()?;
        let metadata = std::fs::metadata(&path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        File::open(&path)
            .ok()?
            .take(MAX_HEADER_BYTES)
            .read_to_end(&mut bytes)
            .ok()?;
        let reader = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        if !matches!(
            reader.format(),
            Some(
                image::ImageFormat::Png
                    | image::ImageFormat::Jpeg
                    | image::ImageFormat::Gif
                    | image::ImageFormat::WebP
                    | image::ImageFormat::Bmp
            )
        ) {
            return None;
        }
        let (width, height) = reader.into_dimensions().ok()?;
        (width > 0 && height > 0).then_some(ImageResolution { width, height })
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
#[path = "../../test_support/image_resolution.rs"]
mod tests;

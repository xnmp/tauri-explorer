//! Lazy intrinsic image metadata, independent of thumbnail decoding. The Tauri
//! command is a thin wrapper in `src-tauri/src/files/image_resolution.rs`
//! (#2040).
use serde::Serialize;
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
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
/// An AVIF's item boxes may follow its media data, so its container is parsed
/// from the whole file, which must not exceed this.
#[cfg(feature = "native-codecs")]
const MAX_AVIF_BYTES: u64 = 64 * 1024 * 1024;

/// Runs `read` on `path` off the caller's thread, within the shared slots.
pub(super) async fn read_header<T: Send + 'static>(
    path: String,
    read: impl FnOnce(&Path) -> Option<T> + Send + 'static,
) -> Option<T> {
    let permit = Arc::clone(&READ_SLOTS).acquire_owned().await.ok()?;
    crate::executor::spawn_blocking(move || {
        // The worker owns admission even if its async caller disappears.
        let _permit = permit;
        read(&crate::wire_path::decode(&path).ok()?)
    })
    .await
    .ok()
    .flatten()
}

/// The width and height an image file's header declares, or `None` when the
/// path is not a readable PNG, JPEG, GIF, WebP, BMP or AVIF file.
pub async fn get_image_resolution(path: String) -> Option<ImageResolution> {
    read_header(path, resolution).await
}

pub(super) fn resolution(path: &Path) -> Option<ImageResolution> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_HEADER_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    #[cfg(feature = "native-codecs")]
    if explorer_avif::is_avif(&bytes) {
        return avif_resolution(path, metadata.len(), bytes);
    }
    header_size(&bytes)
}

/// The size the header in `bytes` declares, whatever follows it.
pub(super) fn header_size(bytes: &[u8]) -> Option<ImageResolution> {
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
}

/// An AVIF's displayed size, by parsing its container without decoding a
/// frame (#2107): the clean aperture applied and the axes swapped by a 90/270
/// degree rotation, as the Preview pane's rendition and the webview show it.
#[cfg(feature = "native-codecs")]
fn avif_resolution(path: &Path, file_len: u64, mut bytes: Vec<u8>) -> Option<ImageResolution> {
    if file_len > MAX_AVIF_BYTES {
        return None;
    }
    if file_len > bytes.len() as u64 {
        bytes = std::fs::read(path).ok()?;
    }
    let metadata = explorer_avif::probe(&bytes).ok()?;
    (metadata.width > 0 && metadata.height > 0).then_some(ImageResolution {
        width: metadata.width,
        height: metadata.height,
    })
}

#[cfg(test)]
#[path = "../../test_support/image_resolution.rs"]
mod tests;

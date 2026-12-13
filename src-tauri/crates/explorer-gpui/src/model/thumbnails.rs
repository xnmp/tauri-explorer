//! Loads one tile thumbnail through `explorer-platform`'s `thumbnails` (the
//! WebView's `get_thumbnail_data`: decode-safety limits, its disk cache and
//! memory LRU, the decode gate) and decodes the small JPEG it returns into a
//! BGRA bitmap for GPUI. Everything runs on the platform runtime, never on
//! the UI thread.

use std::future::Future;
use std::sync::Arc;

use base64::Engine as _;

use crate::domain::folder_preview::{PreviewImage, Tilt};
use crate::domain::thumbnails::TileSize;

/// A decoded thumbnail, BGRA (GPUI's `RenderImage` layout).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Bitmap {
    /// The pixel at (x, y) as RGBA.
    pub fn rgba_at(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        let i = ((y * self.width + x) * 4) as usize;
        let p = self.bgra.get(i..i + 4)?;
        Some([p[2], p[1], p[0], p[3]])
    }
}

/// The thumbnail of `path` (a wire path) at `size`; `None` when the backend
/// cannot make one (unsupported, too large, unreadable, gone, or no ffmpeg
/// for a video). A video's is a frame and an audio file's its cover art,
/// both made by the backend's ffmpeg (`getVideoThumbnailData`, #823).
/// A folder preview's back photo comes `tilt`ed.
pub fn load(
    path: String,
    size: TileSize,
    tilt: Option<Tilt>,
) -> impl Future<Output = Option<Bitmap>> {
    crate::model::platform::spawn(async move {
        let media = crate::domain::thumbnails::is_media(&path);
        let (generate, quality) = (Some(size.generate), Some(size.quality));
        let uri = if media {
            explorer_platform::thumbnails::get_video_thumbnail_data(path, generate, quality).await
        } else {
            explorer_platform::thumbnails::get_thumbnail_data(path, generate, quality).await
        }
        .ok()?;
        tokio::task::spawn_blocking(move || {
            let bitmap = decode_data_uri(&uri)?;
            Some(match tilt {
                None => bitmap,
                Some(tilt) => Bitmap {
                    width: tilt.canvas_px(),
                    height: tilt.canvas_px(),
                    bgra: tilt.render(&bitmap.bgra, bitmap.width, bitmap.height),
                },
            })
        })
        .await
        .ok()
        .flatten()
    })
}

/// The images a folder tile previews (the platform's `get_folder_preview`:
/// up to three, sorted, hidden names skipped), each with its content
/// version for the thumbnail key. Empty when the folder has none or cannot
/// be read.
pub fn folder_preview(path: String) -> impl Future<Output = Arc<Vec<PreviewImage>>> {
    let read = crate::model::platform::spawn(async move {
        let preview = explorer_platform::thumbnails::get_folder_preview(path)
            .await
            .ok()?;
        tokio::task::spawn_blocking(move || {
            preview
                .image_paths
                .into_iter()
                .filter_map(|path| {
                    let meta = std::fs::metadata(crate::domain::wire::native(&path)).ok()?;
                    let since = meta
                        .modified()
                        .ok()
                        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok());
                    Some(PreviewImage {
                        path,
                        version: (
                            since.map(|d| d.as_secs() as i64),
                            since.map_or(0, |d| d.subsec_nanos()),
                            meta.len(),
                        ),
                    })
                })
                .collect::<Vec<_>>()
        })
        .await
        .ok()
    });
    async move { Arc::new(read.await.unwrap_or_default()) }
}

/// Decodes a `data:image/...;base64,` URI into a BGRA bitmap.
pub fn decode_data_uri(uri: &str) -> Option<Bitmap> {
    let (_, payload) = uri.split_once(";base64,")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .ok()?;
    let mut rgba = image::load_from_memory(&bytes).ok()?.into_rgba8();
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Bitmap {
        width: rgba.width(),
        height: rgba.height(),
        bgra: rgba.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::thumbnails::SMALL;

    #[test]
    fn data_uris_decode_to_bgra_and_garbage_does_not() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 1, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let uri = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png)
        );
        let bitmap = decode_data_uri(&uri).unwrap();
        assert_eq!((bitmap.width, bitmap.height), (2, 1));
        assert_eq!(&bitmap.bgra[..4], &[30, 20, 10, 255]);
        assert_eq!(bitmap.rgba_at(1, 0), Some([10, 20, 30, 255]));
        assert_eq!(bitmap.rgba_at(5, 5), None);
        assert!(decode_data_uri("data:image/png;base64,@@@").is_none());
        assert!(decode_data_uri("not a uri").is_none());
        assert!(decode_data_uri("data:image/png;base64,").is_none());
    }

    /// The shared backend makes the thumbnail (into a private cache), and a
    /// non-image or a missing file has none.
    #[test]
    fn the_platform_makes_a_downscaled_thumbnail() {
        let _cache = crate::model::test_cache::private_cache_home();
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("big.png");
        image::RgbaImage::from_pixel(400, 200, image::Rgba([200, 0, 0, 255]))
            .save(&png)
            .unwrap();
        let wire = crate::domain::wire::to_wire(&png);
        let bitmap = futures::executor::block_on(load(wire, SMALL, None)).expect("a thumbnail");
        assert!(bitmap.width <= SMALL.generate && bitmap.height <= SMALL.generate);
        let [r, g, b, _] = bitmap.rgba_at(bitmap.width / 2, bitmap.height / 2).unwrap();
        assert!(
            r > 150 && g < 60 && b < 60,
            "red survives JPEG: {r} {g} {b}"
        );
        let text = dir.path().join("a.txt");
        std::fs::write(&text, "x").unwrap();
        let none = |p: &std::path::Path| {
            futures::executor::block_on(load(crate::domain::wire::to_wire(p), SMALL, None))
        };
        assert!(none(&text).is_none());
        assert!(none(&dir.path().join("gone.png")).is_none());
    }
}

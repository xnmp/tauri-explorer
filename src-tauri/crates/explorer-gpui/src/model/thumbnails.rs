//! Loads one tile thumbnail through `explorer-platform`'s `thumbnails` (the
//! WebView's `get_thumbnail_data`: decode-safety limits, its disk cache and
//! memory LRU, the decode gate) and decodes the small JPEG it returns into a
//! BGRA bitmap for GPUI. Everything runs on the platform runtime, never on
//! the UI thread.

use std::future::Future;
use std::sync::Arc;

use base64::Engine as _;

use crate::domain::folder_preview::{FolderImages, PreviewImage};
use crate::domain::folder_tile::{Art, Picture};
use crate::domain::thumbnails::{ThumbForm, TileSize};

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
/// A micro thumbnail (`getMicroThumbnail`, which also makes the full one
/// for the disk cache) comes scaled up by whole pixels, as
/// `image-rendering: pixelated` draws it; a folder preview's back photo
/// comes turned, and a folder's tile comes composed of its images.
pub fn load(path: String, size: TileSize, form: ThumbForm) -> impl Future<Output = Option<Bitmap>> {
    use explorer_platform::thumbnails as platform;
    crate::model::platform::spawn(async move {
        if let ThumbForm::Folder(art) = form {
            return folder_tile(path, size, art).await;
        }
        let media = crate::domain::thumbnails::is_media(&path);
        let (generate, quality) = (Some(size.generate), Some(size.quality));
        let uri = match form {
            _ if media => platform::get_video_thumbnail_data(path, generate, quality).await,
            ThumbForm::Micro | ThumbForm::TiltedMicro(_) => {
                platform::get_micro_thumbnail(path, generate, quality).await
            }
            _ => platform::get_thumbnail_data(path, generate, quality).await,
        }
        .ok()?;
        tokio::task::spawn_blocking(move || {
            let bitmap = decode_data_uri(&uri)?;
            let turned = |bitmap: Bitmap, tilt: crate::domain::folder_preview::Tilt| Bitmap {
                width: tilt.canvas_px(),
                height: tilt.canvas_px(),
                bgra: tilt.render(&bitmap.bgra, bitmap.width, bitmap.height),
            };
            Some(match form {
                ThumbForm::Full | ThumbForm::Folder(_) => bitmap,
                ThumbForm::Micro => pixelated(bitmap, size.display * 2),
                ThumbForm::Tilted(tilt) => turned(bitmap, tilt),
                ThumbForm::TiltedMicro(tilt) => turned(pixelated(bitmap, size.display * 2), tilt),
            })
        })
        .await
        .ok()
        .flatten()
    })
}

/// The tile of the folder at `path`, of its images' thumbnails.
async fn folder_tile(path: String, size: TileSize, art: Art) -> Option<Bitmap> {
    use explorer_platform::thumbnails as platform;
    let preview = platform::get_folder_preview(path).await.ok()?;
    let (generate, quality) = (Some(size.generate), Some(size.quality));
    let images = (preview.image_paths.into_iter())
        .map(|image| platform::get_thumbnail_data(image, generate, quality));
    let images = futures::future::join_all(images).await;
    tokio::task::spawn_blocking(move || {
        let images = images.into_iter().flatten();
        let images: Vec<Bitmap> = images.filter_map(|uri| decode_data_uri(&uri)).collect();
        let pictures: Vec<Picture> = (images.iter())
            .map(|b| Picture {
                width: b.width,
                height: b.height,
                bgra: &b.bgra,
            })
            .collect();
        let (width, height) = art.canvas_px();
        Some(Bitmap {
            width,
            height,
            bgra: art.compose(&pictures)?,
        })
    })
    .await
    .ok()?
}

/// `bitmap` scaled up by a whole factor to at least `side` px on its long
/// edge, each pixel a solid block (`image-rendering: pixelated`), so the
/// GPU's smooth scaling blurs only the blocks' edges.
fn pixelated(bitmap: Bitmap, side: u32) -> Bitmap {
    let small =
        image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.bgra).unwrap_or_default();
    let (w, h) = small.dimensions();
    let k = side.div_ceil(w.max(h).max(1)).clamp(1, 32);
    let nearest = image::imageops::FilterType::Nearest;
    let bgra = image::imageops::resize(&small, w * k, h * k, nearest).into_raw();
    Bitmap {
        width: w * k,
        height: h * k,
        bgra,
    }
}

/// The images a folder tile previews (the platform's `get_folder_preview`:
/// up to three, sorted, hidden names skipped), each with its content
/// version for the thumbnail key, and how many there are. Empty when the
/// folder has none or cannot be read.
pub fn folder_preview(path: String) -> impl Future<Output = Arc<FolderImages>> {
    let read = crate::model::platform::spawn(async move {
        let preview = explorer_platform::thumbnails::get_folder_preview(path)
            .await
            .ok()?;
        tokio::task::spawn_blocking(move || {
            let shown = preview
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
                .collect();
            FolderImages {
                shown,
                count: preview.image_count,
                subfolder: preview.subfolder,
            }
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

    /// `image-rendering: pixelated`: each micro pixel becomes a solid
    /// block, so two neighbours stay distinct after scaling up.
    #[test]
    fn a_micro_thumbnail_scales_up_in_whole_blocks() {
        let micro = Bitmap {
            width: 2,
            height: 1,
            bgra: vec![0, 0, 255, 255, 255, 0, 0, 255],
        };
        let big = pixelated(micro.clone(), 48);
        assert_eq!((big.width, big.height), (48, 24));
        let at = |x: u32, y: u32| big.rgba_at(x, y).unwrap();
        assert_eq!(at(0, 0), [255, 0, 0, 255]);
        assert_eq!(at(23, 23), [255, 0, 0, 255], "a solid block");
        assert_eq!(at(24, 0), [0, 0, 255, 255], "a hard edge");
        // A tiny source's blocks are capped at 32 px.
        assert_eq!(pixelated(micro, 4096).width, 64);
        let odd = pixelated(
            Bitmap {
                width: 0,
                height: 0,
                bgra: vec![],
            },
            32,
        );
        assert!(
            odd.bgra.iter().all(|&b| b == 0),
            "an empty source draws nothing"
        );
    }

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
        let bitmap =
            futures::executor::block_on(load(wire, SMALL, ThumbForm::Full)).expect("a thumbnail");
        assert!(bitmap.width <= SMALL.generate && bitmap.height <= SMALL.generate);
        let [r, g, b, _] = bitmap.rgba_at(bitmap.width / 2, bitmap.height / 2).unwrap();
        assert!(
            r > 150 && g < 60 && b < 60,
            "red survives JPEG: {r} {g} {b}"
        );
        let text = dir.path().join("a.txt");
        std::fs::write(&text, "x").unwrap();
        let none = |p: &std::path::Path| {
            futures::executor::block_on(load(
                crate::domain::wire::to_wire(p),
                SMALL,
                ThumbForm::Full,
            ))
        };
        assert!(none(&text).is_none());
        assert!(none(&dir.path().join("gone.png")).is_none());
    }
}

//! The image editor's capture and save (#681, #2022 batch IE): the app's
//! `capture_image_crop` and `save_image_crop` (`src-tauri/src/files/
//! image_crop.rs`, `file_mutation.rs`) over the same platform pieces.
//!
//! - Capture reads the image once through one retained handle
//!   (`files::image_crop::read_source`), refuses a body whose format
//!   disagrees with its extension, and builds the preview the editor draws
//!   through the platform's normalizers (`image_crop::canonical_preview`,
//!   `icon_preview`), so the pixels shown are the pixels the encoder crops.
//!   GPUI does not apply EXIF orientation when it decodes a JPEG, so an
//!   oriented preview that is still tagged is normalized through the crop
//!   encoder too.
//! - Save re-verifies that revision, encodes with the platform's
//!   format-preserving codecs (`image_crop::encode_with_viewport`), stages
//!   the bytes beside the target (`publication::StagedEntry`) and publishes
//!   them without overwriting, or replaces the original through
//!   `replacement::replace_verified` (`Runtime::replace_generated` when
//!   the durable recovery feature is on). It runs under the shell's history
//!   (`Mutations::forward`): a saved copy is one Undo-able Copy entry, a
//!   replacement clears Redo.
//!
//! The save plan itself (validation, staging, publication, replacement) is
//! `explorer_platform::files::image_crop::SavePlan`, shared with the app;
//! this shell does not record its Trace provenance (a package SDK surface,
//! ADR 0033).

#![allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)

use std::future::Future;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use explorer_platform::error::AppError;
use explorer_platform::file_history::model::ForwardEffect;
use explorer_platform::file_history::MutationOutcome;
use explorer_platform::file_mutation;
use explorer_platform::files::admission;
use explorer_platform::files::image_crop::{
    self as platform, read_source, SavePlan, MAX_CAPTURE_BYTES,
};
use explorer_platform::files::mutation::FileMutationReceipt;
use explorer_platform::image_crop::{self, SvgViewport};

pub use explorer_platform::files::image_crop::SourceRevision;

use crate::domain::image_crop::{CropRect, Destination, PixelSize};
use crate::domain::wire;
use crate::model::mutations::{ClientId, Forward, Mutations};

pub type Reply<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// How the editor decodes the preview bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Svg,
}

/// One editor opening's immutable source (`ImageCropCapture`).
#[derive(Debug, Clone)]
pub struct Capture {
    /// The resolved image (wire path): its parent's aliases resolved once.
    pub path: String,
    pub revision: SourceRevision,
    /// "PNG", "JPEG", … (`ImageCropCapture.format`).
    pub format: &'static str,
    pub preview: Arc<Vec<u8>>,
    pub preview_format: PreviewFormat,
    /// The oriented pixel size the crop edges address.
    pub size: PixelSize,
}

/// A save request: the capture's source and revision, echoed unchanged.
#[derive(Debug, Clone)]
pub struct SaveRequest {
    pub path: String,
    pub revision: SourceRevision,
    pub rect: CropRect,
    pub viewport: PixelSize,
    pub destination: Destination,
}

/// The editor's backend: the real one is [`Native`]; tests wrap it to hold
/// a capture or a save.
pub trait ImageCrop: Send + Sync {
    fn capture(&self, path: String) -> Reply<Capture>;
    fn save(
        &self,
        mutations: &Arc<Mutations>,
        client: ClientId,
        request: SaveRequest,
    ) -> Pin<Box<dyn Future<Output = Forward<FileMutationReceipt>> + Send>>;
}

/// The platform's capture and save.
#[derive(Debug, Clone, Copy, Default)]
pub struct Native;

impl ImageCrop for Native {
    fn capture(&self, path: String) -> Reply<Capture> {
        Box::pin(async move {
            crate::model::platform::spawn_blocking(move || {
                capture(&path).map_err(|e| e.to_string())
            })
            .await
        })
    }

    fn save(
        &self,
        mutations: &Arc<Mutations>,
        client: ClientId,
        request: SaveRequest,
    ) -> Pin<Box<dyn Future<Output = Forward<FileMutationReceipt>> + Send>> {
        let plan = match plan(request) {
            Ok(plan) => plan,
            Err(error) => {
                return Box::pin(std::future::ready(Forward {
                    result: Err(error.to_string()),
                    warning: None,
                    affected: Vec::new(),
                }))
            }
        };
        let runtime = mutations.runtime().clone();
        let potential = wire_dirs(plan.affected_dirs());
        Box::pin(mutations.forward(client, false, potential, async move {
            let outcome = platform::execute(plan, &runtime).await;
            let completion = outcome.completion;
            let effect = match &completion.result {
                Ok(receipt) => ForwardEffect::Changed(file_mutation::copy_inverse(receipt)),
                Err(_) if admission::changed(&completion.result) => ForwardEffect::Changed(None),
                Err(_) => ForwardEffect::Unchanged,
            };
            let affected = if matches!(effect, ForwardEffect::Changed(_)) {
                wire_dirs(outcome.affected)
            } else {
                Vec::new()
            };
            MutationOutcome {
                result: completion.result,
                warning: completion.warning,
                effect,
                affected,
            }
        }))
    }
}

/// The capture's format for an extension, and whether the body agrees.
fn format_for(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "jpg" | "jpeg" => "JPEG",
        "png" => "PNG",
        "gif" => "GIF",
        "webp" => "WebP",
        "bmp" => "BMP",
        "svg" => "SVG",
        "avif" => "AVIF",
        "icns" => "ICNS",
        _ => return None,
    })
}

/// `capture_image_crop`: resolves the parent once, reads the source through
/// one handle and normalizes the preview.
pub fn capture(wire_path: &str) -> Result<Capture, AppError> {
    capture_with_limit(wire_path, MAX_CAPTURE_BYTES)
}

fn capture_with_limit(wire_path: &str, preview_limit: u64) -> Result<Capture, AppError> {
    let path = PathBuf::from(explorer_platform::wire_path::native_text(wire_path)?.into_owned());
    let parent = crate::domain::wire::canonicalize(
        path.parent()
            .ok_or_else(|| AppError::InvalidPath("Image has no parent directory".into()))?,
    )?;
    let path = parent.join(
        path.file_name()
            .ok_or_else(|| AppError::InvalidPath("Image has no filename".into()))?,
    );
    let (bytes, revision, _) = read_source(&path)?;
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let format = format_for(&extension)
        .ok_or_else(|| AppError::Other("This image format cannot be cropped".into()))?;
    if image_crop::format_name(&bytes)? != format {
        return Err(AppError::Other(
            "The image contents do not match its filename extension; correct the extension before cropping"
                .into(),
        ));
    }
    let (preview, preview_format, size) = match format {
        "SVG" => {
            let size = svg_size(&bytes)?;
            (bytes, PreviewFormat::Svg, size)
        }
        "ICNS" => {
            let png = image_crop::icon_preview(&bytes)?;
            let size = raster_size(&png)?.0;
            (png, PreviewFormat::Png, size)
        }
        _ => {
            let preview = image_crop::canonical_preview(&bytes)?.unwrap_or(bytes);
            let (size, oriented) = raster_size(&preview)?;
            // GPUI draws stored pixels; a still-tagged JPEG is normalized
            // through the save codec so both address the same pixels.
            let preview = if oriented {
                image_crop::encode_with_viewport(
                    &preview,
                    image_crop::CropRect {
                        left: 0,
                        top: 0,
                        right: size.width,
                        bottom: size.height,
                    },
                    None,
                )?
            } else {
                preview
            };
            let kind = match image::guess_format(&preview) {
                Ok(image::ImageFormat::Png) => PreviewFormat::Png,
                Ok(image::ImageFormat::Jpeg) => PreviewFormat::Jpeg,
                Ok(image::ImageFormat::Gif) => PreviewFormat::Gif,
                Ok(image::ImageFormat::WebP) => PreviewFormat::Webp,
                Ok(image::ImageFormat::Bmp) => PreviewFormat::Bmp,
                _ => {
                    return Err(AppError::Other(
                        "This image could not be displayed for cropping".into(),
                    ))
                }
            };
            (preview, kind, size)
        }
    };
    image_crop::dimensions(size.width, size.height)?;
    if preview.len() as u64 > preview_limit {
        return Err(AppError::Other(
            "Normalized image preview exceeds the crop capture size limit".into(),
        ));
    }
    Ok(Capture {
        path: wire::to_wire(&path),
        revision,
        format,
        preview: Arc::new(preview),
        preview_format,
        size,
    })
}

/// A raster's oriented size, and whether it still carries an orientation
/// that GPUI would not apply.
fn raster_size(bytes: &[u8]) -> Result<(PixelSize, bool), AppError> {
    use image::metadata::Orientation;
    use image::ImageDecoder as _;
    let failure = |e: image::ImageError| AppError::Other(e.to_string());
    let mut decoder = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()
        .map_err(failure)?;
    let orientation = decoder.orientation().map_err(failure)?;
    let (width, height) = decoder.dimensions();
    let size = match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => PixelSize {
            width: height,
            height: width,
        },
        _ => PixelSize { width, height },
    };
    Ok((size, orientation != Orientation::NoTransforms))
}

/// An SVG's intrinsic pixel viewport (its width and height, else its
/// viewBox), as the WebView reads it from an unattached decode.
fn svg_size(bytes: &[u8]) -> Result<PixelSize, AppError> {
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).map_err(|e| {
        AppError::Other(format!(
            "This image could not be displayed for cropping: {e}"
        ))
    })?;
    let size = tree.size();
    Ok(PixelSize {
        width: size.width().round().max(1.) as u32,
        height: size.height().round().max(1.) as u32,
    })
}

/// The platform's plan for a shell save request (its validation: absolute
/// source, viewport and crop bounds, revision shape, copy name and
/// extension).
fn plan(request: SaveRequest) -> Result<SavePlan, AppError> {
    SavePlan::new(platform::SaveRequest {
        path: request.path,
        revision: request.revision,
        rect: platform_rect(request.rect),
        viewport: SvgViewport {
            width: request.viewport.width,
            height: request.viewport.height,
        },
        destination: match request.destination {
            Destination::Copy(name) => platform::Destination::Copy { name },
            Destination::Replace => platform::Destination::Replace,
        },
    })
}

/// The platform lists native paths; the shell's history keeps wire paths.
fn wire_dirs(dirs: Vec<String>) -> Vec<String> {
    dirs.iter().map(|d| wire::to_wire(Path::new(d))).collect()
}

fn platform_rect(rect: CropRect) -> image_crop::CropRect {
    image_crop::CropRect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255])
        });
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn capture_reads_the_source_once_and_refuses_a_mismatched_body() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, png(40, 30)).unwrap();
        let c = capture(&wire::to_wire(&path)).unwrap();
        assert_eq!(
            c.size,
            PixelSize {
                width: 40,
                height: 30
            }
        );
        assert_eq!((c.format, c.preview_format), ("PNG", PreviewFormat::Png));
        assert_eq!(c.revision.digest.len(), 64);
        let lying = dir.path().join("b.jpg");
        std::fs::write(&lying, png(4, 4)).unwrap();
        let e = capture(&wire::to_wire(&lying)).unwrap_err().to_string();
        assert!(e.contains("do not match its filename extension"), "{e}");
        let other = dir.path().join("c.tiff");
        std::fs::write(&other, png(4, 4)).unwrap();
        assert!(capture(&wire::to_wire(&other)).is_err());
        assert!(capture_with_limit(&wire::to_wire(&path), 10)
            .unwrap_err()
            .to_string()
            .contains("size limit"));
    }

    #[test]
    fn an_svg_captures_its_intrinsic_viewport() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.svg");
        std::fs::write(
            &path,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="60" height="40"/></svg>"#,
        )
        .unwrap();
        let c = capture(&wire::to_wire(&path)).unwrap();
        assert_eq!(
            c.size,
            PixelSize {
                width: 120,
                height: 80
            }
        );
        assert_eq!(c.preview_format, PreviewFormat::Svg);
    }

    #[test]
    fn a_plan_refuses_a_bad_copy_name_before_any_effect() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, png(8, 8)).unwrap();
        let c = capture(&wire::to_wire(&path)).unwrap();
        let request = |destination| SaveRequest {
            path: c.path.clone(),
            revision: c.revision.clone(),
            rect: CropRect {
                left: 0,
                top: 0,
                right: 4,
                bottom: 4,
            },
            viewport: c.size,
            destination,
        };
        let err = |d| plan(request(d)).err().map(|e| e.to_string());
        assert!(err(Destination::Copy("a.jpg".into()))
            .unwrap()
            .contains("Keep the original image extension"));
        assert!(err(Destination::Copy("a.png".into()))
            .unwrap()
            .contains("separate copy filename"));
        assert!(err(Destination::Copy("x/y.png".into())).is_some());
        assert!(err(Destination::Copy("ok.PNG".into())).is_none());
        assert!(err(Destination::Replace).is_none());
        let mut bad = request(Destination::Replace);
        bad.rect.right = 9;
        assert!(plan(bad).is_err(), "outside the viewport");
    }
}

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
//! Retire-when: the save plan moves into `explorer-platform` (backlog
//! section 5, prerequisite 17). Until then this is the app's `SavePlan`
//! without its Trace provenance recording (a package SDK surface, ADR 0033).

#![allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)

use std::future::Future;
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use explorer_platform::error::AppError;
use explorer_platform::file_history::model::ForwardEffect;
use explorer_platform::file_history::MutationOutcome;
use explorer_platform::file_mutation;
use explorer_platform::files::image_crop::{read_source, verify_source, MAX_CAPTURE_BYTES};
use explorer_platform::files::mutation::FileMutationReceipt;
use explorer_platform::files::publication::StagedEntry;
use explorer_platform::files::{admission, entry_plan, replacement, run_blocking_context};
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
        let plan = match SavePlan::new(request) {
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
        let potential = plan.affected_dirs();
        Box::pin(mutations.forward(client, false, potential, async move {
            let outcome = execute(plan, &runtime).await;
            let completion = outcome.completion;
            let effect = match &completion.result {
                Ok(receipt) => ForwardEffect::Changed(file_mutation::copy_inverse(receipt)),
                Err(_) if admission::changed(&completion.result) => ForwardEffect::Changed(None),
                Err(_) => ForwardEffect::Unchanged,
            };
            let affected = if matches!(effect, ForwardEffect::Changed(_)) {
                outcome.affected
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
    let parent = std::fs::canonicalize(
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

/// The app's `SavePlan`: a validated request bound to its source and
/// target.
struct SavePlan {
    source: PathBuf,
    target: PathBuf,
    request: SaveRequest,
}

impl SavePlan {
    fn new(mut request: SaveRequest) -> Result<Self, AppError> {
        request.path = explorer_platform::wire_path::native_text(&request.path)?.into_owned();
        if let Destination::Copy(name) = &mut request.destination {
            *name = explorer_platform::wire_path::native_text(name)?.into_owned();
        }
        let source = PathBuf::from(&request.path);
        if !source.is_absolute() {
            return Err(AppError::InvalidPath(
                "Crop requires an absolute source path".into(),
            ));
        }
        image_crop::dimensions(request.viewport.width, request.viewport.height)?;
        platform_rect(request.rect).validate(request.viewport.width, request.viewport.height)?;
        let revision = &request.revision;
        if revision.digest.len() != 64
            || !revision.digest.bytes().all(|b| b.is_ascii_hexdigit())
            || revision.identity.len() > 128
            || revision.size > MAX_CAPTURE_BYTES
            || revision.modified_nanos >= 1_000_000_000
        {
            return Err(AppError::Other("Invalid captured image revision".into()));
        }
        let target = match &request.destination {
            Destination::Replace => source.clone(),
            Destination::Copy(name) => {
                entry_plan::validate_entry_name(name)?;
                let ext = |p: &Path| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or_default()
                        .to_string()
                };
                if !ext(&source).eq_ignore_ascii_case(&ext(Path::new(name))) {
                    return Err(AppError::Other(
                        "Keep the original image extension when saving a crop".into(),
                    ));
                }
                let target = source
                    .parent()
                    .ok_or_else(|| AppError::InvalidPath("Image has no parent directory".into()))?
                    .join(name);
                if target == source {
                    return Err(AppError::Other(
                        "Choose a separate copy filename, or confirm replacement of the original"
                            .into(),
                    ));
                }
                target
            }
        };
        Ok(Self {
            source,
            target,
            request,
        })
    }

    fn affected_dirs(&self) -> Vec<String> {
        self.target
            .parent()
            .map(wire::to_wire)
            .into_iter()
            .collect()
    }

    fn replacing(&self) -> bool {
        matches!(self.request.destination, Destination::Replace)
    }

    fn execute(self, runtime: &admission::Runtime) -> Result<FileMutationReceipt, AppError> {
        let revision = &self.request.revision;
        let (bytes, permissions) = verify_source(&self.source, revision)?;
        let encoded = image_crop::encode_with_viewport(
            &bytes,
            platform_rect(self.request.rect),
            Some(SvgViewport {
                width: self.request.viewport.width,
                height: self.request.viewport.height,
            }),
        )?;
        // Unsupported codecs and invalid crops fail before any effect.
        drop(bytes);
        verify_source(&self.source, revision)?;
        let parent = self
            .target
            .parent()
            .ok_or_else(|| AppError::InvalidPath("Crop destination has no parent".into()))?;
        #[cfg(target_os = "linux")]
        let parent_identity = explorer_platform::files::file_identity::of_file(
            &explorer_platform::files::native_directory::Directory::open(parent)?.file,
        )?;
        let stage = StagedEntry::prepare(parent, |path| {
            let mut writer = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(path)?;
            writer.write_all(&encoded)?;
            writer.set_permissions(permissions)?;
            writer.sync_all()?;
            Ok(())
        })?;
        verify_source(&self.source, revision)?;
        #[cfg(target_os = "linux")]
        if self.replacing() && explorer_platform::files::recovery::Runtime::DURABLE {
            // The output digest only labels a Trace run, which the shell
            // does not record.
            return runtime.replace_generated(stage.payload(), &self.target, revision, None, "");
        }
        let _ = runtime;
        let target = self.target.clone();
        let publish = move || -> Result<FileMutationReceipt, AppError> {
            #[cfg(target_os = "linux")]
            {
                let publication = stage.publish_observed_in(&target, Some(&parent_identity))?;
                let mut receipt = FileMutationReceipt::committed(&publication.path);
                receipt.publication = Some(publication.into());
                Ok(receipt)
            }
            #[cfg(not(target_os = "linux"))]
            {
                stage.publish(&target)?;
                Ok(FileMutationReceipt::committed(&target))
            }
        };
        if !self.replacing() {
            return publish();
        }
        let (mut receipt, displaced) = replacement::replace_verified(
            &self.target,
            |held| verify_source(held, revision).map(|_| ()),
            publish,
        )?;
        // A transient replacement keeps no undo authority: a Copy inverse
        // would delete the replacement.
        receipt.publication = None;
        displaced.discard();
        Ok(receipt)
    }
}

#[cfg(target_os = "linux")]
impl admission::Plan for SavePlan {
    fn resources(&self) -> Vec<explorer_platform::files::recovery::resources::Request> {
        use explorer_platform::files::recovery::resources::{Access, Request, Scope};
        vec![
            Request {
                path: self.target.clone(),
                access: Access::Write,
                scope: Scope::Subtree,
            },
            Request {
                path: self.source.clone(),
                access: Access::Read,
                scope: Scope::Entry,
            },
        ]
    }

    fn resolve(mut self, paths: impl Iterator<Item = PathBuf>) -> Result<Self, AppError> {
        let [target, source]: [_; 2] = paths
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| AppError::Other("Invalid crop admission bindings".into()))?;
        if source.parent() != target.parent()
            || source.file_name() != self.source.file_name()
            || target.file_name() != self.target.file_name()
            || (self.replacing() && source != target)
        {
            return Err(AppError::Other(
                "Image crop paths changed during admission".into(),
            ));
        }
        self.source = source;
        self.target = target;
        Ok(self)
    }
}

#[cfg(not(target_os = "linux"))]
impl admission::Plan for SavePlan {}

fn platform_rect(rect: CropRect) -> image_crop::CropRect {
    image_crop::CropRect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

struct Outcome {
    completion: explorer_platform::files::WorkerCompletion<FileMutationReceipt>,
    affected: Vec<String>,
}

impl admission::Settle for Outcome {
    fn refused(error: AppError) -> Self {
        Self {
            completion: explorer_platform::files::WorkerCompletion {
                result: Err(error),
                warning: None,
            },
            affected: Vec::new(),
        }
    }

    fn unretired(&mut self, error: AppError) {
        let warning = admission::unretired_warning("Image crop", &error);
        self.completion.warning = Some(match self.completion.warning.take() {
            Some(previous) => format!("{previous}\n{warning}"),
            None => warning,
        });
    }
}

async fn execute(plan: SavePlan, runtime: &admission::Runtime) -> Outcome {
    let worker_runtime = runtime.clone();
    #[cfg(target_os = "linux")]
    if explorer_platform::files::recovery::Runtime::DURABLE && plan.replacing() {
        // Durable replacement reserves its own source, target and artifact
        // claims; an outer reservation would conflict with them.
        let affected = plan.affected_dirs();
        let completion = run_blocking_context((Some(plan), worker_runtime), |work| {
            work.0.take().expect("crop executes once").execute(&work.1)
        })
        .await;
        return Outcome {
            completion,
            affected,
        };
    }
    admission::admitted_execute(plan, runtime, move |plan, owner| async move {
        let affected = plan.affected_dirs();
        let completion = run_blocking_context((Some(plan), worker_runtime, owner), |work| {
            work.0.take().expect("crop executes once").execute(&work.1)
        })
        .await;
        Outcome {
            completion,
            affected,
        }
    })
    .await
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
        let err = |d| SavePlan::new(request(d)).err().map(|e| e.to_string());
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
        assert!(SavePlan::new(bad).is_err(), "outside the viewport");
    }
}

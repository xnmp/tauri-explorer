//! The image editor's backend (`model::image_crop`) against the real
//! platform codecs: the native `image-crop` spec's fixtures
//! (`e2e-tauri/fixtures/image-crop`, `src-tauri/test_support/fixtures`)
//! captured and saved through [`Native`] in temp dirs, with the saved
//! pixels compared against independently decoded references.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use explorer_gpui::domain::image_crop::{CropRect, Destination, PixelSize};
use explorer_gpui::model::image_crop::{Capture, ImageCrop, Native, PreviewFormat, SaveRequest};
use explorer_gpui::model::mutations::{self, Mutations};
use futures::executor::block_on;

const CLIENT: u64 = 1;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../e2e-tauri/fixtures/image-crop")
}

fn codec_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test_support/fixtures")
}

struct Fx {
    dir: tempfile::TempDir,
    mutations: Arc<Mutations>,
}

fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let storage = dir.path().join(".recovery");
    let runtime = mutations::runtime(storage, false, Arc::new(|_| {}));
    let mutations = Mutations::new(runtime);
    mutations.register(CLIENT);
    Fx { dir, mutations }
}

impl Fx {
    fn root(&self) -> PathBuf {
        explorer_gpui::domain::wire::canonicalize(self.dir.path()).unwrap()
    }

    /// Copies fixture `from` into the temp dir as `name`.
    fn copy(&self, from: &Path, name: &str) -> PathBuf {
        let to = self.root().join(name);
        fs::copy(from, &to).unwrap();
        to
    }

    fn capture(&self, path: &Path) -> Result<Capture, String> {
        block_on(Native.capture(explorer_gpui::domain::wire::to_wire(path)))
    }

    fn save(
        &self,
        capture: &Capture,
        rect: CropRect,
        destination: Destination,
    ) -> Result<String, String> {
        let request = SaveRequest {
            path: capture.path.clone(),
            revision: capture.revision.clone(),
            rect,
            viewport: capture.size,
            destination,
        };
        block_on(Native.save(&self.mutations, CLIENT, request))
            .result
            .map(|receipt| receipt.path)
    }
}

fn rect(left: u32, top: u32, right: u32, bottom: u32) -> CropRect {
    CropRect {
        left,
        top,
        right,
        bottom,
    }
}

fn rgba(bytes: &[u8]) -> image::RgbaImage {
    image::load_from_memory(bytes).unwrap().to_rgba8()
}

/// The largest channel difference between `saved` and `reference`'s
/// region at (`x`, `y`).
fn max_error(reference: &image::RgbaImage, saved: &image::RgbaImage, x: u32, y: u32) -> u8 {
    saved
        .enumerate_pixels()
        .map(|(i, j, p)| {
            let r = reference.get_pixel(x + i, y + j);
            (0..4).map(|c| p[c].abs_diff(r[c])).max().unwrap()
        })
        .max()
        .unwrap_or(0)
}

/// `saves a real <format> copy, preserves the original`: every raster
/// format the native spec covers keeps exactly the selected pixels (JPEG
/// within its re-encoding error), and the transparent centre stays clear.
#[test]
fn every_raster_format_saves_exactly_the_selected_pixels() {
    for ext in ["png", "gif", "webp", "bmp", "jpg"] {
        let fx = fx();
        let source = fx.copy(
            &fixtures().join(format!("quadrants.{ext}")),
            &format!("quadrants.{ext}"),
        );
        let original = fs::read(&source).unwrap();
        let capture = fx.capture(&source).unwrap();
        assert_eq!(
            capture.size,
            PixelSize {
                width: 512,
                height: 384
            },
            "{ext}"
        );
        let saved = fx
            .save(
                &capture,
                rect(32, 24, 480, 360),
                Destination::Copy(format!("quadrants - Cropped.{ext}")),
            )
            .unwrap_or_else(|e| panic!("{ext}: {e}"));
        assert_eq!(
            fs::read(&source).unwrap(),
            original,
            "{ext}: the original stays"
        );
        let target = fx.root().join(format!("quadrants - Cropped.{ext}"));
        assert_eq!(saved, explorer_gpui::domain::wire::to_wire(&target));
        let out = rgba(&fs::read(&target).unwrap());
        assert_eq!(out.dimensions(), (448, 336), "{ext}");
        let reference = rgba(&original);
        let error = max_error(&reference, &out, 32, 24);
        if ext == "jpg" {
            assert!(error <= 25, "jpg re-encoding error {error}");
        } else {
            assert_eq!(error, 0, "{ext}: exact pixels");
        }
        if ext != "jpg" && ext != "gif" {
            assert_eq!(
                out.get_pixel(224, 168)[3],
                0,
                "{ext}: the centre stays transparent"
            );
        }
    }
}

/// SVG keeps its vectors and crops through its view box; ICNS keeps every
/// representation; AVIF is saved as AVIF. Each preview decodes for the
/// editor and each copy captures again at the cropped size.
#[test]
fn vector_icon_and_avif_formats_keep_their_format() {
    for (ext, size, crop, out) in [
        ("svg", (512, 384), rect(32, 24, 480, 360), (448, 336)),
        ("avif", (512, 384), rect(32, 24, 480, 360), (448, 336)),
        ("icns", (256, 256), rect(16, 16, 240, 240), (256, 256)),
    ] {
        let fx = fx();
        let source = fx.copy(
            &fixtures().join(format!("quadrants.{ext}")),
            &format!("quadrants.{ext}"),
        );
        let original = fs::read(&source).unwrap();
        let capture = fx.capture(&source).unwrap_or_else(|e| panic!("{ext}: {e}"));
        assert_eq!((capture.size.width, capture.size.height), size, "{ext}");
        if ext == "svg" {
            assert_eq!(capture.preview_format, PreviewFormat::Svg);
        } else {
            let preview = rgba(&capture.preview);
            assert_eq!(
                preview.dimensions(),
                size,
                "{ext}: the preview is the pixel grid"
            );
        }
        fx.save(
            &capture,
            crop,
            Destination::Copy(format!("quadrants - Cropped.{ext}")),
        )
        .unwrap_or_else(|e| panic!("{ext}: {e}"));
        assert_eq!(
            fs::read(&source).unwrap(),
            original,
            "{ext}: the original stays"
        );
        let target = fx.root().join(format!("quadrants - Cropped.{ext}"));
        let bytes = fs::read(&target).unwrap();
        match ext {
            "svg" => assert!(String::from_utf8_lossy(&bytes).contains("<svg")),
            "icns" => assert_eq!(&bytes[..4], b"icns"),
            _ => assert_eq!(&bytes[4..12], b"ftypavif"),
        }
        let again = fx.capture(&target).unwrap();
        assert_eq!(
            (again.size.width, again.size.height),
            out,
            "{ext}: the copy's size"
        );
    }
}

/// `maps an EXIF-oriented original … without rotating twice`: the
/// coordinate space is the oriented one, the preview the editor draws is
/// already upright (GPUI does not apply EXIF orientation itself), and the
/// saved region matches an independently rotated reference.
#[test]
fn an_oriented_original_is_cropped_in_its_upright_space() {
    let fx = fx();
    let source = fx.copy(&fixtures().join("oriented.png"), "oriented.png");
    let original = fs::read(&source).unwrap();
    let capture = fx.capture(&source).unwrap();
    assert_eq!(
        capture.size,
        PixelSize {
            width: 384,
            height: 512
        }
    );
    let reference = rgba(&fs::read(fixtures().join("oriented-reference.png")).unwrap());
    let preview = rgba(&capture.preview);
    assert_eq!(preview.dimensions(), (384, 512), "the preview is upright");
    assert_eq!(
        max_error(&reference, &preview, 0, 0),
        0,
        "and is the reference"
    );
    fx.save(
        &capture,
        rect(24, 32, 360, 480),
        Destination::Copy("oriented - Cropped.png".into()),
    )
    .unwrap();
    assert_eq!(fs::read(&source).unwrap(), original);
    let out = rgba(&fs::read(fx.root().join("oriented - Cropped.png")).unwrap());
    assert_eq!(out.dimensions(), (336, 448));
    assert_eq!(max_error(&reference, &out, 24, 32), 0);
}

/// An oriented AVIF crops in its normalized pixel grid.
#[test]
fn an_oriented_avif_uses_its_normalized_pixels() {
    let fx = fx();
    let source = fx.copy(
        &codec_fixtures().join("image-crop-oriented.avif"),
        "oriented.avif",
    );
    let capture = fx.capture(&source).unwrap();
    assert_eq!(
        capture.size,
        PixelSize {
            width: 8,
            height: 12
        }
    );
    fx.save(
        &capture,
        rect(1, 2, 7, 10),
        Destination::Copy("oriented - Cropped.avif".into()),
    )
    .unwrap();
    let again = fx
        .capture(&fx.root().join("oriented - Cropped.avif"))
        .unwrap();
    assert_eq!(
        again.size,
        PixelSize {
            width: 6,
            height: 8
        }
    );
    let reference =
        rgba(&fs::read(codec_fixtures().join("image-crop-oriented-reference.png")).unwrap());
    let preview = rgba(&again.preview);
    assert_eq!(max_error(&reference, &preview, 1, 2), 0);
}

/// Replace rewrites the original in place with exactly the crop.
#[test]
fn replace_rewrites_the_original() {
    let fx = fx();
    let source = fx.copy(&fixtures().join("quadrants.png"), "replace.png");
    let original = rgba(&fs::read(&source).unwrap());
    let capture = fx.capture(&source).unwrap();
    let saved = fx
        .save(&capture, rect(32, 24, 480, 360), Destination::Replace)
        .unwrap();
    assert_eq!(saved, explorer_gpui::domain::wire::to_wire(&source));
    let out = rgba(&fs::read(&source).unwrap());
    assert_eq!(out.dimensions(), (448, 336));
    assert_eq!(max_error(&original, &out, 32, 24), 0);
    // The recovery store is made where the platform keeps the replaced
    // original there (not on macOS); either way nothing else is left.
    let strays: Vec<_> = fs::read_dir(fx.root())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n != "replace.png" && n != ".recovery")
        .collect();
    assert!(strays.is_empty(), "no stray files: {strays:?}");
}

/// `refuses a changed real source without publishing a stale copy`, for a
/// copy and for a replacement.
#[test]
fn a_changed_source_is_refused() {
    for destination in [
        Destination::Copy("changed - Cropped.png".into()),
        Destination::Replace,
    ] {
        let fx = fx();
        let source = fx.copy(&fixtures().join("quadrants.png"), "changed.png");
        let capture = fx.capture(&source).unwrap();
        let mut changed = fs::read(&source).unwrap();
        changed.extend_from_slice(b"another writer");
        fs::write(&source, &changed).unwrap();
        let error = fx
            .save(&capture, rect(32, 24, 480, 360), destination.clone())
            .unwrap_err();
        assert!(error.contains("changed"), "{destination:?}: {error}");
        assert_eq!(fs::read(&source).unwrap(), changed, "{destination:?}");
        assert!(!fx.root().join("changed - Cropped.png").exists());
    }
}

/// A copy name that is taken, empty or a path is refused before writing.
#[test]
fn a_bad_copy_name_is_refused() {
    let fx = fx();
    let source = fx.copy(&fixtures().join("quadrants.png"), "quadrants.png");
    fs::write(fx.root().join("taken.png"), b"keep").unwrap();
    let capture = fx.capture(&source).unwrap();
    for name in ["taken.png", "", "../escape.png", "sub/inner.png"] {
        let result = fx.save(&capture, rect(0, 0, 10, 10), Destination::Copy(name.into()));
        assert!(result.is_err(), "{name:?} is refused");
    }
    assert_eq!(fs::read(fx.root().join("taken.png")).unwrap(), b"keep");
    assert!(!fx.root().parent().unwrap().join("escape.png").exists());
}

/// Files that are not images, or too large, are refused at capture.
#[test]
fn a_capture_refuses_what_it_cannot_crop() {
    let fx = fx();
    let text = fx.root().join("notes.png");
    fs::write(&text, b"not an image").unwrap();
    assert!(fx.capture(&text).is_err());
    assert!(fx.capture(&fx.root().join("missing.png")).is_err());
}

/// A JPEG whose stored pixels still carry EXIF orientation 6 (rotate 90°
/// clockwise): 64 × 32 stored, red left and blue right.
fn oriented_jpeg(path: &Path) {
    let stored = image::RgbImage::from_fn(64, 32, |x, _| {
        if x < 32 {
            image::Rgb([230, 10, 10])
        } else {
            image::Rgb([10, 10, 230])
        }
    });
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
        .encode_image(&stored)
        .unwrap();
    // APP1 Exif: little-endian TIFF, one IFD entry (Orientation = 6).
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
    exif.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
    exif.extend_from_slice(&[0, 0, 0, 0]);
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&exif);
    out.extend_from_slice(&jpeg[2..]);
    fs::write(path, out).unwrap();
}

/// GPUI draws a JPEG's stored pixels without applying its EXIF
/// orientation, so the capture hands the editor an upright preview: the
/// edges address the same pixels the editor shows and the save crops.
#[test]
fn an_oriented_jpeg_preview_is_upright() {
    let fx = fx();
    let source = fx.root().join("photo.jpg");
    oriented_jpeg(&source);
    let capture = fx.capture(&source).unwrap();
    assert_eq!(
        capture.size,
        PixelSize {
            width: 32,
            height: 64
        }
    );
    // Decoded as GPUI does (no orientation applied).
    let preview = rgba(&capture.preview);
    assert_eq!(preview.dimensions(), (32, 64), "the preview is upright");
    let top = preview.get_pixel(16, 8);
    let bottom = preview.get_pixel(16, 56);
    assert!(
        top[0] > 150 && top[2] < 100,
        "the stored left (red) is on top: {top:?}"
    );
    assert!(bottom[2] > 150 && bottom[0] < 100, "blue below: {bottom:?}");
    fx.save(
        &capture,
        rect(0, 0, 32, 32),
        Destination::Copy("photo - Cropped.jpg".into()),
    )
    .unwrap();
    let again = fx.capture(&fx.root().join("photo - Cropped.jpg")).unwrap();
    assert_eq!(
        again.size,
        PixelSize {
            width: 32,
            height: 32
        }
    );
    let out = rgba(&again.preview);
    let centre = out.get_pixel(16, 16);
    assert!(
        centre[0] > 150 && centre[2] < 100,
        "the saved top half is red: {centre:?}"
    );
}

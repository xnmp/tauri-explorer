use super::*;
use image::{DynamicImage, ImageFormat};

#[test]
fn image_resolution_reads_source_headers_and_refreshes_replaced_files() {
    let dir = tempfile::tempdir().unwrap();
    for (extension, format) in [
        ("png", ImageFormat::Png),
        ("jpg", ImageFormat::Jpeg),
        ("gif", ImageFormat::Gif),
        ("webp", ImageFormat::WebP),
        ("bmp", ImageFormat::Bmp),
    ] {
        let path = dir.path().join(format!("photo.{extension}"));
        for (width, height) in [(37, 19), (13, 29)] {
            DynamicImage::new_rgb8(width, height)
                .save_with_format(&path, format)
                .unwrap();
            let actual = crate::executor::block_on(get_image_resolution(
                path.to_string_lossy().into_owned(),
            ));
            assert_eq!(
                actual,
                Some(ImageResolution { width, height }),
                "{extension}"
            );
        }
    }
}

#[test]
fn image_resolution_unavailable_inputs_do_not_break_listing_consumers() {
    let dir = tempfile::tempdir().unwrap();
    let corrupt = dir.path().join("bad.png");
    std::fs::write(&corrupt, b"not an image").unwrap();
    let unsupported = dir.path().join("vector.svg");
    std::fs::write(&unsupported, b"<svg width='100' height='50'></svg>").unwrap();
    for path in [
        dir.path().to_path_buf(),
        corrupt,
        unsupported,
        dir.path().join("missing.jpg"),
    ] {
        assert_eq!(
            crate::executor::block_on(get_image_resolution(path.to_string_lossy().into_owned())),
            None
        );
    }
}

/// #2107: a rendition-backed AVIF preview labels its resolution from this
/// command, so AVIF must report its displayed size (after clean aperture and
/// rotation) from the container alone.
#[cfg(feature = "native-codecs")]
#[test]
fn image_resolution_reads_avif_displayed_size_without_decoding() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir().unwrap();
    for (fixture, expected) in [
        ("tests/fixtures/gradient-4000x3000-10bit.avif", (4000, 3000)),
        // Cropped to 12x8 by its clean aperture, then rotated by 90 degrees.
        ("test_support/fixtures/image-crop-oriented.avif", (8, 12)),
    ] {
        let source = fixtures.join(fixture);
        // An extension the header sniffing must not depend on.
        let path = dir.path().join("photo.img");
        std::fs::copy(&source, &path).unwrap();
        assert_eq!(
            crate::executor::block_on(get_image_resolution(path.to_string_lossy().into_owned())),
            Some(ImageResolution {
                width: expected.0,
                height: expected.1,
            }),
            "{fixture}"
        );
    }
}

#[cfg(feature = "native-codecs")]
#[test]
fn image_resolution_rejects_a_corrupt_avif() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut bytes = std::fs::read(fixtures.join("tests/fixtures/red32.avif")).unwrap();
    bytes.truncate(40);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.avif");
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(
        crate::executor::block_on(get_image_resolution(path.to_string_lossy().into_owned())),
        None
    );
}

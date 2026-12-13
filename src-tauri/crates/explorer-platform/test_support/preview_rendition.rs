//! Preview pane renditions (#1054): which images get one, its size and
//! encoding, and the disk-cache contract it shares with tile thumbnails.

use super::*;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::time::SystemTime;
use tempfile::{tempdir, TempDir};

/// A source directory and a separate, initially empty cache directory.
struct Fixture {
    source: TempDir,
    cache: TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self {
            source: tempdir().unwrap(),
            cache: tempdir().unwrap(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.source.path().join(name)
    }

    fn resolve(&self, name: &str, max_edge: u32) -> (PreviewImageSource, Resolution) {
        resolve_preview_image(&self.path(name), max_edge, self.cache.path()).unwrap()
    }

    fn cache_entries(&self) -> Vec<PathBuf> {
        fs::read_dir(self.cache.path())
            .map(|dir| dir.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default()
    }
}

fn opaque(width: u32, height: u32) -> image::RgbImage {
    image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x % 251) as u8, (y % 241) as u8, 90])
    })
}

fn rendition_path(source: &PreviewImageSource) -> PathBuf {
    match source {
        PreviewImageSource::Rendition { path } => PathBuf::from(path),
        PreviewImageSource::Original => panic!("expected a rendition, got the original"),
    }
}

fn with_mtime(path: &Path, mtime: SystemTime) {
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
}

#[test]
fn an_image_within_the_requested_edge_stays_the_original() {
    let fx = Fixture::new();
    opaque(1024, 600).save(fx.path("small.png")).unwrap();

    assert_eq!(
        fx.resolve("small.png", 1024),
        (PreviewImageSource::Original, Resolution::Original)
    );
    assert!(
        fx.cache_entries().is_empty(),
        "no rendition is written for a small image"
    );
}

#[test]
fn a_large_opaque_image_gets_a_jpeg_rendition_fitted_to_the_edge() {
    let fx = Fixture::new();
    opaque(3000, 1500).save(fx.path("wide.png")).unwrap();

    let (source, resolution) = fx.resolve("wide.png", 1024);
    assert!(matches!(resolution, Resolution::Generated { .. }));
    let path = rendition_path(&source);
    assert!(
        path.starts_with(fx.cache.path()),
        "rendition lives in the cache directory"
    );
    assert_eq!(path.extension().unwrap(), "jpg");
    assert_eq!(
        image::image_dimensions(&path).unwrap(),
        (1024, 512),
        "aspect ratio is preserved"
    );
}

#[test]
fn a_portrait_image_is_fitted_by_its_height() {
    let fx = Fixture::new();
    opaque(900, 2700).save(fx.path("tall.jpg")).unwrap();

    let path = rendition_path(&fx.resolve("tall.jpg", 1024).0);
    assert_eq!(image::image_dimensions(path).unwrap(), (341, 1024));
}

#[test]
fn a_translucent_image_gets_a_png_rendition_that_keeps_its_alpha() {
    let fx = Fixture::new();
    let translucent = image::RgbaImage::from_fn(2400, 1200, |x, _| {
        image::Rgba([200, 30, 30, if x < 1200 { 255 } else { 0 }])
    });
    translucent.save(fx.path("alpha.png")).unwrap();

    let path = rendition_path(&fx.resolve("alpha.png", 1024).0);
    assert_eq!(path.extension().unwrap(), "png");
    let decoded = image::open(&path).unwrap().to_rgba8();
    assert_eq!(decoded.dimensions(), (1024, 512));
    assert_eq!(
        decoded.get_pixel(1000, 256).0[3],
        0,
        "transparent half stays transparent"
    );
    assert_eq!(
        decoded.get_pixel(20, 256).0[3],
        255,
        "opaque half stays opaque"
    );
}

#[test]
fn an_rgba_image_with_no_translucent_pixel_is_stored_as_jpeg() {
    let fx = Fixture::new();
    image::DynamicImage::ImageRgb8(opaque(2400, 1200))
        .to_rgba8()
        .save(fx.path("opaque-rgba.png"))
        .unwrap();

    let path = rendition_path(&fx.resolve("opaque-rgba.png", 1024).0);
    assert_eq!(path.extension().unwrap(), "jpg");
}

#[test]
fn a_cached_rendition_is_reused_without_decoding_again() {
    let fx = Fixture::new();
    opaque(3000, 1500).save(fx.path("wide.png")).unwrap();
    let first = rendition_path(&fx.resolve("wide.png", 1024).0);
    // A re-decode would overwrite this marker with a real JPEG.
    fs::write(&first, b"cached").unwrap();

    let (second, resolution) = fx.resolve("wide.png", 1024);
    assert_eq!(resolution, Resolution::CacheHit);
    assert_eq!(rendition_path(&second), first);
    assert_eq!(fs::read(&first).unwrap(), b"cached");
}

#[test]
fn changing_the_source_mtime_produces_a_new_rendition() {
    let fx = Fixture::new();
    let source = fx.path("wide.png");
    opaque(3000, 1500).save(&source).unwrap();
    with_mtime(
        &source,
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000),
    );
    let first = rendition_path(&fx.resolve("wide.png", 1024).0);

    with_mtime(
        &source,
        SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000),
    );
    let (second, resolution) = fx.resolve("wide.png", 1024);
    assert!(matches!(resolution, Resolution::Generated { .. }));
    assert_ne!(rendition_path(&second), first);
}

#[test]
fn each_requested_edge_has_its_own_rendition() {
    let fx = Fixture::new();
    opaque(5000, 2500).save(fx.path("huge.png")).unwrap();

    let small = rendition_path(&fx.resolve("huge.png", 1024).0);
    let large = rendition_path(&fx.resolve("huge.png", 2048).0);
    assert_ne!(small, large);
    assert_eq!(image::image_dimensions(large).unwrap(), (2048, 1024));
}

#[test]
fn rendition_keys_never_collide_with_tile_thumbnail_keys() {
    let fx = Fixture::new();
    let source = fx.path("wide.png");
    opaque(3000, 1500).save(&source).unwrap();

    let thumbnail = crate::thumbnails::generate_cache_key(&source, 1024).unwrap();
    let rendition = rendition_path(&fx.resolve("wide.png", 1024).0);
    assert!(!rendition
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with(&thumbnail));
}

#[test]
fn requested_edges_are_clamped_to_a_sane_range() {
    let fx = Fixture::new();
    opaque(1200, 600).save(fx.path("mid.png")).unwrap();

    // 0 is clamped up to 256, so this still downsizes rather than failing.
    let path = rendition_path(&fx.resolve("mid.png", 0).0);
    assert_eq!(image::image_dimensions(path).unwrap(), (256, 128));
    // u32::MAX is clamped down, and 1200 px is within it: the original.
    assert_eq!(
        fx.resolve("mid.png", u32::MAX).0,
        PreviewImageSource::Original
    );
}

#[test]
fn formats_the_webview_must_render_stay_the_original() {
    let fx = Fixture::new();
    // GIF (animation) and SVG (vector) by extension, whatever their size.
    image::DynamicImage::ImageRgb8(opaque(3000, 1500))
        .save_with_format(fx.path("big.gif"), ImageFormat::Gif)
        .unwrap();
    fs::write(
        fx.path("drawing.svg"),
        "<svg xmlns='http://www.w3.org/2000/svg'/>",
    )
    .unwrap();
    // A GIF named .png: its content decides.
    fs::copy(fx.path("big.gif"), fx.path("disguised.png")).unwrap();

    for name in ["big.gif", "drawing.svg", "disguised.png"] {
        assert_eq!(
            fx.resolve(name, 1024).0,
            PreviewImageSource::Original,
            "{name}"
        );
    }
    assert!(fx.cache_entries().is_empty());
}

#[test]
fn an_animated_png_stays_the_original() {
    let fx = Fixture::new();
    let file = File::create(fx.path("anim.png")).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 2000, 1000);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_animated(2, 0).unwrap();
    let mut writer = encoder.write_header().unwrap();
    let frame = vec![120u8; 2000 * 1000 * 3];
    writer.write_image_data(&frame).unwrap();
    writer.write_image_data(&frame).unwrap();
    writer.finish().unwrap();

    assert_eq!(fx.resolve("anim.png", 1024).0, PreviewImageSource::Original);
}

/// A big-endian TIFF/EXIF block holding only an Orientation tag.
fn exif_orientation(value: u16) -> Vec<u8> {
    let mut exif = b"MM\0\x2a\0\0\0\x08".to_vec();
    exif.extend_from_slice(&1u16.to_be_bytes()); // one IFD entry
    exif.extend_from_slice(&0x0112u16.to_be_bytes()); // Orientation
    exif.extend_from_slice(&3u16.to_be_bytes()); // SHORT
    exif.extend_from_slice(&1u32.to_be_bytes()); // count
    exif.extend_from_slice(&value.to_be_bytes());
    exif.extend_from_slice(&[0, 0]); // value padding
    exif.extend_from_slice(&0u32.to_be_bytes()); // no next IFD
    exif
}

#[test]
fn a_rotated_jpeg_rendition_is_stored_upright() {
    let fx = Fixture::new();
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90);
    encoder.set_exif_metadata(exif_orientation(6)).unwrap(); // rotate 90° clockwise
    let landscape = opaque(3000, 1500);
    encoder
        .encode(
            landscape.as_raw(),
            3000,
            1500,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    fs::write(fx.path("camera.jpg"), bytes).unwrap();

    let path = rendition_path(&fx.resolve("camera.jpg", 1024).0);
    assert_eq!(
        image::image_dimensions(path).unwrap(),
        (512, 1024),
        "shown as the webview shows the original"
    );
}

#[test]
fn a_rotated_png_stays_the_original() {
    let fx = Fixture::new();
    let mut bytes = Vec::new();
    let mut encoder = PngEncoder::new(&mut bytes);
    encoder.set_exif_metadata(exif_orientation(6)).unwrap();
    encoder
        .write_image(
            opaque(3000, 1500).as_raw(),
            3000,
            1500,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    fs::write(fx.path("tagged.png"), bytes).unwrap();

    assert_eq!(
        fx.resolve("tagged.png", 1024).0,
        PreviewImageSource::Original
    );
}

#[test]
fn a_missing_source_is_an_error() {
    let fx = Fixture::new();
    let result = resolve_preview_image(&fx.path("gone.png"), 1024, fx.cache.path());
    assert!(matches!(result, Err(AppError::NotFound(_))));
}

#[test]
fn a_corrupt_large_image_is_an_error_not_a_rendition() {
    let fx = Fixture::new();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(
            opaque(3000, 1500).as_raw(),
            3000,
            1500,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    bytes.truncate(bytes.len() / 2);
    fs::write(fx.path("truncated.png"), bytes).unwrap();

    assert!(resolve_preview_image(&fx.path("truncated.png"), 1024, fx.cache.path()).is_err());
    assert!(
        fx.cache_entries().is_empty(),
        "a failed decode leaves nothing cached"
    );
}

#[test]
fn concurrent_requests_for_one_rendition_decode_it_once() {
    let fx = Fixture::new();
    opaque(3000, 1500).save(fx.path("shared.png")).unwrap();
    let source = fx.path("shared.png");
    let cache = fx.cache.path().to_path_buf();

    let results: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| resolve_preview_image(&source, 1024, &cache).unwrap()))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    });

    let generated = results
        .iter()
        .filter(|(_, resolution)| matches!(resolution, Resolution::Generated { .. }))
        .count();
    assert_eq!(generated, 1, "one decode; the others hit its cache entry");
    assert!(results.iter().all(|(source, _)| *source == results[0].0));
}

#[test]
fn fitted_size_never_upscales_and_never_reaches_zero() {
    assert_eq!(fitted_size(800, 600, 1024), (800, 600));
    assert_eq!(fitted_size(40_000, 10, 1024), (1024, 1));
    assert_eq!(fitted_size(0, 0, 1024), (1, 1));
}

#[test]
fn the_command_answer_serialises_as_the_frontend_expects() {
    assert_eq!(
        serde_json::to_value(PreviewImageSource::Original).unwrap(),
        serde_json::json!({ "kind": "original" })
    );
    assert_eq!(
        serde_json::to_value(PreviewImageSource::Rendition {
            path: "/c/a.preview.jpg".into()
        })
        .unwrap(),
        serde_json::json!({ "kind": "rendition", "path": "/c/a.preview.jpg" })
    );
}

#[test]
fn the_same_mtime_with_a_different_length_produces_a_new_rendition() {
    let fx = Fixture::new();
    let source = fx.path("wide.png");
    let mtime = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
    opaque(3000, 1500).save(&source).unwrap();
    with_mtime(&source, mtime);
    let first = rendition_path(&fx.resolve("wide.png", 1024).0);

    // A different image, written back with the identical mtime.
    opaque(3000, 1499).save(&source).unwrap();
    with_mtime(&source, mtime);
    let second = rendition_path(&fx.resolve("wide.png", 1024).0);
    assert_ne!(first, second);
    assert_eq!(image::image_dimensions(second).unwrap(), (1024, 512));
}

#[test]
fn a_renamed_file_gets_its_own_rendition() {
    let fx = Fixture::new();
    opaque(3000, 1500).save(fx.path("before.png")).unwrap();
    let first = rendition_path(&fx.resolve("before.png", 1024).0);

    fs::rename(fx.path("before.png"), fx.path("after.png")).unwrap();
    let (second, resolution) = fx.resolve("after.png", 1024);
    assert!(matches!(resolution, Resolution::Generated { .. }));
    assert_ne!(rendition_path(&second), first);
}

/// A minimal but well-formed ICC header-sized blob; the decoders treat ICC
/// payloads as opaque bytes.
fn fake_icc_profile() -> Vec<u8> {
    let mut profile = vec![0u8; 132];
    profile[..4].copy_from_slice(&132u32.to_be_bytes());
    profile[36..40].copy_from_slice(b"acsp");
    profile[100..]
        .iter_mut()
        .enumerate()
        .for_each(|(i, b)| *b = i as u8);
    profile
}

#[test]
fn a_jpeg_rendition_keeps_the_source_colour_profile() {
    let fx = Fixture::new();
    let profile = fake_icc_profile();
    let mut bytes = Vec::new();
    let mut encoder = PngEncoder::new(&mut bytes);
    encoder.set_icc_profile(profile.clone()).unwrap();
    encoder
        .write_image(
            opaque(3000, 1500).as_raw(),
            3000,
            1500,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    fs::write(fx.path("profiled.png"), bytes).unwrap();

    let path = rendition_path(&fx.resolve("profiled.png", 1024).0);
    assert_eq!(path.extension().unwrap(), "jpg");
    let data = fs::read(&path).unwrap();
    let mut decoder = JpegDecoder::new(Cursor::new(data.as_slice())).unwrap();
    assert_eq!(decoder.icc_profile().unwrap(), Some(profile));
    assert_eq!(
        image::load_from_memory(&data).unwrap().width(),
        1024,
        "still a valid JPEG"
    );
}

#[test]
fn a_png_rendition_keeps_the_source_colour_profile() {
    let fx = Fixture::new();
    let profile = fake_icc_profile();
    let translucent = image::RgbaImage::from_fn(2400, 1200, |_, _| image::Rgba([10, 20, 30, 128]));
    let mut bytes = Vec::new();
    let mut encoder = PngEncoder::new(&mut bytes);
    encoder.set_icc_profile(profile.clone()).unwrap();
    encoder
        .write_image(
            translucent.as_raw(),
            2400,
            1200,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    fs::write(fx.path("profiled-alpha.png"), bytes).unwrap();

    let path = rendition_path(&fx.resolve("profiled-alpha.png", 1024).0);
    let mut decoder = PngDecoder::new(BufReader::new(File::open(path).unwrap())).unwrap();
    assert_eq!(decoder.icc_profile().unwrap(), Some(profile));
}

#[test]
fn a_cmyk_jpeg_stays_the_original() {
    let fx = Fixture::new();
    let (width, height) = (3000usize, 1500usize);
    let pixels = vec![40u8; width * height * 4];
    let image = turbojpeg::Image {
        pixels: pixels.as_slice(),
        width,
        pitch: width * 4,
        height,
        format: turbojpeg::PixelFormat::CMYK,
    };
    let jpeg = turbojpeg::compress(image, 90, turbojpeg::Subsamp::None).unwrap();
    fs::write(fx.path("print.jpg"), &*jpeg).unwrap();

    assert_eq!(
        fx.resolve("print.jpg", 1024).0,
        PreviewImageSource::Original
    );
}

#[test]
fn jpeg_renditions_keep_full_chroma_resolution() {
    let fx = Fixture::new();
    opaque(3000, 1500).save(fx.path("screenshot.png")).unwrap();
    let data = fs::read(rendition_path(&fx.resolve("screenshot.png", 1024).0)).unwrap();
    let header = turbojpeg::Decompressor::new()
        .unwrap()
        .read_header(&data)
        .unwrap();
    assert_eq!(
        header.subsamp,
        turbojpeg::Subsamp::None,
        "4:4:4, no chroma fringes on text"
    );
}

#[test]
fn transparent_edges_do_not_darken_when_downscaled() {
    let fx = Fixture::new();
    // Opaque white columns between fully transparent *black* ones: every
    // reduction block mixes the two, as at an anti-aliased edge.
    let image = image::RgbaImage::from_fn(2400, 1200, |x, _| {
        if x % 2 == 0 {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    });
    image.save(fx.path("edge.png")).unwrap();

    let decoded = image::open(rendition_path(&fx.resolve("edge.png", 1024).0))
        .unwrap()
        .to_rgba8();
    let edge: Vec<_> = decoded
        .pixels()
        .filter(|p| p.0[3] > 0 && p.0[3] < 255)
        .collect();
    assert!(
        !edge.is_empty(),
        "the fixture must produce partially transparent edge pixels"
    );
    assert!(
        edge.iter().all(|p| p.0[..3].iter().all(|&c| c >= 250)),
        "edge pixels stay white, not a dark halo: {:?}",
        edge.iter().take(3).collect::<Vec<_>>()
    );
}

#[test]
fn an_oversized_file_is_rejected_before_its_header_is_read() {
    let fx = Fixture::new();
    // Sparse, so the test does not write 200 MB.
    let file = File::create(fx.path("huge.jpg")).unwrap();
    file.set_len(crate::thumbnails::MAX_IMAGE_FILE_BYTES + 1)
        .unwrap();

    let error = resolve_preview_image(&fx.path("huge.jpg"), 1024, fx.cache.path()).unwrap_err();
    assert!(error.to_string().contains("too large"), "{error}");
}

/// AVIF fixtures shared with the crop and thumbnail tests.
fn avif_fixture(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match name {
        "gradient-4000x3000-10bit.avif" => {
            root.join("tests/fixtures/gradient-4000x3000-10bit.avif")
        }
        _ => root.join("test_support/fixtures").join(name),
    }
}

/// #2107: a photo-sized, 10-bit AVIF must not depend on the webview's AVIF
/// support or the full-frame PNG fallback; the pane gets a fitted rendition
/// decoded by the bundled decoder, as its thumbnail is.
#[test]
fn a_large_avif_gets_a_rendition_fitted_to_the_edge() {
    let fx = Fixture::new();
    fs::copy(
        avif_fixture("gradient-4000x3000-10bit.avif"),
        fx.path("photo.AVIF"),
    )
    .unwrap();

    let (answer, resolution) = fx.resolve("photo.AVIF", 2048);
    assert!(
        matches!(resolution, Resolution::Generated { .. }),
        "{resolution:?}"
    );
    let path = rendition_path(&answer);
    assert_eq!(path.extension().unwrap(), "jpg", "opaque AVIF → JPEG");
    let decoded = image::open(&path).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (2048, 1536));

    // The second request is served from the cache without decoding again.
    assert_eq!(
        fx.resolve("photo.AVIF", 2048),
        (answer, Resolution::CacheHit)
    );
}

/// #2107: even a still AVIF within the edge is rendered by the backend
/// decoder (never upscaled), with its orientation applied, instead of being
/// left to a webview that may not decode AVIF at all.
#[test]
fn a_small_still_avif_gets_an_upright_rendition_at_its_own_size() {
    let fx = Fixture::new();
    let fixture = avif_fixture("image-crop-oriented.avif");
    fs::copy(&fixture, fx.path("small.avif")).unwrap();

    let decoded = image::open(rendition_path(&fx.resolve("small.avif", 1024).0)).unwrap();
    let expected = explorer_avif::decode_frame(&fs::read(&fixture).unwrap(), 0).unwrap();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (expected.metadata.width, expected.metadata.height)
    );
    assert_eq!(
        (decoded.width(), decoded.height()),
        (8, 12),
        "orientation applied"
    );
}

#[test]
fn a_high_bit_depth_avif_gets_a_rendition() {
    let fx = Fixture::new();
    fs::copy(
        avif_fixture("image-crop-sixteen-bit.avif"),
        fx.path("deep.avif"),
    )
    .unwrap();
    let decoded = image::open(rendition_path(&fx.resolve("deep.avif", 1024).0)).unwrap();
    assert!(decoded.width() > 0 && decoded.height() > 0);
}

/// An animated AVIF stays the original so a webview that can play it does;
/// one that cannot falls back to the backend's first-frame PNG.
#[test]
fn an_animated_avif_stays_the_original() {
    let fx = Fixture::new();
    fs::copy(
        avif_fixture("image-crop-animation.avif"),
        fx.path("anim.avif"),
    )
    .unwrap();
    assert_eq!(
        fx.resolve("anim.avif", 1024),
        (PreviewImageSource::Original, Resolution::Original)
    );
    assert!(fx.cache_entries().is_empty());
}

#[test]
fn a_corrupt_avif_is_an_error_not_a_rendition() {
    let fx = Fixture::new();
    fs::write(fx.path("broken.avif"), b"not an avif").unwrap();
    assert!(resolve_preview_image(&fx.path("broken.avif"), 1024, fx.cache.path()).is_err());
    assert!(fx.cache_entries().is_empty());
}

/// The cICP chunk of a PNG rendition, and its bit depth.
fn png_cicp(path: &Path) -> (Option<png::CodingIndependentCodePoints>, png::BitDepth) {
    let reader = png::Decoder::new(std::io::BufReader::new(fs::File::open(path).unwrap()))
        .read_info()
        .unwrap();
    let info = reader.info();
    (info.coding_independent_code_points, info.bit_depth)
}

/// #2107 review: an AVIF that signals BT.2020/PQ by CICP alone must not become
/// an untagged JPEG (shown as sRGB). The rendition is a 16-bit PNG carrying the
/// same cICP the webview would have honoured on the original.
#[test]
fn a_cicp_only_hdr_avif_keeps_its_colour_signalling() {
    let fx = Fixture::new();
    fs::copy(avif_fixture("image-crop-hdr.avif"), fx.path("hdr.avif")).unwrap();
    let metadata = explorer_avif::probe(&fs::read(fx.path("hdr.avif")).unwrap()).unwrap();
    assert_eq!(
        (metadata.color_primaries, metadata.transfer_function),
        (9, 16),
        "fixture is BT.2020/PQ"
    );

    let path = rendition_path(&fx.resolve("hdr.avif", 1024).0);
    assert_eq!(path.extension().unwrap(), "png", "{path:?}");
    let (cicp, depth) = png_cicp(&path);
    let cicp = cicp.expect("cICP chunk");
    assert_eq!(
        (
            cicp.color_primaries,
            cicp.transfer_function,
            cicp.matrix_coefficients,
            cicp.is_video_full_range_image
        ),
        (9, 16, 0, true)
    );
    assert_eq!(
        depth,
        png::BitDepth::Sixteen,
        "12-bit PQ is not banded to 8"
    );
    let decoded = image::open(&path).unwrap();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (metadata.width, metadata.height)
    );
}

/// The same signalling survives the downscale of a CICP-only AVIF.
#[test]
fn a_cicp_only_avif_rendition_is_fitted_and_tagged() {
    let fx = Fixture::new();
    fs::copy(
        avif_fixture("image-crop-sixteen-bit.avif"),
        fx.path("deep.avif"),
    )
    .unwrap();
    let path = rendition_path(&fx.resolve("deep.avif", 256).0);
    let (cicp, _) = png_cicp(&path);
    let cicp = cicp.expect("cICP chunk");
    assert_eq!((cicp.color_primaries, cicp.transfer_function), (9, 16));
    let decoded = image::open(&path).unwrap();
    assert!(decoded.width().max(decoded.height()) <= 256);
}

/// An AVIF with an ICC profile keeps it, alone: CICP is then not
/// authoritative, and PNG 3 would let a cICP chunk override the profile.
#[test]
fn an_icc_tagged_avif_rendition_keeps_only_its_profile() {
    let fx = Fixture::new();
    fs::copy(avif_fixture("image-crop-static.avif"), fx.path("icc.avif")).unwrap();
    let path = rendition_path(&fx.resolve("icc.avif", 1024).0);
    // The fixture is translucent, so the rendition is a PNG.
    let reader = png::Decoder::new(std::io::BufReader::new(fs::File::open(&path).unwrap()))
        .read_info()
        .unwrap();
    assert!(reader.info().icc_profile.is_some(), "ICC kept");
    assert!(reader.info().coding_independent_code_points.is_none());
}

#[test]
fn only_srgb_or_unspecified_cicp_counts_as_srgb() {
    let cicp = |color_primaries, transfer_function| explorer_avif::Metadata {
        color_primaries,
        transfer_function,
        ..Default::default()
    };
    for (primaries, transfer) in [(1, 13), (2, 2), (1, 2), (2, 13), (0, 0)] {
        assert!(
            avif_cicp_is_srgb(&cicp(primaries, transfer)),
            "{primaries}/{transfer}"
        );
    }
    // Display P3, BT.2020 PQ/HLG, BT.709 transfer.
    for (primaries, transfer) in [(12, 13), (9, 16), (9, 18), (1, 1)] {
        assert!(
            !avif_cicp_is_srgb(&cicp(primaries, transfer)),
            "{primaries}/{transfer}"
        );
    }
}

// ─── PNGs decoded row by row (#2142) ────────────────────────────────────────

#[path = "png_fixtures.rs"]
mod png_fixtures;
use png_fixtures::{adam7_png, assemble, random_png, split_chunks, PNG_LAYOUTS};

fn whole_then_downscaled(path: &Path, max_edge: u32) -> DynamicImage {
    downscale(decode_image_ungated(path, max_edge).unwrap(), max_edge)
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(512))]

    /// The row-by-row decode gives exactly the whole decode's downscale, for
    /// every layout, size and reduction ratio (bands of uneven height
    /// included).
    #[test]
    fn a_png_decoded_row_by_row_matches_the_whole_decode_downscaled(
        width in 1u32..160,
        height in 1u32..160,
        layout in 0..PNG_LAYOUTS.len(),
        trns: bool,
        edge_fraction in 0.0f64..1.0,
        seed: u64,
    ) {
        let longest = width.max(height);
        proptest::prop_assume!(longest > 1);
        let max_edge = 1 + ((longest - 1) as f64 * edge_fraction) as u32;
        let dir = tempdir().unwrap();
        let path = dir.path().join("source.png");
        fs::write(&path, random_png((width, height), PNG_LAYOUTS[layout], trns, seed)).unwrap();

        let streamed = decode_png_scaled(&path, max_edge).unwrap().expect("not interlaced");
        let whole = whole_then_downscaled(&path, max_edge);
        proptest::prop_assert_eq!(streamed.color(), whole.color());
        proptest::prop_assert_eq!((streamed.width(), streamed.height()), (whole.width(), whole.height()));
        proptest::prop_assert!(streamed.as_bytes() == whole.as_bytes(), "pixels differ");
    }
}

#[test]
fn an_interlaced_png_keeps_the_whole_decode() {
    let fx = Fixture::new();
    let image = opaque(600, 400);
    fs::write(fx.path("adam7.png"), adam7_png(&image)).unwrap();
    image.save(fx.path("plain.png")).unwrap();

    assert!(
        decode_png_scaled(&fx.path("adam7.png"), 256)
            .unwrap()
            .is_none(),
        "Adam7 passes span the frame: not decoded row by row"
    );
    let interlaced = fs::read(rendition_path(&fx.resolve("adam7.png", 256).0)).unwrap();
    let plain = fs::read(rendition_path(&fx.resolve("plain.png", 256).0)).unwrap();
    assert!(interlaced == plain, "the same picture, the same rendition");
}

/// A 600×400 RGB PNG's chunks.
fn png_chunks() -> Vec<([u8; 4], Vec<u8>)> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(
            opaque(600, 400).as_raw(),
            600,
            400,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    split_chunks(&bytes).unwrap()
}

/// Damage the whole decode tolerates renders row by row too (the GPUI shell
/// has no original to fall back on).
fn assert_renders_like_the_whole_decode(fx: &Fixture, name: &str) {
    let path = fx.path(name);
    assert!(
        decode_image_ungated(&path, 256).is_ok(),
        "the whole decode takes it"
    );
    let rendition = image::open(rendition_path(&fx.resolve(name, 256).0)).unwrap();
    assert_eq!((rendition.width(), rendition.height()), (256, 171));
}

#[test]
fn a_png_with_a_wrong_zlib_checksum_renders_as_the_whole_decode_does() {
    let fx = Fixture::new();
    let mut chunks = png_chunks();
    // The Adler-32 closing the image data; every chunk CRC stays valid.
    let idat = chunks
        .iter_mut()
        .rev()
        .find(|(kind, _)| kind == b"IDAT")
        .unwrap();
    *idat.1.last_mut().unwrap() ^= 0x55;
    fs::write(fx.path("adler.png"), assemble(&chunks)).unwrap();

    assert_renders_like_the_whole_decode(&fx, "adler.png");
}

#[test]
fn a_png_cut_off_in_a_chunk_after_its_image_data_renders_as_the_whole_decode_does() {
    let fx = Fixture::new();
    let mut chunks = png_chunks();
    assert_eq!(&chunks.pop().unwrap().0, b"IEND");
    let mut bytes = assemble(&chunks);
    // A tEXt chunk announcing 100 bytes, cut off after 11.
    bytes.extend_from_slice(&100u32.to_be_bytes());
    bytes.extend_from_slice(b"tEXtComment\0abc");
    fs::write(fx.path("cut.png"), bytes).unwrap();

    assert_renders_like_the_whole_decode(&fx, "cut.png");
}

#[test]
fn a_truecolour_png_with_a_ragged_suggested_palette_renders() {
    let fx = Fixture::new();
    let mut chunks = png_chunks();
    // A suggested PLTE (never expanded for truecolour) of 10 bytes.
    chunks.insert(1, (*b"PLTE", vec![7; 10]));
    fs::write(fx.path("suggested.png"), assemble(&chunks)).unwrap();

    assert_renders_like_the_whole_decode(&fx, "suggested.png");
}

/// Past the decode budget as a whole frame (5800² × 8 B = 257 MiB > 256 MiB),
/// with translucent pixels: the whole decode refused it.
#[test]
fn a_translucent_16_bit_png_too_large_to_decode_whole_gets_a_rendition() {
    let fx = Fixture::new();
    let side = 5800u32;
    let file = File::create(fx.path("huge.png")).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), side, side);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Sixteen);
    encoder.set_compression(png::Compression::Fastest);
    let mut stream = encoder
        .write_header()
        .unwrap()
        .into_stream_writer()
        .unwrap();
    // Left half opaque red, right half half-transparent blue.
    let row: Vec<u8> = (0..side)
        .flat_map(|x| match x < side / 2 {
            true => [0xFF, 0xFF, 0, 0, 0, 0, 0xFF, 0xFF],
            false => [0, 0, 0, 0, 0xFF, 0xFF, 0x80, 0x00],
        })
        .collect();
    for _ in 0..side {
        std::io::Write::write_all(&mut stream, &row).unwrap();
    }
    stream.finish().unwrap();
    assert!(
        decode_image_ungated(&fx.path("huge.png"), 1024).is_err(),
        "the fixture must be refused whole"
    );

    let path = rendition_path(&fx.resolve("huge.png", 1024).0);
    assert_eq!(path.extension().unwrap(), "png", "translucent: kept as PNG");
    let rendition = image::open(&path).unwrap().to_rgba8();
    assert_eq!(rendition.dimensions(), (1024, 1024));
    assert_eq!(rendition.get_pixel(10, 500).0, [255, 0, 0, 255]);
    assert_eq!(rendition.get_pixel(1000, 500).0, [0, 0, 255, 128]);
}

/// png 0.18 accepts a PLTE that is not whole RGB entries and then panics
/// expanding it (found by `tests/png_rows_fuzz.rs`).
#[test]
fn a_png_whose_palette_is_not_whole_entries_is_an_error_not_a_panic() {
    let fx = Fixture::new();
    let png = random_png(
        (600, 400),
        (png::ColorType::Indexed, png::BitDepth::Eight),
        false,
        7,
    );
    let mut chunks = split_chunks(&png).unwrap();
    let palette = chunks.iter_mut().find(|(kind, _)| kind == b"PLTE").unwrap();
    palette.1.pop();
    fs::write(fx.path("palette.png"), assemble(&chunks)).unwrap();

    assert!(resolve_preview_image(&fx.path("palette.png"), 256, fx.cache.path()).is_err());
    assert!(fx.cache_entries().is_empty());
    // The tile thumbnails' whole decode refuses it too.
    assert!(decode_image_ungated(&fx.path("palette.png"), 128).is_err());
}

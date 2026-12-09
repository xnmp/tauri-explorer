//! Reading and decoding a preview picture within its budget (#208, scar
//! A:185; `domain::image_budget`).
//!
//! The format is sniffed from the bytes, never the file name: content that
//! is no known raster format is tried as SVG, the way GPUI's image loader
//! does, and anything else is no picture. Every decode first checks the
//! bytes it is about to decode, so a file changed between two reads is
//! checked again rather than trusted. A decode runs under the platform's
//! decoder limits and keeps no more frames than its plan.

use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use image::{AnimationDecoder as _, ImageDecoder as _};
use resvg::{tiny_skia, usvg};

use crate::domain::image_budget::{self, Animation, Plan};

/// The bytes hold no picture this build decodes within the budget (or the
/// file could not be read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoPicture;

/// What a picture's bytes hold, and how they decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    /// The picture's own size (the info row's Pixels).
    pub pixels: (u32, u32),
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Raster {
        format: image::ImageFormat,
        plan: Plan,
        animated: bool,
    },
    /// Drawn from a raster of this size.
    Svg { raster: (u32, u32) },
}

impl Probe {
    /// Pixels a decode keeps: every animated frame, or the SVG's raster.
    pub fn decoded_pixels(&self) -> u64 {
        match self.kind {
            Kind::Raster { plan, .. } => image_budget::decoded_pixels(self.pixels, plan.frames()),
            Kind::Svg { raster } => image_budget::decoded_pixels(raster, 1),
        }
    }

    /// Frames a decode keeps.
    pub fn frames(&self) -> u32 {
        match self.kind {
            Kind::Raster { plan, .. } => plan.frames(),
            Kind::Svg { .. } => 1,
        }
    }
}

/// Reads the picture at `path`: a regular file within the decode budget's
/// file size, read once and bounded even if it grows. Gzipped content (an
/// SVGZ) is inflated here, within the same bound.
pub fn read(path: &Path) -> Result<Vec<u8>, NoPicture> {
    let meta = std::fs::metadata(path).map_err(|_| NoPicture)?;
    if !meta.is_file() || !image_budget::file_readable(meta.len()) {
        return Err(NoPicture);
    }
    let file = std::fs::File::open(path).map_err(|_| NoPicture)?;
    let bytes = bounded(file)?;
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return bounded(flate2::read::GzDecoder::new(bytes.as_slice()));
    }
    Ok(bytes)
}

fn bounded(from: impl Read) -> Result<Vec<u8>, NoPicture> {
    let limit = explorer_platform::thumbnails::MAX_IMAGE_FILE_BYTES;
    let mut bytes = Vec::new();
    from.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| NoPicture)?;
    if image_budget::file_readable(bytes.len() as u64) {
        Ok(bytes)
    } else {
        Err(NoPicture)
    }
}

/// What `bytes` hold. An error when they hold no picture this build
/// decodes, or one too large to decode.
pub fn probe(bytes: &[u8]) -> Result<Probe, NoPicture> {
    match image::guess_format(bytes) {
        Ok(format) => probe_raster(bytes, format),
        Err(_) => probe_svg(bytes),
    }
}

fn probe_raster(bytes: &[u8], format: image::ImageFormat) -> Result<Probe, NoPicture> {
    use image::ImageFormat as F;
    let animation = match format {
        F::Gif => Some(image_budget::gif_animation(bytes).ok_or(NoPicture)?),
        F::WebP => image_budget::webp_animation(bytes),
        F::Png => image_budget::apng_animation(bytes),
        _ => None,
    };
    let (canvas, native, frames) = match animation {
        Some(Animation { canvas, frames }) => {
            // The decoder must at least read the header.
            frames_decoder(bytes, format)?;
            (
                canvas,
                canvas.0 as u64 * canvas.1 as u64 * image_budget::RGBA,
                frames,
            )
        }
        None => {
            let decoder = still_decoder(bytes, format)?;
            (decoder.dimensions(), decoder.total_bytes(), 1)
        }
    };
    let plan = image_budget::plan_raster(canvas, native, frames);
    if plan == Plan::Refuse {
        return Err(NoPicture);
    }
    Ok(Probe {
        pixels: canvas,
        kind: Kind::Raster {
            format,
            plan,
            animated: animation.is_some(),
        },
    })
}

fn probe_svg(bytes: &[u8]) -> Result<Probe, NoPicture> {
    let size = svg_tree(bytes)?.size();
    let raster = image_budget::svg_raster((size.width(), size.height())).ok_or(NoPicture)?;
    Ok(Probe {
        pixels: (size.width().round() as u32, size.height().round() as u32),
        kind: Kind::Svg { raster },
    })
}

/// The decoder for a still picture, under the platform's limits; reading
/// it parses the header only.
fn still_decoder(
    bytes: &[u8],
    format: image::ImageFormat,
) -> Result<Box<dyn image::ImageDecoder + '_>, NoPicture> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(explorer_platform::thumbnails::decode_limits());
    reader
        .into_decoder()
        .map(|d| Box::new(d) as _)
        .map_err(|_| NoPicture)
}

/// The frames of an animation, under the platform's limits.
fn frames_decoder(
    bytes: &[u8],
    format: image::ImageFormat,
) -> Result<image::Frames<'_>, NoPicture> {
    use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
    let limits = explorer_platform::thumbnails::decode_limits;
    let fail = |_| NoPicture;
    match format {
        image::ImageFormat::Gif => {
            let mut d = GifDecoder::new(Cursor::new(bytes)).map_err(fail)?;
            d.set_limits(limits()).map_err(fail)?;
            Ok(d.into_frames())
        }
        image::ImageFormat::WebP => {
            let mut d = WebPDecoder::new(Cursor::new(bytes)).map_err(fail)?;
            d.set_limits(limits()).map_err(fail)?;
            d.set_background_color(image::Rgba([0, 0, 0, 0]))
                .map_err(fail)?;
            Ok(d.into_frames())
        }
        image::ImageFormat::Png => {
            let d = PngDecoder::with_limits(Cursor::new(bytes), limits()).map_err(fail)?;
            Ok(d.apng().map_err(fail)?.into_frames())
        }
        _ => Err(NoPicture),
    }
}

/// Decodes `bytes` into the frames to draw, in BGRA with straight alpha
/// (GPUI's `RenderImage`): every frame of an animation within the budget,
/// its first frame alone beyond it, and an SVG at its budgeted raster.
pub fn decode(bytes: &[u8]) -> Result<Vec<image::Frame>, NoPicture> {
    let probe = probe(bytes)?;
    let mut frames = match probe.kind {
        Kind::Svg { raster } => vec![render_svg(bytes, raster)?],
        Kind::Raster {
            format,
            animated: true,
            plan,
        } => {
            let frames: Vec<image::Frame> = frames_decoder(bytes, format)?
                .take(plan.frames() as usize)
                .map_while(Result::ok)
                .collect();
            if frames.is_empty() {
                return Err(NoPicture);
            }
            frames
        }
        Kind::Raster { format, .. } => vec![decode_still(bytes, format)?],
    };
    for frame in &mut frames {
        for pixel in frame.buffer_mut().as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
    Ok(frames)
}

fn decode_still(bytes: &[u8], format: image::ImageFormat) -> Result<image::Frame, NoPicture> {
    let mut decoder = still_decoder(bytes, format)?;
    let orientation = decoder.orientation().map_err(|_| NoPicture)?;
    let decoded = image::DynamicImage::from_decoder(decoder).map_err(|_| NoPicture)?;
    // The decoder's buffer goes before the turned copy is made.
    let mut rgba = image::DynamicImage::ImageRgba8(decoded.into_rgba8());
    rgba.apply_orientation(orientation);
    Ok(image::Frame::new(rgba.into_rgba8()))
}

fn render_svg(bytes: &[u8], (w, h): (u32, u32)) -> Result<image::Frame, NoPicture> {
    let tree = svg_tree(bytes)?;
    let size = tree.size();
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or(NoPicture)?;
    let scale = tiny_skia::Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
    resvg::render(&tree, scale, &mut pixmap.as_mut());
    let mut data = pixmap.take();
    // Premultiplied RGBA to straight alpha, as GPUI's SVG renderer does;
    // the caller swaps to BGRA.
    for px in data.as_chunks_mut::<4>().0 {
        if px[3] > 0 {
            let a = px[3] as f32 / 255.0;
            for c in &mut px[..3] {
                *c = (*c as f32 / a) as u8;
            }
        }
    }
    let buffer = image::RgbaImage::from_raw(w, h, data).ok_or(NoPicture)?;
    Ok(image::Frame::new(buffer))
}

fn svg_tree(bytes: &[u8]) -> Result<usvg::Tree, NoPicture> {
    usvg::Tree::from_data(bytes, &svg_options()).map_err(|_| NoPicture)
}

/// SVG parsing as a picture (an SVG in `<img>`, as the WebView shows it):
/// the system's fonts, embedded raster images only within the decode
/// budget, and no files beside the SVG.
fn svg_options() -> usvg::Options<'static> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fontdb = FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        })
        .clone();
    let embedded = usvg::ImageHrefResolver::default_data_resolver();
    usvg::Options {
        fontdb,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(move |mime, data, options| {
                let raster = image::guess_format(&data).is_ok();
                if raster && probe(&data).is_err() {
                    return None;
                }
                embedded(mime, data, options)
            }),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    /// A PNG whose header claims `w`×`h` (`depth`-bit RGBA): one empty
    /// IDAT, valid CRCs, so only the claimed size can refuse it.
    fn claimed_png(w: u32, h: u32, depth: u8) -> Vec<u8> {
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend((data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend(kind);
            out.extend(data);
            let crc = crc32(&out[start..]);
            out.extend(crc.to_be_bytes());
        }
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &b in bytes {
                crc ^= b as u32;
                for _ in 0..8 {
                    crc = if crc & 1 != 0 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = w.to_be_bytes().to_vec();
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([depth, 6, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(
            &mut out,
            b"IDAT",
            &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
        );
        chunk(&mut out, b"IEND", &[]);
        out
    }

    fn gif(w: u16, h: u16, frames: u32) -> Vec<u8> {
        let mut b = b"GIF89a".to_vec();
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend([0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        b.extend([0x21, 0xFF, 11]);
        b.extend(b"NETSCAPE2.0");
        b.extend([3, 1, 0, 0, 0]);
        for _ in 0..frames {
            b.extend([0x21, 0xF9, 4, 0, 10, 0, 0, 0]);
            b.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 1, 0x44, 0]);
        }
        b.push(0x3B);
        b
    }

    fn svg(w: u32, h: u32) -> Vec<u8> {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect width="{w}" height="{h}" fill="red"/></svg>"#
        )
        .into_bytes()
    }

    #[test]
    fn a_picture_decodes_to_bgra_frames() {
        let frames = decode(&png(3, 2)).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].buffer().dimensions(), (3, 2));
        assert_eq!(
            &frames[0].buffer().as_raw()[..4],
            &[30, 20, 10, 255],
            "BGRA"
        );
        assert_eq!(probe(&png(3, 2)).unwrap().pixels, (3, 2));
    }

    #[test]
    fn a_crafted_header_is_refused_before_decoding() {
        // Each fits w×h×4 in 256 MiB or names a side past 16384.
        assert!(
            probe(&claimed_png(8192, 8192, 16)).is_err(),
            "16-bit 8192²: 512 MiB"
        );
        assert!(decode(&claimed_png(8192, 8192, 16)).is_err());
        assert!(probe(&claimed_png(16_385, 1, 8)).is_err());
        assert!(probe(&claimed_png(65_535, 65_535, 8)).is_err());
        assert_eq!(
            probe(&claimed_png(8192, 8192, 8)).unwrap().pixels,
            (8192, 8192)
        );
    }

    #[test]
    fn a_huge_animation_keeps_only_its_first_frame() {
        let bomb = gif(8192, 8192, 1000);
        assert!(bomb.len() < 32 * 1024, "{} bytes", bomb.len());
        let p = probe(&bomb).unwrap();
        assert_eq!(p.pixels, (8192, 8192));
        assert_eq!(p.frames(), 1);
        assert_eq!(p.decoded_pixels(), 8192 * 8192);

        // Past the budget (20 frames of 2048² = 320 MiB), only one frame
        // is decoded at all.
        let over = gif(2048, 2048, 20);
        assert_eq!(probe(&over).unwrap().frames(), 1);
        assert_eq!(decode(&over).unwrap().len(), 1);

        let small = gif(30, 20, 12);
        let p = probe(&small).unwrap();
        assert_eq!((p.frames(), p.decoded_pixels()), (12, 30 * 20 * 12));
        assert_eq!(decode(&small).unwrap().len(), 12, "a small one animates");
    }

    #[test]
    fn the_format_comes_from_the_content_not_the_name() {
        // GIF bytes go through the GIF budget wherever they are found.
        let p = probe(&gif(65_535, 65_535, 2));
        assert!(p.is_err(), "{p:?}: past 16384 a side");
        assert!(probe(b"not a picture at all").is_err());
        assert!(probe(b"<svg").is_err(), "an SVG that does not parse");
        assert!(probe(&[0u8; 64]).is_err());
        // ICNS has no decoder here.
        assert!(probe(b"icns\0\0\0\x10it32\0\0\0\x08").is_err());
    }

    #[test]
    fn an_svg_is_drawn_at_its_budgeted_raster() {
        let p = probe(&svg(100, 50)).unwrap();
        assert_eq!(p.pixels, (100, 50));
        assert_eq!(p.decoded_pixels(), 200 * 100, "twice its size");
        let frames = decode(&svg(100, 50)).unwrap();
        assert_eq!(frames[0].buffer().dimensions(), (200, 100));
        assert_eq!(
            &frames[0].buffer().as_raw()[..4],
            &[0, 0, 255, 255],
            "red, BGRA"
        );

        let p = probe(&svg(8192, 8192)).unwrap();
        assert_eq!(p.pixels, (8192, 8192));
        assert!(
            p.decoded_pixels() * 4 <= explorer_platform::thumbnails::MAX_IMAGE_ALLOC_BYTES,
            "{}",
            p.decoded_pixels()
        );
    }

    #[test]
    fn an_svg_draws_no_files_beside_it_and_no_oversized_embedded_picture() {
        use base64::Engine as _;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("side.png"), png(4, 4)).unwrap();
        let embed = |href: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="4"><image width="4" height="4" xlink:href="{href}"/></svg>"#
            )
        };
        let painted = |svg: String| {
            let frames = decode(svg.as_bytes()).unwrap();
            frames[0].buffer().as_raw().chunks(4).any(|px| px[3] > 0)
        };
        let data = |bytes: &[u8]| {
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(bytes)
            )
        };
        assert!(
            painted(embed(&data(&png(4, 4)))),
            "an embedded picture draws"
        );
        // The parsed picture keeps an `<image>` only when it may decode.
        let images = |svg: String| svg_tree(svg.as_bytes()).unwrap().root().children().len();
        assert_eq!(images(embed(&data(&png(4, 4)))), 1);
        // Wider than 16384 (cheap to hold, so only the budget refuses it).
        let wide = data(&gif(16_385, 1, 1)).replace("image/png", "image/gif");
        assert_eq!(images(embed(&wide)), 0, "past the budget it is dropped");
        let side = dir.path().join("side.png");
        assert_eq!(
            images(embed(side.to_str().unwrap())),
            0,
            "no file beside it"
        );
        assert!(!painted(embed(side.to_str().unwrap())));
    }

    #[test]
    fn reading_is_bounded_and_svgz_is_inflated() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.png");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(explorer_platform::thumbnails::MAX_IMAGE_FILE_BYTES + 1)
            .unwrap();
        assert!(read(&big).is_err());
        assert!(read(dir.path()).is_err(), "not a file");

        let svgz = dir.path().join("a.svgz");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&svg(10, 10)).unwrap();
        std::fs::write(&svgz, gz.finish().unwrap()).unwrap();
        let bytes = read(&svgz).unwrap();
        assert_eq!(probe(&bytes).unwrap().pixels, (10, 10));

        // A gzip bomb inflates no further than the file bound.
        let bomb = dir.path().join("bomb.svg");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        let zeros = vec![0u8; 1 << 20];
        for _ in 0..201 {
            gz.write_all(&zeros).unwrap();
        }
        std::fs::write(&bomb, gz.finish().unwrap()).unwrap();
        assert!(read(&bomb).is_err());
    }
}

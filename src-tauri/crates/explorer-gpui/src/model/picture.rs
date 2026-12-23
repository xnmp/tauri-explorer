//! Reading and decoding a preview picture within its budget (#208, scar
//! A:185; `domain::image_budget`).
//!
//! The format is sniffed from the bytes, never the file name: content that
//! is no known raster format (or gzip) is tried as SVG, and anything else
//! is no picture.
//!
//! The preview's load reads only a bounded header ([`probe_file`]) for the
//! Pixels row, and refuses a header no decode could draw. It guards
//! nothing: the decode does its own single read ([`load_file`]) and is the
//! guard. It plans from the header of the bytes it decodes what the
//! decoder holds (a JPEG decoder's copy of the file, a progressive one's
//! coefficients, an animation decoder's canvases), counts animation frames
//! as they arrive, and holds no more than the budget at its peak. A still
//! decodes straight from the file into one buffer, converted to RGBA and
//! oriented in place. A still too large to decode whole draws the
//! platform's display-sized rendition instead ([`load_file_or_rendition`]:
//! a JPEG, USER-4; a PNG, WebP or BMP whose own decode fits, USER-4b). An SVG's source is capped before it is parsed, it is
//! parsed once, in the rasteriser's child process (`model::svg_raster`,
//! whose hard limits are the guard), and its filters' work is bounded
//! before it renders, as a first guess. What a decode keeps is
//! counted from what it produced ([`decoded_pixels`]), never from a
//! header.

use std::io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use image::{AnimationDecoder as _, ImageDecoder, ImageFormat};
use resvg::{tiny_skia, usvg};

use crate::domain::image_budget::{
    self, Animated, FilterStep, FilterUse, FrameBudget, JpegFrame, Plan, RGBA, SVG_MAX_SOURCE_BYTES,
};
use explorer_platform::thumbnails::{decode_limits, MAX_IMAGE_FILE_BYTES};

/// The bytes hold no picture this build decodes within the budget (or the
/// file could not be read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoPicture;

fn fail<E>(_: E) -> NoPicture {
    NoPicture
}

/// What the preview's load shows for a picture: its own size (the Pixels
/// row), when its header tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub pixels: Option<(u32, u32)>,
}

/// The pixels decoded `frames` hold: what a picture keeps, counted from
/// the decode's result.
pub fn decoded_pixels(frames: &[image::Frame]) -> u64 {
    frames
        .iter()
        .map(|f| f.buffer().as_raw().len() as u64 / RGBA)
        .sum()
}

/// How much of a file the load reads for a picture's header.
pub const HEADER_BYTES: u64 = 1 << 20;

/// How much the decode reads to sniff a format before it rereads from the
/// start.
const SNIFF_BYTES: u64 = 4096;

/// A picture read for drawing.
pub enum Loaded {
    /// Raster frames decoded within the budget, BGRA with straight alpha
    /// (GPUI's `RenderImage`).
    Frames(Vec<image::Frame>),
    /// SVG source within [`SVG_MAX_SOURCE_BYTES`], for [`render_svg`].
    Svg(Vec<u8>),
}

enum Sniff {
    Gzip,
    Raster(ImageFormat),
    Svg,
}

fn sniff(head: &[u8]) -> Sniff {
    if head.starts_with(&[0x1f, 0x8b]) {
        return Sniff::Gzip;
    }
    match image::guess_format(head) {
        Ok(format) => Sniff::Raster(format),
        Err(_) => Sniff::Svg,
    }
}

/// `path` as a regular file within the decode budget's file size, and its
/// length.
fn open(path: &Path) -> Result<(std::fs::File, u64), NoPicture> {
    let meta = std::fs::metadata(path).map_err(fail)?;
    if !meta.is_file() || !image_budget::file_readable(meta.len()) {
        return Err(NoPicture);
    }
    Ok((std::fs::File::open(path).map_err(fail)?, meta.len()))
}

/// Everything `from` holds, refused past `limit` bytes however much more
/// it holds.
fn bounded(from: impl Read, limit: u64) -> Result<Vec<u8>, NoPicture> {
    let mut bytes = Vec::new();
    from.take(limit + 1).read_to_end(&mut bytes).map_err(fail)?;
    if bytes.len() as u64 <= limit {
        Ok(bytes)
    } else {
        Err(NoPicture)
    }
}

fn inflate_svg(from: impl Read) -> Result<Vec<u8>, NoPicture> {
    bounded(flate2::read::GzDecoder::new(from), SVG_MAX_SOURCE_BYTES)
}

// ── The load: a bounded header ────────────────────────────────────────────

/// What the picture at `path` holds, from its header (at most
/// [`HEADER_BYTES`] and what the decoder reads of its header). An error
/// when it holds no picture this build decodes, or one too large to.
pub fn probe_file(path: &Path) -> Result<Probe, NoPicture> {
    let (file, len) = open(path)?;
    probe_stream(file, len)
}

fn probe_stream<R: Read + Seek>(mut input: R, len: u64) -> Result<Probe, NoPicture> {
    let mut head = Vec::new();
    (&mut input)
        .take(HEADER_BYTES)
        .read_to_end(&mut head)
        .map_err(fail)?;
    match sniff(&head) {
        Sniff::Gzip => {
            input.seek(SeekFrom::Start(0)).map_err(fail)?;
            let mut source = flate2::read::GzDecoder::new(BufReader::new(input));
            let mut head = Vec::new();
            (&mut source)
                .take(HEADER_BYTES)
                .read_to_end(&mut head)
                .map_err(fail)?;
            // The rest is counted, not kept: the decode's cap applies.
            let rest = std::io::copy(
                &mut source.take(SVG_MAX_SOURCE_BYTES + 1),
                &mut std::io::sink(),
            )
            .map_err(fail)?;
            if head.len() as u64 + rest > SVG_MAX_SOURCE_BYTES {
                return Err(NoPicture);
            }
            probe_svg(&head)
        }
        Sniff::Svg if len > SVG_MAX_SOURCE_BYTES => Err(NoPicture),
        Sniff::Svg => probe_svg(&head),
        Sniff::Raster(format) => {
            input.seek(SeekFrom::Start(0)).map_err(fail)?;
            probe_raster(&head, len, BufReader::new(input), format, true)
        }
    }
}

/// What in-memory `bytes` hold (an embedded or `data:` picture).
pub fn probe(bytes: &[u8]) -> Result<Probe, NoPicture> {
    match sniff(bytes) {
        Sniff::Gzip => probe_svg(&inflate_svg(bytes)?),
        Sniff::Svg if bytes.len() as u64 > SVG_MAX_SOURCE_BYTES => Err(NoPicture),
        Sniff::Svg => probe_svg(bytes),
        Sniff::Raster(format) => {
            probe_raster(bytes, bytes.len() as u64, Cursor::new(bytes), format, false)
        }
    }
}

/// A raster's size from its header, refused when its plan is (the decode
/// plans again from what it reads, and that plan is the guard), unless a
/// file (`rendition`) can draw from the platform's rendition: bytes in
/// memory (an SVG's embedded picture, which resvg decodes whole) cannot. A JPEG's
/// decoder reads its whole input, so its size comes from its frame header
/// (`SOFn`) instead, found by seeking over the segments before it.
fn probe_raster<R: BufRead + Seek>(
    head: &[u8],
    len: u64,
    input: R,
    format: ImageFormat,
    rendition: bool,
) -> Result<Probe, NoPicture> {
    let plan = match walk_frames(head, format)? {
        Some((kind, frames)) => {
            let canvas = raster_decoder(input, format)?.dimensions();
            (
                canvas,
                image_budget::plan_animation(kind, canvas, len, frames),
            )
        }
        None if format == ImageFormat::Jpeg => {
            // Its frame header, wherever its metadata puts it. Too large
            // to decode whole, it draws scaled ([`load_file_or_rendition`]).
            let frame = jpeg_frame(input).ok_or(NoPicture)?;
            let held = len.saturating_add(frame.coefficient_bytes());
            match image_budget::plan_still(frame.size, frame.native_bytes(), held) {
                Plan::Refuse if rendition && frame.renders_scaled() => {
                    (frame.size, Plan::Whole { frames: 1 })
                }
                plan => (frame.size, plan),
            }
        }
        None => {
            let decoder = raster_decoder(input, format)?;
            let (canvas, native) = (decoder.dimensions(), decoder.total_bytes());
            let rows_stream = format == ImageFormat::Png && image_budget::png_rows_stream(head);
            match image_budget::plan_still(canvas, native, 0) {
                Plan::Refuse
                    if rendition && image_budget::renders_scaled(canvas, native, rows_stream) =>
                {
                    (canvas, Plan::Whole { frames: 1 })
                }
                plan => (canvas, plan),
            }
        }
    };
    match plan {
        (_, Plan::Refuse) => Err(NoPicture),
        (canvas, _) => Ok(Probe {
            pixels: Some(canvas),
        }),
    }
}

/// An animation's container and the frames it names (an estimate that
/// plans the decode, which counts what it yields). `None` for a still
/// picture. A GIF is always an animation, as its decoder reads it.
fn walk_frames(bytes: &[u8], format: ImageFormat) -> Result<Option<(Animated, u32)>, NoPicture> {
    Ok(match format {
        ImageFormat::Gif => Some((Animated::Gif, image_budget::gif_frames(bytes).unwrap_or(1))),
        ImageFormat::WebP => image_budget::webp_frames(bytes)
            .map_err(fail)?
            .map(|frames| (Animated::WebP, frames)),
        ImageFormat::Png => image_budget::apng_frames(bytes).map(|frames| (Animated::Apng, frames)),
        _ => None,
    })
}

/// An SVG's size from its root element, never parsed here: unknown when
/// the root does not tell.
fn probe_svg(head: &[u8]) -> Result<Probe, NoPicture> {
    let root = image_budget::svg_root(head).ok_or(NoPicture)?;
    Ok(Probe {
        pixels: root.size.map(|(w, h)| (w.round() as u32, h.round() as u32)),
    })
}

/// What a JPEG's decoder holds beside the picture, from its frame header
/// read off `input`: its copy of the `len` bytes it decodes and, when
/// progressive, its coefficients.
fn jpeg_held(input: impl Read + Seek, len: u64) -> Result<u64, NoPicture> {
    let frame = jpeg_frame(input).ok_or(NoPicture)?;
    Ok(len.saturating_add(frame.coefficient_bytes()))
}

/// The frame header (`SOFn`) of the JPEG `input` holds, walking its
/// segments up to it as zune-jpeg does and seeking over each body
/// (metadata can run to megabytes); `None` when there is none before the
/// scan, or where the decoder stops.
///
/// Like the decoder, it resynchronises on stray bytes between segments:
/// a marker is a code after `0xFF`, past any `0xFF` fill, and `0xFF 0x00`
/// (a stuffed byte) is none.
fn jpeg_frame(input: impl Read + Seek) -> Option<JpegFrame> {
    fn byte(input: &mut impl Read) -> Option<u8> {
        let mut b = [0u8; 1];
        input.read_exact(&mut b).ok().map(|_| b[0])
    }
    let mut input = BufReader::with_capacity(4096, input);
    if (byte(&mut input)?, byte(&mut input)?) != (0xFF, 0xD8) {
        return None;
    }
    let mut last = 0u8;
    loop {
        let mut marker = byte(&mut input)?;
        if last == 0xFF && matches!(marker, 0xFF | 0x00) {
            while matches!(marker, 0xFF | 0x00) {
                last = marker;
                marker = byte(&mut input)?;
            }
        }
        if last != 0xFF {
            // Not a marker: a stray byte, skipped.
            last = marker;
            continue;
        }
        last = marker;
        // The scan (or the end) before any frame header, and what the
        // decoder refuses to read: arithmetic coding (DAC) and a height
        // given late (DNL).
        if matches!(marker, 0xD9 | 0xDA | 0xCC | 0xDC) {
            return None;
        }
        // Every other marker carries a length, as the decoder reads it.
        let len = u16::from_be_bytes([byte(&mut input)?, byte(&mut input)?]);
        let body = len.checked_sub(2)?;
        if marker == 0xDD && len != 4 {
            // A restart interval the decoder calls corrupt.
            return None;
        }
        // Other segments are skipped unread.
        if !JpegFrame::is_frame_marker(marker) {
            input.seek_relative(i64::from(body)).ok()?;
            continue;
        }
        // The frame header: one the decoder reads, or none.
        let mut payload = Vec::new();
        (&mut input)
            .take(u64::from(body))
            .read_to_end(&mut payload)
            .ok()?;
        return JpegFrame::parse(marker, &payload);
    }
}

// ── The decode: one read, within the budget ───────────────────────────────

/// Reads the picture at `path` once for drawing: a raster decoded within
/// the budget, or SVG source for [`render_svg`].
pub fn load_file(path: &Path) -> Result<Loaded, NoPicture> {
    let (mut file, len) = open(path)?;
    let mut head = Vec::new();
    (&mut file)
        .take(SNIFF_BYTES)
        .read_to_end(&mut head)
        .map_err(fail)?;
    file.seek(SeekFrom::Start(0)).map_err(fail)?;
    let loaded = match sniff(&head) {
        Sniff::Gzip => inflate_svg(BufReader::new(file)).map(Loaded::Svg),
        Sniff::Svg if len > SVG_MAX_SOURCE_BYTES => Err(NoPicture),
        Sniff::Svg => bounded(file, SVG_MAX_SOURCE_BYTES).map(Loaded::Svg),
        Sniff::Raster(format) => {
            let animated = is_animated(BufReader::new(&mut file), format)?;
            file.seek(SeekFrom::Start(0)).map_err(fail)?;
            if animated {
                decode_animation(&bounded(file, MAX_IMAGE_FILE_BYTES)?, format)
            } else {
                // Straight from the file: no copy of its bytes is held but
                // a JPEG decoder's own.
                let held = match format {
                    ImageFormat::Jpeg => {
                        let held = jpeg_held(&mut file, len)?;
                        file.seek(SeekFrom::Start(0)).map_err(fail)?;
                        held
                    }
                    _ => 0,
                };
                decode_still(raster_decoder(BufReader::new(file), format)?, held)
                    .map(|frame| Loaded::Frames(vec![frame]))
            }
        }
    }?;
    Ok(bgra(loaded))
}

/// The longest side of the rendition a picture too large to decode whole
/// draws: the largest the platform makes, beyond any display.
pub const RENDITION_EDGE: u32 = 4096;

/// [`load_file`] for the picture at wire path `source`, a codec's panic
/// failing it alone. A still too large to decode whole that its probe
/// admits draws the platform's display-sized rendition instead, as the
/// WebView's preview does: a JPEG (USER-4) decoded by libjpeg-turbo at a
/// reduced DCT scale, as Tiles thumbnails are, with its orientation
/// applied; a PNG, WebP or BMP (USER-4b) decoded in its own colour type
/// and reduced. A picture the probe admits whose decode failed anyway
/// asks too, and the platform's decode fails it the same way.
pub async fn load_file_or_rendition(source: String) -> Result<Loaded, NoPicture> {
    let path = crate::domain::wire::native(&source);
    let whole = contained(|| load_file(&path));
    if whole.is_ok() || contained(|| probe_file(&path)).is_err() {
        return whole;
    }
    let made = crate::model::preview::rendition(source, RENDITION_EDGE)
        .await
        .ok_or(NoPicture)?;
    contained(|| load_file(&crate::domain::wire::native(&made)))
}

/// `load`, a codec's panic in it failing this picture alone, with no
/// crash report (`model::crash::contained`).
pub fn contained<T>(load: impl FnOnce() -> Result<T, NoPicture>) -> Result<T, NoPicture> {
    crate::model::crash::contained(load).unwrap_or(Err(NoPicture))
}

/// [`load_file`] for in-memory `bytes` (a `data:` picture).
pub fn load_bytes(bytes: Vec<u8>) -> Result<Loaded, NoPicture> {
    let loaded = match sniff(&bytes) {
        Sniff::Gzip => inflate_svg(bytes.as_slice()).map(Loaded::Svg),
        Sniff::Svg if bytes.len() as u64 > SVG_MAX_SOURCE_BYTES => Err(NoPicture),
        Sniff::Svg => Ok(Loaded::Svg(bytes)),
        Sniff::Raster(format) => {
            if is_animated(Cursor::new(&bytes), format)? {
                decode_animation(&bytes, format)
            } else {
                // The bytes are held while they decode, and a JPEG
                // decoder copies them.
                let len = bytes.len() as u64;
                let held = match format {
                    ImageFormat::Jpeg => len.saturating_add(jpeg_held(Cursor::new(&bytes), len)?),
                    _ => len,
                };
                decode_still(raster_decoder(Cursor::new(&bytes), format)?, held)
                    .map(|frame| Loaded::Frames(vec![frame]))
            }
        }
    }?;
    Ok(bgra(loaded))
}

/// Decodes in-memory `bytes` to the frames to draw, an SVG rendered here:
/// [`load_bytes`] then [`render_svg`].
pub fn decode(bytes: Vec<u8>) -> Result<Vec<image::Frame>, NoPicture> {
    match load_bytes(bytes)? {
        Loaded::Frames(frames) => Ok(frames),
        Loaded::Svg(source) => Ok(vec![render_svg(&source)?]),
    }
}

fn bgra(loaded: Loaded) -> Loaded {
    match loaded {
        Loaded::Frames(mut frames) => {
            for frame in &mut frames {
                for pixel in frame.buffer_mut().as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
            }
            Loaded::Frames(frames)
        }
        svg => svg,
    }
}

fn is_animated<R: BufRead + Seek>(input: R, format: ImageFormat) -> Result<bool, NoPicture> {
    use image::codecs::{png::PngDecoder, webp::WebPDecoder};
    match format {
        ImageFormat::Gif => Ok(true),
        ImageFormat::WebP => Ok(WebPDecoder::new(input).map_err(fail)?.has_animation()),
        ImageFormat::Png => PngDecoder::with_limits(input, decode_limits())
            .map_err(fail)?
            .is_apng()
            .map_err(fail),
        _ => Ok(false),
    }
}

/// The decoder for `format` over `input`, under the platform's limits;
/// opening it reads the header only.
fn raster_decoder<'a, R: BufRead + Seek + 'a>(
    input: R,
    format: ImageFormat,
) -> Result<impl ImageDecoder + 'a, NoPicture> {
    let mut reader = image::ImageReader::with_format(input, format);
    reader.limits(decode_limits());
    reader.into_decoder().map_err(fail)
}

/// An animation's frames within the budget: the canvas is the decoder's
/// own, the walk plans how many frames to start, and [`FrameBudget`]
/// counts the bytes held (the file's, the decoder's canvases and each kept
/// frame's) as frames arrive. Past the budget the first frame alone is
/// kept, as a still.
fn decode_animation(bytes: &[u8], format: ImageFormat) -> Result<Loaded, NoPicture> {
    let (kind, walked) = walk_frames(bytes, format)?.ok_or(NoPicture)?;
    let (canvas, frames) = frames_decoder(bytes, format)?;
    let file = bytes.len() as u64;
    let plan = image_budget::plan_animation(kind, canvas, file, walked);
    if plan == Plan::Refuse {
        return Err(NoPicture);
    }
    keep_frames(frames, plan.frames(), kind.frame_budget(canvas, file)).map(Loaded::Frames)
}

/// The frames `frames` yields, at most `planned`, while `budget` admits
/// them; past it the first frame alone.
fn keep_frames(
    frames: impl Iterator<Item = image::ImageResult<image::Frame>>,
    planned: u32,
    mut budget: FrameBudget,
) -> Result<Vec<image::Frame>, NoPicture> {
    let mut kept = Vec::new();
    for frame in frames.take(planned as usize) {
        let Ok(frame) = frame else {
            break;
        };
        if !budget.admit(frame.buffer().as_raw().len() as u64) {
            kept.truncate(1);
            break;
        }
        kept.push(frame);
    }
    if kept.is_empty() {
        Err(NoPicture)
    } else {
        Ok(kept)
    }
}

/// An animation's canvas (from its decoder) and its frames, under the
/// platform's limits.
fn frames_decoder(
    bytes: &[u8],
    format: ImageFormat,
) -> Result<((u32, u32), image::Frames<'_>), NoPicture> {
    use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
    match format {
        ImageFormat::Gif => {
            let mut d = GifDecoder::new(Cursor::new(bytes)).map_err(fail)?;
            d.set_limits(decode_limits()).map_err(fail)?;
            Ok((d.dimensions(), d.into_frames()))
        }
        ImageFormat::WebP => {
            let mut d = WebPDecoder::new(Cursor::new(bytes)).map_err(fail)?;
            d.set_limits(decode_limits()).map_err(fail)?;
            d.set_background_color(image::Rgba([0, 0, 0, 0]))
                .map_err(fail)?;
            Ok((d.dimensions(), d.into_frames()))
        }
        ImageFormat::Png => {
            let d = PngDecoder::with_limits(Cursor::new(bytes), decode_limits()).map_err(fail)?;
            let canvas = d.dimensions();
            Ok((canvas, d.apng().map_err(fail)?.into_frames()))
        }
        _ => Err(NoPicture),
    }
}

/// A still picture in one buffer: the decoder writes its own colour type
/// into it, which is then converted to RGBA8 and oriented in place, so the
/// peak is the larger of the two beside the `held` bytes the decoder and
/// its input hold (what `plan_still` checks).
fn decode_still(mut decoder: impl ImageDecoder, held: u64) -> Result<image::Frame, NoPicture> {
    let (w, h) = decoder.dimensions();
    let native = decoder.total_bytes();
    if image_budget::plan_still((w, h), native, held) == Plan::Refuse {
        return Err(NoPicture);
    }
    let color = decoder.color_type();
    let orientation = decoder.orientation().map_err(fail)?;
    let pixels = w as usize * h as usize;
    let native = usize::try_from(native).map_err(fail)?;
    let mut buffer = vec![0u8; native.max(pixels * 4)];
    decoder.read_image(&mut buffer[..native]).map_err(fail)?;
    rgba8_in_place(&mut buffer, color, pixels)?;
    buffer.truncate(pixels * 4);
    buffer.shrink_to_fit();
    let image = image::RgbaImage::from_raw(w, h, buffer).ok_or(NoPicture)?;
    Ok(image::Frame::new(orient_in_place(image, orientation)))
}

/// Converts `pixels` pixels of `color` at the start of `buf` to RGBA8 in
/// place (`buf` holds both sizes), as `DynamicImage::into_rgba8` would.
fn rgba8_in_place(buf: &mut [u8], color: image::ColorType, pixels: usize) -> Result<(), NoPicture> {
    use image::ColorType as C;
    fn u16_at(b: &[u8], k: usize) -> u16 {
        u16::from_ne_bytes([b[2 * k], b[2 * k + 1]])
    }
    fn f32_at(b: &[u8], k: usize) -> f32 {
        f32::from_ne_bytes([b[4 * k], b[4 * k + 1], b[4 * k + 2], b[4 * k + 3]])
    }
    // `FromPrimitive` for u8 (`image::color`): rounded.
    fn from16(v: u16) -> u8 {
        ((v as u32 + 128) / 257) as u8
    }
    fn from32(v: f32) -> u8 {
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN is white, as in `image`
        let clamped = if !(v < 1.0) { 1.0 } else { v.max(0.0) };
        (clamped * 255.0).round() as u8
    }
    let convert: fn(&[u8]) -> [u8; 4] = match color {
        C::Rgba8 => return Ok(()),
        C::L8 => |p| [p[0], p[0], p[0], 255],
        C::La8 => |p| [p[0], p[0], p[0], p[1]],
        C::Rgb8 => |p| [p[0], p[1], p[2], 255],
        C::L16 => |p| {
            let l = from16(u16_at(p, 0));
            [l, l, l, 255]
        },
        C::La16 => |p| {
            let l = from16(u16_at(p, 0));
            [l, l, l, from16(u16_at(p, 1))]
        },
        C::Rgb16 => |p| {
            [
                from16(u16_at(p, 0)),
                from16(u16_at(p, 1)),
                from16(u16_at(p, 2)),
                255,
            ]
        },
        C::Rgba16 => |p| [0, 1, 2, 3].map(|k| from16(u16_at(p, k))),
        C::Rgb32F => |p| {
            [
                from32(f32_at(p, 0)),
                from32(f32_at(p, 1)),
                from32(f32_at(p, 2)),
                255,
            ]
        },
        C::Rgba32F => |p| [0, 1, 2, 3].map(|k| from32(f32_at(p, k))),
        _ => return Err(NoPicture),
    };
    let bpp = color.bytes_per_pixel() as usize;
    let mut each = |i: usize| {
        let mut source = [0u8; 16];
        source[..bpp].copy_from_slice(&buf[i * bpp..(i + 1) * bpp]);
        buf[i * 4..i * 4 + 4].copy_from_slice(&convert(&source[..bpp]));
    };
    // A narrower pixel grows: work from the end so no source is
    // overwritten before it is read; a wider one shrinks from the start.
    if bpp < 4 {
        (0..pixels).rev().for_each(&mut each);
    } else {
        (0..pixels).for_each(&mut each);
    }
    Ok(())
}

/// Applies an EXIF orientation in place. `DynamicImage::apply_orientation`
/// flips in place but copies the picture for a quarter turn, so that is a
/// [`transpose`] and the flip that completes it.
fn orient_in_place(
    image: image::RgbaImage,
    orientation: image::metadata::Orientation,
) -> image::RgbaImage {
    use image::metadata::Orientation as O;
    let (image, flip) = match orientation {
        O::Rotate90 => (transpose(image), O::FlipHorizontal),
        O::Rotate270 => (transpose(image), O::FlipVertical),
        O::Rotate90FlipH => (transpose(image), O::NoTransforms),
        O::Rotate270FlipH => (transpose(image), O::Rotate180),
        in_place => (image, in_place),
    };
    let mut image = image::DynamicImage::ImageRgba8(image);
    image.apply_orientation(flip);
    image.into_rgba8()
}

/// Transposes `image` in place by following the permutation's cycles,
/// with one bit per pixel to mark those moved.
fn transpose(image: image::RgbaImage) -> image::RgbaImage {
    let (w, h) = image.dimensions();
    let (cols, rows) = (w as usize, h as usize);
    let mut raw = image.into_raw();
    if cols > 1 && rows > 1 {
        let pixels = raw.as_chunks_mut::<4>().0;
        let count = pixels.len();
        let mut moved = vec![0u64; count.div_ceil(64)];
        // Pixel (x, y) at y·cols + x goes to x·rows + y.
        let target = |k: usize| (k % cols) * rows + k / cols;
        for start in 0..count {
            if moved[start / 64] >> (start % 64) & 1 == 1 {
                continue;
            }
            let mut carry = pixels[start];
            let mut at = start;
            loop {
                let to = target(at);
                std::mem::swap(&mut pixels[to], &mut carry);
                moved[to / 64] |= 1 << (to % 64);
                at = to;
                if to == start {
                    break;
                }
            }
        }
    }
    image::RgbaImage::from_raw(h, w, raw).expect("a transpose keeps the pixel count")
}

// ── SVG ───────────────────────────────────────────────────────────────────

/// Draws SVG `source` (within [`SVG_MAX_SOURCE_BYTES`]), parsed once, at
/// its budgeted raster: with filter primitives, the largest side whose
/// filter work fits the budget (`image_budget::svg_plan`), or none. BGRA
/// with straight alpha.
pub fn render_svg(source: &[u8]) -> Result<image::Frame, NoPicture> {
    render_svg_within(source, image_budget::SVG_MAX_SIDE)
}

/// [`render_svg`] at most `max_side` pixels a side (the rasteriser's retry
/// past a resource limit asks for less).
pub fn render_svg_within(source: &[u8], max_side: f32) -> Result<image::Frame, NoPicture> {
    if source.len() as u64 > SVG_MAX_SOURCE_BYTES {
        return Err(NoPicture);
    }
    let tree = svg_tree(source)?;
    let size = tree.size();
    let mut uses = Vec::new();
    filter_uses(tree.root(), Nesting::Canvas, &mut uses);
    let (w, h) =
        image_budget::svg_plan((size.width(), size.height()), &uses, max_side).ok_or(NoPicture)?;
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or(NoPicture)?;
    let scale = tiny_skia::Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
    resvg::render(&tree, scale, &mut pixmap.as_mut());
    drop(tree);
    let mut data = pixmap.take();
    // Premultiplied RGBA to straight BGRA, as GPUI's SVG renderer draws.
    for px in data.as_chunks_mut::<4>().0 {
        if px[3] > 0 {
            let a = px[3] as f32 / 255.0;
            for c in &mut px[..3] {
                *c = (*c as f32 / a) as u8;
            }
        }
        px.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(w, h, data).ok_or(NoPicture)?;
    Ok(image::Frame::new(buffer))
}

/// Where a group is drawn: on the canvas, where its region is known, or
/// inside a clip path, mask or embedded SVG drawn at `scale` canvas units
/// per unit of its own, where it may cover the whole raster.
#[derive(Clone, Copy)]
enum Nesting {
    Canvas,
    Inside { scale: f32 },
}

/// The filters drawing `group` runs: its own, a descendant's, and those
/// inside its clip path, mask or an embedded SVG, with their regions and
/// radii in canvas units.
fn filter_uses(group: &usvg::Group, nesting: Nesting, out: &mut Vec<FilterUse>) {
    let (sx, sy) = group.abs_transform().get_scale();
    let (outer, area) = match nesting {
        Nesting::Canvas => {
            let region = group.abs_layer_bounding_box();
            (1.0, region.width() * region.height())
        }
        Nesting::Inside { scale } => (scale, f32::INFINITY),
    };
    let (sx, sy) = (sx * outer, sy * outer);
    for filter in group.filters() {
        let steps = filter
            .primitives()
            .iter()
            .map(|p| match p.kind() {
                usvg::filter::Kind::Morphology(m) => FilterStep::Morphology {
                    rx: m.radius_x().get() * sx,
                    ry: m.radius_y().get() * sy,
                },
                usvg::filter::Kind::ConvolveMatrix(c) => FilterStep::Convolve {
                    cells: c.matrix().columns() * c.matrix().rows(),
                },
                usvg::filter::Kind::Turbulence(t) => FilterStep::Turbulence {
                    octaves: t.num_octaves(),
                },
                _ => FilterStep::Other,
            })
            .collect();
        out.push(FilterUse { area, steps });
    }
    let inside = Nesting::Inside {
        scale: outer.max(1.0),
    };
    if let Some(clip) = group.clip_path() {
        filter_uses(clip.root(), inside, out);
    }
    if let Some(mask) = group.mask() {
        filter_uses(mask.root(), inside, out);
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => filter_uses(g, nesting, out),
            usvg::Node::Image(image) => {
                if let usvg::ImageKind::SVG(tree) = image.kind() {
                    let (ix, iy) = image.abs_transform().get_scale();
                    let fit = (image.size().width() / tree.size().width())
                        .max(image.size().height() / tree.size().height());
                    let scale = outer * ix.max(iy) * fit;
                    filter_uses(tree.root(), Nesting::Inside { scale }, out);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
thread_local! {
    /// SVG parses on this thread, for the tests that count them.
    static PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn svg_tree(bytes: &[u8]) -> Result<usvg::Tree, NoPicture> {
    #[cfg(test)]
    PARSES.with(|p| p.set(p.get() + 1));
    usvg::Tree::from_data(bytes, &svg_options()).map_err(fail)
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

    /// Appends a PNG chunk with its CRC.
    fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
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

    /// A PNG whose header claims `w`×`h` (`depth`-bit RGBA): one empty
    /// IDAT, valid CRCs, so only the claimed size can refuse it.
    fn claimed_png(w: u32, h: u32, depth: u8, interlace: u8) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = w.to_be_bytes().to_vec();
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([depth, 6, 0, 0, interlace]);
        png_chunk(&mut out, b"IHDR", &ihdr);
        png_chunk(
            &mut out,
            b"IDAT",
            &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
        );
        png_chunk(&mut out, b"IEND", &[]);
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
        let frames = decode(png(3, 2)).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].buffer().dimensions(), (3, 2));
        assert_eq!(
            &frames[0].buffer().as_raw()[..4],
            &[30, 20, 10, 255],
            "BGRA"
        );
        assert_eq!(probe(&png(3, 2)).unwrap().pixels, Some((3, 2)));
    }

    #[test]
    fn a_crafted_header_is_refused_before_decoding() {
        // Each fits w×h×4 in 256 MiB or names a side past 16384.
        assert!(
            probe(&claimed_png(8192, 8192, 16, 0)).is_err(),
            "16-bit 8192²: 512 MiB"
        );
        assert!(decode(claimed_png(8192, 8192, 16, 0)).is_err());
        assert!(probe(&claimed_png(16_385, 1, 8, 0)).is_err());
        assert!(probe(&claimed_png(65_535, 65_535, 8, 0)).is_err());
        assert_eq!(
            probe(&claimed_png(8192, 8192, 8, 0)).unwrap().pixels,
            Some((8192, 8192))
        );
    }

    /// Too large to decode whole, a non-interlaced PNG of any colour type
    /// probes from a file, which draws the platform's rendition (USER-4b,
    /// #2142). An interlaced one is refused, as there, and so are the same
    /// bytes in memory (an SVG's embedded picture, decoded whole by resvg).
    #[test]
    fn only_a_file_draws_a_png_past_the_budget_from_its_rendition() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("vast.png");
        for (depth, interlace, admitted) in [(8, 0, true), (16, 0, true), (16, 1, false)] {
            let bytes = claimed_png(8192, 8200, depth, interlace);
            std::fs::write(&file, &bytes).unwrap();
            assert_eq!(
                probe_file(&file).map(|p| p.pixels).ok(),
                admitted.then_some(Some((8192, 8200))),
                "{depth}-bit, interlace {interlace}"
            );
            assert!(probe(&bytes).is_err(), "{depth}-bit in memory");
        }
    }

    #[test]
    fn a_huge_animation_keeps_only_its_first_frame() {
        let bomb = gif(4096, 4096, 1000);
        assert!(bomb.len() < 32 * 1024, "{} bytes", bomb.len());
        assert_eq!(probe(&bomb).unwrap().pixels, Some((4096, 4096)));
        let frames = decode(bomb).unwrap();
        assert_eq!(decoded_pixels(&frames), 4096 * 4096, "one frame");

        // Past the budget (20 frames of 2048² = 320 MiB), only one frame
        // is decoded at all.
        assert_eq!(decode(gif(2048, 2048, 20)).unwrap().len(), 1);
        let small = decode(gif(30, 20, 12)).unwrap();
        assert_eq!(small.len(), 12, "a small one animates");
        assert_eq!(decoded_pixels(&small), 30 * 20 * 12);
    }

    /// A 3×2 APNG that declares `declared` frames and holds `held`.
    fn apng(declared: u32, held: u32) -> Vec<u8> {
        let still = png(3, 2);
        let data_at = still.windows(4).position(|w| w == b"IDAT").unwrap() + 4;
        let len = u32::from_be_bytes(still[data_at - 8..data_at - 4].try_into().unwrap());
        let data = &still[data_at..data_at + len as usize];
        // The signature and IHDR.
        let mut out = still[..33].to_vec();
        png_chunk(
            &mut out,
            b"acTL",
            &[declared.to_be_bytes(), [0; 4]].concat(),
        );
        let mut sequence = 0u32..;
        let mut next = || sequence.next().unwrap().to_be_bytes();
        for i in 0..held {
            let mut control = next().to_vec();
            for v in [3u32, 2, 0, 0] {
                control.extend(v.to_be_bytes());
            }
            control.extend([0, 1, 0, 10, 0, 0]);
            png_chunk(&mut out, b"fcTL", &control);
            if i == 0 {
                png_chunk(&mut out, b"IDAT", data);
            } else {
                png_chunk(&mut out, b"fdAT", &[&next()[..], data].concat());
            }
        }
        png_chunk(&mut out, b"IEND", &[]);
        out
    }

    /// The declared count plans the decode: the decoder yields no more,
    /// whatever the file holds.
    #[test]
    fn an_apng_draws_the_frames_it_declares() {
        for (declared, held, drawn) in [(3, 3, 3), (2, 4, 2), (4, 2, 2)] {
            let bytes = apng(declared, held);
            let (_, frames) = frames_decoder(&bytes, ImageFormat::Png).unwrap();
            assert_eq!(
                frames.take_while(Result::is_ok).count(),
                drawn,
                "the decoder: {declared} declared, {held} held"
            );
            assert_eq!(probe(&bytes).unwrap().pixels, Some((3, 2)));
            assert_eq!(decode(bytes).unwrap().len(), drawn);
        }
        assert_eq!(decode(png(3, 2)).unwrap().len(), 1, "a still");
    }

    /// The probe refuses what the decoder could not hold: a GIF decoder
    /// keeps its canvas and a partial frame beside the frame it yields, so
    /// one 8000×8192 frame (250 MiB) cannot decode within 256 MiB.
    #[test]
    fn the_probe_and_the_decode_agree_on_a_gif() {
        for (w, h) in [(8000, 8192), (8192, 8192)] {
            let one = gif(w, h, 1);
            assert!(probe(&one).is_err(), "{w}×{h}");
            assert!(decode(one).is_err());
        }
        let largest = gif(4729, 4729, 1);
        assert_eq!(probe(&largest).unwrap().pixels, Some((4729, 4729)));
        assert_eq!(decode(largest).unwrap().len(), 1, "what it admits decodes");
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
        assert_eq!(probe(&svg(100, 50)).unwrap().pixels, Some((100, 50)));
        let frames = decode(svg(100, 50)).unwrap();
        assert_eq!(frames[0].buffer().dimensions(), (200, 100));
        assert_eq!(
            &frames[0].buffer().as_raw()[..4],
            &[0, 0, 255, 255],
            "red, BGRA"
        );
        assert_eq!(decoded_pixels(&frames), 200 * 100, "twice its size");
        assert_eq!(probe(&svg(8192, 8192)).unwrap().pixels, Some((8192, 8192)));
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
            let frames = decode(svg.into_bytes()).unwrap();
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

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        use std::io::Write as _;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(bytes).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn reading_is_bounded_and_svgz_is_inflated() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.png");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(MAX_IMAGE_FILE_BYTES + 1)
            .unwrap();
        assert!(probe_file(&big).is_err());
        assert!(load_file(&big).is_err());
        assert!(probe_file(dir.path()).is_err(), "not a file");

        let svgz = dir.path().join("a.svgz");
        std::fs::write(&svgz, gzip(&svg(10, 10))).unwrap();
        assert_eq!(probe_file(&svgz).unwrap().pixels, Some((10, 10)));
        assert!(matches!(load_file(&svgz), Ok(Loaded::Svg(_))));

        // A gzip bomb inflates no further than the SVG source cap.
        let bomb = dir.path().join("bomb.svg");
        let mut source = svg(10, 10);
        source.resize(SVG_MAX_SOURCE_BYTES as usize + 1, b' ');
        std::fs::write(&bomb, gzip(&source)).unwrap();
        assert!(std::fs::metadata(&bomb).unwrap().len() < 64 * 1024);
        assert!(probe_file(&bomb).is_err());
        assert!(load_file(&bomb).is_err());
    }

    /// Reads through it, counting the bytes.
    struct Counting<R> {
        inner: R,
        read: u64,
    }

    impl<R: Read> Read for Counting<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.read += n as u64;
            Ok(n)
        }
    }

    impl<R: Seek> Seek for Counting<R> {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(to)
        }
    }

    /// The load reads a picture's header only, however large the file
    /// (the decode does its own read).
    #[test]
    fn the_load_reads_only_a_bounded_header() {
        let mut bytes = png(640, 480);
        bytes.resize(bytes.len() + 32 * 1024 * 1024, 0);
        let len = bytes.len() as u64;
        let mut input = Counting {
            inner: Cursor::new(bytes),
            read: 0,
        };
        assert_eq!(
            probe_stream(&mut input, len).unwrap().pixels,
            Some((640, 480))
        );
        assert!(
            input.read <= HEADER_BYTES + 64 * 1024,
            "{} bytes",
            input.read
        );
    }

    fn parses() -> usize {
        PARSES.with(|p| p.get())
    }

    /// Parsing costs many times the source: the source is capped first,
    /// the load never parses, and a decode parses once.
    #[test]
    fn an_svg_is_capped_before_it_is_parsed_and_parsed_once_per_decode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.svg");
        std::fs::write(&path, svg(30, 20)).unwrap();
        let before = parses();
        assert_eq!(probe_file(&path).unwrap().pixels, Some((30, 20)));
        assert_eq!(parses(), before, "the load reads the root element only");
        let Ok(Loaded::Svg(source)) = load_file(&path) else {
            panic!("SVG source");
        };
        assert_eq!(render_svg(&source).unwrap().buffer().dimensions(), (60, 40));
        assert_eq!(parses(), before + 1, "one parse per decode");

        let mut over = svg(10, 10);
        over.resize(SVG_MAX_SOURCE_BYTES as usize + 1, b' ');
        std::fs::write(&path, &over).unwrap();
        let before = parses();
        assert!(probe_file(&path).is_err());
        assert!(load_file(&path).is_err());
        assert!(render_svg(&over).is_err());
        assert!(probe(&over).is_err() && decode(over).is_err());
        assert_eq!(parses(), before, "refused unparsed");
    }

    fn tree(svg: &str) -> usvg::Tree {
        usvg::Tree::from_str(svg, &usvg::Options::default()).unwrap()
    }

    fn uses(svg: &str) -> Vec<FilterUse> {
        let mut out = Vec::new();
        filter_uses(tree(svg).root(), Nesting::Canvas, &mut out);
        out
    }

    /// A filter's cost grows with the raster (and a morphology's with its
    /// radius too): filters anywhere in an SVG are found, with radii in
    /// canvas units, and bound the side it draws at.
    #[test]
    fn an_svg_with_filters_anywhere_draws_at_a_side_its_filters_afford() {
        let doc = |inner: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="4096" height="4096"><defs><filter id="f"><feMorphology radius="40"/></filter><mask id="m"><rect width="9" height="9" fill="white" filter="url(#f)"/></mask></defs>{inner}</svg>"##
            )
        };
        assert!(uses(&doc(r#"<rect width="9" height="9"/>"#)).is_empty());
        for filtered in [
            r#"<rect width="9" height="9" filter="url(#f)"/>"#,
            r#"<g><g opacity="0.5"><rect width="9" height="9" filter="url(#f)"/></g></g>"#,
            r#"<rect width="9" height="9" mask="url(#m)"/>"#,
        ] {
            assert_eq!(uses(&doc(filtered)).len(), 1, "{filtered}");
        }
        let masked = uses(&doc(r#"<rect width="9" height="9" mask="url(#m)"/>"#));
        assert_eq!(masked[0].area, f32::INFINITY, "inside a mask: anywhere");
        let scaled = uses(&doc(
            r#"<g transform="scale(4)"><rect width="9" height="9" filter="url(#f)"/></g>"#,
        ));
        assert_eq!(
            scaled[0].steps,
            vec![FilterStep::Morphology {
                rx: 160.0,
                ry: 160.0
            }],
            "radii in canvas units"
        );
        let everywhere = uses(&doc(
            r#"<rect width="4096" height="4096" filter="url(#f)"/>"#,
        ));
        assert_eq!(
            image_budget::svg_plan((4096.0, 4096.0), &everywhere, image_budget::SVG_MAX_SIDE),
            Some((1024, 1024)),
            "radius 40 over the whole picture"
        );
        let small = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="600"><filter id="f"><feFlood flood-color="red"/></filter><rect width="1200" height="600" filter="url(#f)"/></svg>"##;
        let frame = render_svg(small.as_bytes()).unwrap();
        assert_eq!(frame.buffer().dimensions(), (2048, 1024), "not 2400×1200");
        assert_eq!(&frame.buffer().as_raw()[..4], &[0, 0, 255, 255], "drawn");
    }

    /// `feMorphology radius="200"` ran for minutes at 2048²: past the
    /// budget even at 512 a side, it is refused before it renders (the plan
    /// has no side, so `render_svg` never reaches resvg; FLAKE-7 replaced a
    /// wall-clock bound that tripped under load).
    #[test]
    fn an_svg_whose_filters_cost_too_much_at_any_side_is_refused() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="500" height="500"><filter id="f"><feMorphology radius="200"/></filter><rect width="500" height="500" filter="url(#f)"/></svg>"##;
        assert_eq!(
            image_budget::svg_plan((500.0, 500.0), &uses(svg), image_budget::SVG_MAX_SIDE),
            None,
            "past the budget at every side"
        );
        assert!(render_svg(svg.as_bytes()).is_err());
    }

    /// A progressive JPEG's decoder holds its coefficients and a copy of
    /// its input beside the picture: the plan counts both, from the frame
    /// header past its other segments.
    #[test]
    fn a_progressive_jpeg_plans_for_its_coefficients() {
        let bytes = include_bytes!("../../tests/fixtures/progressive-444.jpg");
        let frame = jpeg_frame(Cursor::new(bytes)).unwrap();
        assert!(frame.progressive);
        assert_eq!(frame.size, (3000, 2000));
        assert_eq!(frame.sampling, [(1, 1); 3]);
        let len = bytes.len() as u64;
        assert_eq!(
            jpeg_held(Cursor::new(bytes), len),
            Ok(len + 375 * 250 * 3 * 128)
        );
        let sequential = {
            let mut out = Vec::new();
            image::RgbImage::new(8, 8)
                .write_to(&mut Cursor::new(&mut out), ImageFormat::Jpeg)
                .unwrap();
            out
        };
        assert_eq!(
            jpeg_held(Cursor::new(&sequential), 9),
            Ok(9),
            "the file only"
        );
        assert_eq!(
            jpeg_held(Cursor::new(b"\xFF\xD8\xFF\xDA"), 4),
            Err(NoPicture),
            "no frame"
        );
        assert_eq!(jpeg_held(Cursor::new(b"GIF89a"), 6), Err(NoPicture));
    }

    /// A baseline `w`×`h` JPEG with `count` `marker` segments after its
    /// SOI, each `body` bytes starting with `prefix` (metadata as cameras
    /// and editors write it).
    fn jpeg_with(w: u32, h: u32, marker: u8, prefix: &[u8], body: usize, count: usize) -> Vec<u8> {
        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(w, h, image::Rgb([200, 10, 10]))
            .write_to(&mut Cursor::new(&mut jpeg), ImageFormat::Jpeg)
            .unwrap();
        let mut out = jpeg[..2].to_vec();
        for i in 0..count {
            out.extend([0xFF, marker]);
            out.extend(((body + 2) as u16).to_be_bytes());
            let mut payload = prefix.to_vec();
            if prefix.starts_with(b"ICC_PROFILE") {
                payload.extend([i as u8 + 1, count as u8]);
            }
            payload.resize(body, 0x20);
            out.extend(payload);
        }
        out.extend(&jpeg[2..]);
        out
    }

    /// Metadata past the first MiB (a long Exif/XMP block, extended XMP,
    /// a large ICC profile, Photoshop's APP13) leaves the frame header out
    /// of the probe's head: the probe walks to it, seeking over segment
    /// bodies rather than reading them, and both the probe and the decode
    /// see the picture.
    #[test]
    fn a_jpeg_whose_metadata_passes_the_head_still_probes_and_decodes() {
        let dir = tempfile::tempdir().unwrap();
        let cases = [
            (
                "app1",
                0xE1,
                &b"http://ns.adobe.com/xap/1.0/\0"[..],
                65_533,
                17,
            ),
            (
                "xmp-extension",
                0xE1,
                b"http://ns.adobe.com/xmp/extension/\0",
                65_533,
                60,
            ),
            ("icc", 0xE2, b"ICC_PROFILE\0", 65_533, 20),
            ("app13", 0xED, b"Photoshop 3.0\0", 65_533, 18),
        ];
        for (name, marker, prefix, body, count) in cases {
            let bytes = jpeg_with(40, 24, marker, prefix, body, count);
            assert!(bytes.len() as u64 > HEADER_BYTES, "{name}");
            let path = dir.path().join(format!("{name}.jpg"));
            std::fs::write(&path, &bytes).unwrap();
            assert_eq!(
                probe_file(&path).map(|p| p.pixels),
                Ok(Some((40, 24))),
                "{name}"
            );
            let Ok(Loaded::Frames(frames)) = load_file(&path) else {
                panic!("{name} decodes");
            };
            assert_eq!(frames[0].buffer().dimensions(), (40, 24), "{name}");

            let mut counting = Counting {
                inner: Cursor::new(&bytes),
                read: 0,
            };
            assert!(jpeg_frame(&mut counting).is_some(), "{name}");
            assert!(
                counting.read < bytes.len() as u64 / 8,
                "{name}: read {} bytes of {} to find the frame",
                counting.read,
                bytes.len()
            );
        }
    }

    /// A progressive 4:2:0 JPEG of `w`×`h`, encoded from its YUV planes (no
    /// RGB copy): black on its left half, white on its right.
    fn progressive_jpeg(w: usize, h: usize) -> Vec<u8> {
        use turbojpeg::{Subsamp, YuvImage};
        let len = turbojpeg::yuv_pixels_len(w, 1, h, Subsamp::Sub2x2).unwrap();
        let mut pixels = vec![128u8; len];
        for row in pixels[..w * h].chunks_mut(w) {
            row[..w / 2].fill(0);
            row[w / 2..].fill(255);
        }
        let mut c = turbojpeg::Compressor::new().unwrap();
        c.set_progressive(true).unwrap();
        c.set_subsamp(Subsamp::Sub2x2).unwrap();
        let image = YuvImage {
            pixels,
            width: w,
            align: 1,
            height: h,
            subsamp: Subsamp::Sub2x2,
        };
        c.compress_yuv_to_vec(image.as_deref()).unwrap()
    }

    /// USER-4: a 50 MP progressive JPEG (the user's 8688×5792) does not
    /// fit the budget whole beside its coefficients. It draws the
    /// platform's display-sized rendition, and the probe still names its
    /// own size (the Pixels row and the fitted box).
    #[test]
    fn a_jpeg_too_large_to_decode_whole_draws_its_rendition() {
        let _cache = crate::model::test_cache::private_cache_home();
        let bytes = progressive_jpeg(8688, 5792);
        let frame = jpeg_frame(Cursor::new(&bytes)).unwrap();
        let held = bytes.len() as u64 + frame.coefficient_bytes();
        assert_eq!(
            image_budget::plan_still(frame.size, frame.native_bytes(), held),
            Plan::Refuse,
            "the whole decode does not fit"
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("huge.jpg");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(probe_file(&path).map(|p| p.pixels), Ok(Some((8688, 5792))));
        assert!(load_file(&path).is_err(), "never decoded whole");
        let source = path.to_str().unwrap().to_string();
        let Ok(Loaded::Frames(frames)) =
            futures::executor::block_on(load_file_or_rendition(source))
        else {
            panic!("the picture draws");
        };
        let picture = frames[0].buffer();
        assert_eq!(picture.dimensions(), (4096, 2731));
        // BGRA: its left half dark, its right half light.
        assert!(picture.get_pixel(100, 100)[1] < 16);
        assert!(picture.get_pixel(4000, 100)[1] > 240);
    }

    /// The probe refuses exactly the frames its decoder refuses (lossless,
    /// arithmetic-coded, 12-bit, a height left to a later `DNL`, a bogus
    /// sampling factor), so the Pixels row never promises a picture the
    /// decode cannot draw; an extended sequential frame (`SOF1`) both draw.
    #[test]
    fn the_jpeg_probe_refuses_what_its_decoder_refuses() {
        let dir = tempfile::tempdir().unwrap();
        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(40, 24, image::Rgb([200, 10, 10]))
            .write_to(&mut Cursor::new(&mut jpeg), ImageFormat::Jpeg)
            .unwrap();
        let sof = jpeg.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        let patched = |at: usize, byte: u8| {
            let mut bytes = jpeg.clone();
            bytes[sof + at] = byte;
            bytes
        };
        let height_zero = {
            let mut bytes = jpeg.clone();
            bytes[sof + 5] = 0;
            bytes[sof + 6] = 0;
            bytes
        };
        assert_eq!(jpeg[2..4], [0xFF, 0xE0], "an APP0 first");
        let app0_end = 4 + u16::from_be_bytes([jpeg[4], jpeg[5]]) as usize;
        let after_app0 = |junk: &[u8]| [&jpeg[..app0_end], junk, &jpeg[app0_end..]].concat();
        // Arithmetic-coding conditioning before the frame header.
        let dac = [
            &jpeg[..sof],
            &[0xFF, 0xCC, 0x00, 0x04, 0x00, 0x11][..],
            &jpeg[sof..],
        ]
        .concat();
        let cases = [
            ("sof1", patched(1, 0xC1), true),
            ("sof3", patched(1, 0xC3), false),
            ("sof9", patched(1, 0xC9), false),
            ("sof10", patched(1, 0xCA), false),
            ("sof11", patched(1, 0xCB), false),
            ("12-bit", patched(4, 12), false),
            ("dnl-height", height_zero, false),
            ("sampling-3", patched(11, 0x33), false),
            ("dac", dac, false),
            ("sampling-v3", patched(11, 0x13), true),
            ("sampling-v5", patched(11, 0x15), false),
            ("sampling-v0", patched(11, 0x10), false),
            // Stray bytes after a segment: the decoder skips to the next
            // marker, past fill and stuffed bytes.
            ("two-zeros", after_app0(&[0, 0]), true),
            ("four-junk", after_app0(&[0x12, 0x34, 0x56, 0x78]), true),
            ("stuffed-fill", after_app0(&[0xFF, 0x00]), true),
            ("fill", after_app0(&[0xFF, 0xFF]), true),
        ];
        for (name, bytes, draws) in cases {
            assert_eq!(
                image::load_from_memory_with_format(&bytes, ImageFormat::Jpeg).is_ok(),
                draws,
                "{name}: zune-jpeg itself"
            );
            let path = dir.path().join(format!("{name}.jpg"));
            std::fs::write(&path, &bytes).unwrap();
            let decoded = matches!(load_file(&path), Ok(Loaded::Frames(_)));
            assert_eq!(decoded, draws, "{name}: the decoder");
            assert_eq!(probe_file(&path).is_ok(), draws, "{name}: the probe");
        }
    }

    /// An animated WebP of 64×64 frames: its first `VP8X` names `canvas`,
    /// and `spoof` adds a second naming 1×1.
    fn animated_webp(canvas: u32, frames: u32, spoof: bool) -> Vec<u8> {
        fn chunk(fourcc: &[u8; 4], data: &[u8]) -> Vec<u8> {
            let mut c = fourcc.to_vec();
            c.extend((data.len() as u32).to_le_bytes());
            c.extend(data);
            if data.len() % 2 == 1 {
                c.push(0);
            }
            c
        }
        fn vp8x(side: u32) -> Vec<u8> {
            let mut v = vec![0x02 | 0x10, 0, 0, 0];
            v.extend(&(side - 1).to_le_bytes()[..3]);
            v.extend(&(side - 1).to_le_bytes()[..3]);
            v
        }
        let mut still = Vec::new();
        image::RgbaImage::from_pixel(64, 64, image::Rgba([0, 200, 0, 255]))
            .write_to(&mut Cursor::new(&mut still), ImageFormat::WebP)
            .unwrap();
        assert_eq!(&still[12..16], b"VP8L");
        let bitstream = &still[12..];
        let mut body = b"WEBP".to_vec();
        body.extend(chunk(b"VP8X", &vp8x(canvas)));
        body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
        for _ in 0..frames {
            let mut anmf = vec![0; 6];
            anmf.extend(&63u32.to_le_bytes()[..3]);
            anmf.extend(&63u32.to_le_bytes()[..3]);
            anmf.extend([100, 0, 0, 0]);
            anmf.extend(bitstream);
            body.extend(chunk(b"ANMF", &anmf));
        }
        if spoof {
            body.extend(chunk(b"VP8X", &vp8x(1)));
        }
        let mut riff = b"RIFF".to_vec();
        riff.extend((body.len() as u32).to_le_bytes());
        riff.extend(body);
        riff
    }

    /// The reviewer's bypass: the walk took the canvas from a second
    /// `VP8X` (1×1) while the decoder drew 30 frames of the first (2048²).
    #[test]
    fn a_webp_naming_two_canvases_is_refused_and_a_real_one_is_budgeted() {
        let spoof = animated_webp(2048, 30, true);
        assert!(probe(&spoof).is_err());
        assert!(decode(spoof).is_err());

        let honest = animated_webp(2048, 30, false);
        let frames = decode(honest).unwrap();
        assert_eq!(frames.len(), 1, "30 × 16 MiB is past the budget");
        assert_eq!(frames[0].buffer().dimensions(), (2048, 2048));
        let small = decode(animated_webp(64, 5, false)).unwrap();
        assert_eq!(small.len(), 5, "a small one animates");
    }

    /// The walk only estimates: frames are counted as they arrive, and past
    /// the budget the first alone is kept, the rest never decoded.
    #[test]
    fn frames_are_kept_while_the_budget_admits_them() {
        let pulled = std::cell::Cell::new(0);
        let frames = || {
            (0..5).map(|_| {
                pulled.set(pulled.get() + 1);
                Ok(image::Frame::new(image::RgbaImage::new(10, 10)))
            })
        };
        // 100 bytes of file, then 400 a frame against 1000.
        let kept = keep_frames(frames(), 5, FrameBudget::within(1000, 100)).unwrap();
        assert_eq!(kept.len(), 1, "the first frame alone");
        assert_eq!(pulled.get(), 3, "no frame after the one that did not fit");
        let kept = keep_frames(frames(), 5, FrameBudget::within(10_000, 100)).unwrap();
        assert_eq!(kept.len(), 5);
        assert!(keep_frames(frames(), 5, FrameBudget::within(450, 100)).is_err());
    }

    /// Converting in place gives what `DynamicImage::into_rgba8` gives.
    #[test]
    fn a_still_converts_to_rgba_in_place_as_the_image_crate_does() {
        use image::DynamicImage as D;
        let (w, h) = (5u32, 3u32);
        let value = |x: u32, y: u32, c: u32| (x * 53 + y * 97 + c * 31) as f32 / 400.0;
        let rgba32 = image::Rgba32FImage::from_fn(w, h, |x, y| {
            image::Rgba([0, 1, 2, 3].map(|c| value(x, y, c) - 0.1))
        });
        let base = D::ImageRgba32F(rgba32);
        let images = [
            D::ImageLuma8(base.to_luma8()),
            D::ImageLumaA8(base.to_luma_alpha8()),
            D::ImageRgb8(base.to_rgb8()),
            D::ImageRgba8(base.to_rgba8()),
            D::ImageLuma16(base.to_luma16()),
            D::ImageLumaA16(base.to_luma_alpha16()),
            D::ImageRgb16(base.to_rgb16()),
            D::ImageRgba16(base.to_rgba16()),
            D::ImageRgb32F(base.to_rgb32f()),
            base.clone(),
        ];
        for image in images {
            let color = image.color();
            let pixels = (w * h) as usize;
            let mut buf = image.as_bytes().to_vec();
            buf.resize(buf.len().max(pixels * 4), 0);
            rgba8_in_place(&mut buf, color, pixels).unwrap();
            assert_eq!(
                &buf[..pixels * 4],
                image.to_rgba8().as_raw().as_slice(),
                "{color:?}"
            );
        }
    }

    /// Orienting in place gives what `apply_orientation` gives, for every
    /// EXIF orientation and for thin pictures.
    #[test]
    fn a_still_is_oriented_in_place_as_the_image_crate_does() {
        use image::metadata::Orientation as O;
        for (w, h) in [(3, 2), (1, 4), (4, 1), (5, 5)] {
            let image =
                image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 7, 255]));
            for orientation in [
                O::NoTransforms,
                O::Rotate90,
                O::Rotate180,
                O::Rotate270,
                O::FlipHorizontal,
                O::FlipVertical,
                O::Rotate90FlipH,
                O::Rotate270FlipH,
            ] {
                let mut expected = image::DynamicImage::ImageRgba8(image.clone());
                expected.apply_orientation(orientation);
                let got = orient_in_place(image.clone(), orientation);
                assert_eq!(got, expected.to_rgba8(), "{w}×{h} {orientation:?}");
            }
        }
    }
}

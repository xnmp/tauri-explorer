//! Reading and decoding a preview picture within its budget (#208, scar
//! A:185; `domain::image_budget`).
//!
//! The format is sniffed from the bytes, never the file name: content that
//! is no known raster format (or gzip) is tried as SVG, and anything else
//! is no picture.
//!
//! The preview's load reads only a bounded header ([`probe_file`]) for the
//! Pixels row and an estimate of what a decode keeps. The decode does its
//! own single read ([`load_file`]) and is the guard: it checks the header
//! of the bytes it decodes, counts animation frames as they arrive, and
//! holds no more than the budget at its peak. A still decodes straight
//! from the file into one buffer, converted to RGBA and oriented in place;
//! an animation's bytes are held while its frames decode and are counted;
//! an SVG's source is capped before it is parsed, and it is parsed once,
//! by the rasterising worker (`model::svg_worker`).

use std::io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use image::{AnimationDecoder as _, ImageDecoder, ImageFormat};
use resvg::{tiny_skia, usvg};

use crate::domain::image_budget::{self, FrameBudget, Plan, RGBA, SVG_MAX_SOURCE_BYTES};
use explorer_platform::thumbnails::{decode_limits, MAX_IMAGE_FILE_BYTES};

/// The bytes hold no picture this build decodes within the budget (or the
/// file could not be read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoPicture;

fn fail<E>(_: E) -> NoPicture {
    NoPicture
}

/// What the preview's load shows for a picture: its own size (the Pixels
/// row) and how many pixels a decode will keep, an estimate the decode
/// itself enforces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub pixels: (u32, u32),
    decoded: u64,
}

impl Probe {
    /// Pixels a decode keeps: every animated frame, or the SVG's raster.
    /// An animation whose frames lie past the header counts as the most
    /// any decode may keep.
    pub fn decoded_pixels(&self) -> u64 {
        self.decoded
    }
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
    let complete = head.len() as u64 >= len;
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
            probe_raster(&head, complete, BufReader::new(input), format)
        }
    }
}

/// What in-memory `bytes` hold (an embedded or `data:` picture).
pub fn probe(bytes: &[u8]) -> Result<Probe, NoPicture> {
    match sniff(bytes) {
        Sniff::Gzip => probe_svg(&inflate_svg(bytes)?),
        Sniff::Svg if bytes.len() as u64 > SVG_MAX_SOURCE_BYTES => Err(NoPicture),
        Sniff::Svg => probe_svg(bytes),
        Sniff::Raster(format) => probe_raster(bytes, true, Cursor::new(bytes), format),
    }
}

fn probe_raster<R: BufRead + Seek>(
    head: &[u8],
    complete: bool,
    input: R,
    format: ImageFormat,
) -> Result<Probe, NoPicture> {
    let decoder = raster_decoder(input, format)?;
    let canvas = decoder.dimensions();
    let frame = canvas.0 as u64 * canvas.1 as u64 * RGBA;
    let (plan, decoded) = match walk_frames(head, format)? {
        None => (
            image_budget::plan_raster(canvas, decoder.total_bytes(), 1),
            image_budget::decoded_pixels(canvas, 1),
        ),
        Some(frames) if complete => {
            let plan = image_budget::plan_raster(canvas, frame, frames);
            (plan, image_budget::decoded_pixels(canvas, plan.frames()))
        }
        // Frames past the header are not counted here; the decode does.
        Some(_) => (
            image_budget::plan_raster(canvas, frame, 1),
            image_budget::MAX_DECODED_PIXELS,
        ),
    };
    if plan == Plan::Refuse {
        return Err(NoPicture);
    }
    Ok(Probe {
        pixels: canvas,
        decoded,
    })
}

/// The frames an animation's container names (an estimate: the decode
/// counts what it yields). `None` for a still picture.
fn walk_frames(bytes: &[u8], format: ImageFormat) -> Result<Option<u32>, NoPicture> {
    Ok(match format {
        ImageFormat::Gif => Some(image_budget::gif_animation(bytes).map_or(0, |a| a.frames)),
        ImageFormat::WebP => image_budget::webp_animation(bytes)
            .map_err(fail)?
            .map(|a| a.frames),
        ImageFormat::Png => image_budget::apng_animation(bytes).map(|a| a.frames),
        _ => None,
    })
}

/// An SVG sized from its root element, never parsed here.
fn probe_svg(head: &[u8]) -> Result<Probe, NoPicture> {
    let (w, h) = image_budget::svg_root_size(head).ok_or(NoPicture)?;
    let raster = image_budget::svg_raster((w, h), image_budget::SVG_MAX_SIDE).ok_or(NoPicture)?;
    Ok(Probe {
        pixels: (w.round() as u32, h.round() as u32),
        decoded: image_budget::decoded_pixels(raster, 1),
    })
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
                // Straight from the file: no copy of its bytes is held.
                decode_still(raster_decoder(BufReader::new(file), format)?)
                    .map(|frame| Loaded::Frames(vec![frame]))
            }
        }
    }?;
    Ok(bgra(loaded))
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
                decode_still(raster_decoder(Cursor::new(&bytes), format)?)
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
/// counts the bytes held (the file's and each kept frame's) as frames
/// arrive. Past the budget the first frame alone is kept, as a still.
fn decode_animation(bytes: &[u8], format: ImageFormat) -> Result<Loaded, NoPicture> {
    let walked = walk_frames(bytes, format)?.unwrap_or(1);
    let (canvas, frames) = frames_decoder(bytes, format)?;
    let frame = canvas.0 as u64 * canvas.1 as u64 * RGBA;
    let plan = image_budget::plan_raster(canvas, frame, walked.max(1));
    if plan == Plan::Refuse {
        return Err(NoPicture);
    }
    keep_frames(frames, plan.frames(), FrameBudget::new(bytes.len() as u64)).map(Loaded::Frames)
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
/// peak is the larger of the two (what `plan_raster` checks).
fn decode_still(mut decoder: impl ImageDecoder) -> Result<image::Frame, NoPicture> {
    let (w, h) = decoder.dimensions();
    let native = decoder.total_bytes();
    if image_budget::plan_raster((w, h), native, 1) == Plan::Refuse {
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

/// Applies an EXIF orientation in place, as `DynamicImage::apply_orientation`
/// does; a quarter turn transposes in place rather than copying.
fn orient_in_place(
    mut image: image::RgbaImage,
    orientation: image::metadata::Orientation,
) -> image::RgbaImage {
    use image::imageops::{flip_horizontal_in_place, flip_vertical_in_place, rotate180_in_place};
    use image::metadata::Orientation as O;
    match orientation {
        O::NoTransforms => image,
        O::Rotate180 => {
            rotate180_in_place(&mut image);
            image
        }
        O::FlipHorizontal => {
            flip_horizontal_in_place(&mut image);
            image
        }
        O::FlipVertical => {
            flip_vertical_in_place(&mut image);
            image
        }
        O::Rotate90 => {
            let mut image = transpose(image);
            flip_horizontal_in_place(&mut image);
            image
        }
        O::Rotate270 => {
            let mut image = transpose(image);
            flip_vertical_in_place(&mut image);
            image
        }
        O::Rotate90FlipH => transpose(image),
        O::Rotate270FlipH => {
            let mut image = transpose(image);
            rotate180_in_place(&mut image);
            image
        }
    }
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
/// its budgeted raster: [`image_budget::SVG_FILTER_MAX_SIDE`] at most when
/// it has filter primitives. BGRA with straight alpha.
pub fn render_svg(source: &[u8]) -> Result<image::Frame, NoPicture> {
    if source.len() as u64 > SVG_MAX_SOURCE_BYTES {
        return Err(NoPicture);
    }
    let tree = svg_tree(source)?;
    let size = tree.size();
    let max_side = if has_filters(tree.root()) {
        image_budget::SVG_FILTER_MAX_SIDE
    } else {
        image_budget::SVG_MAX_SIDE
    };
    let (w, h) =
        image_budget::svg_raster((size.width(), size.height()), max_side).ok_or(NoPicture)?;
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

/// Whether drawing `group` runs a filter: its own, a descendant's, or one
/// inside its clip path, mask or an embedded SVG.
fn has_filters(group: &usvg::Group) -> bool {
    !group.filters().is_empty()
        || group.clip_path().is_some_and(|c| has_filters(c.root()))
        || group.mask().is_some_and(|m| has_filters(m.root()))
        || group.children().iter().any(|node| match node {
            usvg::Node::Group(g) => has_filters(g),
            usvg::Node::Image(image) => {
                matches!(image.kind(), usvg::ImageKind::SVG(tree) if has_filters(tree.root()))
            }
            _ => false,
        })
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
        let frames = decode(png(3, 2)).unwrap();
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
        assert!(decode(claimed_png(8192, 8192, 16)).is_err());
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
        assert_eq!(p.decoded_pixels(), 8192 * 8192, "one frame");

        // Past the budget (20 frames of 2048² = 320 MiB), only one frame
        // is decoded at all.
        let over = gif(2048, 2048, 20);
        assert_eq!(probe(&over).unwrap().decoded_pixels(), 2048 * 2048);
        assert_eq!(decode(over).unwrap().len(), 1);

        let small = gif(30, 20, 12);
        assert_eq!(probe(&small).unwrap().decoded_pixels(), 30 * 20 * 12);
        assert_eq!(decode(small).unwrap().len(), 12, "a small one animates");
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
        let frames = decode(svg(100, 50)).unwrap();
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
        assert_eq!(probe_file(&svgz).unwrap().pixels, (10, 10));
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
        assert_eq!(probe_stream(&mut input, len).unwrap().pixels, (640, 480));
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
        assert_eq!(probe_file(&path).unwrap().pixels, (30, 20));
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

    /// A filter's cost grows with the raster: an SVG with filter primitives
    /// anywhere in it draws at 2048 a side at most.
    #[test]
    fn an_svg_with_filters_anywhere_draws_at_a_smaller_side() {
        let doc = |inner: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="4096" height="4096"><defs><filter id="f"><feMorphology radius="200"/></filter><mask id="m"><rect width="9" height="9" fill="white" filter="url(#f)"/></mask></defs>{inner}</svg>"##
            )
        };
        let plain = tree(&doc(r#"<rect width="9" height="9"/>"#));
        assert!(!has_filters(plain.root()));
        for filtered in [
            r#"<rect width="9" height="9" filter="url(#f)"/>"#,
            r#"<g><g opacity="0.5"><rect width="9" height="9" filter="url(#f)"/></g></g>"#,
            r#"<rect width="9" height="9" mask="url(#m)"/>"#,
        ] {
            assert!(has_filters(tree(&doc(filtered)).root()), "{filtered}");
        }
        let small = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="600"><filter id="f"><feFlood flood-color="red"/></filter><rect width="1200" height="600" filter="url(#f)"/></svg>"##;
        let frame = render_svg(small.as_bytes()).unwrap();
        assert_eq!(frame.buffer().dimensions(), (2048, 1024), "not 2400×1200");
        assert_eq!(&frame.buffer().as_raw()[..4], &[0, 0, 255, 255], "drawn");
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

//! What decoding a preview picture may hold (#208, scar A:185).
//!
//! A picture's header names its size, and a crafted one names a size whose
//! decode needs gigabytes. A decoder also keeps every frame of an animation
//! at full canvas size, and GPUI rasterizes an SVG at twice its size. So the
//! budget is reckoned from the bytes about to be decoded: the frames they
//! hold, each frame's canvas, and the decoder's own buffer for the colour
//! type and bit depth. The bounds are the platform's thumbnail decode
//! limits (`explorer_platform::thumbnails`), which the WebView's backend
//! applies to the same files.
//!
//! Frames are counted by walking the container's blocks, never by decoding
//! them. The walk is an estimate that plans the decode (so a huge
//! animation never starts its second frame); the guard is
//! [`FrameBudget`], which counts the frames a decode actually yields. The
//! canvas always comes from the decoder itself, never from the walk: a
//! container may name two sizes, and the decoder uses its own.

use explorer_platform::thumbnails::{MAX_IMAGE_ALLOC_BYTES, MAX_IMAGE_DIM, MAX_IMAGE_FILE_BYTES};

/// The scale GPUI rasterizes an SVG at (`SMOOTH_SVG_SCALE_FACTOR`): sharp on
/// a 2× display.
pub const SVG_SCALE: f32 = 2.0;

/// The largest side GPUI rasterizes an SVG at (`rasterize_tree`'s
/// `MAX_SIZE`, which avoids texture allocation panics).
pub const SVG_MAX_SIDE: f32 = 8192.0;

/// The largest side an SVG with filter primitives is drawn at: a filter's
/// cost grows with the raster (and some, like `feMorphology`, with their
/// radius too), and a render cannot be cancelled once it starts.
pub const SVG_FILTER_MAX_SIDE: f32 = 2048.0;

/// The most SVG source a decode parses, after inflating an SVGZ: parsing
/// costs many times the source in memory (a few MiB of `<rect/>` take
/// hundreds of MiB as a tree).
pub const SVG_MAX_SOURCE_BYTES: u64 = 16 * 1024 * 1024;

/// Bytes a decoded RGBA (or BGRA) pixel holds: what GPUI keeps per frame.
pub const RGBA: u64 = 4;

/// Whether a file of `len` bytes may be read for a decode at all.
pub fn file_readable(len: u64) -> bool {
    len <= MAX_IMAGE_FILE_BYTES
}

/// An animation's canvas and the frames it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Animation {
    pub canvas: (u32, u32),
    pub frames: u32,
}

/// How a raster picture is decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// Every frame (one for a still picture).
    Whole { frames: u32 },
    /// An animation too large to keep whole: its first frame, as a still
    /// picture.
    FirstFrame,
    /// Too large to decode, or no picture at all.
    Refuse,
}

impl Plan {
    /// Frames the decode keeps (none when refused).
    pub fn frames(self) -> u32 {
        match self {
            Plan::Whole { frames } => frames,
            Plan::FirstFrame => 1,
            Plan::Refuse => 0,
        }
    }
}

/// The plan for a raster picture of `canvas` pixels whose decoder needs
/// `native_bytes` for one frame in its own colour type and bit depth, with
/// `frames` frames. Each frame is kept as RGBA, so a 16-bit or float
/// picture must fit its decoder's buffer and the RGBA copy both.
pub fn plan_raster(canvas: (u32, u32), native_bytes: u64, frames: u32) -> Plan {
    let (w, h) = canvas;
    if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM || frames == 0 {
        return Plan::Refuse;
    }
    let frame = w as u64 * h as u64 * RGBA;
    if native_bytes > MAX_IMAGE_ALLOC_BYTES || frame > MAX_IMAGE_ALLOC_BYTES {
        return Plan::Refuse;
    }
    if frames == 1 {
        return Plan::Whole { frames: 1 };
    }
    match frame.checked_mul(frames as u64) {
        Some(all) if all <= MAX_IMAGE_ALLOC_BYTES => Plan::Whole { frames },
        _ => Plan::FirstFrame,
    }
}

/// The raster an SVG of `size` (its own pixels) is drawn from: GPUI's
/// [`SVG_SCALE`], shrunk so it fits the decode budget and `max_side`
/// ([`SVG_MAX_SIDE`], or [`SVG_FILTER_MAX_SIDE`] for one with filters),
/// never below one pixel. `None` for a size that is not a picture (empty
/// or not finite).
pub fn svg_raster(size: (f32, f32), max_side: f32) -> Option<(u32, u32)> {
    let (w, h) = size;
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    let budget = (MAX_IMAGE_ALLOC_BYTES / RGBA) as f64;
    let (w, h) = (w as f64, h as f64);
    let scale = (SVG_SCALE as f64)
        .min((budget / (w * h)).sqrt())
        .min(max_side as f64 / w)
        .min(max_side as f64 / h);
    let side = |v: f64| ((v * scale).floor() as u32).max(1);
    Some((side(w), side(h)))
}

/// Pixels a decode of `canvas` keeps for `frames` frames: what the revisit
/// cache counts.
pub fn decoded_pixels(canvas: (u32, u32), frames: u32) -> u64 {
    canvas.0 as u64 * canvas.1 as u64 * frames as u64
}

/// The most pixels any decode may keep: what a picture of unknown size
/// counts as.
pub const MAX_DECODED_PIXELS: u64 = MAX_IMAGE_ALLOC_BYTES / RGBA;

/// The running count of what an animation's decode holds: the file's bytes
/// and every frame kept so far. A frame that would pass the budget is not
/// kept, and the decode falls back to its first frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameBudget {
    held: u64,
    budget: u64,
}

impl FrameBudget {
    /// A decode of a file of `file_bytes`, held while its frames decode.
    pub fn new(file_bytes: u64) -> Self {
        Self::within(MAX_IMAGE_ALLOC_BYTES, file_bytes)
    }

    /// The same against a `budget` of its own.
    pub fn within(budget: u64, file_bytes: u64) -> Self {
        Self {
            held: file_bytes,
            budget,
        }
    }

    /// Whether a frame of `bytes` may be kept too; if so it is counted.
    pub fn admit(&mut self, bytes: u64) -> bool {
        match self.held.checked_add(bytes) {
            Some(held) if held <= self.budget => {
                self.held = held;
                true
            }
            _ => false,
        }
    }
}

/// What one document's pictures (an HTML preview's `data:` images) may
/// hold together: each decode reserves its estimate before it starts, and
/// one that does not fit is not drawn. Without it a small page of many
/// small images could keep the budget many times over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentBudget {
    left: u64,
}

impl Default for DocumentBudget {
    fn default() -> Self {
        Self::within(MAX_IMAGE_ALLOC_BYTES)
    }
}

impl DocumentBudget {
    pub fn within(budget: u64) -> Self {
        Self { left: budget }
    }

    /// Reserves `bytes`; whether they fit what is left.
    pub fn reserve(&mut self, bytes: u64) -> bool {
        match self.left.checked_sub(bytes) {
            Some(left) => {
                self.left = left;
                true
            }
            None => false,
        }
    }
}

/// An SVG's own size, from its root element alone: what usvg would size
/// the picture at, read without parsing the document (a parse costs many
/// times the source). `width`/`height` in absolute units, a percentage or
/// a missing one falling back to the `viewBox`, then to 100. `None` when
/// `bytes` begin with no `<svg>` root element (after an XML declaration,
/// comments, processing instructions and a DOCTYPE) or its size is not a
/// picture.
pub fn svg_root_size(bytes: &[u8]) -> Option<(f32, f32)> {
    let text = std::str::from_utf8(bytes)
        .or_else(|e| std::str::from_utf8(&bytes[..e.valid_up_to()]))
        .ok()?;
    let text = text.trim_start_matches('\u{feff}');
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("<?") {
            rest = &after[after.find("?>")? + 2..];
        } else if let Some(after) = rest.strip_prefix("<!--") {
            rest = &after[after.find("-->")? + 3..];
        } else if let Some(after) = rest.strip_prefix("<!DOCTYPE") {
            // An internal subset ends with `]>`; a plain DOCTYPE with `>`.
            let end = match (after.find('['), after.find('>')) {
                (Some(open), Some(close)) if open < close => after[open..].find("]>")? + open + 2,
                (_, Some(close)) => close + 1,
                _ => return None,
            };
            rest = &after[end..];
        } else {
            break;
        }
    }
    let tag = rest.strip_prefix('<')?;
    let name_end = tag.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
    let name = &tag[..name_end];
    if name != "svg" && !name.ends_with(":svg") {
        return None;
    }
    let attrs = &tag[name_end..tag.find('>')?];
    let attr = |key: &str| -> Option<&str> {
        let mut at = attrs;
        loop {
            let i = at.find(key)?;
            let before = at[..i].chars().next_back();
            let after = at[i + key.len()..].trim_start();
            if before.is_some_and(char::is_whitespace) {
                if let Some(value) = after.strip_prefix('=') {
                    let value = value.trim_start();
                    let quote = value.chars().next()?;
                    if quote == '"' || quote == '\'' {
                        let body = &value[1..];
                        return Some(&body[..body.find(quote)?]);
                    }
                }
            }
            at = &at[i + key.len()..];
        }
    };
    let view_box = attr("viewBox").and_then(|v| {
        let n: Vec<f32> = v
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|p| !p.is_empty())
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        (n.len() == 4 && n[2] > 0.0 && n[3] > 0.0).then(|| (n[2], n[3]))
    });
    // A percentage is of the viewBox's side (else 100), as usvg resolves
    // it.
    let length = |key: &str, side: f32| {
        let value = attr(key)?.trim();
        match value.strip_suffix('%') {
            Some(percent) => Some(percent.trim().parse::<f32>().ok()? / 100.0 * side),
            None => svg_length(value),
        }
    };
    let (vw, vh) = view_box.unwrap_or((100.0, 100.0));
    let (w, h) = match (length("width", vw), length("height", vh), view_box) {
        (Some(w), Some(h), _) => (w, h),
        // One side given: the other keeps the viewBox's aspect.
        (Some(w), None, Some((vw, vh))) => (w, w * vh / vw),
        (None, Some(h), Some((vw, vh))) => (h * vw / vh, h),
        (None, None, Some(view_box)) => view_box,
        (w, h, None) => (w.unwrap_or(100.0), h.unwrap_or(100.0)),
    };
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some((w, h))
}

/// An absolute SVG length in pixels (CSS units at 96 dpi); `None` for a
/// font-relative unit or no number.
fn svg_length(value: &str) -> Option<f32> {
    let value = value.trim();
    let split = value
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    let n: f32 = number.parse().ok()?;
    let scale = match unit.trim() {
        "" | "px" => 1.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        _ => return None,
    };
    Some(n * scale)
}

// ── Container walks ───────────────────────────────────────────────────────

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u24_le(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at + 3)?;
    Some(s[0] as u32 | (s[1] as u32) << 8 | (s[2] as u32) << 16)
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// A GIF's logical screen (the canvas each decoded frame fills) and its
/// image descriptors. `None` when `bytes` is not a GIF or holds no frame.
/// A truncated or malformed stream counts the frames begun before it ends,
/// as many as a decoder could yield.
pub fn gif_animation(bytes: &[u8]) -> Option<Animation> {
    if !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return None;
    }
    let canvas = (u16_le(bytes, 6)? as u32, u16_le(bytes, 8)? as u32);
    let table = |packed: u8| {
        if packed & 0x80 != 0 {
            3usize << ((packed & 0x07) + 1)
        } else {
            0
        }
    };
    // Skips data sub-blocks from `at`; `None` at the end of the bytes.
    let skip_blocks = |mut at: usize| -> Option<usize> {
        loop {
            let len = *bytes.get(at)? as usize;
            at += 1;
            if len == 0 {
                return Some(at);
            }
            at += len;
        }
    };
    let mut at = 13 + table(*bytes.get(10)?);
    let mut frames = 0u32;
    while let Some(&block) = bytes.get(at) {
        match block {
            0x21 => match skip_blocks(at + 2) {
                Some(next) => at = next,
                None => break,
            },
            0x2C => {
                frames = frames.saturating_add(1);
                let Some(&packed) = bytes.get(at + 9) else {
                    break;
                };
                // Separator, position, size and flags; the local colour
                // table; the LZW code size; then the image data.
                match skip_blocks(at + 10 + table(packed) + 1) {
                    Some(next) => at = next,
                    None => break,
                }
            }
            _ => break, // The trailer, or bytes no decoder reads on from.
        }
    }
    (frames > 0).then_some(Animation { canvas, frames })
}

/// A WebP container that names its canvas twice (`VP8X`): the decoder
/// reads the first, so a second can only mislead a walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed;

/// An animated WebP's canvas (its first `VP8X`, the one a decoder reads)
/// and `ANMF` frames. `Ok(None)` for a still WebP (no animation flag) or
/// bytes that are not WebP; an error for a container with more than one
/// `VP8X`.
pub fn webp_animation(bytes: &[u8]) -> Result<Option<Animation>, Malformed> {
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WEBP") {
        return Ok(None);
    }
    let mut at = 12;
    let mut canvas = None;
    let mut headers = 0;
    let mut animated = false;
    let mut frames = 0u32;
    while let (Some(fourcc), Some(len)) = (bytes.get(at..at + 4), u32_le(bytes, at + 4)) {
        let data = at + 8;
        match fourcc {
            b"VP8X" => {
                headers += 1;
                if headers > 1 {
                    return Err(Malformed);
                }
                animated = bytes.get(data).is_some_and(|flags| flags & 0x02 != 0);
                canvas = u24_le(bytes, data + 4)
                    .zip(u24_le(bytes, data + 7))
                    .map(|(w, h)| (w + 1, h + 1));
            }
            b"ANMF" => frames = frames.saturating_add(1),
            _ => {}
        }
        // Chunks are padded to an even length.
        at = data
            .saturating_add(len as usize)
            .saturating_add(len as usize & 1);
    }
    Ok(canvas.filter(|_| animated).map(|canvas| Animation {
        canvas,
        frames: frames.max(1),
    }))
}

/// An APNG's canvas and frames (its `fcTL` chunks, at least the `acTL`
/// count). `None` for a still PNG (no `acTL` before the image data) or
/// bytes that are not PNG.
pub fn apng_animation(bytes: &[u8]) -> Option<Animation> {
    if bytes.get(0..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut at = 8;
    let mut canvas = None;
    let mut declared = None;
    let mut controls = 0u32;
    let mut seen_data = false;
    while let (Some(len), Some(kind)) = (u32_be(bytes, at), bytes.get(at + 4..at + 8)) {
        let data = at + 8;
        match kind {
            b"IHDR" => canvas = Some((u32_be(bytes, data)?, u32_be(bytes, data + 4)?)),
            b"acTL" if !seen_data => declared = Some(u32_be(bytes, data)?),
            b"fcTL" => controls = controls.saturating_add(1),
            b"IDAT" => seen_data = true,
            b"IEND" => break,
            _ => {}
        }
        // Length, type, data and CRC.
        at = data.saturating_add(len as usize).saturating_add(4);
    }
    let declared = declared?;
    Some(Animation {
        canvas: canvas?,
        frames: controls.max(declared).max(1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::usvg;

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn a_still_picture_must_fit_its_decoder_and_its_rgba_copy() {
        assert_eq!(
            plan_raster((4000, 3000), 4000 * 3000 * 3, 1),
            Plan::Whole { frames: 1 }
        );
        // 8192² RGBA8 is exactly the budget.
        assert_eq!(
            plan_raster((8192, 8192), 8192 * 8192 * 4, 1),
            Plan::Whole { frames: 1 }
        );
        // 16-bit RGBA at 8192² needs 512 MiB in the decoder.
        assert_eq!(plan_raster((8192, 8192), 8192 * 8192 * 8, 1), Plan::Refuse);
        assert_eq!(plan_raster((16_385, 10), 16_385 * 10 * 4, 1), Plan::Refuse);
        assert_eq!(
            plan_raster((16_384, 16_384), 16_384 * 16_384, 1),
            Plan::Refuse
        );
        assert_eq!(plan_raster((0, 10), 0, 1), Plan::Refuse);
        assert_eq!(plan_raster((10, 10), 400, 0), Plan::Refuse);
    }

    #[test]
    fn an_animation_too_large_to_keep_whole_keeps_its_first_frame() {
        assert_eq!(
            plan_raster((500, 500), 500 * 500 * 4, 100),
            Plan::Whole { frames: 100 }
        );
        // 8192² × 1000 frames is about 256 GB.
        assert_eq!(
            plan_raster((8192, 8192), 8192 * 8192 * 4, 1000),
            Plan::FirstFrame
        );
        assert_eq!(
            plan_raster((8192, 8192), 8192 * 8192 * 4, 2),
            Plan::FirstFrame
        );
        assert_eq!(
            plan_raster((1, 1), 4, u32::MAX),
            Plan::FirstFrame,
            "no overflow"
        );
        assert_eq!(Plan::FirstFrame.frames(), 1);
        assert_eq!(Plan::Refuse.frames(), 0);
    }

    #[test]
    fn an_svg_draws_at_twice_its_size_within_the_budget() {
        let svg_raster = |size| svg_raster(size, SVG_MAX_SIDE);
        assert_eq!(svg_raster((100.0, 50.0)), Some((200, 100)));
        let (w, h) = svg_raster((8192.0, 8192.0)).unwrap();
        assert!(w as u64 * h as u64 * RGBA <= 256 * MIB, "{w}×{h}");
        assert!(w >= 8000 && w == h, "as large as the budget allows: {w}");
        let (w, h) = svg_raster((1e9, 1.0)).unwrap();
        assert!(w <= SVG_MAX_SIDE as u32 && h == 1, "{w}×{h}");
        assert_eq!(svg_raster((0.0, 10.0)), None);
        assert_eq!(svg_raster((f32::NAN, 10.0)), None);
        assert_eq!(svg_raster((f32::INFINITY, 10.0)), None);
    }

    /// A GIF of `frames` 1×1 images on a `w`×`h` screen, with a global
    /// colour table, a looping extension and a graphic control per frame.
    fn gif(w: u16, h: u16, frames: u32) -> Vec<u8> {
        let mut b = b"GIF89a".to_vec();
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend([0x80, 0, 0]); // two-entry global table
        b.extend([0, 0, 0, 255, 255, 255]);
        b.extend([0x21, 0xFF, 11]);
        b.extend(b"NETSCAPE2.0");
        b.extend([3, 1, 0, 0, 0]);
        for _ in 0..frames {
            b.extend([0x21, 0xF9, 4, 0, 10, 0, 0, 0]);
            b.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
            b.extend([2, 1, 0x44, 0]);
        }
        b.push(0x3B);
        b
    }

    #[test]
    fn gif_frames_are_counted_from_their_descriptors() {
        assert_eq!(
            gif_animation(&gif(8192, 8192, 1000)),
            Some(Animation {
                canvas: (8192, 8192),
                frames: 1000
            })
        );
        assert_eq!(
            gif_animation(&gif(3, 2, 1)),
            Some(Animation {
                canvas: (3, 2),
                frames: 1
            })
        );
        assert_eq!(gif_animation(&gif(3, 2, 0)), None, "no frame");
        assert_eq!(gif_animation(b"GIF89a"), None, "truncated header");
        assert_eq!(gif_animation(b"\x89PNG\r\n\x1a\n"), None);
        // A stream cut inside its third frame (22 bytes each, then the
        // trailer) counts the frame begun.
        let whole = gif(4, 4, 5);
        let cut = &whole[..whole.len() - 1 - 2 * 22 - 3];
        assert_eq!(gif_animation(cut).map(|a| a.frames), Some(3));
    }

    #[test]
    fn gif_frames_decode_as_counted() {
        use image::AnimationDecoder as _;
        let bytes = gif(3, 2, 7);
        let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&bytes)).unwrap();
        let decoded = decoder.into_frames().collect_frames().unwrap().len() as u32;
        assert_eq!(gif_animation(&bytes).map(|a| a.frames), Some(decoded));
    }

    fn chunk(fourcc: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut c = fourcc.to_vec();
        c.extend((data.len() as u32).to_le_bytes());
        c.extend(data);
        if data.len() % 2 == 1 {
            c.push(0);
        }
        c
    }

    fn webp(flags: u8, (w, h): (u32, u32), frames: u32) -> Vec<u8> {
        let mut vp8x = vec![flags, 0, 0, 0];
        vp8x.extend(&(w - 1).to_le_bytes()[..3]);
        vp8x.extend(&(h - 1).to_le_bytes()[..3]);
        let mut body = b"WEBP".to_vec();
        body.extend(chunk(b"VP8X", &vp8x));
        body.extend(chunk(b"ANIM", &[0; 6]));
        for _ in 0..frames {
            body.extend(chunk(b"ANMF", &[0; 17]));
        }
        let mut b = b"RIFF".to_vec();
        b.extend((body.len() as u32).to_le_bytes());
        b.extend(body);
        b
    }

    #[test]
    fn animated_webp_frames_are_counted_from_their_chunks() {
        assert_eq!(
            webp_animation(&webp(0x02, (16_000, 9000), 300)),
            Ok(Some(Animation {
                canvas: (16_000, 9000),
                frames: 300
            }))
        );
        assert_eq!(webp_animation(&webp(0x00, (10, 10), 0)), Ok(None), "still");
        assert_eq!(webp_animation(b"RIFF\0\0\0\0WEBPVP8 "), Ok(None));
        assert_eq!(webp_animation(b"GIF89a"), Ok(None));
    }

    /// A second `VP8X` naming a small canvas once made the walk plan 30
    /// frames of 1×1 while the decoder drew 30 of 2048² (the first).
    #[test]
    fn a_webp_naming_its_canvas_twice_is_refused() {
        let mut spoof = webp(0x02, (2048, 2048), 30);
        let mut small = vec![0x02, 0, 0, 0];
        small.extend([0; 6]);
        spoof.extend(chunk(b"VP8X", &small));
        let len = (spoof.len() - 8) as u32;
        spoof[4..8].copy_from_slice(&len.to_le_bytes());
        assert_eq!(webp_animation(&spoof), Err(Malformed));
    }

    #[test]
    fn a_frame_budget_counts_the_file_and_every_frame_kept() {
        let mut budget = FrameBudget::within(100, 30);
        assert!(budget.admit(40));
        assert!(budget.admit(30), "exactly the budget");
        assert!(!budget.admit(1));
        assert!(!FrameBudget::within(100, 101).admit(0), "the file alone");
        assert!(
            !FrameBudget::within(u64::MAX, 2).admit(u64::MAX),
            "no overflow"
        );
    }

    #[test]
    fn a_document_reserves_its_pictures_from_one_budget() {
        let mut doc = DocumentBudget::within(100);
        assert!(doc.reserve(60));
        assert!(!doc.reserve(41), "past what is left");
        assert!(doc.reserve(40), "a refusal reserves nothing");
        assert!(!doc.reserve(1));
        assert_eq!(
            DocumentBudget::default(),
            DocumentBudget::within(MAX_IMAGE_ALLOC_BYTES)
        );
    }

    #[test]
    fn an_svg_with_filters_draws_at_a_smaller_side() {
        assert_eq!(
            svg_raster((4096.0, 4096.0), SVG_FILTER_MAX_SIDE),
            Some((2048, 2048))
        );
        assert_eq!(
            svg_raster((100.0, 50.0), SVG_FILTER_MAX_SIDE),
            Some((200, 100))
        );
    }

    /// The root scan sizes a picture as usvg's parse does (the oracle).
    #[test]
    fn an_svg_is_sized_from_its_root_element_as_usvg_sizes_it() {
        let cases = [
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="40"/>"#,
            r#"<?xml version="1.0"?><!-- c --><svg xmlns="http://www.w3.org/2000/svg" width='3in' height="2cm"/>"#,
            r#"<!DOCTYPE svg [ <!ENTITY a "b"> ]><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 150"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100%" height="50%" viewBox="0,0,64,32"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" viewBox="0 0 40 10"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="50%" height="30" viewBox="0 0 40 10"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="50%" height="30"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" data-width="9" width="12pt" height="6pc"/>"#,
        ];
        for svg in cases {
            let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).unwrap();
            let (w, h) = svg_root_size(svg.as_bytes()).unwrap();
            let size = tree.size();
            assert!(
                (w - size.width()).abs() < 0.01 && (h - size.height()).abs() < 0.01,
                "{svg}: {w}×{h} vs {size:?}"
            );
        }
        assert_eq!(svg_root_size(b"<svg"), None, "no end to its tag");
        assert_eq!(svg_root_size(b"<html><svg/></html>"), None, "not the root");
        assert_eq!(svg_root_size(b"not a picture"), None);
        assert_eq!(svg_root_size(b"<svg width=\"0\" height=\"5\">"), None);
    }

    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut c = (data.len() as u32).to_be_bytes().to_vec();
        c.extend(kind);
        c.extend(data);
        c.extend([0; 4]); // CRC (not checked by the walk)
        c
    }

    fn apng(declared: u32, controls: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = 4000u32.to_be_bytes().to_vec();
        ihdr.extend(3000u32.to_be_bytes());
        ihdr.extend([8, 6, 0, 0, 0]);
        b.extend(png_chunk(b"IHDR", &ihdr));
        let mut actl = declared.to_be_bytes().to_vec();
        actl.extend([0; 4]);
        b.extend(png_chunk(b"acTL", &actl));
        for i in 0..controls {
            b.extend(png_chunk(b"fcTL", &[0; 26]));
            b.extend(png_chunk(if i == 0 { b"IDAT" } else { b"fdAT" }, &[0; 4]));
        }
        b.extend(png_chunk(b"IEND", &[]));
        b
    }

    #[test]
    fn apng_frames_are_its_frame_controls_or_its_declared_count() {
        let frames = |b: &[u8]| apng_animation(b).map(|a| (a.canvas, a.frames));
        assert_eq!(frames(&apng(3, 3)), Some(((4000, 3000), 3)));
        assert_eq!(
            frames(&apng(1, 40)),
            Some(((4000, 3000), 40)),
            "more than declared"
        );
        assert_eq!(frames(&apng(40, 1)), Some(((4000, 3000), 40)));
        let mut still = b"\x89PNG\r\n\x1a\n".to_vec();
        still.extend(png_chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]));
        still.extend(png_chunk(b"IDAT", &[0; 4]));
        still.extend(png_chunk(b"acTL", &[0, 0, 0, 9, 0, 0, 0, 0]));
        assert_eq!(
            apng_animation(&still),
            None,
            "acTL after the data is not APNG"
        );
    }

    #[test]
    fn decoded_pixels_count_every_frame() {
        assert_eq!(decoded_pixels((10, 20), 3), 600);
        assert_eq!(MAX_DECODED_PIXELS, 64 * MIB);
        assert!(file_readable(200 * MIB) && !file_readable(200 * MIB + 1));
    }
}

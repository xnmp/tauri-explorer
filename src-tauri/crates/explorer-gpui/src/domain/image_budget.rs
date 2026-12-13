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

/// The bytes one RGBA frame of `canvas` holds; `None` for a canvas that is
/// no picture or past the platform's sides.
fn frame_bytes((w, h): (u32, u32)) -> Option<u64> {
    (w > 0 && h > 0 && w <= MAX_IMAGE_DIM && h <= MAX_IMAGE_DIM).then(|| w as u64 * h as u64 * RGBA)
}

/// The plan for a still picture of `canvas` pixels whose decoder writes
/// `native_bytes` (its own colour type and bit depth) into the buffer the
/// RGBA frame is then converted in, while it holds `decoder_bytes` of its
/// own (a JPEG decoder's copy of the file and a progressive one's
/// coefficients). The peak is that buffer, the larger of the two sizes,
/// beside the decoder's bytes.
pub fn plan_still(canvas: (u32, u32), native_bytes: u64, decoder_bytes: u64) -> Plan {
    let Some(frame) = frame_bytes(canvas) else {
        return Plan::Refuse;
    };
    match native_bytes.max(frame).checked_add(decoder_bytes) {
        Some(peak) if peak <= MAX_IMAGE_ALLOC_BYTES => Plan::Whole { frames: 1 },
        _ => Plan::Refuse,
    }
}

/// Whether a still PNG, WebP or BMP of `canvas` too large to decode whole
/// here can be shown from the platform's display-sized rendition
/// (`get_preview_image`, USER-4b): within the platform's sides, a PNG whose
/// rows it streams (`rows_stream`, [`png_rows_stream`]) whatever its colour
/// type; anything else it decodes whole in its own colour type under these
/// limits, so when that decode (`native_bytes`) fits them, though its RGBA
/// frame would not.
pub fn renders_scaled(canvas: (u32, u32), native_bytes: u64, rows_stream: bool) -> bool {
    frame_bytes(canvas).is_some() && (rows_stream || native_bytes <= MAX_IMAGE_ALLOC_BYTES)
}

/// Whether `bytes` open a PNG the platform's rendition reads row by row
/// (`thumbnails::png_rows`, #2142): one not interlaced (Adam7), from the
/// IHDR a PNG must open with.
pub fn png_rows_stream(bytes: &[u8]) -> bool {
    bytes.get(..8) == Some(PNG_SIGNATURE)
        && bytes.get(12..16) == Some(&b"IHDR"[..])
        && bytes.get(28) == Some(&0)
}

/// An animation's container, for what its frames decoder holds beside the
/// frames it yields (`image` 0.25's iterators).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Animated {
    /// The last kept canvas, and a partial frame's own buffer while it is
    /// composited.
    Gif,
    /// The previous and current canvases, the raw frame and its RGBA copy.
    Apng,
    /// Its canvas, the frame being drawn and an RGB frame's copy.
    WebP,
}

impl Animated {
    fn held_canvases(self) -> u64 {
        match self {
            Animated::Gif => 2,
            Animated::Apng => 4,
            Animated::WebP => 3,
        }
    }

    /// What a decode of `canvas` from a file of `file_bytes` (held while
    /// its frames decode) holds before its first frame is kept.
    fn held(self, canvas: (u32, u32), file_bytes: u64) -> Option<u64> {
        frame_bytes(canvas)?
            .checked_mul(self.held_canvases())?
            .checked_add(file_bytes)
    }

    /// The running count for a decode of `canvas` from a file of
    /// `file_bytes`: the file and the decoder's own buffers to start.
    pub fn frame_budget(self, canvas: (u32, u32), file_bytes: u64) -> FrameBudget {
        FrameBudget::new(self.held(canvas, file_bytes).unwrap_or(u64::MAX))
    }
}

/// The plan for an animation of `frames` frames on `canvas`, decoded from
/// a file of `file_bytes`: refused unless its first frame fits beside the
/// file and the decoder's buffers (so a decode the plan admits never
/// fails on the decoder's own limit), its first frame alone when every
/// frame would not fit.
pub fn plan_animation(kind: Animated, canvas: (u32, u32), file_bytes: u64, frames: u32) -> Plan {
    let (Some(frame), Some(held)) = (frame_bytes(canvas), kind.held(canvas, file_bytes)) else {
        return Plan::Refuse;
    };
    let fits = |frames: u32| {
        frame
            .checked_mul(frames as u64)
            .and_then(|all| all.checked_add(held))
            .is_some_and(|peak| peak <= MAX_IMAGE_ALLOC_BYTES)
    };
    if frames == 0 || !fits(1) {
        Plan::Refuse
    } else if frames == 1 || fits(frames) {
        Plan::Whole { frames }
    } else {
        Plan::FirstFrame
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

/// The most pixels any decode may keep: what a picture of unknown size
/// counts as.
pub const MAX_DECODED_PIXELS: u64 = MAX_IMAGE_ALLOC_BYTES / RGBA;

/// The running count of what an animation's decode holds: the file's bytes,
/// the decoder's own buffers ([`Animated::frame_budget`]) and every frame
/// kept so far. A frame that would pass the budget is not kept, and the
/// decode falls back to its first frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameBudget {
    held: u64,
    budget: u64,
}

impl FrameBudget {
    /// A decode that holds `held` bytes before its first frame.
    pub fn new(held: u64) -> Self {
        Self::within(MAX_IMAGE_ALLOC_BYTES, held)
    }

    /// The same against a `budget` of its own.
    pub fn within(budget: u64, held: u64) -> Self {
        Self { held, budget }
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
/// hold together: each decode, once done, reserves the bytes it produced,
/// and one that does not fit is dropped rather than drawn. Without it a
/// small page of many small images could keep the budget many times over.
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

/// What an SVG's root element says of its size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SvgRoot {
    /// Its own size as usvg sizes it, or `None` where the scan cannot tell
    /// (an entity or character reference in a size attribute).
    pub size: Option<(f32, f32)>,
}

/// An SVG's root element, read without parsing the document (a parse costs
/// many times the source): for the Pixels row only, as an estimate that
/// guards nothing (the decode counts what it draws). `width`/`height` in
/// absolute units, a percentage or a missing one falling back to the
/// `viewBox`, then to 100. `None` when `bytes` begin with no `<svg>` root
/// element (after an XML declaration, comments, processing instructions
/// and a DOCTYPE), its start tag does not end, or its size is no picture.
pub fn svg_root(bytes: &[u8]) -> Option<SvgRoot> {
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
    let attrs = start_tag_attributes(&tag[name_end..])?;
    let attr = |key: &str| attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    // A reference stands for text the scan does not resolve.
    if ["width", "height", "viewBox"]
        .iter()
        .any(|key| attr(key).is_some_and(|v| v.contains('&')))
    {
        return Some(SvgRoot { size: None });
    }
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
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some(SvgRoot { size: Some((w, h)) })
}

/// A start tag's attributes, read as XML does: `name="value"` pairs, each
/// value quoted (so a `>` or another attribute's text inside one is part
/// of that value), up to the `>` or `/>` that ends the tag. `None` when
/// the tag is malformed or does not end.
fn start_tag_attributes(mut rest: &str) -> Option<Vec<(&str, &str)>> {
    let mut attrs = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.starts_with('>') || rest.starts_with("/>") {
            return Some(attrs);
        }
        let eq = rest.find('=')?;
        let name = rest[..eq].trim_end();
        if name.is_empty() || name.contains(|c: char| c.is_whitespace() || "<>/\"'".contains(c)) {
            return None;
        }
        let value = rest[eq + 1..].trim_start();
        let quote = value.chars().next().filter(|q| *q == '"' || *q == '\'')?;
        let body = &value[1..];
        let end = body.find(quote)?;
        attrs.push((name, &body[..end]));
        rest = &body[end + 1..];
    }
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

// ── SVG filters ──────────────────────────────────────────────────────────

/// One filter primitive's work per pixel of its region, in samples.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilterStep {
    /// `feMorphology`, its radii in canvas units: resvg reads every pixel
    /// of the `(2rx + 1) × (2ry + 1)` window around each one.
    Morphology { rx: f32, ry: f32 },
    /// `feConvolveMatrix`: one sample per kernel cell.
    Convolve { cells: u32 },
    /// `feTurbulence`: noise per octave.
    Turbulence { octaves: u32 },
    /// Anything else, a blur included (resvg's box blur keeps running
    /// sums, so its radius costs nothing).
    Other,
}

/// Samples [`FilterStep::Other`] (and each turbulence octave) costs a
/// pixel: a handful of passes over it.
const SAMPLES_PER_PASS: f64 = 8.0;

/// A filtered element: its filter region's area on the canvas (canvas
/// units squared; infinite where it is not known) and its primitives.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterUse {
    pub area: f32,
    pub steps: Vec<FilterStep>,
}

/// The most filter work one SVG's render may do, in samples: a few
/// seconds. A render cannot be cancelled once it starts.
pub const SVG_FILTER_BUDGET: f64 = 2.0e9;

/// The sides an SVG with filters is tried at, largest first.
pub const SVG_FILTER_SIDES: [f32; 3] = [SVG_FILTER_MAX_SIDE, 1024.0, 512.0];

/// The samples drawing `uses` costs at `scale` raster pixels per canvas
/// unit on a raster of `raster_pixels`: each region's pixels (at most the
/// raster's) times its primitives' work per pixel.
pub fn filter_cost(uses: &[FilterUse], scale: f32, raster_pixels: u64) -> f64 {
    let scale = scale as f64;
    uses.iter()
        .map(|u| {
            let pixels = (u.area as f64 * scale * scale).min(raster_pixels as f64);
            let per_pixel: f64 = u
                .steps
                .iter()
                .map(|step| match *step {
                    FilterStep::Morphology { rx, ry } => {
                        (2.0 * rx as f64 * scale + 1.0) * (2.0 * ry as f64 * scale + 1.0)
                    }
                    FilterStep::Convolve { cells } => cells as f64,
                    FilterStep::Turbulence { octaves } => SAMPLES_PER_PASS * octaves.max(1) as f64,
                    FilterStep::Other => SAMPLES_PER_PASS,
                })
                .sum();
            pixels * per_pixel
        })
        .sum()
}

/// The raster an SVG of `size` with filters `uses` is drawn at, at most
/// `max_side` a side: without filters as [`svg_raster`] allows; with them
/// the largest of [`SVG_FILTER_SIDES`] whose filter work fits
/// [`SVG_FILTER_BUDGET`]. `None` when even the smallest does not (or the
/// size is no picture).
pub fn svg_plan(size: (f32, f32), uses: &[FilterUse], max_side: f32) -> Option<(u32, u32)> {
    let max_side = max_side.min(SVG_MAX_SIDE);
    if uses.is_empty() {
        return svg_raster(size, max_side);
    }
    SVG_FILTER_SIDES.iter().find_map(|&side| {
        let raster = svg_raster(size, side.min(max_side))?;
        let scale = raster.0 as f32 / size.0;
        let pixels = raster.0 as u64 * raster.1 as u64;
        (filter_cost(uses, scale, pixels) <= SVG_FILTER_BUDGET).then_some(raster)
    })
}

// ── JPEG ─────────────────────────────────────────────────────────────────

/// A JPEG's frame header (`SOFn`): what its decoder holds beside the
/// picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JpegFrame {
    pub progressive: bool,
    pub size: (u32, u32),
    /// Each component's horizontal and vertical sampling factors.
    pub sampling: Vec<(u8, u8)>,
}

impl JpegFrame {
    /// Whether `marker` starts a frame header (`SOFn`: C0–CF but DHT
    /// (C4), JPG (C8) and DAC (CC)).
    pub fn is_frame_marker(marker: u8) -> bool {
        (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC)
    }

    /// The frame described by `SOFn` marker `marker`'s `payload` (after
    /// its length), when the decoder (zune-jpeg) reads it: baseline,
    /// extended sequential or progressive Huffman (SOF0–2), 8-bit, a height
    /// and width given here (not left to a later `DNL`), one to four
    /// components with power-of-two sampling factors up to 4 and
    /// quantisation tables 0–3, and a payload of exactly that length.
    /// `None` for anything else.
    pub fn parse(marker: u8, payload: &[u8]) -> Option<Self> {
        if !matches!(marker, 0xC0..=0xC2) || *payload.first()? != 8 {
            return None;
        }
        let h = u16::from_be_bytes(payload.get(1..3)?.try_into().ok()?) as u32;
        let w = u16::from_be_bytes(payload.get(3..5)?.try_into().ok()?) as u32;
        let count = *payload.get(5)? as usize;
        if w == 0 || h == 0 || !(1..=4).contains(&count) || payload.len() != 6 + 3 * count {
            return None;
        }
        // As the decoder checks: a horizontal factor of 1, 2 or 4, a
        // vertical one of 1 to 4.
        let across = |f: u8| (f.is_power_of_two() && f <= 4).then_some(f);
        let down = |f: u8| (1..=4).contains(&f).then_some(f);
        let sampling = payload[6..]
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| {
                (c[2] < 4).then_some(())?;
                Some((across(c[1] >> 4)?, down(c[1] & 0x0F)?))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            progressive: marker == 0xC2,
            size: (w, h),
            sampling,
        })
    }

    /// The bytes its decoder writes: one per pixel for a grey picture,
    /// else three (RGB; CMYK is converted).
    pub fn native_bytes(&self) -> u64 {
        let channels = if self.sampling.len() == 1 { 1 } else { 3 };
        self.size.0 as u64 * self.size.1 as u64 * channels
    }

    /// The coefficients a progressive decode keeps for the whole picture
    /// before it draws any of it (zune-jpeg: an `i16` per coefficient, 64
    /// per 8×8 block, padded to whole MCUs); none for a sequential one,
    /// which draws as it reads.
    pub fn coefficient_bytes(&self) -> u64 {
        if !self.progressive {
            return 0;
        }
        let h_max = self.sampling.iter().map(|s| s.0).max().unwrap_or(1) as u64;
        let v_max = self.sampling.iter().map(|s| s.1).max().unwrap_or(1) as u64;
        let mcus_x = (self.size.0 as u64).div_ceil(8 * h_max);
        let mcus_y = (self.size.1 as u64).div_ceil(8 * v_max);
        self.sampling
            .iter()
            .map(|&(h, v)| mcus_x * mcus_y * h as u64 * v as u64 * 64 * 2)
            .sum()
    }
}

impl JpegFrame {
    /// Whether, too large to decode whole, it can be shown from the
    /// platform's display-sized rendition (`get_preview_image`, made by
    /// libjpeg-turbo's DCT scaling as Tiles thumbnails are, USER-4): within
    /// the platform's sides, and grey or three-component (the rendition
    /// keeps a CMYK picture as its original).
    pub fn renders_scaled(&self) -> bool {
        let (w, h) = self.size;
        w <= MAX_IMAGE_DIM && h <= MAX_IMAGE_DIM && matches!(self.sampling.len(), 1 | 3)
    }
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

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// An APNG's canvas and frames (its `fcTL` chunks, at least the `acTL`
/// count). `None` for a still PNG (no `acTL` before the image data) or
/// bytes that are not PNG.
pub fn apng_animation(bytes: &[u8]) -> Option<Animation> {
    if bytes.get(0..8)? != PNG_SIGNATURE {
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
            plan_still((4000, 3000), 4000 * 3000 * 3, 0),
            Plan::Whole { frames: 1 }
        );
        // 8192² RGBA8 is exactly the budget.
        assert_eq!(
            plan_still((8192, 8192), 8192 * 8192 * 4, 0),
            Plan::Whole { frames: 1 }
        );
        assert_eq!(
            plan_still((8192, 8192), 8192 * 8192 * 3, 1),
            Plan::Refuse,
            "the decoder's own bytes count beside the buffer"
        );
        // 16-bit RGBA at 8192² needs 512 MiB in the decoder.
        assert_eq!(plan_still((8192, 8192), 8192 * 8192 * 8, 0), Plan::Refuse);
        assert_eq!(plan_still((16_385, 10), 16_385 * 10 * 4, 0), Plan::Refuse);
        assert_eq!(plan_still((0, 10), 0, 0), Plan::Refuse);
        assert_eq!(
            plan_still((10, 10), 400, u64::MAX),
            Plan::Refuse,
            "no overflow"
        );
    }

    #[test]
    fn a_still_past_the_budget_renders_scaled_when_the_platforms_decode_fits() {
        // RGB and grey decodes fit where their RGBA frame does not.
        assert!(renders_scaled((8192, 8200), 8192 * 8200 * 3, false));
        assert!(renders_scaled((16_384, 16_384), 16_384 * 16_384, false));
        // RGBA8 and 16-bit decodes past the budget are refused there too,
        // unless the platform streams their rows.
        assert!(!renders_scaled((8192, 8200), 8192 * 8200 * 4, false));
        assert!(!renders_scaled((8192, 8192), 8192 * 8192 * 6, false));
        assert!(renders_scaled((8192, 8200), 8192 * 8200 * 4, true));
        assert!(renders_scaled((16_384, 16_384), 16_384 * 16_384 * 8, true));
        // Never past the platform's sides.
        assert!(!renders_scaled((16_385, 8), 16_385 * 8, true));
        assert!(!renders_scaled((0, 8), 0, true));
        assert!(!renders_scaled((8, 8), u64::MAX, false));
    }

    #[test]
    fn only_a_non_interlaced_png_streams_its_rows() {
        let png = |interlace: u8| {
            let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
            b.extend([0, 0, 0x20, 0, 0, 0, 0x20, 0x08, 16, 6, 0, 0, interlace]);
            b
        };
        assert!(png_rows_stream(&png(0)));
        assert!(!png_rows_stream(&png(1)), "Adam7");
        assert!(!png_rows_stream(&png(0)[..28]), "cut short");
        assert!(!png_rows_stream(b"GIF89a"));
        assert!(!png_rows_stream(&[]));
        let mut late = png(0);
        late[12..16].copy_from_slice(b"tEXt");
        assert!(!png_rows_stream(&late), "IHDR first");
    }

    #[test]
    fn an_animation_counts_its_decoders_buffers_and_keeps_its_first_frame_past_the_budget() {
        let frame = |side: u64| side * side * RGBA;
        assert_eq!(
            plan_animation(Animated::Gif, (500, 500), 0, 100),
            Plan::Whole { frames: 100 }
        );
        // 4096²: two canvases held and two frames kept are the budget.
        assert_eq!(
            plan_animation(Animated::Gif, (4096, 4096), 0, 2),
            Plan::Whole { frames: 2 }
        );
        assert_eq!(
            plan_animation(Animated::Gif, (4096, 4096), 0, 3),
            Plan::FirstFrame
        );
        // A GIF holds its last canvas and a partial frame beside the one
        // it yields: 8000×8192 fits one frame alone, not three.
        assert_eq!(
            plan_animation(Animated::Gif, (8000, 8192), 0, 1),
            Plan::Refuse
        );
        let gif_side = ((MAX_IMAGE_ALLOC_BYTES / 3 / RGBA) as f64).sqrt() as u32;
        assert_eq!(
            plan_animation(Animated::Gif, (gif_side, gif_side), 0, 1),
            Plan::Whole { frames: 1 }
        );
        assert_eq!(
            plan_animation(Animated::Gif, (gif_side, gif_side), MIB, 1),
            Plan::Refuse,
            "the file counts too"
        );
        assert_eq!(
            Animated::Apng.frame_budget((1000, 1000), 7),
            FrameBudget::new(4 * frame(1000) + 7)
        );
        assert_eq!(
            Animated::WebP.frame_budget((1000, 1000), 0),
            FrameBudget::new(3 * frame(1000))
        );
        assert_eq!(
            plan_animation(Animated::WebP, (1, 1), 0, u32::MAX),
            Plan::FirstFrame,
            "no overflow"
        );
        assert_eq!(plan_animation(Animated::Gif, (10, 10), 0, 0), Plan::Refuse);
        assert_eq!(plan_animation(Animated::Gif, (0, 10), 0, 1), Plan::Refuse);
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

    fn svg_root_size(bytes: &[u8]) -> Option<(f32, f32)> {
        svg_root(bytes)?.size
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
            // Spoofs that once read as a small picture.
            r#"<svg xmlns="http://www.w3.org/2000/svg" data-a=' width="1" height="1"' width="8000" height="8000"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" data-a="a>b" width="8000" height="8000"/>"#,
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
        assert_eq!(svg_root(b"<svg width=8000>"), None, "an unquoted value");
    }

    /// A size the scan cannot resolve is unknown, never a guess.
    #[test]
    fn an_svg_size_behind_an_entity_is_unknown() {
        let svg = r#"<!DOCTYPE svg [ <!ENTITY w "8000"> ]><svg xmlns="http://www.w3.org/2000/svg" width="&w;" height="&w;"/>"#;
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).unwrap();
        assert_eq!(tree.size().width(), 8000.0, "usvg resolves it");
        assert_eq!(svg_root(svg.as_bytes()), Some(SvgRoot { size: None }));
    }

    #[test]
    fn filter_work_picks_the_largest_side_within_its_budget() {
        let size = (500.0, 500.0);
        assert_eq!(
            svg_plan(size, &[], SVG_MAX_SIDE),
            Some((1000, 1000)),
            "no filters"
        );
        let blur = FilterUse {
            area: f32::INFINITY,
            steps: vec![FilterStep::Other],
        };
        assert_eq!(
            svg_plan(size, std::slice::from_ref(&blur), SVG_MAX_SIDE),
            Some((1000, 1000))
        );
        let big = (4096.0, 4096.0);
        assert_eq!(
            svg_plan(big, std::slice::from_ref(&blur), SVG_MAX_SIDE),
            Some((2048, 2048))
        );
        // A smaller side asked for (a retry past a resource limit) caps both.
        assert_eq!(svg_plan(size, &[], 512.0), Some((512, 512)));
        assert_eq!(svg_plan(big, &[blur], 1024.0), Some((1024, 1024)));
        let dilate = |r: f32| FilterUse {
            area: 500.0 * 500.0,
            steps: vec![FilterStep::Morphology { rx: r, ry: r }],
        };
        // Radius 8 at 2× is a 33×33 window: 1089 samples × 1M pixels.
        assert_eq!(
            svg_plan(size, &[dilate(8.0)], SVG_MAX_SIDE),
            Some((1000, 1000))
        );
        // Over the whole of a 4096 SVG, radius 40 at 2048² is a 41×41
        // window on 4M pixels; at 1024², 21×21 on 1M.
        let everywhere = FilterUse {
            area: f32::INFINITY,
            ..dilate(40.0)
        };
        assert_eq!(
            svg_plan(big, &[everywhere], SVG_MAX_SIDE),
            Some((1024, 1024))
        );
        assert_eq!(
            svg_plan(size, &[dilate(200.0)], SVG_MAX_SIDE),
            None,
            "refused"
        );
        let cost = filter_cost(&[dilate(1.0)], 2.0, 1_000_000);
        assert_eq!(cost, 25.0 * 1_000_000.0);
        let small = FilterUse {
            area: 10.0 * 10.0,
            steps: vec![FilterStep::Convolve { cells: 9 }],
        };
        assert_eq!(
            filter_cost(&[small], 2.0, 1_000_000),
            400.0 * 9.0,
            "its region"
        );
    }

    fn sof(marker: u8, (w, h): (u16, u16), sampling: &[u8]) -> Vec<u8> {
        let mut p = vec![8];
        p.extend(h.to_be_bytes());
        p.extend(w.to_be_bytes());
        p.push(sampling.len() as u8);
        for (i, hv) in sampling.iter().enumerate() {
            p.extend([i as u8 + 1, *hv, 0]);
        }
        let mut frame = vec![0xFF, marker];
        frame.extend(((p.len() + 2) as u16).to_be_bytes());
        frame.extend(p);
        frame
    }

    /// A frame header zune-jpeg refuses parses to nothing, whatever guard
    /// sits after it: the probe never promises a picture the decode drops.
    #[test]
    fn a_frame_header_its_decoder_refuses_parses_to_nothing() {
        let parse = |bytes: Vec<u8>| JpegFrame::parse(bytes[1], &bytes[4..]);
        assert!(parse(sof(0xC0, (40, 24), &[0x22, 0x11, 0x11])).is_some());
        // The decoder takes any vertical factor from 1 to 4.
        assert!(parse(sof(0xC0, (40, 24), &[0x13, 0x11, 0x11])).is_some());
        let mut twelve_bit = sof(0xC0, (40, 24), &[0x11]);
        twelve_bit[4] = 12;
        let mut table_four = sof(0xC0, (40, 24), &[0x11]);
        *table_four.last_mut().unwrap() = 4;
        let mut long = sof(0xC0, (40, 24), &[0x11]);
        long.push(0);
        let refused = [
            ("sof3", sof(0xC3, (40, 24), &[0x11])),
            ("sof9", sof(0xC9, (40, 24), &[0x11])),
            ("height left to DNL", sof(0xC0, (40, 0), &[0x11])),
            ("no width", sof(0xC0, (0, 24), &[0x11])),
            ("12-bit", twelve_bit),
            ("five components", sof(0xC0, (40, 24), &[0x11; 5])),
            ("sampling 3 across", sof(0xC0, (40, 24), &[0x31])),
            ("sampling 0 down", sof(0xC0, (40, 24), &[0x10])),
            ("sampling 5 down", sof(0xC0, (40, 24), &[0x15])),
            ("quantisation table 4", table_four),
            ("trailing byte", long),
        ];
        for (name, bytes) in refused {
            assert_eq!(parse(bytes), None, "{name}");
        }
    }

    #[test]
    fn a_progressive_jpeg_counts_its_coefficients() {
        let parse = |bytes: Vec<u8>| JpegFrame::parse(bytes[1], &bytes[4..]).unwrap();
        // 4:2:0 at 3000×2000: 188×125 MCUs of 4 + 1 + 1 blocks.
        let yuv420 = parse(sof(0xC2, (3000, 2000), &[0x22, 0x11, 0x11]));
        assert!(yuv420.progressive);
        assert_eq!(yuv420.coefficient_bytes(), 188 * 125 * 6 * 128);
        let yuv444 = parse(sof(0xC2, (3000, 2000), &[0x11, 0x11, 0x11]));
        assert_eq!(yuv444.coefficient_bytes(), 375 * 250 * 3 * 128);
        let baseline = parse(sof(0xC0, (3000, 2000), &[0x22, 0x11, 0x11]));
        assert!(!baseline.progressive);
        assert_eq!(baseline.coefficient_bytes(), 0);
        assert_eq!(
            JpegFrame::parse(0xC4, &sof(0xC0, (1, 1), &[0x11])[4..]),
            None
        );
        assert_eq!(JpegFrame::parse(0xC2, &[8, 0, 1]), None, "short");
        // 7000² 4:2:0: its picture fits, not beside its coefficients.
        let big = parse(sof(0xC2, (7000, 7000), &[0x22, 0x11, 0x11]));
        let native = 7000 * 7000 * 3;
        assert_eq!(
            plan_still((7000, 7000), native, 0),
            Plan::Whole { frames: 1 }
        );
        assert_eq!(
            plan_still((7000, 7000), native, big.coefficient_bytes()),
            Plan::Refuse
        );
    }

    #[test]
    fn a_jpeg_too_large_whole_renders_scaled_within_the_platforms_sides() {
        let parse = |bytes: Vec<u8>| JpegFrame::parse(bytes[1], &bytes[4..]).unwrap();
        assert!(parse(sof(0xC2, (8688, 5792), &[0x22, 0x11, 0x11])).renders_scaled());
        assert!(parse(sof(0xC0, (16_384, 16_384), &[0x11])).renders_scaled());
        assert!(!parse(sof(0xC0, (16_385, 8), &[0x11])).renders_scaled());
        assert!(!parse(sof(0xC0, (8, 65_535), &[0x11])).renders_scaled());
        assert!(
            !parse(sof(0xC0, (9000, 9000), &[0x11; 4])).renders_scaled(),
            "CMYK"
        );
        assert!(!parse(sof(0xC0, (9000, 9000), &[0x11; 2])).renders_scaled());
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
    fn the_largest_decode_and_file() {
        assert_eq!(MAX_DECODED_PIXELS, 64 * MIB);
        assert!(file_readable(200 * MIB) && !file_readable(200 * MIB + 1));
    }
}

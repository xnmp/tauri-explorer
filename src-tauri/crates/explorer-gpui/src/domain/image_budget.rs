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
//! them. A walk that cannot finish counts what it found; the decoder is
//! capped at the frames planned in any case.

use explorer_platform::thumbnails::{MAX_IMAGE_ALLOC_BYTES, MAX_IMAGE_DIM, MAX_IMAGE_FILE_BYTES};

/// The scale GPUI rasterizes an SVG at (`SMOOTH_SVG_SCALE_FACTOR`): sharp on
/// a 2× display.
pub const SVG_SCALE: f32 = 2.0;

/// The largest side GPUI rasterizes an SVG at (`rasterize_tree`'s
/// `MAX_SIZE`, which avoids texture allocation panics).
pub const SVG_MAX_SIDE: f32 = 8192.0;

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
/// [`SVG_SCALE`], shrunk so it fits the decode budget and GPUI's
/// [`SVG_MAX_SIDE`], never below one pixel. `None` for a size that is not
/// a picture (empty or not finite).
pub fn svg_raster(size: (f32, f32)) -> Option<(u32, u32)> {
    let (w, h) = size;
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    let budget = (MAX_IMAGE_ALLOC_BYTES / RGBA) as f64;
    let (w, h) = (w as f64, h as f64);
    let scale = (SVG_SCALE as f64)
        .min((budget / (w * h)).sqrt())
        .min(SVG_MAX_SIDE as f64 / w)
        .min(SVG_MAX_SIDE as f64 / h);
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

/// An animated WebP's canvas and `ANMF` frames. `None` for a still WebP
/// (no `VP8X` chunk with the animation flag) or bytes that are not WebP.
pub fn webp_animation(bytes: &[u8]) -> Option<Animation> {
    if bytes.get(0..4)? != b"RIFF" || bytes.get(8..12)? != b"WEBP" {
        return None;
    }
    let mut at = 12;
    let mut canvas = None;
    let mut frames = 0u32;
    while let (Some(fourcc), Some(len)) = (bytes.get(at..at + 4), u32_le(bytes, at + 4)) {
        let data = at + 8;
        match fourcc {
            b"VP8X" => {
                let flags = *bytes.get(data)?;
                if flags & 0x02 == 0 {
                    return None;
                }
                canvas = Some((u24_le(bytes, data + 4)? + 1, u24_le(bytes, data + 7)? + 1));
            }
            b"ANMF" => frames = frames.saturating_add(1),
            _ => {}
        }
        // Chunks are padded to an even length.
        at = data
            .saturating_add(len as usize)
            .saturating_add(len as usize & 1);
    }
    Some(Animation {
        canvas: canvas?,
        frames: frames.max(1),
    })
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
            Some(Animation {
                canvas: (16_000, 9000),
                frames: 300
            })
        );
        assert_eq!(webp_animation(&webp(0x00, (10, 10), 0)), None, "still");
        assert_eq!(webp_animation(b"RIFF\0\0\0\0WEBPVP8 "), None);
        assert_eq!(webp_animation(b"GIF89a"), None);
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

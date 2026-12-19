//! Decoding and preparing the window's wallpaper (AUD-1).
//!
//! The picture is read through the preview's loader (`model::picture`:
//! sniffed, decoded within the decode budget, a JPEG too large to decode
//! whole drawn from the platform's rendition, an SVG rasterised in the
//! helper child), so a wallpaper can do no more than a preview could.
//! [`load`] decodes and prepares in one go, blocking work for a background
//! thread that never runs per frame; no decoded source is kept, since a
//! window's [`Want`] is quantised and changes rarely.

use std::sync::Arc;

use image::imageops::{self, FilterType};
use image::{ImageBuffer, Rgba};

use crate::domain::wallpaper::{self, Plan, Want};
use crate::model::picture::{self, Loaded, NoPicture};
use crate::model::svg_worker::SvgWorker;

/// Pixels as the picture loader yields them and GPUI draws them: BGRA,
/// straight alpha.
pub type Bitmap = ImageBuffer<Rgba<u8>, Vec<u8>>;

/// The picture at wire path `source` (every frame of an animated GIF/WebP,
/// keeping its delay) prepared as `want` asks.
pub async fn load(
    source: String,
    want: Want,
    svg: Arc<SvgWorker>,
) -> Result<Vec<image::Frame>, NoPicture> {
    match picture::load_file_or_rendition(source).await? {
        Loaded::Frames(frames) => {
            let first = frames.first().ok_or(NoPicture)?;
            let plan = want.plan(first.buffer().dimensions());
            Ok(frames
                .into_iter()
                .map(|frame| {
                    let delay = frame.delay();
                    let prepared = prepare(frame.buffer(), plan);
                    image::Frame::from_parts(prepared, 0, 0, delay)
                })
                .collect())
        }
        Loaded::Svg(svg_source) => {
            let decoded = svg.render(None, svg_source).await?.into_buffer();
            let plan = want.plan(decoded.dimensions());
            Ok(vec![image::Frame::new(prepare(&decoded, plan))])
        }
    }
}

/// The picture `plan` asks for from `source`: scaled, blurred with a
/// Gaussian of the plan's sigma (none at zero), and saturated by the plan's
/// CSS `saturate()` factor (unchanged at `1.0`).
pub fn prepare(source: &Bitmap, plan: Plan) -> Bitmap {
    let scaled = if source.dimensions() == (plan.width, plan.height) {
        source.clone()
    } else {
        imageops::resize(source, plan.width, plan.height, FilterType::Triangle)
    };
    let mut out = if plan.sigma > 0.0 {
        blur_fading(&scaled, plan.sigma)
    } else {
        scaled
    };
    if plan.saturate.is_finite() && (plan.saturate - 1.0).abs() >= 1e-3 {
        // BGRA byte order: px[2] is R, px[1] is G, px[0] is B.
        for px in out.pixels_mut() {
            let (r, g, b) = wallpaper::saturate_rgb(px[2], px[1], px[0], plan.saturate);
            px[0] = b;
            px[1] = g;
            px[2] = r;
        }
    }
    out
}

/// `filter: blur(σ)` on the layer: the picture blurred with transparent
/// beyond its edges, so its rim fades out as CSS's does (the clamp of
/// `imageops::blur` would keep it opaque). Blurred premultiplied, over a
/// transparent margin of 3σ, then cropped back and un-premultiplied.
fn blur_fading(source: &Bitmap, sigma: f32) -> Bitmap {
    let margin = (3.0 * sigma).ceil() as u32;
    let (w, h) = source.dimensions();
    let mut padded = Bitmap::new(w + 2 * margin, h + 2 * margin);
    for (x, y, px) in source.enumerate_pixels() {
        let a = px[3] as u32;
        let premul = |c: u8| ((c as u32 * a + 127) / 255) as u8;
        padded.put_pixel(
            x + margin,
            y + margin,
            Rgba([premul(px[0]), premul(px[1]), premul(px[2]), px[3]]),
        );
    }
    let blurred = imageops::blur(&padded, sigma);
    Bitmap::from_fn(w, h, |x, y| {
        let px = blurred.get_pixel(x + margin, y + margin);
        let a = px[3] as u32;
        let straight = |c: u8| {
            ((c as u32 * 255 + a / 2)
                .checked_div(a)
                .unwrap_or(0)
                .min(255)) as u8
        };
        Rgba([straight(px[0]), straight(px[1]), straight(px[2]), px[3]])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-pixel checkerboard, black and white.
    fn checker(w: u32, h: u32) -> Bitmap {
        ImageBuffer::from_fn(w, h, |x, y| {
            let v = if (x + y) % 2 == 0 { 255 } else { 0 };
            Rgba([v, v, v, 255])
        })
    }

    /// Mean absolute difference between horizontal neighbours: high for
    /// a sharp picture, near zero for a blurred one.
    fn sharpness(image: &Bitmap) -> f32 {
        let (w, h) = image.dimensions();
        let mut sum = 0u64;
        for y in 0..h {
            for x in 1..w {
                sum += image.get_pixel(x, y)[0].abs_diff(image.get_pixel(x - 1, y)[0]) as u64;
            }
        }
        sum as f32 / ((w - 1) * h) as f32
    }

    #[test]
    fn an_unblurred_plan_at_the_source_size_is_the_source() {
        let src = checker(40, 30);
        let out = prepare(
            &src,
            Plan {
                width: 40,
                height: 30,
                sigma: 0.0,
                saturate: 1.0,
            },
        );
        assert_eq!(out, src);
    }

    #[test]
    fn a_blurred_plan_smooths_the_picture_and_keeps_its_tone() {
        let src = checker(64, 64);
        let out = prepare(
            &src,
            Plan {
                width: 64,
                height: 64,
                sigma: 2.0,
                saturate: 1.0,
            },
        );
        assert!(sharpness(&src) > 200.0);
        assert!(sharpness(&out) < 5.0, "{}", sharpness(&out));
        let mid = out.get_pixel(32, 32)[0];
        assert!((118..=138).contains(&mid), "grey stays mid grey: {mid}");
        assert_eq!(out.get_pixel(32, 32)[3], 255, "the middle stays opaque");
        let corner = out.get_pixel(0, 0)[3];
        assert!(corner < 200, "the rim fades as CSS blur does: {corner}");
    }

    #[test]
    fn a_plan_scales_to_its_size() {
        let out = prepare(
            &checker(100, 50),
            Plan {
                width: 10,
                height: 5,
                sigma: 1.0,
                saturate: 1.0,
            },
        );
        assert_eq!(out.dimensions(), (10, 5));
    }

    #[test]
    fn a_saturated_plan_boosts_bgra_chroma_and_keeps_alpha() {
        // BGRA pixel: B=80, G=100, R=180, A=255.
        let src = ImageBuffer::from_pixel(4, 4, Rgba([80, 100, 180, 255]));
        let out = prepare(
            &src,
            Plan {
                width: 4,
                height: 4,
                sigma: 0.0,
                saturate: 1.25,
            },
        );
        let px = out.get_pixel(0, 0);
        assert!(px[2] > 180, "R boosted: {px:?}");
        assert!(px[0] < 80, "B lowered: {px:?}");
        assert_eq!(px[3], 255);
    }
}

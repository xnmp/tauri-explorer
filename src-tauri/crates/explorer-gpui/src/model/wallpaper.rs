//! Decoding and preparing the window's wallpaper (AUD-1).
//!
//! The picture is read through the preview's loader (`model::picture`:
//! sniffed, decoded within the decode budget, a JPEG too large to decode
//! whole drawn from the platform's rendition, an SVG rasterised in the
//! helper child), so a wallpaper can do no more than a preview could. Both
//! steps are blocking work for a background thread; neither runs per
//! frame. The decoded source is kept at most [`SOURCE_EDGE`] a side, and
//! [`prepare`] makes the picture a window draws from it
//! (`domain::wallpaper::plan`).

use std::sync::Arc;

use image::imageops::{self, FilterType};
use image::{ImageBuffer, Rgba};

use crate::domain::wallpaper::Plan;
use crate::model::picture::{self, Loaded, NoPicture, RENDITION_EDGE};
use crate::model::svg_worker::SvgWorker;

/// Pixels as the picture loader yields them and GPUI draws them: BGRA,
/// straight alpha.
pub type Bitmap = ImageBuffer<Rgba<u8>, Vec<u8>>;

/// The longest side of the source kept for preparing: the platform's
/// rendition size, beyond any display.
pub const SOURCE_EDGE: u32 = RENDITION_EDGE;

/// The picture at wire path `source`, its first frame (an animation shows
/// still), at most [`SOURCE_EDGE`] a side.
pub async fn decode(source: String, svg: Arc<SvgWorker>) -> Result<Bitmap, NoPicture> {
    let frame = match picture::load_file_or_rendition(source).await? {
        Loaded::Frames(frames) => frames.into_iter().next().ok_or(NoPicture)?,
        Loaded::Svg(svg_source) => svg.render(None, svg_source).await?,
    };
    Ok(fit(frame.into_buffer(), SOURCE_EDGE))
}

/// `image` shrunk to at most `edge` a side, its aspect kept.
fn fit(image: Bitmap, edge: u32) -> Bitmap {
    let (w, h) = image.dimensions();
    if w.max(h) <= edge {
        return image;
    }
    let s = edge as f32 / w.max(h) as f32;
    let side = |n: u32| ((n as f32 * s).round() as u32).max(1);
    imageops::resize(&image, side(w), side(h), FilterType::Triangle)
}

/// The picture `plan` asks for from `source`: scaled, then blurred with a
/// Gaussian of the plan's sigma (none at zero).
pub fn prepare(source: &Bitmap, plan: Plan) -> Bitmap {
    let scaled = if source.dimensions() == (plan.width, plan.height) {
        source.clone()
    } else {
        imageops::resize(source, plan.width, plan.height, FilterType::Triangle)
    };
    if plan.sigma_quarters == 0 {
        scaled
    } else {
        imageops::blur(&scaled, plan.sigma())
    }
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
                sigma_quarters: 0,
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
                sigma_quarters: 8,
            },
        );
        assert!(sharpness(&src) > 200.0);
        assert!(sharpness(&out) < 5.0, "{}", sharpness(&out));
        let mid = out.get_pixel(32, 32)[0];
        assert!((118..=138).contains(&mid), "grey stays mid grey: {mid}");
        assert_eq!(out.get_pixel(0, 0)[3], 255, "opaque edges: no fade");
    }

    #[test]
    fn a_plan_scales_to_its_size() {
        let out = prepare(
            &checker(100, 50),
            Plan {
                width: 10,
                height: 5,
                sigma_quarters: 4,
            },
        );
        assert_eq!(out.dimensions(), (10, 5));
    }

    #[test]
    fn a_huge_source_is_kept_at_the_rendition_edge() {
        let big = ImageBuffer::from_pixel(SOURCE_EDGE * 2, 10, Rgba([1, 2, 3, 255]));
        let kept = fit(big, SOURCE_EDGE);
        assert_eq!(kept.dimensions(), (SOURCE_EDGE, 5));
        let small = checker(5, 5);
        assert_eq!(fit(small.clone(), SOURCE_EDGE), small);
    }
}

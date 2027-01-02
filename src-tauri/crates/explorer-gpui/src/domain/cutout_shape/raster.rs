//! An opening's frame mask, rim and inner shadow as pixels.

use super::{OpeningPaint, ResolvedOpening, SS};
use crate::domain::island_seam::Pixels;

/// Evaluates the straight-alpha RGBA pixel at CSS coordinate `(x, y)` for an
/// opening overlay (frame mask, rim edge line, and recessed inner shadow),
/// compositing each 4×4 subsample before averaging in premultiplied space so
/// boundary pixels never bleed background colour through.
#[inline]
fn eval_opening_pixel(
    opening: &ResolvedOpening,
    paint: &OpeningPaint,
    x: f32,
    y: f32,
    inv_scale: f32,
) -> [u8; 4] {
    // Fast interior reject: far inside the opening, completely transparent.
    let reach = paint.interior_reach() + 1.0;
    let d_center = opening.sdf(x + 0.5 * inv_scale, y + 0.5 * inv_scale);
    if d_center < -reach - inv_scale {
        return [0, 0, 0, 0];
    }
    if d_center > inv_scale * 1.5 {
        return [paint.frame.0, paint.frame.1, paint.frame.2, paint.frame.3];
    }

    let total = (SS * SS) as f32;
    let step = inv_scale / SS as f32;
    let has_shadow = paint.shadow.3 > 0 && paint.shadow_blur > 0.0;
    let frame_alpha = paint.frame.3 as f32 / 255.0;
    let edge_alpha = paint.edge.3 as f32 / 255.0;

    let mut r_sum = 0.0_f32;
    let mut g_sum = 0.0_f32;
    let mut b_sum = 0.0_f32;
    let mut a_sum = 0.0_f32;

    for sy in 0..SS {
        let py = y + (sy as f32 + 0.5) * step;
        for sx in 0..SS {
            let px = x + (sx as f32 + 0.5) * step;
            let d = opening.sdf(px, py);
            let (sr, sg, sb, sa) = if d > 0.0 {
                (
                    paint.frame.0 as f32 * frame_alpha,
                    paint.frame.1 as f32 * frame_alpha,
                    paint.frame.2 as f32 * frame_alpha,
                    frame_alpha,
                )
            } else {
                let mut r = 0.0_f32;
                let mut g = 0.0_f32;
                let mut b = 0.0_f32;
                let mut a = 0.0_f32;
                if has_shadow {
                    let ds = opening.sdf(px, py - paint.shadow_dy);
                    let sa = paint.shadow_alpha(-ds);
                    r = paint.shadow.0 as f32 * sa;
                    g = paint.shadow.1 as f32 * sa;
                    b = paint.shadow.2 as f32 * sa;
                    a = sa;
                }
                if d >= -paint.edge_width && edge_alpha > 0.0 {
                    let inv = 1.0 - edge_alpha;
                    r = paint.edge.0 as f32 * edge_alpha + r * inv;
                    g = paint.edge.1 as f32 * edge_alpha + g * inv;
                    b = paint.edge.2 as f32 * edge_alpha + b * inv;
                    a = edge_alpha + a * inv;
                }
                (r, g, b, a)
            };
            r_sum += sr;
            g_sum += sg;
            b_sum += sb;
            a_sum += sa;
        }
    }

    let out_a = a_sum / total;
    if out_a <= 1e-4 {
        return [0, 0, 0, 0];
    }
    [
        (r_sum / a_sum).round().clamp(0.0, 255.0) as u8,
        (g_sum / a_sum).round().clamp(0.0, 255.0) as u8,
        (b_sum / a_sum).round().clamp(0.0, 255.0) as u8,
        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Rasterises sub-rectangle `[x0, x0 + w] × [y0, y0 + h]` (CSS pixels) of
/// `opening` at `scale` device pixels per CSS pixel.
pub fn rasterize_region(
    opening: &ResolvedOpening,
    paint: &OpeningPaint,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    scale: f32,
) -> Pixels {
    let scale = scale.max(0.01);
    // A hair under, so a whole number of pixels is not rounded up to one more.
    let pw = (w * scale - 0.01).ceil().max(1.0) as u32;
    let ph = (h * scale - 0.01).ceil().max(1.0) as u32;
    let inv = 1.0 / scale;
    let mut rgba = vec![0u8; (pw * ph * 4) as usize];
    for py in 0..ph {
        let cy = y0 + py as f32 * inv;
        let row = (py * pw * 4) as usize;
        for px in 0..pw {
            let cx = x0 + px as f32 * inv;
            let p = eval_opening_pixel(opening, paint, cx, cy, inv);
            let i = row + (px * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&p);
        }
    }
    Pixels {
        width: pw,
        height: ph,
        rgba,
    }
}

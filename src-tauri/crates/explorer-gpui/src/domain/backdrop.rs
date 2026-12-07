//! Paints a layout's window body (`domain::layout::Background`) as pixels:
//! CSS `linear-gradient` and `radial-gradient` layers over a colour, the way
//! a browser composites them (stops interpolated premultiplied, layers
//! painted last-first). GPUI's quads take at most a two-stop linear
//! gradient, so the shell draws a body with gradient layers from this
//! raster (`ui::layout`).

use crate::domain::layout::{over_any, Background, Gradient, Stop};
use crate::domain::theme::Rgba;

/// The colour of `stops` at `t` (premultiplied interpolation, clamped).
pub fn sample(stops: &[Stop], t: f32) -> Rgba {
    let Some(first) = stops.first() else {
        return Rgba(0, 0, 0, 0);
    };
    if t <= first.1 {
        return first.0;
    }
    for pair in stops.windows(2) {
        let ((a, pa), (b, pb)) = (pair[0], pair[1]);
        if t <= pb {
            let f = if pb > pa { (t - pa) / (pb - pa) } else { 1.0 };
            let (aa, ab) = (a.3 as f32 / 255.0, b.3 as f32 / 255.0);
            let alpha = aa + (ab - aa) * f;
            if alpha <= 0.0 {
                return Rgba(0, 0, 0, 0);
            }
            let ch = |x: u8, y: u8| {
                let v = (x as f32 * aa + (y as f32 * ab - x as f32 * aa) * f) / alpha;
                v.round().clamp(0.0, 255.0) as u8
            };
            return Rgba(
                ch(a.0, b.0),
                ch(a.1, b.1),
                ch(a.2, b.2),
                (alpha * 255.0).round() as u8,
            );
        }
    }
    stops[stops.len() - 1].0
}

/// A layer's colour at `(x, y)` of a `w` x `h` box (CSS pixels).
pub fn layer_at(g: &Gradient, x: f32, y: f32, w: f32, h: f32) -> Rgba {
    match g {
        Gradient::Linear { angle, stops } => {
            let a = angle.to_radians();
            let (dx, dy) = (a.sin(), -a.cos());
            let len = (w * dx).abs() + (h * dy).abs();
            let t = if len > 0.0 {
                ((x - w / 2.0) * dx + (y - h / 2.0) * dy) / len + 0.5
            } else {
                0.0
            };
            sample(stops, t)
        }
        Gradient::Radial { radii, at, stops } => {
            let (rx, ry) = (radii.0 * w, radii.1 * h);
            let (cx, cy) = (at.0 * w, at.1 * h);
            let t = if rx > 0.0 && ry > 0.0 {
                (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt()
            } else {
                1.0
            };
            sample(stops, t)
        }
    }
}

/// The body's colour at a point: every layer over its colour.
pub fn color_at(bg: &Background, x: f32, y: f32, w: f32, h: f32) -> Rgba {
    bg.layers
        .iter()
        .rev()
        .fold(bg.color, |acc, g| over_any(layer_at(g, x, y, w, h), acc))
}

/// Straight-alpha RGBA of the body over a `w` x `h` CSS-pixel box, at
/// `scale` device pixels per CSS pixel divided by `step` (gradients are
/// smooth, so a coarser raster scaled up loses nothing visible).
pub fn rasterize(bg: &Background, w: f32, h: f32, scale: f32, step: u32) -> (u32, u32, Vec<u8>) {
    let step = step.max(1) as f32;
    let pw = ((w * scale) / step).ceil().max(1.0) as u32;
    let ph = ((h * scale) / step).ceil().max(1.0) as u32;
    let mut out = Vec::with_capacity((pw * ph * 4) as usize);
    for y in 0..ph {
        for x in 0..pw {
            let cx = (x as f32 + 0.5) * step / scale;
            let cy = (y as f32 + 0.5) * step / scale;
            let c = color_at(bg, cx, cy, w, h);
            out.extend_from_slice(&[c.0, c.1, c.2, c.3]);
        }
    }
    (pw, ph, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba = Rgba(255, 0, 0, 255);
    const CLEAR: Rgba = Rgba(0, 0, 0, 0);

    #[test]
    fn stops_interpolate_premultiplied() {
        // Red to transparent: the colour stays red while it fades.
        let mid = sample(&[(RED, 0.0), (CLEAR, 1.0)], 0.5);
        assert_eq!(mid, Rgba(255, 0, 0, 128));
        assert_eq!(
            sample(&[(RED, 0.2), (CLEAR, 0.4)], 0.0),
            RED,
            "clamped before"
        );
        assert_eq!(
            sample(&[(RED, 0.2), (CLEAR, 0.4)], 1.0),
            CLEAR,
            "clamped after"
        );
        assert_eq!(sample(&[], 0.5), CLEAR);
    }

    #[test]
    fn a_180deg_linear_gradient_runs_top_to_bottom() {
        let g = Gradient::Linear {
            angle: 180.0,
            stops: vec![(Rgba(0, 0, 0, 255), 0.0), (Rgba(200, 200, 200, 255), 1.0)],
        };
        assert_eq!(layer_at(&g, 50.0, 0.0, 100.0, 100.0).0, 0);
        assert_eq!(layer_at(&g, 50.0, 100.0, 100.0, 100.0).0, 200);
        assert_eq!(layer_at(&g, 0.0, 50.0, 100.0, 100.0).0, 100);
    }

    #[test]
    fn a_radial_gradient_follows_its_ellipse() {
        let g = Gradient::Radial {
            radii: (1.0, 0.5),
            at: (0.5, 0.0),
            stops: vec![(RED, 0.0), (CLEAR, 1.0)],
        };
        assert_eq!(layer_at(&g, 50.0, 0.0, 100.0, 100.0), RED, "the centre");
        assert_eq!(layer_at(&g, 50.0, 50.0, 100.0, 100.0), CLEAR, "ry away");
        assert_eq!(layer_at(&g, 150.0, 0.0, 100.0, 100.0), CLEAR, "rx away");
    }

    #[test]
    fn the_raster_covers_the_box_at_its_step() {
        let bg = Background::solid(RED);
        let (w, h, px) = rasterize(&bg, 100.0, 50.0, 1.4, 4);
        assert_eq!((w, h), (35, 18));
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert_eq!(&px[..4], &[255, 0, 0, 255]);
        let (w, h, _) = rasterize(&bg, 0.0, 0.0, 1.0, 1);
        assert_eq!((w, h), (1, 1), "never empty");
    }
}

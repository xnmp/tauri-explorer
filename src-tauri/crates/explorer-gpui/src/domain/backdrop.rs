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

/// A layer's gradient parameter split into a per-column and a per-row
/// term, so a raster evaluates each once per column or row; `t` combines
/// them with the same operations, in the same order, as [`layer_at`].
enum Axes {
    /// `t = (col + row) / len + 0.5` (or `0` for an empty box).
    Linear { len: f32 },
    /// `t = sqrt(col + row)`.
    Radial,
    /// A degenerate ellipse: `t = 1` everywhere.
    Flat,
}

struct Split<'a> {
    stops: &'a [Stop],
    axes: Axes,
    cols: Vec<f32>,
    rows: Vec<f32>,
}

impl Split<'_> {
    fn t(&self, x: usize, y: usize) -> f32 {
        match self.axes {
            Axes::Linear { len } if len > 0.0 => (self.cols[x] + self.rows[y]) / len + 0.5,
            Axes::Linear { .. } => 0.0,
            Axes::Radial => (self.cols[x] + self.rows[y]).sqrt(),
            Axes::Flat => 1.0,
        }
    }
}

fn split<'a>(g: &'a Gradient, xs: &[f32], ys: &[f32], w: f32, h: f32) -> Split<'a> {
    let terms = |vs: &[f32], f: &dyn Fn(f32) -> f32| vs.iter().map(|&v| f(v)).collect();
    match g {
        Gradient::Linear { angle, stops } => {
            let a = angle.to_radians();
            let (dx, dy) = (a.sin(), -a.cos());
            Split {
                stops,
                axes: Axes::Linear {
                    len: (w * dx).abs() + (h * dy).abs(),
                },
                cols: terms(xs, &|x| (x - w / 2.0) * dx),
                rows: terms(ys, &|y| (y - h / 2.0) * dy),
            }
        }
        Gradient::Radial { radii, at, stops } => {
            let (rx, ry) = (radii.0 * w, radii.1 * h);
            let (cx, cy) = (at.0 * w, at.1 * h);
            if !(rx > 0.0 && ry > 0.0) {
                return Split {
                    stops,
                    axes: Axes::Flat,
                    cols: Vec::new(),
                    rows: Vec::new(),
                };
            }
            Split {
                stops,
                axes: Axes::Radial,
                cols: terms(xs, &|x| ((x - cx) / rx).powi(2)),
                rows: terms(ys, &|y| ((y - cy) / ry).powi(2)),
            }
        }
    }
}

/// The most texels a body raster spends: about a 1080p window at half its
/// device resolution. Skia draws a gradient from a 256-entry colour ramp;
/// this keeps several times that many samples along either axis of any
/// window, and the sampler filters linearly between them.
pub const BODY_TEXELS: f32 = 960.0 * 540.0;

/// Device pixels per texel for a `w` x `h` CSS-pixel body at `scale`: half
/// the device resolution, coarser where that would exceed
/// [`BODY_TEXELS`]. The body rasters again at every window size, so a
/// large HiDPI window would otherwise pay for millions of pixels on each
/// resize (#2022).
pub fn body_step(w: f32, h: f32, scale: f32) -> f32 {
    let device = (w * scale).max(0.0) * (h * scale).max(0.0);
    (device / BODY_TEXELS).sqrt().max(2.0)
}

/// Whether the body is the same picture at every size, stretched: each
/// layer's geometry is a fraction of the box (radial gradients are, here;
/// a linear one is at a multiple of 90deg, so its line ignores the aspect).
/// Such a body rasters once ([`rasterize_scale_free`]) and a resize only
/// stretches it.
pub fn scale_free(bg: &Background) -> bool {
    bg.layers.iter().all(|g| match g {
        Gradient::Linear { angle, .. } => angle.rem_euclid(90.0) == 0.0,
        Gradient::Radial { .. } => true,
    })
}

/// The side of a [`scale_free`] body's square raster: several samples per
/// stop transition at any window size (Skia draws a gradient from a
/// 256-entry ramp), drawn stretched with linear filtering.
pub const SCALE_FREE_SIDE: f32 = 512.0;

/// A [`scale_free`] body over the unit square, [`SCALE_FREE_SIDE`] texels
/// a side, to stretch over the window.
pub fn rasterize_scale_free(bg: &Background) -> (u32, u32, Vec<u8>) {
    rasterize(bg, SCALE_FREE_SIDE, SCALE_FREE_SIDE, 1.0, 1.0)
}

/// Straight-alpha RGBA of the body over a `w` x `h` CSS-pixel box, at
/// `scale` device pixels per CSS pixel divided by `step` (gradients are
/// smooth, so a coarser raster scaled up loses nothing visible).
///
/// Every pixel is [`color_at`] its centre, bit for bit; the layers'
/// column and row terms are computed once, a layer whose parameter
/// repeats the previous pixel's reuses its colour (a vertical gradient's
/// does across a whole row), and a pixel whose layers all kept their
/// colours copies the previous one. The body rasters again at each window size,
/// so this runs on every resize (#2022).
pub fn rasterize(bg: &Background, w: f32, h: f32, scale: f32, step: f32) -> (u32, u32, Vec<u8>) {
    let step = step.max(1.0);
    let pw = ((w * scale) / step).ceil().max(1.0) as u32;
    let ph = ((h * scale) / step).ceil().max(1.0) as u32;
    let centres =
        |n: u32| -> Vec<f32> { (0..n).map(|i| (i as f32 + 0.5) * step / scale).collect() };
    let (xs, ys) = (centres(pw), centres(ph));
    let layers: Vec<Split> = bg.layers.iter().map(|g| split(g, &xs, &ys, w, h)).collect();
    // The previous pixel's parameter and colour, per layer.
    // (no parameter yet: even a NaN one is sampled once).
    let mut last: Vec<(Option<u32>, Rgba)> = vec![(None, Rgba(0, 0, 0, 0)); layers.len()];
    let mut out = Vec::with_capacity((pw * ph * 4) as usize);
    for y in 0..ph as usize {
        for x in 0..pw as usize {
            let mut changed = x == 0;
            for (layer, memo) in layers.iter().zip(last.iter_mut()) {
                let t = layer.t(x, y);
                if memo.0 != Some(t.to_bits()) {
                    let c = sample(layer.stops, t);
                    changed |= c != memo.1;
                    *memo = (Some(t.to_bits()), c);
                }
            }
            if changed {
                let c = last
                    .iter()
                    .rev()
                    .fold(bg.color, |acc, (_, layer)| over_any(*layer, acc));
                out.extend_from_slice(&[c.0, c.1, c.2, c.3]);
            } else {
                out.extend_from_within(out.len() - 4..);
            }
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

    /// The raster as it was first written: [`color_at`] per pixel.
    fn reference(bg: &Background, w: f32, h: f32, scale: f32, step: f32) -> (u32, u32, Vec<u8>) {
        let step = step.max(1.0);
        let pw = ((w * scale) / step).ceil().max(1.0) as u32;
        let ph = ((h * scale) / step).ceil().max(1.0) as u32;
        let mut out = Vec::new();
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

    fn accent_body() -> Background {
        // Floating Islands' body: an accent glow over a vertical wash.
        Background {
            layers: vec![
                Gradient::Radial {
                    radii: (1.2, 0.9),
                    at: (0.5, -0.1),
                    stops: vec![(Rgba(122, 162, 247, 18), 0.0), (CLEAR, 0.55)],
                },
                Gradient::Linear {
                    angle: 180.0,
                    stops: vec![(Rgba(26, 27, 38, 255), 0.0), (Rgba(22, 22, 30, 255), 1.0)],
                },
            ],
            color: Rgba(26, 27, 38, 255),
        }
    }

    #[test]
    fn the_raster_is_color_at_every_pixel_centre() {
        let diagonal = Background {
            layers: vec![
                Gradient::Linear {
                    angle: 135.0,
                    stops: vec![(RED, 0.1), (Rgba(0, 0, 255, 90), 0.6), (CLEAR, 0.9)],
                },
                Gradient::Radial {
                    radii: (0.0, 0.5),
                    at: (0.2, 0.3),
                    stops: vec![(RED, 0.0), (CLEAR, 1.0)],
                },
                Gradient::Linear {
                    angle: 90.0,
                    stops: vec![(Rgba(10, 200, 30, 255), 0.0), (Rgba(250, 2, 9, 128), 1.0)],
                },
            ],
            color: Rgba(1, 2, 3, 255),
        };
        // A NaN parameter (`at NaN%` parses) must still be sampled.
        let nan = Background {
            layers: vec![Gradient::Radial {
                radii: (1.2, 0.9),
                at: (f32::NAN, 0.5),
                stops: vec![(CLEAR, 0.0), (RED, 0.55)],
            }],
            color: Rgba(0, 0, 255, 255),
        };
        for bg in [accent_body(), diagonal, Background::solid(RED), nan] {
            for (w, h) in [(1600.0, 1000.0), (283.5, 791.0), (0.0, 0.0), (37.0, 1.0)] {
                for (scale, step) in [(1.0, 2.0), (1.25, 2.0), (1.4, 1.0), (2.0, 3.0), (2.0, 7.3)] {
                    assert_eq!(
                        rasterize(&bg, w, h, scale, step),
                        reference(&bg, w, h, scale, step),
                        "{w}x{h} at {scale}/{step}"
                    );
                }
            }
        }
    }

    /// An axis-aligned body is one picture stretched to any size: the
    /// colour at the same fraction of every box matches the unit square's.
    #[test]
    fn an_axis_aligned_body_is_one_picture_at_every_size() {
        let bg = accent_body();
        assert!(scale_free(&bg));
        let side = SCALE_FREE_SIDE;
        for (w, h) in [(1600.0, 1000.0), (6400.0, 800.0), (300.0, 900.0)] {
            for i in 0..=8 {
                for j in 0..=8 {
                    let (u, v) = (i as f32 / 8.0, j as f32 / 8.0);
                    let a = color_at(&bg, u * w, v * h, w, h);
                    let b = color_at(&bg, u * side, v * side, side, side);
                    let near = |x: u8, y: u8| x.abs_diff(y) <= 1;
                    assert!(
                        near(a.0, b.0) && near(a.1, b.1) && near(a.2, b.2) && near(a.3, b.3),
                        "{w}x{h} at ({u}, {v}): {a:?} vs {b:?}"
                    );
                }
            }
        }
        for angle in [0.0, 90.0, 270.0, -90.0] {
            let g = Gradient::Linear {
                angle,
                stops: vec![(RED, 0.0), (CLEAR, 1.0)],
            };
            assert!(scale_free(&Background {
                layers: vec![g],
                color: RED
            }));
        }
        let diagonal = Background {
            layers: vec![Gradient::Linear {
                angle: 135.0,
                stops: vec![(RED, 0.0), (CLEAR, 1.0)],
            }],
            color: RED,
        };
        assert!(!scale_free(&diagonal), "a diagonal follows the aspect");
        let (w, h, px) = rasterize_scale_free(&bg);
        assert_eq!((w, h, px.len()), (512, 512, 512 * 512 * 4));
    }

    #[test]
    fn a_body_keeps_half_resolution_until_its_texel_budget() {
        assert_eq!(body_step(1600.0, 1000.0, 1.0), 2.0, "a 1600x1000 window");
        assert_eq!(body_step(1920.0, 1080.0, 1.0), 2.0, "1080p, the budget");
        assert_eq!(body_step(0.0, 0.0, 2.0), 2.0, "an empty box");
        assert_eq!(body_step(f32::NAN, 800.0, 1.0), 2.0, "a NaN width");
        for (w, h, scale) in [
            (3840.0, 2160.0, 2.0),
            (6400.0, 800.0, 2.0),
            (1.0e6, 1.0e6, 3.0),
        ] {
            let step = body_step(w, h, scale);
            let texels = (w * scale / step).ceil() * (h * scale / step).ceil();
            assert!(step > 2.0, "{w}x{h}@{scale}");
            assert!(
                texels <= BODY_TEXELS * 1.01 + (w + h) * scale / step,
                "{w}x{h}@{scale}: {texels} texels"
            );
        }
    }

    /// The body rasters again at every window size, so a resize pays for
    /// it: a 4K window at 2x took seconds of a debug build per resize at
    /// half its device resolution.
    #[test]
    fn a_large_body_rasterises_quickly() {
        let (w, h, scale) = (3840.0, 2160.0, 2.0);
        let started = std::time::Instant::now();
        let (pw, ph, _) = rasterize(&accent_body(), w, h, scale, body_step(w, h, scale));
        let took = started.elapsed();
        assert!(((pw * ph) as f32) < BODY_TEXELS * 1.01, "{pw}x{ph}");
        assert!(took.as_millis() < 500, "took {took:?}");
    }

    #[test]
    fn the_raster_covers_the_box_at_its_step() {
        let bg = Background::solid(RED);
        let (w, h, px) = rasterize(&bg, 100.0, 50.0, 1.4, 4.0);
        assert_eq!((w, h), (35, 18));
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert_eq!(&px[..4], &[255, 0, 0, 255]);
        let (w, h, _) = rasterize(&bg, 0.0, 0.0, 1.0, 1.0);
        assert_eq!((w, h), (1, 1), "never empty");
    }
}

//! What the last frame painted (#2022): GPUI's quads in paint order and a
//! model of the quad shader, so a test can ask which colour is on top at a
//! point instead of which elements exist. Shared by the title-row and the
//! window-chrome suites.
#![allow(dead_code)]

use gpui_kit::AppContext as _;
use gpui_kit::{
    point, size, AnyWindowHandle, Bounds, Hsla, Pixels, Point, Quad, ScaledPixels, TestAppContext,
};

/// What one quad paints at a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Paint {
    Solid(Hsla),
    Gradient,
}

pub fn same(a: Hsla, b: Hsla) -> bool {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    (a.r - b.r).abs() < 0.01
        && (a.g - b.g).abs() < 0.01
        && (a.b - b.b).abs() < 0.01
        && (a.a - b.a).abs() < 0.01
}

/// The last frame's quads in paint order, in window pixels.
pub fn painted_quads(cx: &mut TestAppContext, handle: AnyWindowHandle) -> (Vec<Quad>, f32) {
    cx.update_window(handle, |_, w, _| (w.painted_quads(), w.scale_factor()))
        .unwrap()
}

/// What `q` paints at `p` (window pixels): its border inside the border
/// band, else its background, within its rounded outline and content mask.
/// A model of GPUI's quad shader without its half-pixel antialiasing, so
/// sample points should keep a pixel from any edge.
pub fn paint_at(q: &Quad, scale: f32, p: Point<f32>) -> Option<Paint> {
    let in_border = hit(q, scale, p)?;
    if in_border && !q.border_color.is_transparent() {
        return Some(Paint::Solid(q.border_color));
    }
    if q.background.is_transparent() {
        return None;
    }
    Some(match q.background.as_solid() {
        Some(c) => Paint::Solid(c),
        None => Paint::Gradient,
    })
}

/// The colour every quad under `p` adds up to, as the shader blends them:
/// each quad's border over its own background (`over(background,
/// border)`), each quad over those painted before it. Gradients count as
/// transparent.
pub fn composite_at(quads: &[Quad], scale: f32, p: Point<f32>) -> gpui_kit::Rgba {
    let over = |top: gpui_kit::Rgba, base: gpui_kit::Rgba| {
        let a = top.a + base.a * (1. - top.a);
        let ch = |t: f32, b: f32| {
            if a == 0. {
                0.
            } else {
                (t * top.a + b * base.a * (1. - top.a)) / a
            }
        };
        gpui_kit::Rgba {
            r: ch(top.r, base.r),
            g: ch(top.g, base.g),
            b: ch(top.b, base.b),
            a,
        }
    };
    let clear = gpui_kit::Rgba {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 0.,
    };
    quads.iter().fold(clear, |acc, q| {
        let Some(in_border) = hit(q, scale, p) else {
            return acc;
        };
        let bg = q.background.as_solid().map_or(clear, |c| c.to_rgb());
        let own = if in_border {
            over(q.border_color.to_rgb(), bg)
        } else {
            bg
        };
        over(own, acc)
    })
}

/// Whether `q` covers `p`, and if so whether `p` is in its border band.
fn hit(q: &Quad, scale: f32, p: Point<f32>) -> Option<bool> {
    let f = |b: Bounds<ScaledPixels>| {
        Bounds::new(
            point(b.origin.x.0 / scale, b.origin.y.0 / scale),
            size(b.size.width.0 / scale, b.size.height.0 / scale),
        )
    };
    let (b, mask) = (f(q.bounds), f(q.content_mask.bounds));
    if !mask.contains(&p) || !b.contains(&p) {
        return None;
    }
    let half = point(b.size.width / 2., b.size.height / 2.);
    let c = point(p.x - (b.origin.x + half.x), p.y - (b.origin.y + half.y));
    let (left, top) = (c.x < 0., c.y < 0.);
    let r = match (left, top) {
        (true, true) => q.corner_radii.top_left,
        (false, true) => q.corner_radii.top_right,
        (true, false) => q.corner_radii.bottom_left,
        (false, false) => q.corner_radii.bottom_right,
    }
    .0 / scale;
    let r = r.min(half.x).min(half.y);
    let w = &q.border_widths;
    let border = point(
        if left { w.left.0 } else { w.right.0 } / scale,
        if top { w.top.0 } else { w.bottom.0 } / scale,
    );
    // Mirrored into the bottom-right quadrant: both components <= 0 inside.
    let to_corner = point(c.x.abs() - half.x, c.y.abs() - half.y);
    let to_centre = point(to_corner.x + r, to_corner.y + r);
    let rounded = to_centre.x > 0. && to_centre.y > 0.;
    let outer = if rounded {
        (to_centre.x.powi(2) + to_centre.y.powi(2)).sqrt() - r
    } else {
        to_corner.x.max(to_corner.y)
    };
    if outer > 0. {
        return None;
    }
    let in_border = if rounded {
        let inner_r = (r - border.x.max(border.y)).max(0.);
        let inner_centre = point(to_centre.x, to_centre.y);
        to_corner.x + border.x > 0.
            || to_corner.y + border.y > 0.
            || (inner_centre.x.powi(2) + inner_centre.y.powi(2)).sqrt() > inner_r
    } else {
        to_corner.x + border.x > 0. || to_corner.y + border.y > 0.
    };
    Some(in_border)
}

/// The colour `q` paints at `p`: its solid fill, or where a two-stop
/// left-to-right (90°) gradient has reached (stops interpolated straight,
/// not premultiplied; exact for stops of one colour at two alphas, as the
/// tab fades are). GPUI keeps a gradient's stops private, so they are read
/// from its `Debug` form. `None` where `q` paints nothing, or for any other
/// gradient.
pub fn colour_at(q: &Quad, scale: f32, p: Point<f32>) -> Option<Hsla> {
    match paint_at(q, scale, p)? {
        Paint::Solid(c) => Some(c),
        Paint::Gradient => {
            let debug = format!("{:?}", q.background);
            let n: Vec<f32> = debug
                .strip_prefix("LinearGradient(")?
                .split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | 'e')))
                .filter_map(|s| s.parse().ok())
                .collect();
            // angle, then h, s, l, a and the percentage of each stop.
            let [angle, h0, s0, l0, a0, p0, h1, s1, l1, a1, p1] = n[..] else {
                return None;
            };
            if angle != 90. {
                return None;
            }
            let (left, width) = (q.bounds.origin.x.0 / scale, q.bounds.size.width.0 / scale);
            let t = (((p.x - left) / width - p0) / (p1 - p0)).clamp(0., 1.);
            let (c0, c1) = (
                Hsla {
                    h: h0,
                    s: s0,
                    l: l0,
                    a: a0,
                }
                .to_rgb(),
                Hsla {
                    h: h1,
                    s: s1,
                    l: l1,
                    a: a1,
                }
                .to_rgb(),
            );
            let mix = |a: f32, b: f32| a + (b - a) * t;
            Some(
                gpui_kit::Rgba {
                    r: mix(c0.r, c1.r),
                    g: mix(c0.g, c1.g),
                    b: mix(c0.b, c1.b),
                    a: mix(c0.a, c1.a),
                }
                .into(),
            )
        }
    }
}

/// The topmost quad paint at `p`.
pub fn top_paint(quads: &[Quad], scale: f32, p: Point<f32>) -> Option<Paint> {
    quads.iter().rev().find_map(|q| paint_at(q, scale, p))
}

/// A painted primitive's bounds in window px.
pub fn f32_bounds_scaled(b: Bounds<ScaledPixels>, scale: f32) -> Bounds<f32> {
    Bounds::new(
        point(b.origin.x.0 / scale, b.origin.y.0 / scale),
        size(b.size.width.0 / scale, b.size.height.0 / scale),
    )
}

pub fn f32_bounds(b: Bounds<Pixels>) -> Bounds<f32> {
    Bounds::new(
        point(f32::from(b.origin.x), f32::from(b.origin.y)),
        size(f32::from(b.size.width), f32::from(b.size.height)),
    )
}

/// Samples every whole pixel centre inside `b`.
pub fn pixels(b: Bounds<f32>) -> impl Iterator<Item = Point<f32>> {
    let (x0, y0) = (b.left().ceil() as i32, b.top().ceil() as i32);
    let (x1, y1) = (b.right().floor() as i32, b.bottom().floor() as i32);
    (y0..y1).flat_map(move |y| (x0..x1).map(move |x| point(x as f32 + 0.5, y as f32 + 0.5)))
}

/// Whether `colour` is the topmost paint at any sampled point of `band`
/// (a resize handle's mark has no element id of its own).
pub fn band_paints(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    band: Bounds<Pixels>,
    colour: Hsla,
) -> bool {
    let (quads, scale) = painted_quads(cx, handle);
    let (w, h) = (f32::from(band.size.width), f32::from(band.size.height));
    let (x0, y0) = (f32::from(band.left()), f32::from(band.top()));
    let steps = |len: f32| (len as i32).clamp(1, 40);
    let (nx, ny) = (steps(w), steps(h));
    (0..=nx)
        .flat_map(|i| (0..=ny).map(move |j| (i, j)))
        .any(|(i, j)| {
            let p = point(x0 + i as f32 * w / nx as f32, y0 + j as f32 * h / ny as f32);
            let top = quads.iter().rev().find_map(|q| paint_at(q, scale, p));
            matches!(top, Some(Paint::Solid(c)) if same(c, colour))
        })
}

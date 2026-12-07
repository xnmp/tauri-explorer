//! The active tab's seam when it owns the window (#1734, #1785), drawn as
//! pixels: a port of `domain/tab-seam.ts`'s geometry plus a rasteriser for
//! what the WebView's two SVG layers paint (`TitleBar.svelte`): the strip
//! shade with the tab's hole, the shade pockets outside the surface's
//! rounded top corners, the tab's lift and key shadows, and the one outline.
//!
//! GPUI has no masks, clip paths or path blur, so a layout whose seam has
//! rounded surface corners or shadows (Floating Islands) is drawn from this
//! raster; the flat seam keeps its quads (`ui::workspace::tabs`). Every
//! length is a CSS pixel in the title bar's space (x right, y down), and
//! `base` is the strip base, where the tabs end and the surface begins.

use crate::domain::layout::over_any;
use crate::domain::theme::Rgba;

/// `TAB_FILLET`: the concave foot of a fully open active tab.
pub const TAB_FILLET: f32 = 14.0;
/// `SURFACE_TAB_GAP`: straight run between the surface's corner and the
/// first tab's foot.
pub const SURFACE_TAB_GAP: f32 = 2.0;
/// `TAB_STRIP_PADDING`: the strip's lead when nothing aligns it.
pub const TAB_STRIP_PADDING: f32 = 12.0;
/// `TAB_LIGHT`: the key shadow's offset and both blurs (SVG stdDeviation).
pub const LIGHT_DX: f32 = 2.5;
pub const LIGHT_DY: f32 = 2.5;
pub const KEY_BLUR: f32 = 2.5;
pub const LIFT_BLUR: f32 = 2.5;

/// `tabStripPadding`: the lead that puts the first tab's foot past the
/// surface's rounded top-left corner.
pub fn strip_padding(surface_radius: f32, area_left: f32, fillet: f32) -> f32 {
    TAB_STRIP_PADDING.max(surface_radius.max(0.0) + SURFACE_TAB_GAP + fillet.max(0.0) - area_left)
}

/// `tabContour`: the tab's outline before offsetting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contour {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub base: f32,
    /// Top-corner radius, narrowed to fit.
    pub radius: f32,
    /// Concave fillet radius, narrowed to the tab's height.
    pub fillet: f32,
}

impl Contour {
    pub fn new(left: f32, width: f32, top: f32, base: f32, radius: f32, fillet: f32) -> Self {
        let width = width.max(0.0);
        let top = top.min(base);
        let height = base - top;
        let flare = fillet.max(0.0).min(height);
        let corner = radius
            .max(0.0)
            .min(width / 2.0)
            .min(height - flare)
            .max(0.0);
        Contour {
            left,
            right: left + width,
            top,
            base,
            radius: corner,
            fillet: flare,
        }
    }

    /// Whether `(x, y)` lies inside the silhouette (tab plus fillets, closed
    /// below the base) grown by `offset` along its normal.
    pub fn contains(&self, offset: f32, x: f32, y: f32) -> bool {
        let o = offset;
        let f = self.fillet;
        let (mut xl, mut xr) = (self.left - o, self.right + o);
        if xr < xl {
            xl = (self.left + self.right) / 2.0;
            xr = xl;
        }
        let top = (self.top - o).min(self.base - f);
        let corner = (self.radius + o)
            .min((xr - xl) / 2.0)
            .min(self.base - f - top)
            .max(0.0);
        let ring = (f - o).max(0.0);
        let foot_y = self.base - f + ring;
        // The band under the feet, from foot to foot.
        if y >= foot_y && x >= self.left - f && x <= self.right + f {
            return true;
        }
        // The tab body with its rounded top corners.
        if x >= xl && x <= xr && y >= top {
            let in_corner = |cx: f32| {
                let (dx, dy) = (x - cx, y - (top + corner));
                dy >= 0.0 || dx * dx + dy * dy <= corner * corner
            };
            if x < xl + corner {
                return in_corner(xl + corner);
            }
            if x > xr - corner {
                return in_corner(xr - corner);
            }
            return true;
        }
        // The feet: outside the circles centred off the tab's base corners.
        if f > 0.0 && y >= self.base - f {
            let outside = |cx: f32| {
                let (dx, dy) = (x - cx, y - (self.base - f));
                dx * dx + dy * dy >= ring * ring
            };
            if x >= self.left - f && x < xl {
                return outside(self.left - f);
            }
            if x > xr && x <= self.right + f {
                return outside(self.right + f);
            }
        }
        false
    }
}

/// `surfaceCorners`: a corner never meets the tab's foot.
pub fn surface_corners(width: f32, radius: f32, foot: Option<(f32, f32)>) -> (f32, f32) {
    let r = radius.max(0.0).min(width.max(0.0) / 2.0);
    match foot {
        None => (r, r),
        Some((l, rr)) => (r.min(l).max(0.0), r.min(width - rr).max(0.0)),
    }
}

/// What the seam paints, in CSS pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Seam {
    pub width: f32,
    pub base: f32,
    pub surface_radius: f32,
    /// The strip's viewport: the tab's hole opens only inside it.
    pub view: (f32, f32),
    pub tab: Option<Contour>,
    /// The tab's shadows fade in over its first 16px (`tabPresence`).
    pub presence: f32,
    pub shade: Rgba,
    pub lift: Option<Rgba>,
    pub key: Option<Rgba>,
    pub edge: Rgba,
}

/// Straight-alpha RGBA pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Pixels {
    pub fn at(&self, x: u32, y: u32) -> Rgba {
        let i = ((y * self.width + x) * 4) as usize;
        Rgba(
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        )
    }
}

/// Samples per device pixel along each axis.
const SS: usize = 4;

/// One Gaussian pass along a row-major buffer's rows (`horizontal`) or
/// columns, `sigma` in pixels.
fn blur(buf: &mut [f32], w: usize, h: usize, sigma: f32, horizontal: bool) {
    if sigma <= 0.0 {
        return;
    }
    let radius = (sigma * 3.0).ceil() as isize;
    let kernel: Vec<f32> = (-radius..=radius)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = kernel.iter().sum();
    let (len, lines) = if horizontal { (w, h) } else { (h, w) };
    let mut line = vec![0.0f32; len];
    for l in 0..lines {
        let idx = |i: usize| if horizontal { l * w + i } else { i * w + l };
        for (i, out) in line.iter_mut().enumerate() {
            let mut acc = 0.0;
            for (k, kv) in kernel.iter().enumerate() {
                let j = i as isize + k as isize - radius;
                if j >= 0 && (j as usize) < len {
                    acc += kv * buf[idx(j as usize)];
                }
            }
            *out = acc / sum;
        }
        for (i, v) in line.iter().enumerate() {
            buf[idx(i)] = *v;
        }
    }
}

impl Seam {
    /// The rows the seam covers below the bar's top: the strip and the
    /// pockets under its base.
    pub fn height(&self) -> f32 {
        self.base + self.surface_radius.max(1.0) + 1.0
    }

    fn corners(&self) -> (f32, f32) {
        let foot = self.tab.map(|c| {
            (
                (c.left - c.fillet).max(self.view.0),
                (c.right + c.fillet).min(self.view.1),
            )
        });
        surface_corners(self.width, self.surface_radius, foot)
    }

    fn in_view(&self, x: f32) -> bool {
        x >= self.view.0 && x < self.view.1
    }

    /// Strip shade and pockets.
    fn shaded(&self, x: f32, y: f32, corners: (f32, f32)) -> bool {
        if y < 0.0 || x < 0.0 || x >= self.width {
            return false;
        }
        if y < self.base {
            return !(self.in_view(x) && self.tab.is_some_and(|c| c.contains(-0.5, x, y)));
        }
        let pocket = |k: f32, cx: f32| {
            if k <= 0.5 {
                return false;
            }
            let (dx, dy) = (x - cx, y - (self.base + k));
            let inner = k - 0.5;
            dx * dx + dy * dy > inner * inner
        };
        let (l, r) = corners;
        (x < l && y < self.base + l && pocket(l, l))
            || (x >= self.width - r && y < self.base + r && pocket(r, self.width - r))
    }

    /// The surface plus the tab, shrunk by `inset` (for the outline's band).
    fn owned(&self, inset: f32, x: f32, y: f32, corners: (f32, f32)) -> bool {
        if self.in_view(x) && self.tab.is_some_and(|c| c.contains(-inset, x, y)) {
            return true;
        }
        if y < self.base + inset {
            return false;
        }
        let corner = |k: f32, cx: f32| {
            let rad = (k - inset).max(0.0);
            let (dx, dy) = (x - cx, y - (self.base + k));
            dy >= 0.0 || dx * dx + dy * dy <= rad * rad
        };
        let (l, r) = corners;
        if l > 0.0 && x < l {
            return corner(l, l);
        }
        if r > 0.0 && x > self.width - r {
            return corner(r, self.width - r);
        }
        true
    }

    /// Rasterises at `scale` device pixels per CSS pixel, with a stroke of
    /// `stroke` CSS pixels (one device pixel in the WebView).
    pub fn rasterize(&self, scale: f32, stroke: f32) -> Pixels {
        let w = (self.width * scale).ceil().max(0.0) as usize;
        let h = (self.height() * scale).ceil().max(0.0) as usize;
        let mut px = vec![Rgba(0, 0, 0, 0); w * h];
        if w == 0 || h == 0 {
            return Pixels {
                width: w as u32,
                height: h as u32,
                rgba: Vec::new(),
            };
        }
        let corners = self.corners();
        let n = (SS * SS) as f32;
        let coverage = |x: usize, y: usize, test: &dyn Fn(f32, f32) -> bool| -> f32 {
            let mut hits = 0;
            for sy in 0..SS {
                for sx in 0..SS {
                    let cx = (x as f32 + (sx as f32 + 0.5) / SS as f32) / scale;
                    let cy = (y as f32 + (sy as f32 + 0.5) / SS as f32) / scale;
                    if test(cx, cy) {
                        hits += 1;
                    }
                }
            }
            hits as f32 / n
        };
        // The shade.
        for y in 0..h {
            for x in 0..w {
                let a = coverage(x, y, &|cx, cy| self.shaded(cx, cy, corners));
                if a > 0.0 {
                    px[y * w + x] = with_alpha(self.shade, a);
                }
            }
        }
        // The tab's shadows: its silhouette blurred (the key's offset down
        // and right), never inside the silhouette, inside the strip's
        // viewport and the bar.
        if let Some(c) = self.tab {
            let bar_h = ((self.base * scale).ceil() as usize).min(h);
            for (colour, dx, dy, sigma) in [
                (self.lift, 0.0, 0.0, LIFT_BLUR),
                (self.key, LIGHT_DX, LIGHT_DY, KEY_BLUR),
            ] {
                let Some(colour) = colour else { continue };
                let mut mask = vec![0.0f32; w * bar_h];
                for y in 0..bar_h {
                    for x in 0..w {
                        mask[y * w + x] =
                            coverage(x, y, &|cx, cy| c.contains(0.0, cx - dx, cy - dy));
                    }
                }
                // Below the bar the silhouette continues (closed under the
                // base); extend it so the blur does not fade at the base.
                let extra = ((sigma * scale) * 3.0).ceil() as usize;
                let total = bar_h + extra;
                mask.resize(w * total, 0.0);
                for y in bar_h..total {
                    for x in 0..w {
                        mask[y * w + x] = mask[(bar_h.max(1) - 1) * w + x];
                    }
                }
                blur(&mut mask, w, total, sigma * scale, true);
                blur(&mut mask, w, total, sigma * scale, false);
                for y in 0..bar_h {
                    for x in 0..w {
                        let cx = (x as f32 + 0.5) / scale;
                        if !self.in_view(cx) {
                            continue;
                        }
                        let outside = 1.0 - coverage(x, y, &|cx, cy| c.contains(0.0, cx, cy));
                        let a = mask[y * w + x] * outside * self.presence;
                        if a > 0.0 {
                            px[y * w + x] = over_any(with_alpha(colour, a), px[y * w + x]);
                        }
                    }
                }
            }
        }
        // The outline: the band between the owned region and itself shrunk
        // by the stroke.
        for y in 0..h {
            for x in 0..w {
                let a = coverage(x, y, &|cx, cy| {
                    self.owned(0.0, cx, cy, corners) && !self.owned(stroke, cx, cy, corners)
                });
                if a > 0.0 {
                    px[y * w + x] = over_any(with_alpha(self.edge, a), px[y * w + x]);
                }
            }
        }
        let mut rgba = Vec::with_capacity(w * h * 4);
        for p in px {
            rgba.extend_from_slice(&[p.0, p.1, p.2, p.3]);
        }
        Pixels {
            width: w as u32,
            height: h as u32,
            rgba,
        }
    }
}

fn with_alpha(c: Rgba, coverage: f32) -> Rgba {
    Rgba(
        c.0,
        c.1,
        c.2,
        (c.3 as f32 * coverage.clamp(0.0, 1.0)).round() as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHADE: Rgba = Rgba(100, 100, 100, 200);
    const EDGE: Rgba = Rgba(0, 0, 0, 255);

    fn seam(tab: Option<Contour>) -> Seam {
        Seam {
            width: 400.0,
            base: 38.0,
            surface_radius: 14.0,
            view: (0.0, 400.0),
            tab,
            presence: 1.0,
            shade: SHADE,
            lift: Some(Rgba(0, 0, 0, 51)),
            key: Some(Rgba(0, 0, 0, 77)),
            edge: EDGE,
        }
    }

    fn tab() -> Contour {
        Contour::new(100.0, 200.0, 8.0, 38.0, 14.0, TAB_FILLET)
    }

    #[test]
    fn the_padding_clears_the_surface_corner() {
        assert_eq!(strip_padding(14.0, 0.0, 14.0), 30.0);
        assert_eq!(strip_padding(0.0, 0.0, 14.0), 16.0);
        assert_eq!(
            strip_padding(0.0, 40.0, 14.0),
            12.0,
            "never below the floor"
        );
    }

    #[test]
    fn contours_narrow_their_radii_to_fit() {
        let c = Contour::new(0.0, 10.0, 8.0, 38.0, 14.0, 14.0);
        assert_eq!(c.radius, 5.0, "half the width");
        let short = Contour::new(0.0, 100.0, 30.0, 38.0, 14.0, 14.0);
        assert_eq!(short.fillet, 8.0, "the tab's height");
        assert_eq!(short.radius, 0.0);
    }

    #[test]
    fn the_silhouette_is_the_tab_its_rounded_corners_and_feet() {
        let c = tab();
        assert!(c.contains(0.0, 200.0, 20.0), "body");
        assert!(
            !c.contains(0.0, 101.0, 9.0),
            "outside the rounded top-left corner"
        );
        assert!(c.contains(0.0, 114.0, 9.0), "inside past the corner");
        assert!(c.contains(0.0, 99.0, 37.5), "the left foot near the base");
        assert!(!c.contains(0.0, 87.0, 25.0), "outside the foot's flare");
        assert!(
            !c.contains(0.0, 50.0, 39.0),
            "the band under the feet stops at them"
        );
        assert!(c.contains(0.0, 90.0, 39.0), "the band under the feet");
        assert!(!c.contains(0.0, 100.0, 7.0), "above the tab");
        assert!(
            c.contains(0.5, 99.8, 20.0) && !c.contains(-0.5, 100.2, 20.0),
            "offsets move the edge"
        );
    }

    #[test]
    fn the_raster_shades_the_strip_but_not_the_tab_and_strokes_one_outline() {
        let p = seam(Some(tab())).rasterize(1.0, 1.0);
        assert_eq!(p.width, 400);
        // Strip far from the tab: pure shade.
        assert_eq!(p.at(20, 10), SHADE);
        // Inside the tab: nothing (the surface shows through).
        assert_eq!(p.at(200, 20).3, 0);
        // The outline along the surface's top edge, beside the tab.
        assert_eq!(p.at(50, 38), EDGE);
        // And down the tab's side.
        assert_eq!(p.at(100, 25), EDGE);
        // Under the active tab the surface edge breaks.
        assert_eq!(p.at(200, 38).3, 0);
        // The pocket outside the rounded top-left corner, below the base.
        assert_eq!(p.at(0, 39), SHADE);
        // Inside the surface's corner: nothing.
        assert_eq!(p.at(13, 51).3, 0);
        // The key shadow falls down and right of the tab, on the strip.
        let right = p.at(303, 20);
        let left = p.at(97, 20);
        assert!(
            right.0 < SHADE.0 && right.3 >= SHADE.3,
            "darker than the shade: {right:?}"
        );
        assert!(
            right.0 <= left.0,
            "the key shadow is heavier on the right: {right:?} vs {left:?}"
        );
    }

    #[test]
    fn without_a_tab_the_edge_runs_straight_and_the_strip_is_whole() {
        let p = seam(None).rasterize(1.0, 1.0);
        assert_eq!(p.at(200, 20), SHADE);
        assert_eq!(p.at(200, 38), EDGE);
    }

    #[test]
    fn degenerate_inputs_never_panic() {
        let mut s = seam(Some(Contour::new(-50.0, 0.0, 40.0, 38.0, -3.0, 999.0)));
        s.width = 0.0;
        let _ = s.rasterize(1.0, 1.0);
        s.width = 3.0;
        s.view = (10.0, -10.0);
        let _ = s.rasterize(2.5, 0.4);
    }
}

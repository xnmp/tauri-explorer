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

/// `paintedWidth(grid, 1)`: the outline's stroke as layout paints a 1px
/// border at `scale` device pixels per CSS pixel, whole device pixels and
/// at least one, in CSS pixels.
pub fn painted_stroke(scale: f32) -> f32 {
    (scale + 1e-6).floor().max(1.0) / scale
}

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
#[cfg(test)]
fn blur(buf: &mut [f32], w: usize, h: usize, sigma: f32, horizontal: bool) {
    blur_columns(buf, w, h, sigma, horizontal, &vec![true; w]);
}

/// [`blur`] for the columns in `keep` only: the others are left as they
/// were (the caller copies them from a kept column with the same inputs).
fn blur_columns(buf: &mut [f32], w: usize, h: usize, sigma: f32, horizontal: bool, keep: &[bool]) {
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
        if !horizontal && !keep[l] {
            continue;
        }
        let idx = |i: usize| if horizontal { l * w + i } else { i * w + l };
        let wanted = |i: usize| !horizontal || keep[i];
        for (i, out) in line.iter_mut().enumerate() {
            if !wanted(i) {
                continue;
            }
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
            if wanted(i) {
                buf[idx(i)] = *v;
            }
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

    /// Device columns `[a, b)` covering CSS `[from, to]`, a pixel wider each
    /// side, within a `w`-column raster.
    fn cols(scale: f32, w: usize, from: f32, to: f32) -> (usize, usize) {
        let a = ((from * scale).floor() - 1.0).max(0.0) as usize;
        let b = ((to * scale).ceil() + 1.0).max(0.0) as usize;
        (a.min(w), b.min(w))
    }

    /// Which device columns differ from their neighbours, and how far the
    /// tab's shadows reach. Every column's pixels depend on x only through
    /// the geometry's vertical edges: the strip's corners, the tab's flanks
    /// (and the key shadow's, shifted), the viewport's edges where the tab
    /// is, and for a shadow its blur's reach and the crop around it.
    /// Between those, columns are identical (a "run"), so each run is
    /// computed once and copied. `cuts` start runs of their own.
    fn plan(&self, scale: f32, cuts: &[usize]) -> Plan {
        let w = (self.width * scale).ceil().max(0.0) as usize;
        let cols = |from: f32, to: f32| Self::cols(scale, w, from, to);
        let mut special = vec![false; w];
        let mut mark = |(a, b): (usize, usize)| special[a..b].iter_mut().for_each(|s| *s = true);
        let (l, r) = self.corners();
        mark(cols(0.0, l.max(0.0) + 1.0));
        mark(cols(self.width - r.max(0.0) - 1.0, w as f32 / scale));
        let mut shadows = Vec::new();
        if let Some(c) = self.tab {
            for (colour, dx, dy, sigma) in [
                (self.lift, 0.0, 0.0, LIFT_BLUR),
                (self.key, LIGHT_DX, LIGHT_DY, KEY_BLUR),
            ] {
                let Some(colour) = colour else { continue };
                let reach = (sigma * scale * 3.0).ceil() as usize + 1;
                let (m0, m1) = cols(c.left - c.fillet + dx, c.right + c.fillet + dx);
                let (x0, x1) = (m0.saturating_sub(reach), (m1 + reach).min(w));
                shadows.push(Shadow {
                    colour,
                    dx,
                    dy,
                    sigma,
                    x0,
                    x1,
                });
                let flanks = [
                    (c.left - c.fillet - 2.0 + dx, c.left + c.radius + 2.0 + dx),
                    (c.right - c.radius - 2.0 + dx, c.right + c.fillet + 2.0 + dx),
                ];
                for (from, to) in flanks {
                    let (a, b) = cols(from, to);
                    mark((a.saturating_sub(reach), (b + reach).min(w)));
                }
                mark((x0, (x0 + reach + 1).min(w)));
                mark((x1.saturating_sub(reach + 1), x1));
            }
            mark(cols(c.left - c.fillet - 2.0, c.left + c.radius + 2.0));
            mark(cols(c.right - c.radius - 2.0, c.right + c.fillet + 2.0));
            // The viewport only matters where the tab or its shadows are.
            let (lo, hi) = self.tab_span(scale, &shadows);
            for edge in [self.view.0, self.view.1] {
                if edge >= lo && edge <= hi {
                    mark(cols(edge - 1.0, edge + 1.0));
                }
            }
        }
        for &x in cuts {
            if x < w {
                special[x] = true;
            }
        }
        // Each column's representative: itself, or its run's first column.
        let mut first = 0;
        let rep: Vec<usize> = (0..w)
            .map(|x| {
                if special[x] || x == 0 || special[x - 1] {
                    first = x;
                }
                first
            })
            .collect();
        Plan {
            w,
            special,
            rep,
            shadows,
        }
    }

    /// The CSS x range the tab and its shadows can touch (a pixel wider),
    /// where the viewport clips them.
    fn tab_span(&self, scale: f32, shadows: &[Shadow]) -> (f32, f32) {
        let Some(c) = self.tab else {
            return (f32::INFINITY, f32::NEG_INFINITY);
        };
        let (mut lo, mut hi) = (c.left - c.fillet - 1.0, c.right + c.fillet + 1.0);
        for s in shadows {
            lo = lo.min(s.x0 as f32 / scale);
            hi = hi.max(s.x1 as f32 / scale);
        }
        (lo - 1.0, hi + 1.0)
    }

    /// Rasterises at `scale` device pixels per CSS pixel, with a stroke of
    /// `stroke` CSS pixels (one device pixel in the WebView).
    ///
    /// The strip is as wide as the window but only changes along x near the
    /// tab and the surface's corners: every other column is the same (the
    /// shade above the base, the surface below it), so it is computed once
    /// and copied, and the tab's shadows are blurred over the columns they
    /// can reach. The result is the per-pixel rasterisation's, bit for bit
    /// (`tests::the_fast_raster_matches_the_per_pixel_one`); the per-pixel
    /// one took seconds a frame for a wide window in a debug build, which
    /// stalled the layout sweep.
    pub fn rasterize(&self, scale: f32, stroke: f32) -> Pixels {
        let w = (self.width * scale).ceil().max(0.0) as usize;
        self.raster_columns(scale, stroke, 0, w)
    }

    /// Splits a strip whose middle is plain into a left piece (its corner,
    /// the tab and the shadows), the plain middle and the right piece (its
    /// other corner): `[0, left)`, `[left, right)` and `[right, width)` in
    /// device columns. `None` when nothing plain separates them (a narrow
    /// strip, or the tab at its end).
    ///
    /// The left piece depends on the strip's width only through
    /// [`Seam::left_key`], so a resize keeps it; the middle is one column
    /// ([`Seam::raster_columns`]) and the right piece is small.
    pub fn pieces(&self, scale: f32) -> Option<Pieces> {
        let plan = self.plan(scale, &[]);
        let right = (0..plan.w).rev().find(|&x| !plan.special[x])? + 1;
        let left = (0..right).rev().find(|&x| plan.special[x])? + 1;
        (left < right).then_some(Pieces { left, right })
    }

    /// What the left piece (`[0, left)`) of [`Seam::pieces`] depends on: the
    /// strip without its width, and the viewport only where the tab and its
    /// shadows can be. Two strips with equal keys have equal left pieces.
    pub fn left_key(&self, scale: f32, stroke: f32, left: usize) -> LeftKey {
        let plan = self.plan(scale, &[]);
        let (lo, hi) = self.tab_span(scale, &plan.shadows);
        let clamp = |v: f32| {
            if lo <= hi {
                v.clamp(lo - 1.0, hi + 1.0)
            } else {
                0.0
            }
        };
        LeftKey {
            seam: Seam {
                width: 0.0,
                view: (clamp(self.view.0), clamp(self.view.1)),
                ..self.clone()
            },
            corners: self.corners(),
            scale: scale.to_bits(),
            stroke: stroke.to_bits(),
            left,
        }
    }

    /// Device columns `[from, to)` of [`Seam::rasterize`]'s raster, computed
    /// alone (identical to the same columns of the whole).
    pub fn raster_columns(&self, scale: f32, stroke: f32, from: usize, to: usize) -> Pixels {
        let h = (self.height() * scale).ceil().max(0.0) as usize;
        let plan = self.plan(scale, &[from, to]);
        let w = plan.w;
        let (from, to) = (from.min(w), to.min(w).max(from.min(w)));
        let pw = to - from;
        if pw == 0 || h == 0 {
            return Pixels {
                width: pw as u32,
                height: h as u32,
                rgba: Vec::new(),
            };
        }
        let rep = &plan.rep;
        // The representatives this range shows, left to right.
        let reps: Vec<usize> = (from..to).filter(|&x| rep[x] == x).collect();
        let mut px = vec![Rgba(0, 0, 0, 0); pw * h];
        let at = |x: usize, y: usize| y * pw + (x - from);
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
            for &x in &reps {
                let a = coverage(x, y, &|cx, cy| self.shaded(cx, cy, corners));
                if a > 0.0 {
                    px[at(x, y)] = with_alpha(self.shade, a);
                }
            }
        }
        // The tab's shadows: its silhouette blurred (the key's offset down
        // and right), never inside the silhouette, inside the strip's
        // viewport and the bar. Only the columns the blur can reach from
        // the silhouette are computed; elsewhere the mask is zero.
        if let Some(c) = self.tab {
            let bar_h = ((self.base * scale).ceil() as usize).min(h);
            for s in &plan.shadows {
                let (x0, x1) = (s.x0, s.x1);
                if x0 >= x1 || x1 <= from || x0 >= to {
                    continue;
                }
                let cw = x1 - x0;
                let mut mask = vec![0.0f32; cw * bar_h];
                for y in 0..bar_h {
                    for x in x0..x1 {
                        mask[y * cw + (x - x0)] = if rep[x] == x || rep[x] < x0 {
                            coverage(x, y, &|cx, cy| c.contains(0.0, cx - s.dx, cy - s.dy))
                        } else {
                            mask[y * cw + (rep[x] - x0)]
                        };
                    }
                }
                // Below the bar the silhouette continues (closed under the
                // base); extend it so the blur does not fade at the base.
                let extra = ((s.sigma * scale) * 3.0).ceil() as usize;
                let total = bar_h + extra;
                mask.resize(cw * total, 0.0);
                for y in bar_h..total {
                    for x in 0..cw {
                        mask[y * cw + x] = mask[(bar_h.max(1) - 1) * cw + x];
                    }
                }
                // A run's columns see the same mask within the blur's reach
                // (the flanks and crop edges are marked that far out), so
                // only the representatives shown are blurred.
                let keep: Vec<bool> = (x0..x1)
                    .map(|x| rep[x] == x && x >= from && x < to)
                    .collect();
                blur_columns(&mut mask, cw, total, s.sigma * scale, true, &keep);
                blur_columns(&mut mask, cw, total, s.sigma * scale, false, &keep);
                for y in 0..bar_h {
                    for &x in reps.iter().filter(|&&x| x >= x0 && x < x1) {
                        let cx = (x as f32 + 0.5) / scale;
                        if !self.in_view(cx) {
                            continue;
                        }
                        let m = mask[y * cw + (x - x0)];
                        if m <= 0.0 {
                            continue;
                        }
                        let outside = 1.0 - coverage(x, y, &|cx, cy| c.contains(0.0, cx, cy));
                        let a = m * outside * self.presence;
                        if a > 0.0 {
                            px[at(x, y)] = over_any(with_alpha(s.colour, a), px[at(x, y)]);
                        }
                    }
                }
            }
        }
        // The outline: the band between the owned region and itself shrunk
        // by the stroke.
        for y in 0..h {
            for &x in &reps {
                let a = coverage(x, y, &|cx, cy| {
                    self.owned(0.0, cx, cy, corners) && !self.owned(stroke, cx, cy, corners)
                });
                if a > 0.0 {
                    px[at(x, y)] = over_any(with_alpha(self.edge, a), px[at(x, y)]);
                }
            }
        }
        // Each representative's pixel, then copies of it across its run.
        let mut rgba = vec![0u8; pw * h * 4];
        for (y, row) in rgba.chunks_exact_mut(pw * 4).enumerate() {
            for (i, &x) in reps.iter().enumerate() {
                let p = px[at(x, y)];
                let start = (x - from) * 4;
                row[start..start + 4].copy_from_slice(&[p.0, p.1, p.2, p.3]);
                let end = reps.get(i + 1).copied().unwrap_or(to) - from;
                repeat_pixel(row, start, end * 4);
            }
        }
        Pixels {
            width: pw as u32,
            height: h as u32,
            rgba,
        }
    }
}

/// [`Seam::plan`]'s result.
struct Plan {
    w: usize,
    special: Vec<bool>,
    rep: Vec<usize>,
    shadows: Vec<Shadow>,
}

/// One of the tab's shadows and the device columns `[x0, x1)` it covers.
struct Shadow {
    colour: Rgba,
    dx: f32,
    dy: f32,
    sigma: f32,
    x0: usize,
    x1: usize,
}

/// [`Seam::pieces`]: the left piece is device columns `[0, left)`, the
/// plain middle `[left, right)`, the right piece `[right, width)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pieces {
    pub left: usize,
    pub right: usize,
}

/// [`Seam::left_key`].
#[derive(Debug, Clone, PartialEq)]
pub struct LeftKey {
    seam: Seam,
    corners: (f32, f32),
    scale: u32,
    stroke: u32,
    left: usize,
}

/// Fills `row[from + 4..to]` with copies of the pixel at `row[from..]`,
/// doubling each copy (a few `memcpy`s for a run of any length).
fn repeat_pixel(row: &mut [u8], from: usize, to: usize) {
    let mut filled = from + 4;
    while filled < to {
        let n = (filled - from).min(to - filled);
        row.copy_within(from..from + n, filled);
        filled += n;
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

    /// The per-pixel rasterisation `Seam::rasterize` replaced: the oracle
    /// its column shortcuts must match exactly.
    fn reference(seam: &Seam, scale: f32, stroke: f32) -> Pixels {
        let w = (seam.width * scale).ceil().max(0.0) as usize;
        let h = (seam.height() * scale).ceil().max(0.0) as usize;
        let mut px = vec![Rgba(0, 0, 0, 0); w * h];
        if w == 0 || h == 0 {
            return Pixels {
                width: w as u32,
                height: h as u32,
                rgba: Vec::new(),
            };
        }
        let corners = seam.corners();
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
                let a = coverage(x, y, &|cx, cy| seam.shaded(cx, cy, corners));
                if a > 0.0 {
                    px[y * w + x] = with_alpha(seam.shade, a);
                }
            }
        }
        // The tab's shadows: its silhouette blurred (the key's offset down
        // and right), never inside the silhouette, inside the strip's
        // viewport and the bar.
        if let Some(c) = seam.tab {
            let bar_h = ((seam.base * scale).ceil() as usize).min(h);
            for (colour, dx, dy, sigma) in [
                (seam.lift, 0.0, 0.0, LIFT_BLUR),
                (seam.key, LIGHT_DX, LIGHT_DY, KEY_BLUR),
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
                        if !seam.in_view(cx) {
                            continue;
                        }
                        let outside = 1.0 - coverage(x, y, &|cx, cy| c.contains(0.0, cx, cy));
                        let a = mask[y * w + x] * outside * seam.presence;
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
                    seam.owned(0.0, cx, cy, corners) && !seam.owned(stroke, cx, cy, corners)
                });
                if a > 0.0 {
                    px[y * w + x] = over_any(with_alpha(seam.edge, a), px[y * w + x]);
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

    #[test]
    fn the_fast_raster_matches_the_per_pixel_one() {
        let base = seam(Some(tab()));
        let cases = [
            base.clone(),
            Seam {
                tab: None,
                ..base.clone()
            },
            // Scrolled: the tab clipped by the viewport.
            Seam {
                view: (150.0, 380.0),
                ..base.clone()
            },
            // At the strip's start and end, square corners, no shadows.
            Seam {
                tab: Some(Contour::new(2.0, 60.0, 8.0, 38.0, 14.0, TAB_FILLET)),
                ..base.clone()
            },
            Seam {
                tab: Some(Contour::new(330.0, 70.0, 8.0, 38.0, 14.0, TAB_FILLET)),
                ..base.clone()
            },
            Seam {
                surface_radius: 0.0,
                lift: None,
                key: None,
                ..base.clone()
            },
            Seam {
                tab: Some(Contour::new(100.0, 200.0, 8.0, 38.0, 0.0, 0.0)),
                surface_radius: 0.0,
                ..base.clone()
            },
            Seam {
                presence: 0.4,
                ..base.clone()
            },
            // The viewport's edge inside the tab's flat top, and a tab at
            // a fractional offset with a fractional strip width.
            Seam {
                view: (180.0, 260.5),
                ..base.clone()
            },
            Seam {
                width: 399.3,
                tab: Some(Contour::new(57.37, 251.6, 7.5, 38.0, 6.0, TAB_FILLET)),
                ..base.clone()
            },
        ];
        for (i, s) in cases.iter().enumerate() {
            for scale in [1.0, 1.25, 1.4, 2.0] {
                let stroke = 1.0 / scale;
                let fast = s.rasterize(scale, stroke);
                let slow = reference(s, scale, stroke);
                assert_eq!(
                    (fast.width, fast.height),
                    (slow.width, slow.height),
                    "case {i} at {scale}"
                );
                assert!(fast.rgba == slow.rgba, "case {i} at {scale}: pixels differ");
            }
        }
    }

    /// The pieces a wide strip draws in (left piece, the middle column
    /// repeated, right piece) are the whole raster, bit for bit.
    #[test]
    fn the_pieces_compose_the_whole_strip() {
        let wide = |s: Seam| Seam {
            width: 1300.0,
            view: (s.view.0, s.view.1.max(1300.0)),
            ..s
        };
        let base = seam(Some(tab()));
        let cases = [
            wide(base.clone()),
            wide(Seam {
                tab: None,
                ..base.clone()
            }),
            Seam {
                width: 1300.0,
                view: (150.0, 260.5),
                ..base.clone()
            },
            wide(Seam {
                width: 1299.3,
                tab: Some(Contour::new(57.37, 251.6, 7.5, 38.0, 6.0, TAB_FILLET)),
                ..base.clone()
            }),
            // The tab at the strip's end: in the right piece.
            Seam {
                width: 1300.0,
                view: (0.0, 1300.0),
                tab: Some(Contour::new(1150.0, 140.0, 8.0, 38.0, 14.0, TAB_FILLET)),
                ..base.clone()
            },
        ];
        for (i, s) in cases.iter().enumerate() {
            for scale in [1.0, 1.25, 1.4, 2.0] {
                let stroke = 1.0 / scale;
                let whole = reference(s, scale, stroke);
                let p = s.pieces(scale).expect("a wide strip has a plain middle");
                let w = whole.width as usize;
                assert!(
                    p.left < p.right && p.right < w,
                    "case {i} at {scale}: {p:?}"
                );
                let left = s.raster_columns(scale, stroke, 0, p.left);
                let column = s.raster_columns(scale, stroke, p.left, p.left + 1);
                let right = s.raster_columns(scale, stroke, p.right, w);
                let mut composed = Vec::new();
                for y in 0..whole.height as usize {
                    let row = |px: &Pixels| {
                        let pw = px.width as usize * 4;
                        px.rgba[y * pw..(y + 1) * pw].to_vec()
                    };
                    composed.extend(row(&left));
                    for _ in p.left..p.right {
                        composed.extend(row(&column));
                    }
                    composed.extend(row(&right));
                }
                assert!(composed == whole.rgba, "case {i} at {scale}: pixels differ");
            }
        }
        let narrow = Seam {
            width: 60.0,
            view: (0.0, 60.0),
            ..seam(Some(Contour::new(10.0, 40.0, 8.0, 38.0, 14.0, TAB_FILLET)))
        };
        assert_eq!(narrow.pieces(2.0), None, "nothing plain between the ends");
    }

    /// A resize changes the strip's width and the tab strip's viewport; the
    /// left piece's key ignores both while the viewport stays clear of the
    /// tab, so the cached piece survives the resize.
    #[test]
    fn the_left_piece_survives_a_resize() {
        let at = |width: f32, view_end: f32| Seam {
            width,
            view: (0.0, view_end),
            ..seam(Some(tab()))
        };
        let (a, b) = (at(1200.0, 600.0), at(2900.0, 1100.0));
        for scale in [1.0, 3.0] {
            let stroke = 1.0 / scale;
            let (pa, pb) = (a.pieces(scale).unwrap(), b.pieces(scale).unwrap());
            assert_eq!(pa.left, pb.left, "at {scale}");
            assert_eq!(
                a.left_key(scale, stroke, pa.left),
                b.left_key(scale, stroke, pb.left),
                "at {scale}"
            );
            assert_eq!(
                a.raster_columns(scale, stroke, 0, pa.left),
                b.raster_columns(scale, stroke, 0, pb.left),
                "equal keys, equal pieces at {scale}"
            );
        }
        // A viewport that clips the tab is part of the key.
        let clipped = at(1200.0, 250.0);
        let p = clipped.pieces(2.0).unwrap();
        assert_ne!(
            clipped.left_key(2.0, 0.5, p.left),
            a.left_key(2.0, 0.5, a.pieces(2.0).unwrap().left)
        );
    }

    /// The raster's work grows with the tab's flanks, not the window: a
    /// 4000px strip with a wide tab at 2x, and a 3500px one scrolled to a
    /// short viewport at 3x (a dual-pane window at 150% on a HiDPI
    /// screen), stay within a frame or two of a debug build's time, and a
    /// resize, which redraws only the middle column and the right piece,
    /// costs a few milliseconds. The per-pixel raster took 0.3-3 s.
    #[test]
    fn a_wide_strip_rasterises_quickly() {
        let wide_tab = Seam {
            width: 4000.0,
            view: (0.0, 4000.0),
            ..seam(Some(Contour::new(
                100.0, 1500.0, 8.0, 38.0, 14.0, TAB_FILLET,
            )))
        };
        let scrolled = Seam {
            width: 3484.0,
            view: (0.0, 265.3),
            ..seam(Some(Contour::new(30.0, 220.0, 9.3, 38.0, 14.0, TAB_FILLET)))
        };
        for (strip, scale) in [(wide_tab, 2.0), (scrolled, 3.0)] {
            let stroke = 1.0 / scale;
            let started = std::time::Instant::now();
            let whole = strip.rasterize(scale, stroke);
            let took = started.elapsed();
            assert_eq!(whole.width, (strip.width * scale).ceil() as u32);
            assert!(
                took < std::time::Duration::from_millis(1000),
                "{}px at {scale}x took {took:?}",
                strip.width
            );
            let started = std::time::Instant::now();
            let p = strip.pieces(scale).unwrap();
            let _ = strip.raster_columns(scale, stroke, p.left, p.left + 1);
            let _ = strip.raster_columns(scale, stroke, p.right, whole.width as usize);
            let resize = started.elapsed();
            assert!(
                resize < std::time::Duration::from_millis(100),
                "{}px at {scale}x: a resize took {resize:?}",
                strip.width
            );
        }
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

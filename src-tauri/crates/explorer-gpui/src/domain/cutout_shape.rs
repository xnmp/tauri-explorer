//! Pure geometry and supersampled rasterisation for cutout openings and the
//! glass tab strip (#2628, #2655).
//!
//! A cutout opening is a rounded rectangle inside a solid window frame with
//! optional rounded notches cut into its corners (address bar or folder title
//! at top-left, single-tab window controls at top-right, status bar at
//! bottom-right). Every corner — both the notch's convex outer corner and its
//! concave inner fillets — is a 90° circular arc, so the exact Euclidean
//! signed distance field (SDF) is closed-form and C1-continuous everywhere.
//!
//! Because GPUI has no arbitrary clip paths or path-based inset shadows, the
//! opening's frame mask, crisp rim edge line and recessed inner shadow are
//! rasterised from the SDF at 4×4 supersampling into small corner/notch pieces
//! plus 1px stretched straight-edge strips. Resizing an opening reuses the
//! cached corner pieces without re-rasterising them.

use crate::domain::theme::Rgba;

mod grip;
mod raster;
mod slices;
mod tab_strip;

pub use grip::{rasterize_grip_bulge, GripBulge};
pub use raster::rasterize_region;
pub use slices::{plan_slices, SlicePlan, SliceRect};
pub use tab_strip::{rasterize_tab_strip, tab_in_view, TabStripPaint, TabStripShape};

/// Subpixel samples per device pixel along each axis (4×4 = 16 samples/px).
const SS: usize = 4;

/// Minimum usable opening width beside a notch before the notch collapses into
/// a full-width inset band above/below the opening.
pub const MIN_OPENING_BESIDE: f32 = 44.0;

/// One corner notch in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Notch {
    pub width: f32,
    pub height: f32,
}

impl Notch {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// Requested notches on the four corners of an opening.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Notches {
    pub top_left: Option<Notch>,
    pub top_right: Option<Notch>,
    pub bottom_left: Option<Notch>,
    pub bottom_right: Option<Notch>,
}

/// Corner radii of a cutout opening in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpeningRadii {
    /// Un-notched opening corner radius.
    pub opening: f32,
    /// Convex outer corner radius of a notch protruding into the opening.
    pub notch_outer: f32,
    /// Concave inner fillet radius where a notch joins an opening edge.
    pub notch_inner: f32,
}

/// Paint parameters for an opening's frame mask, rim edge line, and inner shadow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpeningPaint {
    /// Solid frame surface outside the opening.
    pub frame: Rgba,
    /// Crisp rim line just inside the opening boundary.
    pub edge: Rgba,
    /// Rim line thickness in CSS pixels.
    pub edge_width: f32,
    /// Recessed inner shadow colour (alpha is peak shadow opacity at the rim).
    pub shadow: Rgba,
    /// Inner shadow blur radius in CSS pixels (0 disables inner shadow).
    pub shadow_blur: f32,
    /// Downward offset of the inner shadow in CSS pixels.
    pub shadow_dy: f32,
}

impl OpeningPaint {
    /// The inner shadow's alpha `dist` CSS px inside the opening's boundary.
    fn shadow_alpha(&self, dist: f32) -> f32 {
        if self.shadow.3 == 0 || self.shadow_blur <= 0.0 {
            return 0.0;
        }
        let sigma = (self.shadow_blur * 0.5).max(0.5);
        let t = (dist.max(0.0) / (sigma * 2.6)).min(1.0);
        (1.0 - t).powi(3) * self.shadow.3 as f32 / 255.0
    }

    /// How far inside the opening the edge line and inner shadow reach (CSS px).
    pub fn interior_reach(&self) -> f32 {
        let shadow_reach = if self.shadow.3 > 0 && self.shadow_blur > 0.0 {
            (self.shadow_blur * 1.45 + self.shadow_dy.abs()).ceil()
        } else {
            0.0
        };
        shadow_reach.max(self.edge_width.ceil() + 2.0)
    }
}

/// Resolved opening geometry after applying narrow-pane notch collapse.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedOpening {
    /// Total slot width and height in CSS pixels.
    pub width: f32,
    pub height: f32,
    /// Top/bottom bands where collapsed notches pushed the opening inward.
    pub top_inset: f32,
    pub bottom_inset: f32,
    /// Active (non-collapsed) notches relative to the opening's inset box.
    pub notches: Notches,
    pub radii: OpeningRadii,
    primitives: Vec<Primitive>,
}

/// A single axis-aligned segment or 90° circular arc on the opening boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Primitive {
    HSeg {
        y: f32,
        x0: f32,
        x1: f32,
    },
    VSeg {
        x: f32,
        y0: f32,
        y1: f32,
    },
    /// Quarter-circle centred at `(cx, cy)` with radius `r` spanning the
    /// quadrant where `(x - cx) * sx >= 0` and `(y - cy) * sy >= 0`.
    Arc {
        cx: f32,
        cy: f32,
        r: f32,
        sx: f32,
        sy: f32,
    },
}

impl Primitive {
    #[inline]
    fn distance(&self, x: f32, y: f32) -> f32 {
        match *self {
            Primitive::HSeg { y: sy, x0, x1 } => {
                let cx = x.clamp(x0.min(x1), x0.max(x1));
                (x - cx).hypot(y - sy)
            }
            Primitive::VSeg { x: sx, y0, y1 } => {
                let cy = y.clamp(y0.min(y1), y0.max(y1));
                (x - sx).hypot(y - cy)
            }
            Primitive::Arc { cx, cy, r, sx, sy } => {
                let dx = x - cx;
                let dy = y - cy;
                if dx * sx >= 0.0 && dy * sy >= 0.0 {
                    (dx.hypot(dy) - r).abs()
                } else {
                    let d1 = (dx - sx * r).hypot(dy);
                    let d2 = dx.hypot(dy - sy * r);
                    d1.min(d2)
                }
            }
        }
    }
}

/// Effective radii of one notch clamped so its convex corner and concave
/// fillets never exceed its own dimensions.
#[derive(Debug, Clone, Copy)]
struct ClampedNotch {
    w: f32,
    h: f32,
    r_out: f32,
    r_in: f32,
}

fn clamp_notch(n: Notch, radii: OpeningRadii) -> ClampedNotch {
    let w = n.width.max(0.0);
    let h = n.height.max(0.0);
    let r_out = radii.notch_outer.max(0.0).min(w * 0.5).min(h * 0.5);
    let r_in = radii
        .notch_inner
        .max(0.0)
        .min((w - r_out).max(0.0))
        .min((h - r_out).max(0.0));
    ClampedNotch { w, h, r_out, r_in }
}

impl ResolvedOpening {
    /// Resolves `notches` inside a `width × height` slot, collapsing any edge's
    /// notches into a full-width inset when the opening would be too narrow for
    /// them to sit cleanly beside it.
    pub fn resolve(width: f32, height: f32, radii: OpeningRadii, mut notches: Notches) -> Self {
        let width = width.max(0.0);
        let height = height.max(0.0);
        let r_open = radii.opening.max(0.0);
        let r_in = radii.notch_inner.max(0.0);

        let clean = |n: Option<Notch>| n.filter(|n| n.width > 0.5 && n.height > 0.5);
        notches.top_left = clean(notches.top_left);
        notches.top_right = clean(notches.top_right);
        notches.bottom_left = clean(notches.bottom_left);
        notches.bottom_right = clean(notches.bottom_right);

        // An edge whose notches do not fit turns to frame, as deep as the
        // tallest of them, so what stands in them keeps its backing.
        let collapse = |pair: [&mut Option<Notch>; 2]| {
            let heights = pair.into_iter().filter_map(|n| n.take()).map(|n| n.height);
            heights.fold(0.0_f32, f32::max)
        };
        // Too narrow for an edge's notches and usable glass beside them.
        let crowded = |pair: [Option<Notch>; 2]| {
            let corners = pair.map(|n| n.map_or(r_open, |n| n.width + r_in));
            pair.iter().any(Option::is_some)
                && width < corners.iter().sum::<f32>() + MIN_OPENING_BESIDE
        };
        let n = &mut notches;
        let (mut top_inset, mut bottom_inset) = (0.0_f32, 0.0_f32);
        if crowded([n.top_left, n.top_right]) {
            top_inset = collapse([&mut n.top_left, &mut n.top_right]);
        }
        if crowded([n.bottom_left, n.bottom_right]) {
            bottom_inset = collapse([&mut n.bottom_left, &mut n.bottom_right]);
        }

        // Too short for what stands above and below each other: the bottom
        // edge collapses, then the top one.
        let overlap = |n: &Notches, insets: f32| {
            let corner = |n: Option<Notch>| n.map_or(r_open, |n| n.height + r_in);
            let side = |top, bottom| corner(top) + corner(bottom) > height - insets;
            side(n.top_left, n.bottom_left) || side(n.top_right, n.bottom_right)
        };
        if overlap(n, top_inset + bottom_inset) {
            bottom_inset += collapse([&mut n.bottom_left, &mut n.bottom_right]);
        }
        if overlap(n, top_inset + bottom_inset) {
            top_inset += collapse([&mut n.top_left, &mut n.top_right]);
        }

        let primitives = build_primitives(width, height, top_inset, bottom_inset, radii, notches);
        Self {
            width,
            height,
            top_inset,
            bottom_inset,
            notches,
            radii,
            primitives,
        }
    }

    /// The glass opening's vertical span `[top, bottom]` in slot coordinates.
    pub fn opening_y(&self) -> (f32, f32) {
        let top = self.top_inset.min(self.height);
        let bottom = (self.height - self.bottom_inset).max(top);
        (top, bottom)
    }

    /// True if `(x, y)` lies inside the glass opening (not in the solid frame
    /// or inside any corner notch).
    #[inline]
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let (y0, y1) = self.opening_y();
        let w = self.width;
        let h = y1 - y0;
        if x < 0.0 || x > w || y < y0 || y > y1 || w <= 0.0 || h <= 0.0 {
            return false;
        }
        let ly = y - y0;
        let r = self.radii.opening.max(0.0).min(w * 0.5).min(h * 0.5);

        // Top-left corner
        if !corner_contains(x, ly, r, self.notches.top_left, self.radii) {
            return false;
        }
        // Top-right corner
        if !corner_contains(w - x, ly, r, self.notches.top_right, self.radii) {
            return false;
        }
        // Bottom-left corner
        if !corner_contains(x, h - ly, r, self.notches.bottom_left, self.radii) {
            return false;
        }
        // Bottom-right corner
        if !corner_contains(w - x, h - ly, r, self.notches.bottom_right, self.radii) {
            return false;
        }
        true
    }

    /// Exact Euclidean signed distance to the opening boundary in CSS pixels:
    /// negative inside the glass opening, positive outside (solid frame).
    #[inline]
    pub fn sdf(&self, x: f32, y: f32) -> f32 {
        let mut d = f32::INFINITY;
        for p in &self.primitives {
            d = d.min(p.distance(x, y));
        }
        if self.contains(x, y) {
            -d
        } else {
            d
        }
    }
}

/// Checks whether local corner point `(lx, ly)` (measured inward from one
/// corner of the opening's bounding box) lies inside the opening.
#[inline]
fn corner_contains(
    lx: f32,
    ly: f32,
    r_open: f32,
    notch: Option<Notch>,
    radii: OpeningRadii,
) -> bool {
    match notch {
        None => {
            if lx < r_open && ly < r_open {
                let dx = r_open - lx;
                let dy = r_open - ly;
                dx * dx + dy * dy <= r_open * r_open
            } else {
                true
            }
        }
        Some(n) => {
            let c = clamp_notch(n, radii);
            if lx < c.w && ly < c.h {
                // Inside the notch rectangle unless past its convex outer corner arc.
                if lx > c.w - c.r_out && ly > c.h - c.r_out {
                    let dx = lx - (c.w - c.r_out);
                    let dy = ly - (c.h - c.r_out);
                    dx * dx + dy * dy > c.r_out * c.r_out
                } else {
                    false
                }
            } else if lx < c.r_in && ly >= c.h && ly < c.h + c.r_in {
                // Concave fillet meeting the vertical wall below the notch.
                let dx = c.r_in - lx;
                let dy = (c.h + c.r_in) - ly;
                dx * dx + dy * dy <= c.r_in * c.r_in
            } else if ly < c.r_in && lx >= c.w && lx < c.w + c.r_in {
                // Concave fillet meeting the horizontal wall beside the notch.
                let dx = (c.w + c.r_in) - lx;
                let dy = c.r_in - ly;
                dx * dx + dy * dy <= c.r_in * c.r_in
            } else {
                true
            }
        }
    }
}

fn build_primitives(
    width: f32,
    height: f32,
    top_inset: f32,
    bottom_inset: f32,
    radii: OpeningRadii,
    notches: Notches,
) -> Vec<Primitive> {
    let y0 = top_inset.min(height);
    let y1 = (height - bottom_inset).max(y0);
    let h = y1 - y0;
    if width <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let r = radii.opening.max(0.0).min(width * 0.5).min(h * 0.5);
    let mut out = Vec::with_capacity(20);

    // Top-left corner extent along top and left edges
    let (tl_top_x, tl_left_y) = match notches.top_left {
        None => {
            if r > 0.0 {
                out.push(Primitive::Arc {
                    cx: r,
                    cy: y0 + r,
                    r,
                    sx: -1.0,
                    sy: -1.0,
                });
            }
            (r, y0 + r)
        }
        Some(n) => {
            let c = clamp_notch(n, radii);
            if c.r_in > 0.0 {
                out.push(Primitive::Arc {
                    cx: c.r_in,
                    cy: y0 + c.h + c.r_in,
                    r: c.r_in,
                    sx: -1.0,
                    sy: -1.0,
                });
            }
            if c.w - c.r_out > c.r_in {
                out.push(Primitive::HSeg {
                    y: y0 + c.h,
                    x0: c.r_in,
                    x1: c.w - c.r_out,
                });
            }
            if c.r_out > 0.0 {
                out.push(Primitive::Arc {
                    cx: c.w - c.r_out,
                    cy: y0 + c.h - c.r_out,
                    r: c.r_out,
                    sx: 1.0,
                    sy: 1.0,
                });
            }
            if c.h - c.r_out > c.r_in {
                out.push(Primitive::VSeg {
                    x: c.w,
                    y0: y0 + c.r_in,
                    y1: y0 + c.h - c.r_out,
                });
            }
            if c.r_in > 0.0 {
                out.push(Primitive::Arc {
                    cx: c.w + c.r_in,
                    cy: y0 + c.r_in,
                    r: c.r_in,
                    sx: -1.0,
                    sy: -1.0,
                });
            }
            (c.w + c.r_in, y0 + c.h + c.r_in)
        }
    };

    // Top-right corner
    let (tr_top_x, tr_right_y) = match notches.top_right {
        None => {
            if r > 0.0 {
                out.push(Primitive::Arc {
                    cx: width - r,
                    cy: y0 + r,
                    r,
                    sx: 1.0,
                    sy: -1.0,
                });
            }
            (width - r, y0 + r)
        }
        Some(n) => {
            let c = clamp_notch(n, radii);
            if c.r_in > 0.0 {
                out.push(Primitive::Arc {
                    cx: width - c.r_in,
                    cy: y0 + c.h + c.r_in,
                    r: c.r_in,
                    sx: 1.0,
                    sy: -1.0,
                });
            }
            if c.w - c.r_out > c.r_in {
                out.push(Primitive::HSeg {
                    y: y0 + c.h,
                    x0: width - c.w + c.r_out,
                    x1: width - c.r_in,
                });
            }
            if c.r_out > 0.0 {
                out.push(Primitive::Arc {
                    cx: width - c.w + c.r_out,
                    cy: y0 + c.h - c.r_out,
                    r: c.r_out,
                    sx: -1.0,
                    sy: 1.0,
                });
            }
            if c.h - c.r_out > c.r_in {
                out.push(Primitive::VSeg {
                    x: width - c.w,
                    y0: y0 + c.r_in,
                    y1: y0 + c.h - c.r_out,
                });
            }
            if c.r_in > 0.0 {
                out.push(Primitive::Arc {
                    cx: width - c.w - c.r_in,
                    cy: y0 + c.r_in,
                    r: c.r_in,
                    sx: 1.0,
                    sy: -1.0,
                });
            }
            (width - c.w - c.r_in, y0 + c.h + c.r_in)
        }
    };

    // Bottom-left corner
    let (bl_bot_x, bl_left_y) = match notches.bottom_left {
        None => {
            if r > 0.0 {
                out.push(Primitive::Arc {
                    cx: r,
                    cy: y1 - r,
                    r,
                    sx: -1.0,
                    sy: 1.0,
                });
            }
            (r, y1 - r)
        }
        Some(n) => {
            let c = clamp_notch(n, radii);
            if c.r_in > 0.0 {
                out.push(Primitive::Arc {
                    cx: c.r_in,
                    cy: y1 - c.h - c.r_in,
                    r: c.r_in,
                    sx: -1.0,
                    sy: 1.0,
                });
            }
            if c.w - c.r_out > c.r_in {
                out.push(Primitive::HSeg {
                    y: y1 - c.h,
                    x0: c.r_in,
                    x1: c.w - c.r_out,
                });
            }
            if c.r_out > 0.0 {
                out.push(Primitive::Arc {
                    cx: c.w - c.r_out,
                    cy: y1 - c.h + c.r_out,
                    r: c.r_out,
                    sx: 1.0,
                    sy: -1.0,
                });
            }
            if c.h - c.r_out > c.r_in {
                out.push(Primitive::VSeg {
                    x: c.w,
                    y0: y1 - c.h + c.r_out,
                    y1: y1 - c.r_in,
                });
            }
            if c.r_in > 0.0 {
                out.push(Primitive::Arc {
                    cx: c.w + c.r_in,
                    cy: y1 - c.r_in,
                    r: c.r_in,
                    sx: -1.0,
                    sy: 1.0,
                });
            }
            (c.w + c.r_in, y1 - c.h - c.r_in)
        }
    };

    // Bottom-right corner
    let (br_bot_x, br_right_y) = match notches.bottom_right {
        None => {
            if r > 0.0 {
                out.push(Primitive::Arc {
                    cx: width - r,
                    cy: y1 - r,
                    r,
                    sx: 1.0,
                    sy: 1.0,
                });
            }
            (width - r, y1 - r)
        }
        Some(n) => {
            let c = clamp_notch(n, radii);
            if c.r_in > 0.0 {
                out.push(Primitive::Arc {
                    cx: width - c.r_in,
                    cy: y1 - c.h - c.r_in,
                    r: c.r_in,
                    sx: 1.0,
                    sy: 1.0,
                });
            }
            if c.w - c.r_out > c.r_in {
                out.push(Primitive::HSeg {
                    y: y1 - c.h,
                    x0: width - c.w + c.r_out,
                    x1: width - c.r_in,
                });
            }
            if c.r_out > 0.0 {
                out.push(Primitive::Arc {
                    cx: width - c.w + c.r_out,
                    cy: y1 - c.h + c.r_out,
                    r: c.r_out,
                    sx: -1.0,
                    sy: -1.0,
                });
            }
            if c.h - c.r_out > c.r_in {
                out.push(Primitive::VSeg {
                    x: width - c.w,
                    y0: y1 - c.h + c.r_out,
                    y1: y1 - c.r_in,
                });
            }
            if c.r_in > 0.0 {
                out.push(Primitive::Arc {
                    cx: width - c.w - c.r_in,
                    cy: y1 - c.r_in,
                    r: c.r_in,
                    sx: 1.0,
                    sy: 1.0,
                });
            }
            (width - c.w - c.r_in, y1 - c.h - c.r_in)
        }
    };

    // Straight outer edges connecting the four corners
    if tr_top_x > tl_top_x {
        out.push(Primitive::HSeg {
            y: y0,
            x0: tl_top_x,
            x1: tr_top_x,
        });
    }
    if br_bot_x > bl_bot_x {
        out.push(Primitive::HSeg {
            y: y1,
            x0: bl_bot_x,
            x1: br_bot_x,
        });
    }
    if bl_left_y > tl_left_y {
        out.push(Primitive::VSeg {
            x: 0.0,
            y0: tl_left_y,
            y1: bl_left_y,
        });
    }
    if br_right_y > tr_right_y {
        out.push(Primitive::VSeg {
            x: width,
            y0: tr_right_y,
            y1: br_right_y,
        });
    }

    out
}

/// Corner extent `(w, h)` needed to capture a corner's curves and inner shadow
/// completely in CSS pixels.
pub fn corner_piece_size(notch: Option<Notch>, radii: OpeningRadii, reach: f32) -> (f32, f32) {
    match notch {
        None => {
            let s = (radii.opening.max(0.0) + reach).ceil().max(1.0);
            (s, s)
        }
        Some(n) => {
            let c = clamp_notch(n, radii);
            let w = (c.w + c.r_in + reach).ceil().max(1.0);
            let h = (c.h + c.r_in + reach).ceil().max(1.0);
            (w, h)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RADII: OpeningRadii = OpeningRadii {
        opening: 16.0,
        notch_outer: 12.0,
        notch_inner: 15.0,
    };

    #[test]
    fn plain_opening_sdf_matches_rounded_rect_corners() {
        let o = ResolvedOpening::resolve(400.0, 300.0, RADII, Notches::default());
        assert_eq!(o.top_inset, 0.0);
        assert_eq!(o.bottom_inset, 0.0);
        // Centre is well inside.
        assert!(o.contains(200.0, 150.0));
        assert!((o.sdf(200.0, 150.0) + 150.0).abs() < 0.01);
        // Very corner (0, 0) is outside the rounded corner by (sqrt(2) - 1) * 16.
        assert!(!o.contains(0.5, 0.5));
        let expected_corner = (2.0_f32.sqrt() - 1.0) * 16.0;
        assert!((o.sdf(0.0, 0.0) - expected_corner).abs() < 0.05);
        // Straight top edge midpoint has sdf = 0.
        assert!(o.sdf(200.0, 0.0).abs() < 0.01);
    }

    #[test]
    fn top_left_notch_carves_corner_with_smooth_inner_and_outer_curves() {
        let notches = Notches {
            top_left: Some(Notch::new(180.0, 38.0)),
            ..Default::default()
        };
        let o = ResolvedOpening::resolve(600.0, 400.0, RADII, notches);
        assert_eq!(o.top_inset, 0.0);
        assert!(o.notches.top_left.is_some());
        // Inside the notch rectangle is solid frame (outside opening).
        assert!(!o.contains(50.0, 20.0));
        // Just past the notch's convex outer corner (180, 38) is inside the opening.
        assert!(o.contains(179.0, 37.0));
        // To the right of the notch at the top is open glass.
        assert!(o.contains(220.0, 10.0));
        // Directly below the notch is open glass.
        assert!(o.contains(50.0, 60.0));
        // Concave fillet at (0, 38) is solid frame (rounded into opening).
        assert!(!o.contains(1.0, 39.0));
        // Concave fillet at (180, 0) is solid frame.
        assert!(!o.contains(181.0, 1.0));
    }

    #[test]
    fn short_pane_drops_notch_that_would_collide_with_opposite_corner() {
        let notches = Notches {
            top_left: Some(Notch::new(180.0, 38.0)),
            ..Default::default()
        };
        // 38 + 15 + 16 = 69px needed vertically; 60px must drop the notch so its
        // concave fillet never crosses the bottom-left rounded corner.
        let short = ResolvedOpening::resolve(600.0, 60.0, RADII, notches);
        assert!(short.notches.top_left.is_none());
        // What stood in it keeps the frame behind it.
        assert_eq!((short.top_inset, short.bottom_inset), (38.0, 0.0));
        let tall = ResolvedOpening::resolve(600.0, 80.0, RADII, notches);
        assert!(tall.notches.top_left.is_some());
    }

    #[test]
    fn narrow_pane_collapses_notches_instead_of_overlapping() {
        // Two top notches that don't leave enough room side by side collapse.
        let notches = Notches {
            top_left: Some(Notch::new(180.0, 38.0)),
            top_right: Some(Notch::new(110.0, 38.0)),
            bottom_right: Some(Notch::new(220.0, 32.0)),
            ..Default::default()
        };
        let narrow = ResolvedOpening::resolve(260.0, 400.0, RADII, notches);
        assert_eq!(narrow.top_inset, 38.0);
        assert!(narrow.notches.top_left.is_none());
        assert!(narrow.notches.top_right.is_none());
        assert_eq!(narrow.bottom_inset, 32.0);
        assert!(narrow.notches.bottom_right.is_none());
        // Opening starts cleanly below the collapsed top band.
        assert!(!narrow.contains(130.0, 20.0));
        assert!(narrow.contains(130.0, 60.0));
        assert!(!narrow.contains(130.0, 390.0));
    }

    #[test]
    fn nine_slice_plan_splits_wide_opening_and_falls_back_on_tiny() {
        let paint = OpeningPaint {
            frame: Rgba(240, 244, 248, 255),
            edge: Rgba(255, 255, 255, 220),
            edge_width: 1.5,
            shadow: Rgba(20, 30, 50, 40),
            shadow_blur: 10.0,
            shadow_dy: 2.0,
        };
        let notches = Notches {
            top_left: Some(Notch::new(180.0, 38.0)),
            bottom_right: Some(Notch::new(220.0, 32.0)),
            ..Default::default()
        };
        let wide = ResolvedOpening::resolve(800.0, 500.0, RADII, notches);
        assert!(matches!(
            plan_slices(&wide, &paint, 2.0),
            SlicePlan::NineSlice { .. }
        ));

        let tiny = ResolvedOpening::resolve(60.0, 50.0, RADII, Notches::default());
        assert!(matches!(
            plan_slices(&tiny, &paint, 2.0),
            SlicePlan::Full(_)
        ));
    }

    /// A zoomed window's pieces still land on whole device pixels, or the edge
    /// line steps where a corner meets a straight run.
    #[test]
    fn slices_are_whole_device_pixels_at_a_fractional_scale() {
        let paint = OpeningPaint {
            frame: Rgba(240, 244, 248, 255),
            edge: Rgba(255, 255, 255, 220),
            edge_width: 1.5,
            shadow: Rgba(20, 30, 50, 40),
            shadow_blur: 10.0,
            shadow_dy: 2.0,
        };
        for scale in [1.1_f32, 1.25, 1.4, 2.8] {
            let (w, h) = (900.0 / scale, 700.0 / scale);
            let o = ResolvedOpening::resolve(w, h, RADII, Notches::default());
            let SlicePlan::NineSlice { tl, tr, bl, br, .. } = plan_slices(&o, &paint, scale) else {
                panic!("{scale}: wide enough for slices");
            };
            for v in [tl, tr, bl, br].iter().flat_map(|r| [r.x, r.y, r.w, r.h]) {
                let device = v * scale;
                assert!((device - device.round()).abs() < 0.01, "{scale}: {device}");
            }
        }
    }

    #[test]
    fn a_grip_bulge_reaches_only_into_the_sides_it_may() {
        let paint = OpeningPaint {
            frame: Rgba(240, 244, 248, 255),
            edge: Rgba(255, 255, 255, 200),
            edge_width: 1.5,
            shadow: Rgba(20, 30, 50, 40),
            shadow_blur: 10.0,
            shadow_dy: 2.0,
        };
        let bulge = GripBulge {
            gutter: 16.0,
            rise: 8.0,
            len: 76.0,
            shoulder: 14.0,
            sides: [true, false],
        };
        let px = rasterize_grip_bulge(&bulge, &paint, 1.0);
        let mid = px.width / 2;
        // Level with the grip, the frame covers `rise` of the left opening,
        // then its edge line; the right opening is untouched.
        assert_eq!(px.at(mid - 8 - 4, 38), paint.frame);
        assert_eq!(px.at(mid - 8 - 9, 38), paint.edge);
        assert_eq!(px.at(mid + 8 + 4, 38).3, 0);
        // The ends meet the straight edge: nothing of the frame is left.
        assert_eq!(px.at(mid - 8 - 4, 0).3, 0);
        // The gutter is the frame's own.
        assert_eq!(px.at(mid, 38).3, 0);
    }

    #[test]
    fn tab_strip_first_tab_forms_window_corner_and_tight_strip_is_clear_after_plus() {
        let paint = TabStripPaint {
            frame: Rgba(235, 240, 246, 255),
            strip: Rgba(180, 200, 220, 180),
            edge: Rgba(255, 255, 255, 255),
            edge_width: 1.5,
        };
        // First tab active, tight strip ending at x = 320 in a 600px window.
        let shape = TabStripShape {
            width: 600.0,
            base: 38.0,
            tab_raise: 5.0,
            window_radius: 22.0,
            surface_radius: 16.0,
            active_tab: Some((0.0, 130.0)),
            first_tab_active: true,
            tab_radius: 14.0,
            tab_fillet: 16.0,
            left_inset: 0.0,
            strip_end_x: Some(320.0),
        };
        let px = rasterize_tab_strip(&shape, &paint, 1.0);
        // Active tab interior is solid frame.
        assert_eq!(px.at(60, 20), paint.frame);
        // Active tab's base is open: no edge line crosses it.
        assert_eq!(px.at(60, 37), paint.frame);
        assert_eq!(px.at(60, 40).3, 0);
        // Inactive tab area inside strip is glass strip tint.
        assert_eq!(px.at(200, 20), paint.strip);
        // Past the tight strip's curved right end is transparent (desktop shows).
        assert_eq!(px.at(450, 20), Rgba(0, 0, 0, 0));
        // Below the strip the raster leaves the frame, and the openings in it,
        // alone.
        assert!(shape.in_frame(450.0, 44.0));
        assert_eq!(px.at(450, 44).3, 0);
    }

    #[test]
    fn tab_strip_second_tab_wraps_left_corner_and_has_both_feet() {
        let shape = TabStripShape {
            width: 600.0,
            base: 38.0,
            tab_raise: 5.0,
            window_radius: 22.0,
            surface_radius: 16.0,
            active_tab: Some((120.0, 250.0)),
            first_tab_active: false,
            tab_radius: 14.0,
            tab_fillet: 16.0,
            left_inset: 0.0,
            strip_end_x: None,
        };
        // First tab's area is glass strip, not frame.
        assert!(!shape.in_frame(50.0, 20.0));
        assert!(shape.in_strip_outer(50.0, 20.0));
        // Below base at x=1, y=base+1 is in the left wrap pocket (glass strip, not frame).
        assert!(!shape.in_frame(1.0, 39.0));
        assert!(shape.in_strip_outer(1.0, 39.0));
        // Both feet of the active tab are inside the frame near the base.
        assert!(shape.in_frame(118.0, 37.0));
        assert!(shape.in_frame(252.0, 37.0));
    }

    /// On macOS an open first tab and the block behind the traffic lights are
    /// one piece of frame, with no cleft where they meet.
    #[test]
    fn the_traffic_lights_block_joins_an_open_first_tab() {
        let shape = TabStripShape {
            width: 600.0,
            base: 38.0,
            tab_raise: 5.0,
            window_radius: 12.0,
            surface_radius: 16.0,
            active_tab: Some((78.0, 250.0)),
            first_tab_active: true,
            tab_radius: 14.0,
            tab_fillet: 16.0,
            left_inset: 78.0,
            strip_end_x: None,
        };
        for x in 20..230 {
            assert!(shape.in_frame(x as f32, 1.0), "{x}");
        }
        assert!(!shape.in_frame(0.5, 0.5), "the window's corner");
    }

    #[test]
    fn a_scrolled_strip_shows_only_the_part_of_a_tab_inside_it() {
        let view = (40.0, 400.0);
        assert_eq!(tab_in_view((60.0, 190.0), view), Some((60.0, 190.0)));
        assert_eq!(tab_in_view((350.0, 480.0), view), Some((350.0, 400.0)));
        assert_eq!(tab_in_view((-50.0, 80.0), view), Some((40.0, 80.0)));
        assert_eq!(tab_in_view((410.0, 540.0), view), None);
        assert_eq!(tab_in_view((-100.0, 30.0), view), None);
    }
}

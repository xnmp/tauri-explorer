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

use crate::domain::island_seam::Pixels;
use crate::domain::theme::Rgba;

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

        // Collapse top edge if notches cannot sit side-by-side with usable glass.
        let mut top_inset = 0.0_f32;
        match (notches.top_left, notches.top_right) {
            (Some(tl), Some(tr)) => {
                let need = tl.width + tr.width + 2.0 * r_in + MIN_OPENING_BESIDE;
                if width < need {
                    top_inset = tl.height.max(tr.height);
                    notches.top_left = None;
                    notches.top_right = None;
                }
            }
            (Some(tl), None) => {
                let need = tl.width + r_in + r_open + MIN_OPENING_BESIDE;
                if width < need {
                    top_inset = tl.height;
                    notches.top_left = None;
                }
            }
            (None, Some(tr)) => {
                let need = tr.width + r_in + r_open + MIN_OPENING_BESIDE;
                if width < need {
                    top_inset = tr.height;
                    notches.top_right = None;
                }
            }
            (None, None) => {}
        }

        // Collapse bottom edge under the same rule.
        let mut bottom_inset = 0.0_f32;
        match (notches.bottom_left, notches.bottom_right) {
            (Some(bl), Some(br)) => {
                let need = bl.width + br.width + 2.0 * r_in + MIN_OPENING_BESIDE;
                if width < need {
                    bottom_inset = bl.height.max(br.height);
                    notches.bottom_left = None;
                    notches.bottom_right = None;
                }
            }
            (Some(bl), None) => {
                let need = bl.width + r_in + r_open + MIN_OPENING_BESIDE;
                if width < need {
                    bottom_inset = bl.height;
                    notches.bottom_left = None;
                }
            }
            (None, Some(br)) => {
                let need = br.width + r_in + r_open + MIN_OPENING_BESIDE;
                if width < need {
                    bottom_inset = br.height;
                    notches.bottom_right = None;
                }
            }
            (None, None) => {}
        }

        // Guard against vertical overlap on both sides: every corner needs
        // either `notch.height + r_in` (notched) or `r_open` (un-notched).
        let open_h = (height - top_inset - bottom_inset).max(0.0);
        let corner_v = |n: Option<Notch>| n.map_or(r_open, |n| n.height + r_in);
        if corner_v(notches.top_left) + corner_v(notches.bottom_left) > open_h {
            notches.bottom_left = None;
            if corner_v(notches.top_left) + r_open > open_h {
                notches.top_left = None;
            }
        }
        if corner_v(notches.top_right) + corner_v(notches.bottom_right) > open_h {
            notches.bottom_right = None;
            if corner_v(notches.top_right) + r_open > open_h {
                notches.top_right = None;
            }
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

/// One piece of a 9-slice decomposition of an opening overlay (in CSS pixels
/// relative to the opening's top-left `(0, y0)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// How an opening overlay is decomposed for cached painting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SlicePlan {
    /// Four independent corner/notch pieces + four 1px straight-edge strips
    /// stretched across the runs between them.
    NineSlice {
        tl: SliceRect,
        tr: SliceRect,
        bl: SliceRect,
        br: SliceRect,
        top: Option<SliceRect>,
        bottom: Option<SliceRect>,
        left: Option<SliceRect>,
        right: Option<SliceRect>,
        reach: f32,
    },
    /// Opening is too small for non-overlapping corner pieces: rasterise whole.
    Full(SliceRect),
}

/// Plans the 9-slice (or full fallback) decomposition for `opening`, in pieces
/// of whole device pixels at `scale` device pixels per CSS pixel.
pub fn plan_slices(opening: &ResolvedOpening, paint: &OpeningPaint, scale: f32) -> SlicePlan {
    let (y0, y1) = opening.opening_y();
    let w = opening.width;
    let h = y1 - y0;
    let whole = |css: f32| (css * scale - 0.01).ceil() / scale;
    let reach = whole(paint.interior_reach().max(2.0));
    let piece = |notch| {
        let (w, h) = corner_piece_size(notch, opening.radii, reach);
        (whole(w), whole(h))
    };
    let (tl_w, tl_h) = piece(opening.notches.top_left);
    let (tr_w, tr_h) = piece(opening.notches.top_right);
    let (bl_w, bl_h) = piece(opening.notches.bottom_left);
    let (br_w, br_h) = piece(opening.notches.bottom_right);

    let top_overlap = tl_w + tr_w > w;
    let bot_overlap = bl_w + br_w > w;
    let left_overlap = tl_h + bl_h > h;
    let right_overlap = tr_h + br_h > h;

    if top_overlap || bot_overlap || left_overlap || right_overlap {
        return SlicePlan::Full(SliceRect {
            x: 0.0,
            y: y0,
            w,
            h,
        });
    }

    let tl = SliceRect {
        x: 0.0,
        y: y0,
        w: tl_w,
        h: tl_h,
    };
    let tr = SliceRect {
        x: w - tr_w,
        y: y0,
        w: tr_w,
        h: tr_h,
    };
    let bl = SliceRect {
        x: 0.0,
        y: y1 - bl_h,
        w: bl_w,
        h: bl_h,
    };
    let br = SliceRect {
        x: w - br_w,
        y: y1 - br_h,
        w: br_w,
        h: br_h,
    };

    let top = (tr.x > tl.w).then_some(SliceRect {
        x: tl.w,
        y: y0,
        w: tr.x - tl.w,
        h: reach,
    });
    let bottom = (br.x > bl.w).then_some(SliceRect {
        x: bl.w,
        y: y1 - reach,
        w: br.x - bl.w,
        h: reach,
    });
    let left = (bl.y > y0 + tl.h).then_some(SliceRect {
        x: 0.0,
        y: y0 + tl.h,
        w: reach,
        h: bl.y - (y0 + tl.h),
    });
    let right = (br.y > y0 + tr.h).then_some(SliceRect {
        x: w - reach,
        y: y0 + tr.h,
        w: reach,
        h: br.y - (y0 + tr.h),
    });

    SlicePlan::NineSlice {
        tl,
        tr,
        bl,
        br,
        top,
        bottom,
        left,
        right,
        reach,
    }
}

/// The frame's bulge into the openings beside a split divider, round its grip.
/// Drawn along `y`, across `x`, centred on the gutter; the openings' own
/// straight edges are already painted under it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GripBulge {
    /// The gutter between the two openings.
    pub gutter: f32,
    /// How far the frame reaches into an opening.
    pub rise: f32,
    /// Length along the divider, its two sloped shoulders included.
    pub len: f32,
    pub shoulder: f32,
    /// Which sides have one unbroken opening edge to reach into.
    pub sides: [bool; 2],
}

impl GripBulge {
    /// The bulge's height and slope `y` along its length.
    fn profile(&self, y: f32) -> (f32, f32) {
        let shoulder = self.shoulder.max(0.01);
        let (along, sign) = if y <= self.len * 0.5 {
            (y, 1.0)
        } else {
            (self.len - y, -1.0)
        };
        let t = (along / shoulder).clamp(0.0, 1.0);
        let height = self.rise * t * t * (3.0 - 2.0 * t);
        let slope = sign * self.rise * 6.0 * t * (1.0 - t) / shoulder;
        (height, slope)
    }

    /// The raster's size across the divider.
    pub fn across(&self, paint: &OpeningPaint) -> f32 {
        self.gutter + 2.0 * (self.rise + paint.interior_reach())
    }
}

/// Rasterises a divider's bulge: frame, edge line, and the part of the inner
/// shadow the straight edge under it has not already drawn.
pub fn rasterize_grip_bulge(bulge: &GripBulge, paint: &OpeningPaint, scale: f32) -> Pixels {
    let scale = scale.max(0.01);
    let across = bulge.across(paint);
    let width = (across * scale).round().max(1.0) as u32;
    let height = (bulge.len * scale).round().max(1.0) as u32;
    let step = 1.0 / (scale * SS as f32);
    let total = (SS * SS) as f32;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for py in 0..height {
        for px in 0..width {
            let mut sum = [0.0_f32; 4];
            for s in 0..SS * SS {
                let x = (px as usize * SS + s % SS) as f32 * step + step * 0.5;
                let y = (py as usize * SS + s / SS) as f32 * step + step * 0.5;
                let x = x - width as f32 / scale * 0.5;
                // Into the opening from its straight edge.
                let inward = x.abs() - bulge.gutter * 0.5;
                // A little of the gutter too: its edge can be a pixel off this
                // raster's.
                if inward < -2.0 || !bulge.sides[usize::from(x > 0.0)] {
                    continue;
                }
                let (rise, slope) = bulge.profile(y);
                let d = (inward - rise) / slope.hypot(1.0);
                let under_edge = inward < paint.edge_width;
                let (c, a) = if d < 0.0 && rise > paint.edge_width {
                    (paint.frame, paint.frame.3 as f32 / 255.0)
                } else if under_edge {
                    continue;
                } else if d < paint.edge_width {
                    (paint.edge, paint.edge.3 as f32 / 255.0)
                } else {
                    let drawn = paint.shadow_alpha(inward);
                    let wanted = paint.shadow_alpha(d);
                    (paint.shadow, (wanted - drawn) / (1.0 - drawn).max(0.01))
                };
                sum[0] += c.0 as f32 * a;
                sum[1] += c.1 as f32 * a;
                sum[2] += c.2 as f32 * a;
                sum[3] += a;
            }
            let a = sum[3].max(1e-6);
            rgba.extend([
                (sum[0] / a).round() as u8,
                (sum[1] / a).round() as u8,
                (sum[2] / a).round() as u8,
                (sum[3] / total * 255.0).round() as u8,
            ]);
        }
    }
    Pixels {
        width,
        height,
        rgba,
    }
}

/// Geometry of the Frame layout's glass tab strip along the top of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabStripShape {
    /// Full window width in CSS pixels.
    pub width: f32,
    /// Total height of the title row (top of window to top of frame body).
    pub base: f32,
    /// How far the active tab rises above the glass strip's top edge.
    pub tab_raise: f32,
    /// Outer window top corner radius.
    pub window_radius: f32,
    /// Top corner radius of the solid frame under the glass strip (where the
    /// strip wraps down around the frame's corner to the window's side).
    pub surface_radius: f32,
    /// Active tab `[left, right]` in CSS pixels, if visible.
    pub active_tab: Option<(f32, f32)>,
    /// True when the first tab is active (forms the window's top-left corner
    /// when `left_inset == 0`, or joins the traffic-light frame with no left foot).
    pub first_tab_active: bool,
    /// Top corner radius of the active tab.
    pub tab_radius: f32,
    /// Concave foot radius joining the active tab to the solid frame below.
    pub tab_fillet: f32,
    /// Leading solid-frame inset (macOS integrated title bar traffic lights).
    pub left_inset: f32,
    /// Where a tight glass strip ends (just after `+` when window controls are
    /// off and the window is translucent). `None` runs full width.
    pub strip_end_x: Option<f32>,
}

/// Colours for the Frame tab strip raster.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabStripPaint {
    /// Solid frame colour (active tab, frame corners, macOS left inset).
    pub frame: Rgba,
    /// Glass strip tint behind inactive tabs.
    pub strip: Rgba,
    /// Rim edge line along the strip-to-frame join and up around the active tab.
    pub edge: Rgba,
    /// Rim edge line thickness in CSS pixels.
    pub edge_width: f32,
}

impl TabStripShape {
    /// Total raster height: `base` plus enough room below it for the frame's
    /// rounded top corners (`surface_radius` when wrapped by the strip, or
    /// `window_radius` when a tight strip ends early).
    pub fn raster_height(&self) -> f32 {
        let below = if self.strip_end_x.is_some() {
            self.surface_radius.max(self.window_radius).max(0.0)
        } else {
            self.surface_radius.max(0.0)
        };
        self.base + below
    }

    /// True if `(x, y)` lies inside the solid window frame (including the
    /// active tab and its curved feet, the macOS traffic-light left block, and
    /// the main frame body below `base`).
    #[inline]
    pub fn in_frame(&self, x: f32, y: f32) -> bool {
        let w = self.width;
        let base = self.base;
        let sr = self.surface_radius.max(0.0).min(w * 0.5);
        let fillet = self.tab_fillet.max(0.0).min(base);
        let wr = self.window_radius.max(0.0).min(w * 0.5);

        // 1. Main frame body below `base`, with rounded top corners where the
        //    glass strip sits above them.
        if y >= base {
            // Left corner wraps down only when the glass strip reaches the left edge.
            let left_wrap = self.left_inset <= 0.0 && !self.first_tab_active;
            if left_wrap && x < sr && y < base + sr {
                let dx = sr - x;
                let dy = (base + sr) - y;
                return dx * dx + dy * dy <= sr * sr;
            }
            // Right corner wraps down when the strip reaches the right edge.
            let right_wrap = self.strip_end_x.is_none();
            if right_wrap && x > w - sr && y < base + sr {
                let dx = x - (w - sr);
                let dy = (base + sr) - y;
                return dx * dx + dy * dy <= sr * sr;
            }
            // When the strip ends early, the frame top-right corner is the
            // window's own top-right corner (rounded by `window_radius`).
            if let Some(end_x) = self.strip_end_x {
                let tr_r = wr.min((w - end_x).max(0.0));
                if x > w - tr_r && y < base + tr_r {
                    let dx = x - (w - tr_r);
                    let dy = (base + tr_r) - y;
                    return dx * dx + dy * dy <= tr_r * tr_r;
                }
            }
            return x >= 0.0 && x <= w;
        }

        // 2. macOS integrated title bar: solid frame fills the top-left corner
        //    behind the traffic lights up to `left_inset`, with a concave foot
        //    joining the glass strip to the right.
        if self.left_inset > 0.0 {
            let li = self.left_inset;
            let top = self.tab_raise.clamp(0.0, base);
            let span = (base - top).max(0.0);
            if x <= li && y >= top {
                // Window top-left corner
                let r = wr.min(li).min(span);
                if x < r && y < top + r {
                    let dx = r - x;
                    let dy = (top + r) - y;
                    return dx * dx + dy * dy <= r * r;
                }
                // If first tab is NOT active, round the top-right of the traffic-light block.
                if !self.first_tab_active {
                    let rr = self
                        .tab_radius
                        .min(li * 0.5)
                        .min((span - fillet).max(0.0))
                        .max(0.0);
                    if x > li - rr && y < top + rr {
                        let dx = x - (li - rr);
                        let dy = (top + rr) - y;
                        return dx * dx + dy * dy <= rr * rr;
                    }
                }
                return true;
            }
            // Concave foot on the right of the traffic-light block (when first tab isn't active)
            if !self.first_tab_active
                && fillet > 0.0
                && x > li
                && x <= li + fillet
                && y >= base - fillet
            {
                let dx = x - (li + fillet);
                let dy = y - (base - fillet);
                return dx * dx + dy * dy >= fillet * fillet;
            }
        }

        // 3. Active tab rising from `base` up to `y = 0`.
        if let Some((tl, tr)) = self.active_tab {
            let tl = if self.first_tab_active {
                self.left_inset.max(0.0)
            } else {
                tl
            };
            let tw = (tr - tl).max(0.0);
            if tw > 0.0 {
                let r_left = if self.first_tab_active && self.left_inset <= 0.0 {
                    wr.min(tw * 0.5).min(base)
                } else {
                    self.tab_radius.min(tw * 0.5).min((base - fillet).max(0.0))
                };
                let r_right = self.tab_radius.min(tw * 0.5).min((base - fillet).max(0.0));

                if x >= tl && x <= tr && y >= 0.0 {
                    if x < tl + r_left && y < r_left {
                        let dx = (tl + r_left) - x;
                        let dy = r_left - y;
                        return dx * dx + dy * dy <= r_left * r_left;
                    }
                    if x > tr - r_right && y < r_right {
                        let dx = x - (tr - r_right);
                        let dy = r_right - y;
                        return dx * dx + dy * dy <= r_right * r_right;
                    }
                    return true;
                }
                // Left concave foot (none when first tab is active)
                if !self.first_tab_active
                    && fillet > 0.0
                    && x >= tl - fillet
                    && x < tl
                    && y >= base - fillet
                {
                    let dx = x - (tl - fillet);
                    let dy = y - (base - fillet);
                    return dx * dx + dy * dy >= fillet * fillet;
                }
                // Right concave foot
                if fillet > 0.0 && x > tr && x <= tr + fillet && y >= base - fillet {
                    let dx = x - (tr + fillet);
                    let dy = y - (base - fillet);
                    return dx * dx + dy * dy >= fillet * fillet;
                }
            }
        }

        false
    }

    /// True if `(x, y)` lies inside the glass strip's outer silhouette (which
    /// sits behind inactive tabs, below `tab_raise`, and stops at `strip_end_x`
    /// with a curved right end when tight).
    #[inline]
    pub fn in_strip_outer(&self, x: f32, y: f32) -> bool {
        let w = self.width;
        let top = self.tab_raise.clamp(0.0, self.base);
        let base = self.base;
        let span = (base - top).max(0.0);
        let wr = self.window_radius.max(0.0).min(w * 0.5);
        let end_x = self.strip_end_x.unwrap_or(w).clamp(0.0, w);

        if x < 0.0 || x > w || y < top {
            return false;
        }
        // Below `base`, strip only occupies the wrap-around pockets outside the frame.
        if y >= base {
            return x <= end_x;
        }
        // Above `base`, strip runs from x = 0 (or left_inset) to end_x.
        let r_tl = wr.min(end_x * 0.5).min(span);
        if x < r_tl && y < top + r_tl {
            let dx = r_tl - x;
            let dy = (top + r_tl) - y;
            if dx * dx + dy * dy > r_tl * r_tl {
                return false;
            }
        }

        match self.strip_end_x {
            None => {
                // Full-width strip: window's top-right corner.
                let r_tr = wr.min(w * 0.5).min(span);
                if x > w - r_tr && y < top + r_tr {
                    let dx = x - (w - r_tr);
                    let dy = (top + r_tr) - y;
                    return dx * dx + dy * dy <= r_tr * r_tr;
                }
                true
            }
            Some(ex) => {
                // Tight strip: convex top-right corner + concave foot meeting `base`.
                let fillet = self.tab_fillet.max(0.0).min(span * 0.5);
                let r_tr = self.tab_radius.min((span - fillet).max(0.0)).min(ex * 0.5);
                if x <= ex {
                    if x > ex - r_tr && y < top + r_tr {
                        let dx = x - (ex - r_tr);
                        let dy = (top + r_tr) - y;
                        return dx * dx + dy * dy <= r_tr * r_tr;
                    }
                    true
                } else if fillet > 0.0 && x <= ex + fillet && y >= base - fillet {
                    let dx = x - (ex + fillet);
                    let dy = y - (base - fillet);
                    dx * dx + dy * dy >= fillet * fillet
                } else {
                    false
                }
            }
        }
    }

    /// True if `(x, y)` lies on the join rim line (inside the glass strip or
    /// right along the frame boundary by `edge_width`, leaving the active tab's
    /// base open).
    #[inline]
    fn on_join_edge(&self, x: f32, y: f32, edge_w: f32) -> bool {
        if !self.in_frame(x, y) {
            return false;
        }
        // Check 8-neighbourhood at distance `edge_w`: if any neighbour is NOT in
        // frame, this frame pixel lies on the exposed rim (along the strip join
        // and up around the active tab, while the active tab's base is surrounded
        // by frame pixels on all sides so it stays cleanly open!).
        let d = edge_w;
        let d7 = edge_w * 0.707_106_77;
        let dirs = [
            (0.0, -d),
            (-d, 0.0),
            (d, 0.0),
            (0.0, d),
            (-d7, -d7),
            (d7, -d7),
            (-d7, d7),
            (d7, d7),
        ];
        for (dx, dy) in dirs {
            let nx = x + dx;
            let ny = y + dy;
            // Don't stroke the outer window edges (left/right/bottom of raster).
            if nx < 0.0 || nx > self.width || ny > self.raster_height() - 0.5 {
                continue;
            }
            if !self.in_frame(nx, ny) {
                return true;
            }
        }
        false
    }
}

/// Rasterises the Frame layout's glass tab strip + rising active tab + corner
/// wraps + continuous rim edge line at `scale` device pixels per CSS pixel.
pub fn rasterize_tab_strip(shape: &TabStripShape, paint: &TabStripPaint, scale: f32) -> Pixels {
    let scale = scale.max(0.01);
    let pw = (shape.width * scale).ceil().max(1.0) as u32;
    let ph = (shape.raster_height() * scale).ceil().max(1.0) as u32;
    let inv = 1.0 / scale;
    let step = inv / SS as f32;
    let total = (SS * SS) as f32;
    let mut rgba = vec![0u8; (pw * ph * 4) as usize];

    for py in 0..ph {
        let y0 = py as f32 * inv;
        let row = (py * pw * 4) as usize;
        for px in 0..pw {
            let x0 = px as f32 * inv;
            let mut r = 0.0_f32;
            let mut g = 0.0_f32;
            let mut b = 0.0_f32;
            let mut a = 0.0_f32;

            for sy in 0..SS {
                let y = y0 + (sy as f32 + 0.5) * step;
                for sx in 0..SS {
                    let x = x0 + (sx as f32 + 0.5) * step;
                    let c = if shape.in_frame(x, y) {
                        if paint.edge_width > 0.0
                            && paint.edge.3 > 0
                            && shape.on_join_edge(x, y, paint.edge_width)
                        {
                            paint.edge.over(paint.frame)
                        } else if y >= shape.base + inv {
                            // The frame under the strip paints itself: painted
                            // again here it would cover the openings' top edge.
                            // One pixel laps over it, as `base` may fall inside
                            // a pixel.
                            Rgba(0, 0, 0, 0)
                        } else {
                            paint.frame
                        }
                    } else if shape.in_strip_outer(x, y) {
                        paint.strip
                    } else {
                        Rgba(0, 0, 0, 0)
                    };
                    let ca = c.3 as f32 / 255.0;
                    r += c.0 as f32 * ca;
                    g += c.1 as f32 * ca;
                    b += c.2 as f32 * ca;
                    a += ca;
                }
            }

            let out_a = a / total;
            if out_a > 1e-4 {
                let i = row + (px * 4) as usize;
                rgba[i] = (r / a).round().clamp(0.0, 255.0) as u8;
                rgba[i + 1] = (g / a).round().clamp(0.0, 255.0) as u8;
                rgba[i + 2] = (b / a).round().clamp(0.0, 255.0) as u8;
                rgba[i + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    Pixels {
        width: pw,
        height: ph,
        rgba,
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
}

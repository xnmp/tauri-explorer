//! The Frame layout's glass tab strip: its outline as a signed distance
//! field, and its raster.

use super::SS;
use crate::domain::island_seam::Pixels;
use crate::domain::theme::Rgba;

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

/// What a scrolled strip showing `view` shows of a tab, if anything (each a
/// left and a right edge).
pub fn tab_in_view(tab: (f32, f32), view: (f32, f32)) -> Option<(f32, f32)> {
    let (left, right) = (tab.0.max(view.0), tab.1.min(view.1));
    (left + 1.0 <= right).then_some((left, right))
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
            // An open first tab is one piece with it, as high.
            let top = match self.first_tab_active {
                true => 0.0,
                false => self.tab_raise.clamp(0.0, base),
            };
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
                let r_left = match (self.first_tab_active, self.left_inset <= 0.0) {
                    (true, true) => wr.min(tw * 0.5).min(base),
                    (true, false) => 0.0,
                    _ => self.tab_radius.min(tw * 0.5).min((base - fillet).max(0.0)),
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

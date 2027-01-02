//! The frame's bulge round a split divider's grip.

use super::{OpeningPaint, SS};
use crate::domain::island_seam::Pixels;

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

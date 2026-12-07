//! Acrylic grey compensation (#1966): cancels the neutral luminance floor
//! Windows 11 acrylic adds to dark translucent surfaces
//! (`src/lib/domain/material-compensation.ts`).
//!
//! Pure, GPUI-free domain math.

use crate::domain::theme::Rgba;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialResponse {
    /// Backdrop luminance over a black wallpaper, 0..=255.
    pub l0: f64,
    /// Share of the wallpaper's luminance the backdrop keeps.
    pub k: f64,
}

/// Measured on Windows 11 build 26200 with Transparency effects on (#1966).
pub const ACRYLIC_DARK: MaterialResponse = MaterialResponse {
    l0: 54.0,
    k: 92.0 / 255.0,
};

pub const ACRYLIC_LIGHT: MaterialResponse = MaterialResponse {
    l0: 135.0,
    k: 92.0 / 255.0,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialLayer {
    pub target: [f64; 3],
    pub alpha: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Compensation {
    pub colors: Vec<[f64; 3]>,
    pub clamped: bool,
}

/// Solves bottom-up neutral offsets for `layers` so the floor `response` adds
/// over `wallpaper_lum` cancels without shifting hue.
pub fn compensate(
    layers: &[MaterialLayer],
    response: MaterialResponse,
    wallpaper_lum: f64,
) -> Compensation {
    let mut excess = response.l0 - (1.0 - response.k) * wallpaper_lum;
    let mut clamped = false;
    let colors = layers
        .iter()
        .map(|layer| {
            if layer.alpha.is_nan() || layer.alpha <= 0.0 {
                return layer.target;
            }
            let a = layer.alpha.min(1.0);
            let ideal = ((1.0 - a) * excess) / a;
            let min_ch = layer.target[0].min(layer.target[1]).min(layer.target[2]);
            let max_ch = layer.target[0].max(layer.target[1]).max(layer.target[2]);
            let offset = min_ch.min((max_ch - 255.0).max(ideal));
            if (offset - ideal).abs() > 1e-9 {
                clamped = true;
            }
            excess = (1.0 - a) * excess - a * offset;
            [
                layer.target[0] - offset,
                layer.target[1] - offset,
                layer.target[2] - offset,
            ]
        })
        .collect();
    Compensation { colors, clamped }
}

fn layer_of(c: Rgba) -> MaterialLayer {
    MaterialLayer {
        target: [c.0 as f64, c.1 as f64, c.2 as f64],
        alpha: c.3 as f64 / 255.0,
    }
}

fn to_rgba(rgb: [f64; 3], alpha: u8) -> Rgba {
    let ch = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    Rgba(ch(rgb[0]), ch(rgb[1]), ch(rgb[2]), alpha)
}

/// Compensated `(window, island, structural)` colours under Windows 11 acrylic
/// for dark themes (#1966). Light themes return the inputs unchanged.
pub fn compensate_acrylic(
    dark: bool,
    window: Rgba,
    island: Option<Rgba>,
    structural: Option<Rgba>,
) -> (Rgba, Option<Rgba>, Option<Rgba>) {
    if !dark {
        return (window, island, structural);
    }
    let body_layer = layer_of(window);
    let body_comp = compensate(&[body_layer], ACRYLIC_DARK, 0.0).colors[0];
    let out_window = to_rgba(body_comp, window.3);
    let comp_over = |surface: Option<Rgba>| {
        surface.map(|s| {
            let res = compensate(&[body_layer, layer_of(s)], ACRYLIC_DARK, 0.0);
            to_rgba(res.colors[1], s.3)
        })
    };
    (out_window, comp_over(island), comp_over(structural))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_acrylic_shifts_channels_by_equal_neutral_offset() {
        // Dark theme body whose channel minimum clamps, so the island above
        // takes up the remaining luminance floor.
        let body = Rgba(28, 30, 38, 110);
        let island = Rgba(44, 46, 56, 150);
        let (c_body, c_island, _) = compensate_acrylic(true, body, Some(island), None);
        let dr = body.0 as i32 - c_body.0 as i32;
        let dg = body.1 as i32 - c_body.1 as i32;
        let db = body.2 as i32 - c_body.2 as i32;
        assert!(dr > 1, "body darkened by neutral offset, got {dr}");
        assert!((dg - dr).abs() <= 1 && (db - dr).abs() <= 1);
        assert_eq!(c_body.3, body.3, "alpha unchanged");
        let c_island = c_island.unwrap();
        let idr = island.0 as i32 - c_island.0 as i32;
        let idg = island.1 as i32 - c_island.1 as i32;
        let idb = island.2 as i32 - c_island.2 as i32;
        assert!(idr > 1, "island absorbs remaining floor, got {idr}");
        assert!((idg - idr).abs() <= 1 && (idb - idr).abs() <= 1);
        assert_eq!(c_island.3, island.3);

        // When the body can cancel the entire floor itself, the island keeps
        // its theme colour unchanged.
        let high_body = Rgba(70, 80, 90, 128);
        let (_, kept_island, _) = compensate_acrylic(true, high_body, Some(island), None);
        assert_eq!(kept_island, Some(island));
    }

    #[test]
    fn light_themes_are_not_compensated() {
        let body = Rgba(240, 240, 245, 38);
        let island = Rgba(255, 255, 255, 100);
        assert_eq!(
            compensate_acrylic(false, body, Some(island), None),
            (body, Some(island), None)
        );
    }
}

//! Acrylic grey compensation (#1966): cancels the neutral luminance floor
//! Windows 11 acrylic adds to dark translucent surfaces
//! (`src/lib/domain/material-compensation.ts`).
//!
//! Pure, GPUI-free domain math.

use crate::domain::theme::Rgba;

/// Luminance (0..=255) Windows 11 build 26200's dark acrylic shows over a
/// black wallpaper with Transparency effects on (#1966).
const ACRYLIC_DARK_FLOOR: f64 = 54.0;

/// Darkens `layer` by the neutral offset that cancels `excess` luminance
/// behind it without shifting its hue. Returns its colour, and the excess a
/// clamped offset leaves for the layer above.
fn darken(layer: Rgba, excess: f64) -> (Rgba, f64) {
    if layer.3 == 0 {
        return (layer, excess);
    }
    let a = layer.3 as f64 / 255.0;
    let min = layer.0.min(layer.1).min(layer.2) as f64;
    let max = layer.0.max(layer.1).max(layer.2) as f64;
    let offset = min.min((max - 255.0).max(((1.0 - a) * excess) / a));
    let ch = |v: u8| (v as f64 - offset).round().clamp(0.0, 255.0) as u8;
    (
        Rgba(ch(layer.0), ch(layer.1), ch(layer.2), layer.3),
        (1.0 - a) * excess - a * offset,
    )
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
    let (window, excess) = darken(window, ACRYLIC_DARK_FLOOR);
    let over = |surface: Option<Rgba>| surface.map(|s| darken(s, excess).0);
    (window, over(island), over(structural))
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

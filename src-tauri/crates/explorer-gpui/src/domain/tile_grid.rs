//! The Tiles grid's columns (`TilesView.svelte`): as many columns of at
//! least `gridMinWidth` as the pane's content width holds
//! (`autoFillColumns(contentWidth - TILE_GRID_PAD_X, gridMinWidth, gap)`),
//! each a `minmax(0, 1fr)` track sharing the row. The count comes from the
//! pane's width, not the scrollport's, so the scrollbar appearing never
//! reflows the grid; it narrows the tracks instead.
//!
//! Every length here is in design pixels: divide a measured width by the
//! zoom first.

use crate::domain::thumbnails::TileLayout;

/// The grid's side padding, each side (`TILE_GRID_PAD_X` / 2).
pub const PAD_X: f32 = 8.0;

/// `autoFillColumns`: CSS `repeat(auto-fill, minmax(min, 1fr))`.
pub fn auto_fill_columns(available: f32, min: f32, gap: f32) -> usize {
    if available.is_nan() || available <= 0.0 || min.is_nan() || min <= 0.0 {
        return 1;
    }
    (((available + gap) / (min + gap.max(0.0))).floor() as usize).max(1)
}

/// The column count for a pane `content_width` wide.
pub fn columns(content_width: f32, layout: &TileLayout) -> usize {
    auto_fill_columns(content_width - 2.0 * PAD_X, layout.min_width, layout.gap)
}

/// One track's width when `columns` share `row_width` (the row inside its
/// padding and scrollbar gutter).
pub fn track(row_width: f32, columns: usize, gap: f32) -> f32 {
    let c = columns.max(1) as f32;
    ((row_width - (c - 1.0) * gap) / c).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::thumbnails::{tile_layout, ThumbnailSize};

    #[test]
    fn columns_fill_the_width_with_tracks_no_narrower_than_the_minimum() {
        let layout = tile_layout(ThumbnailSize::Medium); // 108 wide, gap 6
        assert_eq!(columns(16.0 + 108.0, &layout), 1);
        assert_eq!(columns(16.0 + 2.0 * 108.0 + 6.0, &layout), 2);
        assert_eq!(columns(16.0 + 2.0 * 108.0 + 5.0, &layout), 1);
        for width in [130.0, 250.0, 333.0, 480.0, 1920.0] {
            let c = columns(width, &layout);
            let t = track(width - 2.0 * PAD_X, c, layout.gap);
            assert!(t >= layout.min_width || c == 1, "{width}: {c} x {t}");
            // One more column would be under the minimum.
            assert!(track(width - 2.0 * PAD_X, c + 1, layout.gap) < layout.min_width);
        }
    }

    #[test]
    fn degenerate_widths_still_give_one_column() {
        let layout = tile_layout(ThumbnailSize::Small);
        assert_eq!(columns(0.0, &layout), 1);
        assert_eq!(columns(-50.0, &layout), 1);
        assert_eq!(columns(f32::NAN, &layout), 1);
        assert_eq!(auto_fill_columns(500.0, 0.0, 6.0), 1);
        assert_eq!(track(10.0, 4, 6.0), 0.0);
        assert_eq!(track(100.0, 0, 6.0), 100.0);
    }
}

//! HTML preview magnification (#1352, #1361; `domain/html-preview-zoom.ts`).
//!
//! The document is laid out as a desktop page [`FIT_LAYOUT_WIDTH`] CSS
//! pixels wide, and zoom only scales its paint, like an image: Fit shows
//! that page in full (never magnifying), zooming in magnifies it and the
//! pane scrolls sideways, and zooming out past Fit widens the layout to fill
//! the pane. Re-laying the page out at `pane / scale` (browser page zoom)
//! made responsive pages reflow at every step, so zooming never revealed
//! more of them (#1361). Widths here are in the pane's design pixels.

/// Layout width Fit shows in full: a common desktop browser viewport.
pub const FIT_LAYOUT_WIDTH: f32 = 1280.0;

/// Browser-style page zoom stops.
pub const LEVELS: [f32; 15] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
];

/// Narrow docked panes need Fit below the smallest explicit stop.
pub const FIT_MIN_SCALE: f32 = 0.1;

/// A zoom choice: Fit, or a painted scale.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Zoom {
    #[default]
    Fit,
    Scale(f32),
}

/// The document's frame: its paint scale, its layout width (document CSS
/// pixels) and the width it occupies in the pane once scaled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub scale: f32,
    pub width: f32,
    pub painted_width: f32,
}

fn positive(v: f32) -> bool {
    v.is_finite() && v > 0.0
}

/// The painted scale for `zoom` in a pane `pane` wide.
pub fn scale(zoom: Zoom, pane: f32) -> f32 {
    match zoom {
        Zoom::Scale(s) if positive(s) => s.clamp(LEVELS[0], LEVELS[LEVELS.len() - 1]),
        Zoom::Scale(_) => 1.0,
        Zoom::Fit if !positive(pane) => 1.0,
        Zoom::Fit => (pane / FIT_LAYOUT_WIDTH).clamp(FIT_MIN_SCALE, 1.0),
    }
}

/// The frame: the Fit layout (the desktop width, or the whole pane when
/// wider) at every magnification, widened to fill the pane past Fit.
pub fn frame(zoom: Zoom, pane: f32) -> Frame {
    let scale = scale(zoom, pane);
    if !positive(pane) {
        return Frame {
            scale,
            width: 0.0,
            painted_width: 0.0,
        };
    }
    let width = FIT_LAYOUT_WIDTH.max(pane).max(pane / scale);
    Frame {
        scale,
        width,
        painted_width: width * scale,
    }
}

/// The next stop strictly beyond the painted scale in `direction` (+1 in,
/// -1 out), or `None` at the limit.
pub fn step(zoom: Zoom, pane: f32, direction: i32) -> Option<f32> {
    let current = scale(zoom, pane);
    // Fit scales usually fall between stops; tolerate rounding at a stop.
    const EPSILON: f32 = 1e-6;
    if direction > 0 {
        LEVELS.iter().copied().find(|l| *l > current + EPSILON)
    } else {
        LEVELS
            .iter()
            .rev()
            .copied()
            .find(|l| *l < current - EPSILON)
    }
}

/// The whole-percent label for the painted scale.
pub fn label(zoom: Zoom, pane: f32) -> String {
    format!("{}%", (scale(zoom, pane) * 100.0).round() as i64)
}

/// The scroll offset (from the left) that keeps the visible centre where it
/// was when the painted width goes from `before` to `after` (#1361: zoom
/// about the visible centre, as magnifiers do).
pub fn recentre(offset: f32, viewport: f32, before: f32, after: f32) -> f32 {
    if !positive(before) || !positive(after) {
        return 0.0;
    }
    let centre = (offset + viewport / 2.0) / before;
    let max = (after - viewport).max(0.0);
    (centre * after - viewport / 2.0).clamp(0.0, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_shows_the_desktop_page_in_full_and_never_magnifies() {
        assert!((scale(Zoom::Fit, 640.0) - 0.5).abs() < 1e-6);
        assert_eq!(scale(Zoom::Fit, 2000.0), 1.0);
        assert_eq!(scale(Zoom::Fit, 50.0), FIT_MIN_SCALE);
        let f = frame(Zoom::Fit, 640.0);
        assert_eq!(f.width, FIT_LAYOUT_WIDTH);
        assert!((f.painted_width - 640.0).abs() < 1e-3);
        // A pane wider than the desktop page lays out at the pane's width.
        assert_eq!(frame(Zoom::Fit, 2000.0).width, 2000.0);
    }

    #[test]
    fn zooming_never_relays_the_page_out_narrower() {
        // In: the same 1280px layout, painted larger (#1361).
        for s in [1.0, 1.5, 3.0] {
            let f = frame(Zoom::Scale(s), 640.0);
            assert_eq!(f.width, FIT_LAYOUT_WIDTH);
            assert!((f.painted_width - 1280.0 * s).abs() < 1e-3);
        }
        // Out past Fit: the layout widens to fill the pane.
        let f = frame(Zoom::Scale(0.25), 640.0);
        assert_eq!(f.width, 2560.0);
        assert!((f.painted_width - 640.0).abs() < 1e-3);
    }

    #[test]
    fn steps_go_to_the_next_stop_beyond_the_painted_scale() {
        // Fit at 0.45 (576px): in to 0.5, out to 0.33.
        assert_eq!(step(Zoom::Fit, 576.0, 1), Some(0.5));
        assert_eq!(step(Zoom::Fit, 576.0, -1), Some(0.33));
        assert_eq!(step(Zoom::Scale(1.0), 576.0, 1), Some(1.1));
        assert_eq!(step(Zoom::Scale(1.0), 576.0, -1), Some(0.9));
        assert_eq!(step(Zoom::Scale(3.0), 576.0, 1), None);
        assert_eq!(step(Zoom::Scale(0.25), 576.0, -1), None);
    }

    #[test]
    fn labels_and_bad_input() {
        assert_eq!(label(Zoom::Fit, 576.0), "45%");
        assert_eq!(label(Zoom::Scale(1.0), 0.0), "100%");
        assert_eq!(label(Zoom::Scale(f32::NAN), 500.0), "100%");
        assert_eq!(scale(Zoom::Scale(9.0), 500.0), 3.0);
        assert_eq!(scale(Zoom::Fit, f32::INFINITY), 1.0);
        let f = frame(Zoom::Fit, 0.0);
        assert_eq!((f.width, f.painted_width), (0.0, 0.0));
    }

    #[test]
    fn recentring_keeps_the_visible_centre() {
        // Fit shows the whole page: its centre is the page's centre.
        let offset = recentre(0.0, 400.0, 400.0, 1280.0);
        assert!((offset + 200.0 - 640.0).abs() < 1e-3);
        // A centre off to the right stays there.
        let offset = recentre(600.0, 400.0, 1280.0, 2560.0);
        assert!(((offset + 200.0) / 2560.0 - 800.0 / 1280.0).abs() < 1e-6);
        // Clamped at the edges.
        assert_eq!(recentre(880.0, 400.0, 1280.0, 400.0), 0.0);
        assert_eq!(recentre(5.0, 400.0, 0.0, 1280.0), 0.0);
    }
}

//! Cross-window tab drop and tear-off target resolution (#2007;
//! `src/lib/domain/tab-drag.ts`). The WebView's three-stage transfer
//! registry (`src-tauri/src/tab_transfer.rs`) is not ported: its windows are
//! separate JS contexts, while every GPUI window shares one `App` and
//! `ui::transfer_tab` adopts and removes the tab in one synchronous call.

/// How far vertically outside the strip a tab drag must move to tear off
/// (`DETACH_THRESHOLD_PX` in `src/lib/domain/tab-drag.ts`).
pub const DETACH_THRESHOLD_PX: f32 = 36.0;

/// Cursor offset when positioning a torn-off window (`window-launch.ts`).
pub const TEAR_OFF_OFFSET_X: f32 = 120.0;
pub const TEAR_OFF_OFFSET_Y: f32 = 16.0;

/// Visible window rectangle in screen coordinates for drop hit-testing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowRect {
    pub id: u64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub visible: bool,
}

impl WindowRect {
    pub fn contains(&self, sx: f32, sy: f32) -> bool {
        self.visible && sx >= self.x && sx < self.x + self.w && sy >= self.y && sy < self.y + self.h
    }
}

/// Returns the first visible window containing `(sx, sy)` (`windowAtScreenPos`).
/// Hidden windows (such as parked windows) are skipped. Non-explorer windows
/// (such as pickers) are still returned when visible so dropping over them
/// rejects cleanly instead of tearing off a new window over the picker.
pub fn window_at_screen_pos(windows: &[WindowRect], sx: f32, sy: f32) -> Option<u64> {
    windows.iter().find(|w| w.contains(sx, sy)).map(|w| w.id)
}

/// The window a tab dragged out of `source` lands in when released at
/// `(sx, sy)`: the source itself whenever it contains the point, so a release
/// just below its own strip stays put (`WindowTabBar.svelte`: "released over
/// our own window, but not the tab strip: no-op") even where another window
/// overlaps it; otherwise the first other visible window containing the
/// point, as [`window_at_screen_pos`]. The WebView walks Tauri's window
/// list, which has no stacking order, so between two overlapping other
/// windows neither shell knows the topmost: callers pass the newest first.
pub fn release_target(windows: &[WindowRect], source: u64, sx: f32, sy: f32) -> Option<u64> {
    if windows.iter().any(|w| w.id == source && w.contains(sx, sy)) {
        return Some(source);
    }
    window_at_screen_pos(windows, sx, sy)
}

/// Whether a tab drag outside the strip has crossed the vertical tear-off
/// threshold (`DETACH_THRESHOLD_PX`, scaled by UI zoom).
pub fn should_vertical_detach(
    start_y: f32,
    current_y: f32,
    outside_strip: bool,
    scale: f32,
) -> bool {
    outside_strip && (current_y - start_y).abs() > DETACH_THRESHOLD_PX * scale.max(0.5)
}

/// What happens when a dragged tab is released outside its source tab strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutsideDrop {
    /// Released over the source window (below vertical detach threshold): stay.
    Stay,
    /// Released over another visible window: attempt transfer to `target`.
    TransferTo(u64),
    /// Released on the desktop (no visible window under cursor): tear off.
    TearOff { origin_x: f32, origin_y: f32 },
}

pub fn resolve_outside_drop(
    source_id: u64,
    target_id: Option<u64>,
    screen_x: f32,
    screen_y: f32,
) -> OutsideDrop {
    match target_id {
        Some(id) if id == source_id => OutsideDrop::Stay,
        Some(id) => OutsideDrop::TransferTo(id),
        None => OutsideDrop::TearOff {
            origin_x: screen_x - TEAR_OFF_OFFSET_X,
            origin_y: screen_y - TEAR_OFF_OFFSET_Y,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_hit_test_and_detach_threshold_rules() {
        let windows = [
            WindowRect {
                id: 1,
                x: 0.0,
                y: 0.0,
                w: 800.0,
                h: 600.0,
                visible: true,
            },
            WindowRect {
                id: 2,
                x: 900.0,
                y: 0.0,
                w: 800.0,
                h: 600.0,
                visible: false,
            },
            WindowRect {
                id: 3,
                x: 900.0,
                y: 0.0,
                w: 800.0,
                h: 600.0,
                visible: true,
            },
        ];
        assert_eq!(window_at_screen_pos(&windows, 100.0, 100.0), Some(1));
        assert_eq!(
            window_at_screen_pos(&windows, 950.0, 100.0),
            Some(3),
            "hidden window 2 is skipped"
        );
        assert_eq!(window_at_screen_pos(&windows, 2000.0, 100.0), None);

        // Window 3 overlaps window 1 and is listed first: a release inside
        // the source resolves to the source; outside it, to the overlap.
        let overlapping = [
            WindowRect {
                id: 3,
                x: 30.0,
                y: 30.0,
                w: 800.0,
                h: 600.0,
                visible: true,
            },
            windows[0],
        ];
        assert_eq!(release_target(&overlapping, 1, 100.0, 100.0), Some(1));
        assert_eq!(release_target(&overlapping, 1, 820.0, 100.0), Some(3));
        assert_eq!(release_target(&overlapping, 3, 100.0, 100.0), Some(3));
        assert_eq!(release_target(&overlapping, 1, 2000.0, 100.0), None);
        let mut hidden_source = overlapping;
        hidden_source[1].visible = false;
        assert_eq!(release_target(&hidden_source, 1, 100.0, 100.0), Some(3));

        assert!(!should_vertical_detach(20.0, 50.0, true, 1.0));
        assert!(should_vertical_detach(20.0, 57.0, true, 1.0));
        assert!(!should_vertical_detach(20.0, 100.0, false, 1.0));

        assert_eq!(
            resolve_outside_drop(1, Some(1), 200.0, 200.0),
            OutsideDrop::Stay
        );
        assert_eq!(
            resolve_outside_drop(1, Some(3), 950.0, 100.0),
            OutsideDrop::TransferTo(3)
        );
        assert_eq!(
            resolve_outside_drop(1, None, 1500.0, 100.0),
            OutsideDrop::TearOff {
                origin_x: 1380.0,
                origin_y: 84.0
            }
        );
    }
}

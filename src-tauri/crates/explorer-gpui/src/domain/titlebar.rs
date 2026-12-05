//! Title bar and tab strip visibility (`src/lib/domain/titlebar.ts`).
//!
//! The title row hosts the tab strip, a drag region and, off macOS, the
//! window controls. Once the controls hold the row open, hiding a lone tab
//! saves no space and costs the label of the open folder (#504), so the
//! strip then shows even for one tab.

/// Whether this shell draws its own window controls (`effectiveWindowControls`
/// with the setting on): everywhere but macOS, whose native traffic lights
/// stay (#1756).
pub fn draws_window_controls(is_mac: bool) -> bool {
    !is_mac
}

/// Whether the tab strip renders (`showTabStrip`): more than one tab, or the
/// row is held open by drawn window controls. `row_held_open` is required on
/// purpose; the WebView lost this clause once when it was defaultable.
pub fn show_tab_strip(tab_count: usize, row_held_open: bool) -> bool {
    tab_count > 1 || row_held_open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lone_tab_shows_when_the_controls_hold_the_row_open() {
        assert!(show_tab_strip(1, draws_window_controls(false)));
        assert!(!show_tab_strip(1, draws_window_controls(true)));
    }

    #[test]
    fn several_tabs_always_show() {
        assert!(show_tab_strip(2, false));
        assert!(show_tab_strip(usize::MAX, true));
    }

    #[test]
    fn no_tabs_and_no_controls_hide_the_strip() {
        assert!(!show_tab_strip(0, false));
    }
}

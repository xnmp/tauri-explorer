//! When the file list's cursor row draws the keyboard focus ring
//! (`:focus-visible`, `.entry-item:focus-visible` in `FileList.svelte`).
//!
//! The WebView leaves the ring to the browser's heuristic, plus #1729's
//! restore rule (`state/row-focus-ring.ts`): restore-type row focus (a new
//! tab's or split's first load) keeps the ring state the last focused row
//! had. What that adds up to, as the parity captures show it
//! (`scripts/parity`, 2026-12-07, and since the harness holds a keyboard
//! on the seat, 2026-12-11):
//!
//! - A fresh window has the ring: WebKit makes script focus `:focus-visible`
//!   unless the last focus came from a click, and its first row focus is
//!   script focus before any click (`miller`, PIX-1213b). The 2026-12-07
//!   captures showed none only because the cage then had no keyboard, so
//!   the page never held focus and `:focus` itself failed.
//! - Moving the cursor from the keyboard (arrows, Home/End, pages,
//!   type-ahead) shows it (`preview-*`: type-ahead, then the ring).
//! - A pointer press hides it (#1351).
//! - Focus coming back to the list from elsewhere (the palette, a dialog,
//!   the address bar) follows the input that sent it back: after keys, the
//!   ring (`main-details`: the palette's Details View, already in Details).
//! - A view switch leaves no row focused, so no ring, and focus coming back
//!   does not bring it until the keyboard moves the cursor again
//!   (`main-list`, `main-tiles`, `peek-list`: type-ahead, List View, then
//!   Peek into Folder from the palette, all without a ring).
//! - A new tab's or split's first focus is a restore: it keeps the ring as
//!   it was (`tabs-3`: Ctrl+T twice after start-up keeps the load's ring).
//! - Opening a folder or committing a rename focuses a row by script, as
//!   navigation does in the WebView (`ExplorerPane.svelte` keeps the
//!   browser's heuristic there): the ring follows the last input.
//!
//! Window-wide, as the WebView's record is: the restoring row belongs to a
//! different pane than the recorded one.

/// The ring's state. Pure: the shell feeds it input and reads [`shown`].
///
/// [`shown`]: RowFocusRing::shown
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowFocusRing {
    /// No pointer press since the last key press, or none at all (the
    /// browser's modality: WebKit's script focus is visible unless the last
    /// focus came from a click).
    keyboard: bool,
    /// The focused row matches `:focus-visible`.
    visible: bool,
    /// A row holds focus. A view switch leaves none until the keyboard or
    /// the pointer picks one again.
    row_focused: bool,
    /// The last row focus came from a pointer press, so WebKit's sequential
    /// focus navigation still starts from the clicked node (PS-47).
    click_start: bool,
}

impl Default for RowFocusRing {
    /// A fresh window: a row focused by script before any click, so with
    /// the ring.
    fn default() -> Self {
        Self {
            keyboard: true,
            visible: true,
            row_focused: true,
            click_start: false,
        }
    }
}

impl RowFocusRing {
    /// Whether the focused pane's cursor row draws the ring.
    pub fn shown(self) -> bool {
        self.visible && self.row_focused
    }

    /// The browser's `:focus-visible` modality on its own: a key press sets
    /// it and only a pointer press clears it (a pointer move does not).
    /// Buttons and separators the keyboard focused draw their ring while it
    /// holds.
    pub fn keyboard_modality(self) -> bool {
        self.keyboard
    }

    /// Any key press, wherever focus is: the modality only. Keys typed into
    /// the palette do not light a row until focus comes back to it.
    pub fn key_press(self) -> Self {
        Self {
            keyboard: true,
            ..self
        }
    }

    /// A pointer press: the browser drops `:focus-visible`, and a click on
    /// the list focuses a row.
    pub fn pointer_press(self) -> Self {
        Self {
            keyboard: false,
            visible: false,
            row_focused: true,
            click_start: true,
        }
    }

    /// The keyboard moved the cursor (navigation keys, type-ahead): the new
    /// row is focused from the keyboard.
    pub fn keyboard_move(self) -> Self {
        Self {
            keyboard: true,
            visible: true,
            row_focused: true,
            click_start: false,
        }
    }

    /// Focus came back to the list from outside it (an overlay closed, the
    /// address bar handed it back): ordinary script focus, which shows the
    /// ring after keys. With no row focused it lands on the list itself.
    pub fn focus_returned(self) -> Self {
        if !self.row_focused {
            return self;
        }
        Self {
            visible: self.keyboard,
            ..self
        }
    }

    /// The pane moved focus to a row by script inside the list (a folder
    /// opened from the keyboard or the pointer, a rename committed): the
    /// browser's heuristic, so the ring follows the last input, and a row
    /// holds focus again.
    pub fn row_refocused(self) -> Self {
        Self {
            visible: self.keyboard,
            row_focused: true,
            ..self
        }
    }

    /// The pane's view changed: no row holds focus.
    pub fn view_switched(self) -> Self {
        Self {
            visible: false,
            row_focused: false,
            ..self
        }
    }

    /// Tab moved focus onto the list's stop (`FileItem.svelte`'s roving
    /// `tabindex=0` on the cursor row). From a keyboard start it is
    /// `:focus-visible`, whatever the last pointer press did.
    ///
    /// After a click it is not: WebKit starts sequential navigation from the
    /// clicked node, not the focused element
    /// (`e2e/file-list-backward-focus.spec.ts:100-114`, #692), so Shift+Tab
    /// leaves the row for the header's last separator and the following Tab
    /// goes on from the clicked row, past the list: no row draws the ring
    /// (parity run `2026-12-10-235159`, `focus-ring-tab-in`: notes.md
    /// selected, no ring). GPUI keeps the row focused, without a ring.
    pub fn tabbed_in(self) -> Self {
        if self.click_start {
            return Self {
                keyboard: true,
                visible: false,
                row_focused: true,
                click_start: false,
            };
        }
        Self {
            keyboard: true,
            visible: true,
            row_focused: true,
            click_start: false,
        }
    }

    /// The keyboard switched the active pane (Focus Pane Left/Right/Up/Down,
    /// Focus Next Pane): the WebView only changes which pane is active and
    /// blurs the row the left pane had (`PaneContainer.svelte`, #1703), so
    /// no row holds focus and no ring shows until the keyboard moves the new
    /// pane's cursor.
    pub fn pane_switched(self) -> Self {
        Self {
            visible: false,
            row_focused: false,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> RowFocusRing {
        RowFocusRing::default()
    }

    #[test]
    fn a_fresh_window_shows_the_ring_until_a_pointer_press() {
        assert!(start().shown());
        assert!(start().keyboard_modality());
        assert!(!start().pointer_press().shown());
        assert!(start().pointer_press().keyboard_move().shown());
    }

    #[test]
    fn keys_typed_elsewhere_show_it_once_focus_returns() {
        let palette = start().pointer_press().key_press();
        assert!(!palette.shown(), "the palette has focus, not the row");
        assert!(palette.focus_returned().shown());
    }

    #[test]
    fn a_pointer_press_hides_it_and_focus_returned_by_the_pointer_keeps_it_off() {
        let ring = start().keyboard_move().pointer_press();
        assert!(!ring.shown());
        assert!(!ring.focus_returned().shown());
    }

    #[test]
    fn a_view_switch_leaves_no_ring_until_the_keyboard_moves_the_cursor() {
        // `peek-list`: type-ahead, List View, then a palette command.
        let switched = start()
            .key_press()
            .keyboard_move()
            .key_press()
            .focus_returned()
            .view_switched();
        assert!(!switched.shown());
        assert!(!switched.key_press().focus_returned().shown());
        assert!(switched.keyboard_move().shown());
        assert!(!switched.pointer_press().shown());
        assert!(
            switched
                .pointer_press()
                .key_press()
                .focus_returned()
                .shown(),
            "a click focuses a row again"
        );
    }

    #[test]
    fn a_folder_opened_or_a_rename_committed_follows_the_last_input() {
        // Enter on a folder after a click: the key press lights the new row.
        assert!(start().pointer_press().key_press().row_refocused().shown());
        // A double-click: no ring.
        assert!(!start().key_press().pointer_press().row_refocused().shown());
        // After a view switch, a keyboard navigation focuses a row again.
        assert!(start().view_switched().key_press().row_refocused().shown());
    }

    #[test]
    fn a_restore_keeps_what_the_last_row_showed() {
        // `tabs-3`: Ctrl+T is a key press, but the new tab's row restores.
        assert!(!start().pointer_press().key_press().shown());
        assert!(start().key_press().shown(), "the load's ring");
        assert!(start().keyboard_move().key_press().shown());
    }

    /// PS-47: Tab into the list shows the ring after a click; a keyboard
    /// pane switch hides it until a key moves the cursor, and focus handed
    /// back meanwhile brings no ring.
    #[test]
    fn tab_into_the_list_shows_and_a_pane_switch_hides_the_ring() {
        let clicked = RowFocusRing::default().keyboard_move().pointer_press();
        assert!(!clicked.shown());
        assert!(
            !clicked.key_press().tabbed_in().shown(),
            "WebKit's start point is the clicked node"
        );
        assert!(clicked.keyboard_move().key_press().tabbed_in().shown());
        let switched = clicked.key_press().keyboard_move().pane_switched();
        assert!(!switched.shown());
        assert!(!switched.focus_returned().shown());
        assert!(switched.keyboard_move().shown());
    }
}

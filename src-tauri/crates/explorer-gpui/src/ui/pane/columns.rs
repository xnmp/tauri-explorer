//! The Details header's column menu (`DetailsView.svelte`): a right-click
//! on the header opens it at the pointer, kept inside the window; each item
//! toggles one optional column for every pane and closes the menu. It is
//! the file list's own menu ([`FileMenu`]) in its `.column-menu` style, so
//! it shares the keyboard (Up/Down/Enter/Escape) and outside-click rules.

use gpui_kit::*;

use super::PaneView;
use crate::ui::app_state::AppState;
use crate::ui::menus::{self, FileMenu, MenuStyle};

impl PaneView {
    pub(super) fn open_column_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visibility = AppState::get(cx).settings.column_visibility;
        let entries = menus::column_menu_entries(&visibility);
        let target = self.focus.clone();
        let menu =
            cx.new(|cx| FileMenu::styled(entries, MenuStyle::Columns, target, false, window, cx));
        self.show_menu(menu, at, window, cx);
    }
}

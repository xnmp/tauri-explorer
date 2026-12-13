//! The Details header's column menu (`DetailsView.svelte`): a right-click
//! on the header opens it at the pointer, kept inside the window; each item
//! toggles one optional or plugin column for every pane and closes the
//! menu, and the plugins' actions follow under a separator (#1884). It is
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
        let state = AppState::get(cx);
        let plugin_columns: Vec<(String, String)> = self
            .plugin_columns()
            .iter()
            .map(|c| (c.key.clone(), c.label.clone()))
            .collect();
        let actions: Vec<(String, String, bool)> = state
            .plugins
            .registry
            .column_menu_items()
            .into_iter()
            .map(|(c, enabled)| (c.key.clone(), c.label.clone(), enabled))
            .collect();
        let entries = menus::column_menu_entries(
            &state.settings.column_visibility,
            &state.settings.plugin_column_visibility,
            &plugin_columns,
            &actions,
        );
        let target = self.focus.clone();
        let menu =
            cx.new(|cx| FileMenu::styled(entries, MenuStyle::Columns, target, false, window, cx));
        self.show_menu(menu, at, window, cx);
    }
}

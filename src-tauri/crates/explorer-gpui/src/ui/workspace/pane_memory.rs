//! What a folder's last closed pane showed beside its files, for the next
//! pane that opens there (#2704): the address bar and the Miller columns.

use gpui_kit::App;

use super::WorkspaceView;
use crate::model::pane::PaneState;
use crate::model::workspace::PaneId;
use crate::ui::app_state::AppState;

/// Gives a new pane at `folder` what the last one closed there had. Where
/// nothing was remembered it follows Settings.
pub(crate) fn recall(state: &mut PaneState, folder: &str, cx: &App) {
    let (address_bar, miller) = AppState::get(cx).folder_views.panels(folder);
    state.address_bar = address_bar.or(state.address_bar);
    state.miller = miller.or(state.miller);
}

impl WorkspaceView {
    /// Notes what a closing pane showed, where it differed from Settings.
    pub(super) fn remember_panels(&self, pane: PaneId, cx: &mut App) {
        let Some(view) = self.panes.get(&pane).map(|p| p.read(cx)) else {
            return;
        };
        if view.home.is_some() || self.file_picker.is_some() {
            return;
        }
        let settings = &AppState::get(cx).settings;
        let state = &view.state;
        let panels = (
            (state.address_bar).filter(|shown| *shown != settings.show_address_bar),
            (state.miller).filter(|layers| *layers != settings.miller_layers),
        );
        let folder = state.path().to_string();
        if AppState::get(cx).folder_views.panels(&folder) != panels {
            AppState::update_folder_views(cx, |views| views.set_panels(&folder, panels));
        }
    }
}

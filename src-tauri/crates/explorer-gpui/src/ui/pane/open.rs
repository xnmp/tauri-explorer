//! Opening what the list shows: a folder in the pane, a file in its app or
//! the large preview.

use super::*;

impl PaneView {
    /// Whether a double click on `path` previews it, by the "Double-Click a
    /// File" setting (#2626), which this then does. A file picker's double
    /// click still chooses the file.
    pub(super) fn previews_on_double_click(
        &self,
        path: &str,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let previews = !is_dir
            && AppState::get(cx).settings.double_click_file == "preview"
            && self.state.picking().is_none()
            && self.bin_entry(path).is_none();
        if previews {
            cx.emit(PaneEvent::Preview);
        }
        previews
    }

    pub(super) fn open_position(&mut self, pos: usize, cx: &mut Context<Self>) {
        let Some(row) = self.state.row(pos) else {
            return;
        };
        let (path, is_dir) = (row.path_wire(), row.is_dir());
        if self.bin_entry(&path).is_some() {
            self.explain_trashed_open(cx);
        } else if is_dir {
            self.navigate_as(&path, Move::Browse, cx);
        } else {
            self.open_file(path, cx);
        }
    }

    pub fn open_file(&mut self, path: String, cx: &mut Context<Self>) {
        if self.state.picking().is_some() {
            return cx.emit(PaneEvent::Choose(path));
        }
        AppState::update_history(cx, crate::model::history::opened(&path, false));
        let launch = AppState::get(cx).launcher.clone();
        let task = AppState::spawn_blocking(cx, {
            let path = path.clone();
            move || launch(&native(&path), None)
        });
        cx.spawn(async move |this, cx| match task.await {
            // A successful launch is an open (`onFileLaunched`, #1525).
            Ok(()) => cx.update(|cx| crate::ui::opened::record(&path, cx)),
            Err(e) => {
                this.update(cx, |_, cx| {
                    cx.emit(PaneEvent::Toast(
                        ToastKind::Error,
                        format!("Failed to open: {e}"),
                    ))
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn open_selected(&mut self, cx: &mut Context<Self>) {
        let first = self
            .state
            .selection
            .ordered(&self.state.rows())
            .into_iter()
            .next();
        if let Some(pos) = first.and_then(|p| self.state.position_of(&p)) {
            self.open_position(pos, cx);
        } else if let Some(folder) = self.state.context_folder() {
            self.browse_to(&folder, cx);
        } else {
            self.open_loose_selection(cx);
        }
    }
}

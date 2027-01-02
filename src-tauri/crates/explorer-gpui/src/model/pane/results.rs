//! The filter's matches on their own, in place of the folder's tree (#2684).

use super::*;

impl PaneState {
    /// Whether this listing has a results view: not the Recycle Bin's, which
    /// is filtered by labels, nor a file picker's, which offers fewer files.
    pub fn can_show_results(&self) -> bool {
        self.labels.is_none() && self.picking.is_none()
    }

    /// Whether the pane shows the filter's matches alone.
    pub fn shows_results(&self) -> bool {
        self.results_only && self.can_show_results() && !self.effective_filter().trim().is_empty()
    }

    /// Shows the filter's matches alone, or the filtered folder again. The
    /// first match is selected when the selection is not among them.
    pub fn show_results(&mut self, on: bool) {
        self.results_only = on;
        self.rebuild_tree();
        if self.shows_results() && self.selection.is_empty() && !self.is_empty() {
            self.selection.select_only(self.path_at(0));
        }
    }

    pub(super) fn result_counts(&self) -> KindCounts {
        let mut counts = KindCounts::default();
        for row in (0..self.len()).filter_map(|pos| self.row(pos)) {
            counts.add(row.is_dir(), row.size());
        }
        counts
    }

    /// The folder that holds the result at `pos`, from the pane's folder;
    /// none for a result in that folder itself.
    pub fn result_folder(&self, pos: usize) -> Option<String> {
        if !self.shows_results() {
            return None;
        }
        let folder = self.place(pos)?.parent;
        let below = folder.strip_prefix(self.path())?;
        let below = below.trim_start_matches(['/', '\\']);
        (!below.is_empty()).then(|| crate::domain::wire::display(below))
    }
}

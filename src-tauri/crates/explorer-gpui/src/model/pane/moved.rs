//! A pane going on in another place: in a split of its own, or in another
//! window (#2591).

use super::*;

impl PaneState {
    /// A pane opened from `source`: same location and view options.
    pub fn split_from(source: &PaneState) -> Self {
        let mut pane = Self::split_at(source, source.path());
        pane.labels = source.labels.clone();
        if let Some(listing) = &source.listing {
            pane.view = source.view;
            pane.pane_view = source.pane_view;
            let view = ListingView {
                filter: String::new(),
                ..source.listing_view()
            };
            pane.install(view.prepare(Arc::clone(listing.arena())));
            pane.select_first_unless_chosen();
        }
        pane
    }

    /// This pane as it goes on in another window: where it has been, what is
    /// selected, filtered and peeked into. What was still being read or typed
    /// is not taken along.
    pub fn moved(&self) -> Self {
        let mut pane = Self::split_from(self);
        pane.miller = self.miller;
        pane.address_bar = self.address_bar;
        pane.history = self.history.clone();
        pane.miller_tree = self.miller_tree;
        pane.miller_open = self.miller_open.clone();
        pane.manual_hidden = Arc::clone(&self.manual_hidden);
        pane.show_manually_hidden = self.show_manually_hidden;
        pane.peek = self.peek.moved();
        // With their listings the selection inside peeks holds from the start.
        pane.folders = self.folders.moved();
        pane.capability = self.capability;
        // A question still with the model ends with its window.
        if !matches!(self.ai, crate::domain::ai_filter::State::Loading(_)) {
            pane.ai = self.ai.clone();
            pane.filter = self.filter.clone();
            pane.filter_open = self.filter_open;
            pane.results_only = self.results_only;
        }
        if pane.listing.is_some() {
            pane.reproject_all();
        }
        pane.selection = self.selection.clone();
        pane.cursor_pos = self.cursor_pos;
        pane
    }
}

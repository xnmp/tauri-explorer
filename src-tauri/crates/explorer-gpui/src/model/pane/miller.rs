//! Miller folder-tree root and expansion helpers on [`PaneState`] (#2625).

use crate::domain::miller::{self, NavKind};
use crate::model::pane::{LoadRequest, PaneState};

impl PaneState {
    /// The Miller tree root active for the current history slot (#2625).
    pub fn miller_root(&self) -> Option<&str> {
        self.history.current_root()
    }

    /// Updates the current history slot's Miller tree root in place (#2625).
    pub fn set_miller_root(&mut self, root: Option<String>) {
        self.history.set_current_root(root);
        self.expand_miller_ancestors();
    }

    /// Expands the current folder's parents inside the active Miller tree root
    /// so it is visible in the tree.
    pub fn expand_miller_ancestors(&mut self) {
        let Some(root) = self.history.current_root() else {
            return;
        };
        for ancestor in miller::ancestors_in_root(root, self.history.current()) {
            self.miller_expanded.open(&ancestor);
        }
    }

    /// Navigates to `path` with explicit [`NavKind`] for Miller tree root rules.
    pub fn navigate_with(&mut self, path: &str, kind: NavKind) -> LoadRequest {
        let root = miller::next_root(self.history.current_root(), path, kind);
        if path != self.path() || self.history.at_home().is_some() {
            self.history.push_with_root(path, root);
            self.expand_miller_ancestors();
            self.leave_location();
            return self.reload();
        }
        // The folder already shown: update the root in place (e.g. clicking the
        // current breadcrumb) and take a fresh look at it, unfiltered.
        self.history.set_current_root(root);
        self.expand_miller_ancestors();
        self.close_filter();
        let request = self.reload();
        self.reselect = Some((request.ticket, self.selection.clone()));
        request
    }
}

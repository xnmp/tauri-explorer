//! Where a pane goes, and what becomes of its Miller tree (#2625).

use super::*;
use crate::domain::miller_tree::{self, Move};

impl PaneState {
    pub fn navigate(&mut self, path: &str) -> LoadRequest {
        self.go(path, Move::Jump)
    }

    /// Goes to `path` the way `how` says, which decides what becomes of the
    /// Miller tree's root (#2625).
    pub fn go(&mut self, path: &str, how: Move) -> LoadRequest {
        let root = self.root_after(path, how);
        if path != self.path() || self.history.at_home().is_some() {
            self.history.push(path);
            self.history.set_root(root);
            self.leave_location();
            return self.reload();
        }
        self.set_miller_root(root);
        // The folder already shown: a fresh look at it, unfiltered.
        self.close_filter();
        let request = self.reload();
        self.reselect = Some((request.ticket, self.selection.clone()));
        request
    }

    pub fn up(&mut self) -> Option<LoadRequest> {
        let parent = paths::parent(self.path())?;
        Some(self.go(&parent, Move::Browse))
    }

    /// The Miller tree's root: the one it was given here, or the folder's
    /// own. `None` where no column would show.
    pub fn miller_root(&self) -> Option<String> {
        (self.history.root().map(str::to_string)).or_else(|| miller_tree::root_around(self.path()))
    }

    /// What becomes of the root on the way to `path`; without a tree there
    /// is none to keep.
    pub(super) fn root_after(&self, path: &str, how: Move) -> Option<String> {
        let root = self.miller_root().filter(|_| self.miller_tree);
        miller_tree::root_after(root.as_deref(), path, how)
    }

    /// Moves the tree's root, the pane staying where it is.
    pub fn set_miller_root(&mut self, root: Option<String>) {
        self.history.set_root(root);
        self.open_to_here();
    }

    /// Opens what the tree hides the pane's folder in.
    pub(super) fn open_to_here(&mut self) {
        let Some(root) = self.miller_root() else {
            return;
        };
        for folder in miller_tree::parents_below(&root, self.history.current()) {
            self.miller_open.open(&folder);
        }
    }
}

//! Per-pane back/forward history.

/// A place visited: its folder, and the root its Miller tree had there
/// (`None` for the one its folder gives, `miller_tree::root_around`), which
/// Back brings back with it (#2625).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Slot {
    path: String,
    root: Option<String>,
}

impl From<String> for Slot {
    fn from(path: String) -> Self {
        Slot { path, root: None }
    }
}

/// Browser-style history: navigating clears the forward stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavHistory {
    back: Vec<Slot>,
    current: Slot,
    forward: Vec<Slot>,
    /// The folder the home screen was opened from, where the first slot is
    /// that screen (#2516): its path is only where the pane stands then.
    home: Option<String>,
}

impl NavHistory {
    pub fn new(start: impl Into<String>) -> Self {
        Self {
            back: Vec::new(),
            current: start.into().into(),
            forward: Vec::new(),
            home: None,
        }
    }

    /// Puts the home screen, opened from `from`, in the first slot: there
    /// now if `at` is all there is, else before everything visited.
    pub fn start_at_home(&mut self, at: &str, from: String) {
        if self.current.path != at || !self.back.is_empty() {
            self.back.insert(0, at.to_string().into());
        }
        self.home = Some(from);
    }

    /// The folder the home screen was opened from, while it is what shows.
    pub fn at_home(&self) -> Option<&str> {
        self.home.as_deref().filter(|_| self.back.is_empty())
    }

    /// Whether slot `index` is the home screen.
    pub fn is_home(&self, index: usize) -> bool {
        self.home.is_some() && index == 0
    }

    /// Where Back leads.
    pub fn back_slot(&self) -> Option<usize> {
        self.back.len().checked_sub(1)
    }

    pub fn current(&self) -> &str {
        &self.current.path
    }

    /// The Miller tree's root here, where it was chosen or kept.
    pub fn root(&self) -> Option<&str> {
        self.current.root.as_deref()
    }

    pub fn set_root(&mut self, root: Option<String>) {
        self.current.root = root;
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Records a visit. Re-visiting the current location is a no-op; the
    /// home screen is no folder, not even the one the pane stands at.
    pub fn push(&mut self, path: impl Into<String>) {
        let path = path.into();
        if path == self.current.path && self.at_home().is_none() {
            return;
        }
        let previous = std::mem::replace(&mut self.current, path.into());
        self.back.push(previous);
        self.forward.clear();
    }

    /// Replaces the current location in place (a vanished folder's
    /// fallback): Back does not return to the folder that is gone.
    pub fn replace_current(&mut self, path: impl Into<String>) {
        self.current = path.into().into();
        let same = self
            .back
            .last()
            .is_some_and(|b| b.path == self.current.path);
        if same && !self.is_home(self.back.len() - 1) {
            self.back.pop();
        }
    }

    pub fn back(&mut self) -> Option<&str> {
        let target = self.back.pop()?;
        let previous = std::mem::replace(&mut self.current, target);
        self.forward.push(previous);
        Some(&self.current.path)
    }

    pub fn forward(&mut self) -> Option<&str> {
        let target = self.forward.pop()?;
        let previous = std::mem::replace(&mut self.current, target);
        self.back.push(previous);
        Some(&self.current.path)
    }

    /// Every slot, oldest first, and the current slot's index.
    pub fn slots(&self) -> (Vec<&str>, usize) {
        let slots = self
            .back
            .iter()
            .chain(std::iter::once(&self.current))
            .chain(self.forward.iter().rev())
            .map(|slot| slot.path.as_str())
            .collect();
        (slots, self.back.len())
    }

    /// The history popup's rows (`NavigationHistoryMenu.svelte`): every
    /// slot, newest first, the current one marked.
    pub fn menu(&self) -> Vec<HistoryItem> {
        let (slots, current) = self.slots();
        slots
            .into_iter()
            .enumerate()
            .rev()
            .map(|(index, path)| HistoryItem {
                index,
                path: path.to_string(),
                current: index == current,
                home: self.is_home(index),
            })
            .collect()
    }

    /// Jumps to slot `index` (`goToHistoryIndex`), as that many Back or
    /// Forward steps would; the slots stay as they were. `None` for the
    /// current slot or one out of range.
    pub fn go_to(&mut self, index: usize) -> Option<&str> {
        let current = self.back.len();
        if index < current {
            for _ in index..current {
                self.back();
            }
        } else if index > current && index - current <= self.forward.len() {
            for _ in current..index {
                self.forward();
            }
        } else {
            return None;
        }
        Some(&self.current.path)
    }
}

/// One row of the history popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryItem {
    /// The slot, oldest first, for [`NavHistory::go_to`].
    pub index: usize,
    pub path: String,
    pub current: bool,
    /// The home screen, not the folder at `path`.
    pub home: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #2516: the home screen is a slot like any other, but only the first,
    /// and the folder it stands at is another place.
    #[test]
    fn the_home_screen_is_the_first_slot() {
        let mut h = NavHistory::new("/home/me");
        h.start_at_home("/home/me", "/work".into());
        assert_eq!(h.at_home(), Some("/work"));
        assert!(!h.can_go_back() && !h.can_go_forward());
        // The folder it stands at, opened from it, is a visit.
        h.push("/home/me");
        assert_eq!((h.at_home(), h.back_slot()), (None, Some(0)));
        h.push("/a");
        assert!(h.is_home(0) && !h.is_home(1));
        let home: Vec<bool> = h.menu().iter().map(|i| i.home).collect();
        assert_eq!(home, [false, false, true]);
        h.go_to(0);
        assert_eq!(h.at_home(), Some("/work"));
        assert!(h.can_go_forward());
        h.push("/b");
        assert_eq!((h.can_go_forward(), h.back_slot()), (false, Some(0)));
        // A folder that vanished falls back to the one the screen stands at,
        // and Back still leads to the screen.
        h.replace_current("/home/me");
        h.back();
        assert_eq!(h.at_home(), Some("/work"));
        // A tab reopened in its place has it before what it shows.
        let mut reopened = NavHistory::new("/c");
        reopened.start_at_home("/home/me", "/work".into());
        assert_eq!(reopened.at_home(), None);
        reopened.back();
        assert_eq!(reopened.at_home(), Some("/work"));
        assert_eq!(reopened.forward(), Some("/c"));
    }

    #[test]
    fn the_popup_lists_every_slot_newest_first_and_jumps_keep_them() {
        let mut h = NavHistory::new("/a");
        h.push("/a/b");
        h.push("/a/b/c");
        h.back();
        let row = |index, path: &str, current| HistoryItem {
            index,
            path: path.to_string(),
            current,
            home: false,
        };
        assert_eq!(
            h.menu(),
            [
                row(2, "/a/b/c", false),
                row(1, "/a/b", true),
                row(0, "/a", false)
            ]
        );
        assert_eq!(h.go_to(0), Some("/a"));
        assert_eq!(h.slots(), (vec!["/a", "/a/b", "/a/b/c"], 0));
        assert_eq!(h.go_to(2), Some("/a/b/c"));
        assert_eq!(h.slots(), (vec!["/a", "/a/b", "/a/b/c"], 2));
        assert_eq!(h.go_to(2), None, "the current slot");
        assert_eq!(h.go_to(3), None, "out of range");
        assert!(!h.can_go_forward() && h.can_go_back());
    }

    #[test]
    fn back_and_forward_round_trip() {
        let mut h = NavHistory::new("/a");
        h.push("/a/b");
        h.push("/a/b/c");
        assert_eq!(h.back(), Some("/a/b"));
        assert_eq!(h.back(), Some("/a"));
        assert_eq!(h.back(), None);
        assert_eq!(h.forward(), Some("/a/b"));
        assert!(h.can_go_back() && h.can_go_forward());
    }

    #[test]
    fn navigating_clears_forward_and_ignores_same_location() {
        let mut h = NavHistory::new("/a");
        h.push("/b");
        h.back();
        h.push("/a");
        assert!(
            h.can_go_forward(),
            "same-location push must not clear forward"
        );
        h.push("/c");
        assert!(!h.can_go_forward());
        assert_eq!(h.back(), Some("/a"));
    }

    /// #2625: each slot keeps the root it had, however it is come back to.
    #[test]
    fn back_forward_and_the_popup_bring_back_a_places_root() {
        let root = |h: &NavHistory| h.root().map(str::to_string);
        let mut h = NavHistory::new("/h/docs/notes");
        h.set_root(Some("/h/docs".into()));
        h.push("/h/music");
        assert_eq!(root(&h), None, "a new place has no root of its own");
        h.back();
        assert_eq!(root(&h).as_deref(), Some("/h/docs"));
        h.forward();
        assert_eq!(root(&h), None);
        h.go_to(0);
        assert_eq!(root(&h).as_deref(), Some("/h/docs"));
    }

    #[test]
    fn replacing_a_vanished_location_does_not_leave_a_dead_back_step() {
        let mut h = NavHistory::new("/a");
        h.push("/a/b");
        h.push("/a/b/c");
        h.replace_current("/a/b");
        assert_eq!(h.current(), "/a/b");
        assert_eq!(h.back(), Some("/a"), "the duplicate step is gone");
    }
}

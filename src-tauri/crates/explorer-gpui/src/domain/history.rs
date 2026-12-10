//! Per-pane back/forward history.

/// Browser-style history: navigating clears the forward stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavHistory {
    back: Vec<String>,
    current: String,
    forward: Vec<String>,
}

impl NavHistory {
    pub fn new(start: impl Into<String>) -> Self {
        Self {
            back: Vec::new(),
            current: start.into(),
            forward: Vec::new(),
        }
    }

    pub fn current(&self) -> &str {
        &self.current
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Records a visit. Re-visiting the current location is a no-op.
    pub fn push(&mut self, path: impl Into<String>) {
        let path = path.into();
        if path == self.current {
            return;
        }
        let previous = std::mem::replace(&mut self.current, path);
        self.back.push(previous);
        self.forward.clear();
    }

    /// Replaces the current location in place (a vanished folder's
    /// fallback): Back does not return to the folder that is gone.
    pub fn replace_current(&mut self, path: impl Into<String>) {
        self.current = path.into();
        if self.back.last() == Some(&self.current) {
            self.back.pop();
        }
    }

    pub fn back(&mut self) -> Option<&str> {
        let target = self.back.pop()?;
        let previous = std::mem::replace(&mut self.current, target);
        self.forward.push(previous);
        Some(&self.current)
    }

    pub fn forward(&mut self) -> Option<&str> {
        let target = self.forward.pop()?;
        let previous = std::mem::replace(&mut self.current, target);
        self.back.push(previous);
        Some(&self.current)
    }

    /// Every slot, oldest first, and the current slot's index.
    pub fn slots(&self) -> (Vec<&str>, usize) {
        let slots = self
            .back
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(self.current.as_str()))
            .chain(self.forward.iter().rev().map(String::as_str))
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
        Some(&self.current)
    }
}

/// One row of the history popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryItem {
    /// The slot, oldest first, for [`NavHistory::go_to`].
    pub index: usize,
    pub path: String,
    pub current: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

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

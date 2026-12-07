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
}

#[cfg(test)]
mod tests {
    use super::*;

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

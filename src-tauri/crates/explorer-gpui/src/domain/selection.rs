//! Selection, anchor and keyboard cursor keyed by canonical wire path
//! (ADR 0031), so they survive re-sorting and watcher refreshes.

use std::collections::HashSet;

/// The rows a selection operates over, in display order.
pub trait VisibleRows {
    fn len(&self) -> usize;
    fn path(&self, index: usize) -> String;
    fn index_of(&self, path: &str) -> Option<usize>;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl VisibleRows for [String] {
    fn len(&self) -> usize {
        <[String]>::len(self)
    }
    fn path(&self, index: usize) -> String {
        self[index].clone()
    }
    fn index_of(&self, path: &str) -> Option<usize> {
        self.iter().position(|p| p == path)
    }
}

/// How a keyboard move or click changes the selected set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionChange {
    /// Select only the target.
    Replace,
    /// Select anchor..=target (Shift).
    Extend,
    /// Move the cursor only (Ctrl+arrow).
    Preserve,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClickModifiers {
    /// Ctrl on Linux/Windows, Cmd on macOS.
    pub toggle: bool,
    pub range: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    selected: HashSet<String>,
    anchor: Option<String>,
    cursor: Option<String>,
}

impl Selection {
    pub fn is_selected(&self, path: &str) -> bool {
        self.selected.contains(path)
    }

    pub fn count(&self) -> usize {
        self.selected.len()
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }

    pub fn anchor(&self) -> Option<&str> {
        self.anchor.as_deref()
    }

    /// Selected paths in display order.
    pub fn ordered<R: VisibleRows + ?Sized>(&self, rows: &R) -> Vec<String> {
        if self.selected.is_empty() {
            return Vec::new();
        }
        let mut indexed: Vec<(usize, &String)> = self
            .selected
            .iter()
            .filter_map(|p| rows.index_of(p).map(|i| (i, p)))
            .collect();
        indexed.sort_unstable_by_key(|(i, _)| *i);
        indexed.into_iter().map(|(_, p)| p.clone()).collect()
    }

    /// The cursor's row; falls back to the first selected row, then row 0.
    pub fn cursor_index<R: VisibleRows + ?Sized>(&self, rows: &R) -> Option<usize> {
        if rows.is_empty() {
            return None;
        }
        if let Some(i) = self.cursor.as_deref().and_then(|c| rows.index_of(c)) {
            return Some(i);
        }
        let first_selected = self.selected.iter().filter_map(|p| rows.index_of(p)).min();
        Some(first_selected.unwrap_or(0))
    }

    pub fn click<R: VisibleRows + ?Sized>(&mut self, rows: &R, index: usize, mods: ClickModifiers) {
        if index >= rows.len() {
            return;
        }
        let path = rows.path(index);
        match (mods.toggle, mods.range) {
            (false, false) => self.select_only(path),
            (true, false) => {
                if !self.selected.remove(&path) {
                    self.selected.insert(path.clone());
                }
                self.anchor = Some(path.clone());
                self.cursor = Some(path);
            }
            (toggle, true) => {
                if !toggle {
                    self.selected.clear();
                }
                self.extend_to(rows, index);
            }
        }
    }

    pub fn move_to<R: VisibleRows + ?Sized>(
        &mut self,
        rows: &R,
        index: usize,
        change: SelectionChange,
    ) {
        if index >= rows.len() {
            return;
        }
        match change {
            SelectionChange::Replace => self.select_only(rows.path(index)),
            SelectionChange::Extend => {
                self.selected.clear();
                self.extend_to(rows, index);
            }
            SelectionChange::Preserve => self.cursor = Some(rows.path(index)),
        }
    }

    /// Ctrl+Space: toggle the row under the cursor.
    pub fn toggle_cursor<R: VisibleRows + ?Sized>(&mut self, rows: &R) {
        if let Some(i) = self.cursor_index(rows) {
            self.click(
                rows,
                i,
                ClickModifiers {
                    toggle: true,
                    range: false,
                },
            );
        }
    }

    pub fn select_all<R: VisibleRows + ?Sized>(&mut self, rows: &R) {
        self.selected = (0..rows.len()).map(|i| rows.path(i)).collect();
    }

    pub fn select_only(&mut self, path: String) {
        self.selected.clear();
        self.selected.insert(path.clone());
        self.anchor = Some(path.clone());
        self.cursor = Some(path);
    }

    /// Selects `paths` (e.g. just-pasted or created entries), cursor on the first.
    pub fn select_paths(&mut self, paths: impl IntoIterator<Item = String>) {
        self.selected = paths.into_iter().collect();
        let first = self.selected.iter().min().cloned();
        self.anchor = first.clone();
        self.cursor = first;
    }

    pub fn clear(&mut self) {
        self.selected.clear();
    }

    /// Moves the keyboard cursor (and range anchor) without selecting.
    pub fn set_cursor(&mut self, path: String) {
        self.anchor = Some(path.clone());
        self.cursor = Some(path);
    }

    /// Replaces the selected set, keeping cursor and anchor (Ctrl+A).
    pub fn set_selected(&mut self, paths: impl IntoIterator<Item = String>) {
        self.selected = paths.into_iter().collect();
    }

    /// A marquee's covered paths: they replace the selected set, or with
    /// `additive` (Ctrl/Cmd held at the press) join it. Cursor and anchor
    /// stay where they were (TraceExplorer #61). Returns whether the set
    /// changed.
    pub fn apply_band(&mut self, paths: Vec<String>, additive: bool) -> bool {
        if additive {
            let before = self.selected.len();
            self.selected.extend(paths);
            return self.selected.len() != before;
        }
        let next: HashSet<String> = paths.into_iter().collect();
        if next == self.selected {
            return false;
        }
        self.selected = next;
        true
    }

    /// Drop selected paths that are no longer listed (deleted, filtered out).
    pub fn retain_listed<R: VisibleRows + ?Sized>(&mut self, rows: &R) {
        self.selected.retain(|p| rows.index_of(p).is_some());
    }

    /// After rows disappear (a peek closed, the tree flattened): a cursor
    /// or anchor that is no longer listed moves to its nearest listed
    /// ancestor (the folder that held it), or clears.
    pub fn lift_to_listed<R: VisibleRows + ?Sized>(&mut self, rows: &R) {
        let lift = |p: Option<String>| {
            let mut at = p?;
            loop {
                if rows.index_of(&at).is_some() {
                    return Some(at);
                }
                at = crate::domain::paths::parent(&at)?;
            }
        };
        self.cursor = lift(self.cursor.take());
        self.anchor = lift(self.anchor.take());
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn extend_to<R: VisibleRows + ?Sized>(&mut self, rows: &R, index: usize) {
        let anchor_index = match self.anchor.as_deref().and_then(|a| rows.index_of(a)) {
            Some(i) => i,
            None => {
                self.anchor = Some(rows.path(index));
                index
            }
        };
        let (lo, hi) = (anchor_index.min(index), anchor_index.max(index));
        for i in lo..=hi {
            self.selected.insert(rows.path(i));
        }
        self.cursor = Some(rows.path(index));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<String> {
        (0..6).map(|i| format!("/d/{i}")).collect()
    }

    #[test]
    fn a_band_replaces_or_adds_and_keeps_cursor_and_anchor() {
        let r = rows();
        let mut sel = Selection::default();
        sel.click(r.as_slice(), 4, ClickModifiers::default());
        assert!(sel.apply_band(vec![r[1].clone(), r[2].clone()], false));
        assert_eq!(picked(&sel, &r), [1, 2]);
        assert_eq!(sel.cursor(), Some(r[4].as_str()), "cursor stays put");
        assert_eq!(sel.anchor(), Some(r[4].as_str()), "anchor stays put");
        assert!(
            !sel.apply_band(vec![r[2].clone(), r[1].clone()], false),
            "same set"
        );
        assert!(sel.apply_band(vec![r[5].clone()], true));
        assert_eq!(picked(&sel, &r), [1, 2, 5]);
        assert!(
            !sel.apply_band(vec![r[1].clone()], true),
            "already selected"
        );
        assert!(sel.apply_band(Vec::new(), false));
        assert!(sel.is_empty());
    }

    fn picked(sel: &Selection, rows: &[String]) -> Vec<usize> {
        sel.ordered(rows)
            .iter()
            .map(|p| rows.index_of(p).unwrap())
            .collect()
    }

    const PLAIN: ClickModifiers = ClickModifiers {
        toggle: false,
        range: false,
    };
    const CTRL: ClickModifiers = ClickModifiers {
        toggle: true,
        range: false,
    };
    const SHIFT: ClickModifiers = ClickModifiers {
        toggle: false,
        range: true,
    };
    const CTRL_SHIFT: ClickModifiers = ClickModifiers {
        toggle: true,
        range: true,
    };

    #[test]
    fn plain_click_replaces_and_anchors() {
        let r = rows();
        let mut s = Selection::default();
        s.click(r.as_slice(), 1, PLAIN);
        s.click(r.as_slice(), 3, PLAIN);
        assert_eq!(picked(&s, &r), vec![3]);
        assert_eq!(s.anchor(), Some("/d/3"));
    }

    #[test]
    fn shift_click_selects_range_from_anchor_in_either_direction() {
        let r = rows();
        let mut s = Selection::default();
        s.click(r.as_slice(), 3, PLAIN);
        s.click(r.as_slice(), 5, SHIFT);
        assert_eq!(picked(&s, &r), vec![3, 4, 5]);
        s.click(r.as_slice(), 1, SHIFT);
        assert_eq!(
            picked(&s, &r),
            vec![1, 2, 3],
            "range re-pivots on the same anchor"
        );
    }

    #[test]
    fn ctrl_click_toggles_and_ctrl_shift_adds_range() {
        let r = rows();
        let mut s = Selection::default();
        s.click(r.as_slice(), 0, PLAIN);
        s.click(r.as_slice(), 2, CTRL);
        assert_eq!(picked(&s, &r), vec![0, 2]);
        s.click(r.as_slice(), 2, CTRL);
        assert_eq!(picked(&s, &r), vec![0]);
        s.click(r.as_slice(), 4, CTRL);
        s.click(r.as_slice(), 5, CTRL_SHIFT);
        assert_eq!(picked(&s, &r), vec![0, 4, 5]);
    }

    #[test]
    fn keyboard_moves() {
        let r = rows();
        let mut s = Selection::default();
        s.move_to(r.as_slice(), 2, SelectionChange::Replace);
        s.move_to(r.as_slice(), 4, SelectionChange::Extend);
        assert_eq!(picked(&s, &r), vec![2, 3, 4]);
        s.move_to(r.as_slice(), 5, SelectionChange::Preserve);
        assert_eq!(picked(&s, &r), vec![2, 3, 4]);
        assert_eq!(s.cursor_index(r.as_slice()), Some(5));
        s.toggle_cursor(r.as_slice());
        assert_eq!(picked(&s, &r), vec![2, 3, 4, 5]);
    }

    #[test]
    fn selection_survives_reorder_and_drops_vanished_rows() {
        let r = rows();
        let mut s = Selection::default();
        s.click(r.as_slice(), 1, PLAIN);
        s.click(r.as_slice(), 2, CTRL);
        let mut reordered = r.clone();
        reordered.reverse();
        reordered.retain(|p| p != "/d/2");
        s.retain_listed(reordered.as_slice());
        assert_eq!(s.ordered(reordered.as_slice()), vec!["/d/1".to_string()]);
    }

    #[test]
    fn out_of_range_and_empty_inputs_are_ignored() {
        let r: Vec<String> = Vec::new();
        let mut s = Selection::default();
        s.click(r.as_slice(), 0, PLAIN);
        s.move_to(r.as_slice(), 3, SelectionChange::Extend);
        assert!(s.is_empty());
        assert_eq!(s.cursor_index(r.as_slice()), None);
    }

    #[test]
    fn cursor_falls_back_to_first_selected_then_zero() {
        let r = rows();
        let mut s = Selection::default();
        assert_eq!(s.cursor_index(r.as_slice()), Some(0));
        s.select_paths(["/d/4".to_string(), "/d/2".to_string()]);
        s.cursor = Some("/gone".into());
        assert_eq!(s.cursor_index(r.as_slice()), Some(2));
    }
}

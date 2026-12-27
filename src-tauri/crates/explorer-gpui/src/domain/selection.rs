//! Selection, anchor and keyboard cursor keyed by canonical wire path
//! (ADR 0031), so they survive re-sorting and watcher refreshes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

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

#[derive(Debug, Clone, Default)]
pub struct Selection {
    selected: Picks,
    anchor: Option<String>,
    cursor: Option<String>,
}

/// Each selected path and when it was picked: later is larger, one gesture's
/// paths are equal.
#[derive(Debug, Clone, Default)]
struct Picks {
    paths: HashMap<String, u64>,
    /// Which paths these are: every edit takes a value no selection had, so
    /// two equal revisions are the same paths. 0 while never picked.
    revision: u64,
}

impl Picks {
    fn edit(&mut self) -> &mut HashMap<String, u64> {
        self.revision = next_pick();
        &mut self.paths
    }
}

impl std::ops::Deref for Picks {
    type Target = HashMap<String, u64>;
    fn deref(&self) -> &Self::Target {
        &self.paths
    }
}

/// The order of picks across every pane, so files picked in several panes can
/// be put in the order they were clicked.
fn next_pick() -> u64 {
    static PICKS: AtomicU64 = AtomicU64::new(1);
    PICKS.fetch_add(1, Ordering::Relaxed)
}

/// The entries picked in several panes, each with when, in the order they were
/// picked and each once. The first pane is the active one: all it has selected
/// counts, but in the others only what somebody picked, not the entry a folder
/// opens on (time 0).
pub fn in_pick_order(
    panes: impl IntoIterator<Item = Vec<(u64, String, bool)>>,
) -> Vec<(String, bool)> {
    let panes = panes.into_iter().enumerate();
    let mut picks: Vec<(u64, String, bool)> = panes
        .flat_map(|(i, entries)| {
            entries
                .into_iter()
                .filter(move |(at, ..)| i == 0 || *at > 0)
        })
        .collect();
    picks.sort_by_key(|(at, ..)| *at);
    let mut seen = std::collections::HashSet::new();
    picks.retain(|(_, path, _)| seen.insert(path.clone()));
    picks
        .into_iter()
        .map(|(_, path, is_dir)| (path, is_dir))
        .collect()
}

/// When its files were picked is no part of what is selected.
impl PartialEq for Selection {
    fn eq(&self, other: &Self) -> bool {
        self.anchor == other.anchor && self.cursor == other.cursor && self.same_paths(other)
    }
}

impl Selection {
    fn same_paths(&self, other: &Self) -> bool {
        self.selected.len() == other.selected.len()
            && self.selected.keys().all(|p| other.is_selected(p))
    }

    /// When `path` was picked.
    pub fn picked_at(&self, path: &str) -> Option<u64> {
        self.selected.get(path).copied()
    }

    /// Selects `path` as a folder's first entry, which nobody picked.
    pub fn select_default(&mut self, path: String) {
        self.clear();
        self.selected.edit().insert(path.clone(), 0);
        self.anchor = Some(path.clone());
        self.cursor = Some(path);
    }

    /// Whether only the folder's first entry is selected, by nobody.
    pub fn is_default(&self) -> bool {
        self.selected.len() == 1 && self.selected.values().all(|&at| at == 0)
    }

    /// Selects `paths` as one gesture; those selected already stay as they
    /// were picked.
    fn pick(&mut self, paths: impl IntoIterator<Item = String>) {
        let at = next_pick();
        for path in paths {
            self.selected.edit().entry(path).or_insert(at);
        }
    }

    pub fn is_selected(&self, path: &str) -> bool {
        self.selected.contains_key(path)
    }

    pub fn count(&self) -> usize {
        self.selected.len()
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    /// Changes whenever the selected paths do, and never repeats: what is
    /// worked out from them holds while it stays.
    pub fn revision(&self) -> u64 {
        self.selected.revision
    }

    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }

    pub fn anchor(&self) -> Option<&str> {
        self.anchor.as_deref()
    }

    /// Selected paths, in no order.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.selected.keys().map(String::as_str)
    }

    /// Selected paths in display order.
    pub fn ordered<R: VisibleRows + ?Sized>(&self, rows: &R) -> Vec<String> {
        if self.selected.is_empty() {
            return Vec::new();
        }
        let mut indexed: Vec<(usize, &String)> = self
            .selected
            .keys()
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
        let first_selected = self.selected.keys().filter_map(|p| rows.index_of(p)).min();
        Some(first_selected.unwrap_or(0))
    }

    pub fn click<R: VisibleRows + ?Sized>(&mut self, rows: &R, index: usize, mods: ClickModifiers) {
        if index >= rows.len() {
            return;
        }
        let path = rows.path(index);
        match (mods.toggle, mods.range) {
            (false, false) => self.select_only(path),
            (true, false) => self.toggle(path),
            (toggle, true) => {
                if !toggle {
                    self.clear();
                }
                self.extend_to(rows, index);
            }
        }
    }

    /// The file at `from` is at `to` now, selected as it was.
    pub fn follow(&mut self, from: &str, to: &str) {
        if let Some(at) = self.selected.edit().remove(from) {
            self.selected.edit().insert(to.to_string(), at);
        }
        for place in [&mut self.anchor, &mut self.cursor] {
            if place.as_deref() == Some(from) {
                *place = Some(to.to_string());
            }
        }
    }

    /// Adds `path` to the selection, or takes it out.
    pub fn toggle(&mut self, path: String) {
        if self.selected.edit().remove(&path).is_none() {
            self.pick([path.clone()]);
        }
        self.anchor = Some(path.clone());
        self.cursor = Some(path);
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
                self.clear();
                self.extend_to(rows, index);
            }
            SelectionChange::Preserve => self.cursor = Some(rows.path(index)),
        }
    }

    pub fn select_only(&mut self, path: String) {
        self.clear();
        self.pick([path.clone()]);
        self.anchor = Some(path.clone());
        self.cursor = Some(path);
    }

    /// Selects `paths` (e.g. just-pasted or created entries), cursor on the first.
    pub fn select_paths(&mut self, paths: impl IntoIterator<Item = String>) {
        self.set_selected(paths);
        let first = self.selected.keys().min().cloned();
        self.anchor = first.clone();
        self.cursor = first;
    }

    /// Adds `paths` to the selection; the cursor and anchor stay.
    pub fn add_paths(&mut self, paths: impl IntoIterator<Item = String>) {
        self.pick(paths);
    }

    pub fn clear(&mut self) {
        self.selected.edit().clear();
    }

    /// Moves the keyboard cursor (and range anchor) without selecting.
    pub fn set_cursor(&mut self, path: String) {
        self.anchor = Some(path.clone());
        self.cursor = Some(path);
    }

    /// Replaces the selected set, keeping cursor and anchor (Ctrl+A).
    pub fn set_selected(&mut self, paths: impl IntoIterator<Item = String>) {
        self.clear();
        self.pick(paths);
    }

    /// A marquee's covered paths: they replace the selected set, or with
    /// `additive` (Ctrl/Cmd held at the press) join it. Cursor and anchor
    /// stay where they were (TraceExplorer #61). Returns whether the set
    /// changed.
    pub fn apply_band(&mut self, paths: Vec<String>, additive: bool) -> bool {
        if additive {
            let before = self.selected.len();
            self.pick(paths);
            return self.selected.len() != before;
        }
        // What the band still covers keeps its place among the picks.
        let before = std::mem::take(self.selected.edit());
        let at = next_pick();
        *self.selected.edit() = paths
            .into_iter()
            .map(|p| {
                let picked = before.get(&p).copied().unwrap_or(at);
                (p, picked)
            })
            .collect();
        self.selected.len() != before.len() || !self.selected.keys().all(|p| before.contains_key(p))
    }

    /// Drop selected paths that are no longer listed (deleted, filtered out).
    pub fn retain_listed<R: VisibleRows + ?Sized>(&mut self, rows: &R) {
        self.selected
            .edit()
            .retain(|p, _| rows.index_of(p).is_some());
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
        self.pick((lo..=hi).map(|i| rows.path(i)));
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
    fn picks_of_several_panes_come_in_the_order_they_were_made() {
        let entries = |sel: &Selection| -> Vec<(u64, String, bool)> {
            let mut paths: Vec<&str> = sel.iter().collect();
            paths.sort_unstable();
            let at = |p: &str| sel.picked_at(p).unwrap();
            paths
                .iter()
                .map(|p| (at(p), p.to_string(), false))
                .collect()
        };
        let [mut left, mut right, mut idle] = std::array::from_fn(|_| Selection::default());
        left.select_only("/l/2".into());
        right.select_only("/r/1".into());
        left.toggle("/l/1".into());
        left.toggle("/shared".into());
        right.toggle("/shared".into());
        idle.select_default("/i/first".into());
        let picks = |panes: [&Selection; 3]| {
            let all = in_pick_order(panes.map(&entries));
            all.into_iter().map(|(p, _)| p).collect::<Vec<_>>()
        };
        let order = ["/l/2", "/r/1", "/l/1", "/shared"];
        assert_eq!(picks([&left, &right, &idle]), order);
        assert_eq!(picks([&right, &left, &idle]), order);
        // What the active pane has selected counts, whoever selected it.
        assert_eq!(picks([&idle, &left, &right])[0], "/i/first");
        assert!(in_pick_order([]).is_empty());
    }

    #[test]
    fn a_selection_follows_a_file_that_moved() {
        let mut sel = Selection::default();
        sel.select_only("/tmp/a".into());
        sel.toggle("/d/b".into());
        sel.follow("/tmp/a", "/d/a");
        sel.follow("/not/selected", "/d/c");
        let mut paths: Vec<&str> = sel.iter().collect();
        paths.sort_unstable();
        assert_eq!(paths, ["/d/a", "/d/b"]);
        assert!(sel.picked_at("/d/a") < sel.picked_at("/d/b"));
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

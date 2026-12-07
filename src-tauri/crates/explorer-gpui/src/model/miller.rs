//! The ancestor listings behind one pane's Miller columns
//! (`state/miller-columns.svelte.ts`, #598, #1642).
//!
//! The columns list folders outside the pane's own listing, so they keep
//! their own bounded cache. Every read carries a ticket and only the newest
//! read of a folder settles: a slow listing can never overwrite the one that
//! superseded it (#1642). A shown column re-reads on a watcher change (after
//! the view's debounce) and at once after a local mutation (#598); a hidden
//! one is evicted instead, so it re-reads when it returns. Emptiness answers
//! for "hide empty folders" are cached per hidden-file setting (A:053), and
//! late probe answers that a newer question superseded are dropped.

use std::collections::{HashMap, HashSet};

use crate::domain::miller::ColumnEntry;
use crate::domain::paths;

/// Listings kept beyond the shown columns (`MAX_CACHED_LISTINGS`).
pub const MAX_CACHED: usize = 50;

#[derive(Debug, Default, Clone)]
struct Slot {
    /// The read in flight, if any; only it may settle.
    pending: Option<u64>,
    entries: Option<Vec<ColumnEntry>>,
}

/// A read to run: list `path`'s folders, then call [`MillerListings::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Load {
    pub path: String,
    pub ticket: u64,
}

/// Emptiness questions to answer, then [`MillerListings::apply_probe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub paths: Vec<String>,
    pub ticket: u64,
    pub show_hidden: bool,
}

#[derive(Debug, Default)]
pub struct MillerListings {
    slots: HashMap<String, Slot>,
    /// Recency, oldest first.
    order: Vec<String>,
    shown: Vec<String>,
    /// Shown columns whose watcher refresh has not run yet.
    dirty: HashSet<String>,
    next: u64,
    empty: HashMap<String, bool>,
    empty_hidden: bool,
    probes: HashMap<String, u64>,
}

impl MillerListings {
    fn ticket(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn touch(&mut self, path: &str) {
        self.order.retain(|p| p != path);
        self.order.push(path.to_string());
    }

    fn evict(&mut self, path: &str) {
        self.slots.remove(path);
        self.order.retain(|p| p != path);
    }

    fn load(&mut self, path: &str) -> Load {
        let ticket = self.ticket();
        self.dirty.remove(path);
        self.slots.entry(path.to_string()).or_default().pending = Some(ticket);
        self.touch(path);
        Load {
            path: path.to_string(),
            ticket,
        }
    }

    pub fn shown(&self) -> &[String] {
        &self.shown
    }

    /// Reconciles the shown columns and returns the reads to start: every
    /// column entering view (a returning one keeps its cached rows on screen
    /// while it re-reads) and every shown one without rows. A column leaving
    /// with a refresh still due, or with no rows yet, is forgotten.
    pub fn show(&mut self, paths: &[String]) -> Vec<Load> {
        let leaving: Vec<String> = self
            .shown
            .iter()
            .filter(|p| !paths.contains(p))
            .cloned()
            .collect();
        for path in leaving {
            let stale = self.dirty.remove(&path);
            let rowless = self.slots.get(&path).is_none_or(|s| s.entries.is_none());
            if stale || rowless {
                self.evict(&path);
            } else if let Some(slot) = self.slots.get_mut(&path) {
                slot.pending = None;
            }
        }
        let mut loads = Vec::new();
        for path in paths {
            let entering = !self.shown.contains(path);
            if entering {
                self.forget_emptiness(path);
            }
            let rowless = self.slots.get(path).is_none_or(|s| s.entries.is_none());
            let pending = self.slots.get(path).is_some_and(|s| s.pending.is_some());
            if entering || (rowless && !pending) {
                loads.push(self.load(path));
            }
        }
        self.shown = paths.to_vec();
        loads
    }

    /// Settles a read. Only the newest read of a shown folder lands; a failed
    /// one keeps what the column showed. Returns whether anything changed.
    pub fn apply(&mut self, load: &Load, result: Result<Vec<ColumnEntry>, String>) -> bool {
        let Some(slot) = self.slots.get_mut(&load.path) else {
            return false;
        };
        if slot.pending != Some(load.ticket) {
            return false;
        }
        slot.pending = None;
        let Ok(mut entries) = result else {
            return false;
        };
        entries.sort_by(|a, b| explorer_core::collation::cmp_wire_names(&a.name, &b.name));
        slot.entries = Some(entries);
        self.touch(&load.path);
        self.trim();
        true
    }

    fn trim(&mut self) {
        let mut i = 0;
        while self.slots.len() > MAX_CACHED + self.shown.len() && i < self.order.len() {
            let path = self.order[i].clone();
            if self.shown.contains(&path) {
                i += 1;
            } else {
                self.evict(&path);
            }
        }
    }

    /// A watcher saw `path` change; its re-read is scheduled (debounced).
    pub fn mark_dirty(&mut self, path: &str) {
        self.forget_emptiness(path);
        if self.shown.iter().any(|p| p == path) {
            self.dirty.insert(path.to_string());
        } else {
            self.evict(path);
        }
    }

    /// `path` changed (a due watcher refresh, or a local mutation, #598): a
    /// shown column re-reads now, a hidden one is forgotten.
    pub fn changed(&mut self, path: &str) -> Option<Load> {
        self.forget_emptiness(path);
        if self.shown.iter().any(|p| p == path) {
            Some(self.load(path))
        } else {
            self.dirty.remove(path);
            self.evict(path);
            None
        }
    }

    /// The folders a column lists, sorted by name; `None` until read.
    pub fn entries(&self, path: &str) -> Option<&[ColumnEntry]> {
        self.slots.get(path)?.entries.as_deref()
    }

    /// Whether `path` has no visible entries, as last answered under the
    /// current hidden-file setting.
    pub fn is_empty(&self, path: &str, show_hidden: bool) -> Option<bool> {
        (self.empty_hidden == show_hidden)
            .then(|| self.empty.get(path).copied())
            .flatten()
    }

    /// Emptiness questions for the folders of a shown column that have no
    /// answer under `show_hidden` (none asked twice while in flight).
    pub fn probe(&mut self, column: &str, show_hidden: bool) -> Option<Probe> {
        if self.empty_hidden != show_hidden {
            self.empty.clear();
            self.probes.clear();
            self.empty_hidden = show_hidden;
        }
        let paths: Vec<String> = self
            .entries(column)?
            .iter()
            .filter(|e| !self.empty.contains_key(&e.path) && !self.probes.contains_key(&e.path))
            .map(|e| e.path.clone())
            .collect();
        if paths.is_empty() {
            return None;
        }
        let ticket = self.ticket();
        for p in &paths {
            self.probes.insert(p.clone(), ticket);
        }
        Some(Probe {
            paths,
            ticket,
            show_hidden,
        })
    }

    /// Records answers that no newer question superseded.
    pub fn apply_probe(&mut self, probe: &Probe, answers: Vec<(String, bool)>) -> bool {
        if probe.show_hidden != self.empty_hidden {
            return false;
        }
        let mut changed = false;
        for (path, answer) in answers {
            if self.probes.get(&path) != Some(&probe.ticket) {
                continue;
            }
            self.probes.remove(&path);
            // A folder that could not be read answers "not empty" (the
            // platform probe never ghosts on a guess) and is remembered as
            // such: otherwise every render would ask about it again. A
            // change to it forgets the answer, as for any other.
            changed |= self.empty.insert(path, answer) != Some(answer);
        }
        changed
    }

    /// A change in `path` can change its own emptiness, its parent's, and
    /// that of its children.
    fn forget_emptiness(&mut self, path: &str) {
        let parent = paths::parent(path);
        let affected = |c: &String| {
            c == path || Some(c) == parent.as_ref() || paths::parent(c).as_deref() == Some(path)
        };
        self.empty.retain(|c, _| !affected(c));
        self.probes.retain(|c, _| !affected(c));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(dir: &str, name: &str) -> ColumnEntry {
        ColumnEntry {
            name: name.into(),
            path: format!("{dir}/{name}"),
        }
    }

    fn names(m: &MillerListings, path: &str) -> Option<Vec<String>> {
        m.entries(path)
            .map(|es| es.iter().map(|e| e.name.clone()).collect())
    }

    #[test]
    fn a_slow_listing_cannot_overwrite_the_newer_one() {
        let mut m = MillerListings::default();
        let first = m.show(&["/a".into()]).remove(0);
        // A change re-reads while the first read is still out.
        let second = m.changed("/a").unwrap();
        assert!(m.apply(&second, Ok(vec![e("/a", "new")])));
        assert!(!m.apply(&first, Ok(vec![e("/a", "old")])), "superseded");
        assert_eq!(names(&m, "/a").unwrap(), ["new"]);
    }

    #[test]
    fn rows_are_sorted_by_name_case_insensitively() {
        let mut m = MillerListings::default();
        let load = m.show(&["/a".into()]).remove(0);
        m.apply(&load, Ok(vec![e("/a", "b"), e("/a", "C"), e("/a", "a")]));
        assert_eq!(names(&m, "/a").unwrap(), ["a", "b", "C"]);
        let load = m.changed("/a").unwrap();
        m.apply(&load, Ok(vec![e("/a", "zed"), e("/a", "Éclair")]));
        assert_eq!(names(&m, "/a").unwrap(), ["Éclair", "zed"], "collated");
    }

    #[test]
    fn a_failed_read_keeps_what_the_column_showed() {
        let mut m = MillerListings::default();
        let load = m.show(&["/a".into()]).remove(0);
        m.apply(&load, Ok(vec![e("/a", "x")]));
        let again = m.changed("/a").unwrap();
        assert!(!m.apply(&again, Err("gone".into())));
        assert_eq!(names(&m, "/a").unwrap(), ["x"]);
    }

    #[test]
    fn a_returning_column_keeps_its_rows_while_it_rereads() {
        let mut m = MillerListings::default();
        let load = m.show(&["/a".into()]).remove(0);
        m.apply(&load, Ok(vec![e("/a", "x")]));
        assert!(m.show(&["/b".into()]).len() == 1);
        let back = m.show(&["/a".into()]);
        assert_eq!(back.len(), 1, "re-reads on return");
        assert_eq!(names(&m, "/a").unwrap(), ["x"], "cached rows meanwhile");
    }

    #[test]
    fn a_column_leaving_with_a_refresh_due_is_forgotten() {
        let mut m = MillerListings::default();
        let load = m.show(&["/a".into()]).remove(0);
        m.apply(&load, Ok(vec![e("/a", "x")]));
        m.mark_dirty("/a");
        m.show(&[]);
        assert_eq!(m.entries("/a"), None, "its cache was stale");
        // A change to a hidden column forgets it too.
        let load = m.show(&["/b".into()]).remove(0);
        m.apply(&load, Ok(vec![]));
        m.show(&[]);
        assert!(m.entries("/b").is_some());
        assert_eq!(m.changed("/b"), None);
        assert_eq!(m.entries("/b"), None);
    }

    #[test]
    fn a_local_change_rereads_a_shown_column_at_once() {
        let mut m = MillerListings::default();
        let load = m.show(&["/a".into()]).remove(0);
        m.apply(&load, Ok(vec![e("/a", "x"), e("/a", "y")]));
        let again = m.changed("/a").expect("shown: re-read");
        assert!(m.apply(&again, Ok(vec![e("/a", "y")])));
        assert_eq!(names(&m, "/a").unwrap(), ["y"]);
    }

    #[test]
    fn the_cache_is_bounded_but_never_drops_a_shown_column() {
        let mut m = MillerListings::default();
        for i in 0..(MAX_CACHED + 10) {
            let p = format!("/d{i}");
            let load = m.show(std::slice::from_ref(&p)).remove(0);
            m.apply(&load, Ok(vec![]));
        }
        let shown = m.shown()[0].clone();
        assert!(m.entries(&shown).is_some());
        assert!(m.slots.len() <= MAX_CACHED + 1);
        assert_eq!(m.entries("/d0"), None, "oldest evicted");
    }

    #[test]
    fn emptiness_is_per_hidden_setting_and_late_answers_are_dropped() {
        let mut m = MillerListings::default();
        let load = m.show(&["/a".into()]).remove(0);
        m.apply(&load, Ok(vec![e("/a", "x"), e("/a", "y")]));
        let probe = m.probe("/a", false).unwrap();
        assert_eq!(probe.paths.len(), 2);
        assert_eq!(m.probe("/a", false), None, "already asked");
        // The question changes before the answer lands.
        m.changed("/a/x");
        let fresh = m.probe("/a", false).unwrap();
        assert_eq!(fresh.paths, ["/a/x"]);
        m.apply_probe(&probe, vec![("/a/x".into(), true), ("/a/y".into(), false)]);
        assert_eq!(m.is_empty("/a/x", false), None, "superseded answer dropped");
        assert_eq!(m.is_empty("/a/y", false), Some(false));
        m.apply_probe(&fresh, vec![("/a/x".into(), false)]);
        assert_eq!(m.is_empty("/a/x", false), Some(false));
        // Turning hidden files on asks again.
        assert_eq!(m.is_empty("/a/y", true), None);
        assert_eq!(m.probe("/a", true).unwrap().paths.len(), 2);
    }

    #[test]
    fn an_unreadable_folder_is_kept_and_not_asked_about_again() {
        let mut m = MillerListings::default();
        let load = m.show(&["/a".into()]).remove(0);
        m.apply(&load, Ok(vec![e("/a", "locked")]));
        let probe = m.probe("/a", false).unwrap();
        m.apply_probe(&probe, vec![("/a/locked".into(), false)]);
        assert_eq!(m.is_empty("/a/locked", false), Some(false), "kept");
        assert_eq!(m.probe("/a", false), None, "not asked again");
        // Until it changes.
        m.changed("/a/locked");
        assert_eq!(m.probe("/a", false).unwrap().paths, ["/a/locked"]);
    }
}

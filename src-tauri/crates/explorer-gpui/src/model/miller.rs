//! The ancestor columns of one pane's Miller view
//! (`state/miller-columns.svelte.ts`, #598, #1642).
//!
//! The columns list folders outside the pane's own listing; their listings
//! live in the pane's folder cache (`model::folders`), which orders reads so
//! a slow listing never overwrites the one that superseded it (#1642). Here
//! are the shown columns, each one's folders as drawn, and which of them a
//! watcher changed. A shown column re-reads on a watcher change (after the
//! view's debounce) and at once after a local mutation (#598); a hidden one
//! is forgotten instead, so it re-reads when it returns. A column entering
//! view draws its cached folders while it re-reads. Emptiness answers for
//! "hide empty folders" are cached per hidden-file setting (A:053), and late
//! probe answers that a newer question superseded are dropped.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use crate::domain::distinct_name::diff_points;
use crate::domain::miller::ColumnEntry;
use crate::domain::paths;
use crate::model::folders::{FolderListings, FolderLoad};

/// Emptiness questions to answer, then [`MillerListings::apply_probe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub paths: Vec<String>,
    pub ticket: u64,
    pub show_hidden: bool,
}

#[derive(Debug, Default)]
pub struct MillerListings {
    shown: Vec<String>,
    /// Each shown column's folders, sorted by name, from its last listing.
    entries: HashMap<String, Vec<ColumnEntry>>,
    /// Shown columns whose watcher refresh has not run yet.
    dirty: HashSet<String>,
    next: u64,
    empty: HashMap<String, bool>,
    empty_hidden: bool,
    probes: HashMap<String, u64>,
}

/// A listing's folders, sorted by name as the columns show them.
fn folders_of(arena: &explorer_core::DirArena) -> Vec<ColumnEntry> {
    let mut entries: Vec<ColumnEntry> = (0..arena.len() as u32)
        .filter_map(|i| arena.row(i))
        .filter(|r| r.is_dir())
        .map(|r| ColumnEntry {
            name: r.name_wire().into_owned(),
            path: r.path_wire(),
            is_git_repo: r.is_git_repo(),
            is_symlink: r.is_symlink(),
            diff_at: 0,
        })
        .collect();
    entries.sort_by(|a, b| explorer_core::collation::cmp_wire_names(&a.name, &b.name));
    let points = diff_points(entries.len(), |i| entries[i].name.as_bytes());
    for (entry, point) in entries.iter_mut().zip(points) {
        entry.diff_at = point as usize;
    }
    entries
}

impl MillerListings {
    fn ticket(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub fn shown(&self) -> &[String] {
        &self.shown
    }

    /// Reconciles the shown columns and returns the reads to start: every
    /// column entering view (it draws its cached folders while it re-reads)
    /// and every shown one without rows. A column leaving with a refresh
    /// still due is forgotten.
    pub fn show(
        &mut self,
        paths: &[String],
        folders: &mut FolderListings,
        now: Instant,
    ) -> Vec<FolderLoad> {
        let leaving: Vec<String> = self
            .shown
            .iter()
            .filter(|p| !paths.contains(p))
            .cloned()
            .collect();
        for path in leaving {
            self.entries.remove(&path);
            if self.dirty.remove(&path) {
                folders.forget(&path);
            }
        }
        let mut loads = Vec::new();
        for path in paths {
            if !self.shown.contains(path) {
                self.forget_emptiness(path);
                folders.mark_stale(path);
                if let Some(arena) = folders.listed(path) {
                    self.entries.insert(path.clone(), folders_of(arena));
                }
            }
            loads.extend(folders.want(path, now));
        }
        self.shown = paths.to_vec();
        loads
    }

    /// A read of `path` landed in the folder cache: a shown column takes its
    /// folders (a failed read keeps what it showed). Returns whether a
    /// column changed.
    pub fn landed(&mut self, path: &str, folders: &FolderListings) -> bool {
        if !self.shown.iter().any(|p| p == path) {
            return false;
        }
        match (folders.listed(path), folders.level(path)) {
            (Some(arena), Some(crate::model::folders::Level::Loaded(_))) => {
                self.entries.insert(path.to_string(), folders_of(arena));
                true
            }
            _ => false,
        }
    }

    /// A watcher saw `path` change; its re-read is scheduled (debounced).
    /// Returns true when no column shows it, so the cache can forget it.
    pub fn mark_dirty(&mut self, path: &str) -> bool {
        self.forget_emptiness(path);
        if self.shown.iter().any(|p| p == path) {
            self.dirty.insert(path.to_string());
            false
        } else {
            true
        }
    }

    /// `path` changed (a due watcher refresh, or a local mutation, #598): a
    /// shown column re-reads now; `None` for a hidden one, which the cache
    /// can forget.
    pub fn changed(
        &mut self,
        path: &str,
        folders: &mut FolderListings,
        now: Instant,
    ) -> Option<FolderLoad> {
        self.forget_emptiness(path);
        self.dirty.remove(path);
        self.shown
            .iter()
            .any(|p| p == path)
            .then(|| folders.read(path, now))
    }

    /// The folders a column lists, sorted by name; `None` until read.
    pub fn entries(&self, path: &str) -> Option<&[ColumnEntry]> {
        self.entries.get(path).map(Vec::as_slice)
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
    use explorer_core::{MemoryVfs, ScanOptions, Vfs};
    use std::sync::Arc;

    /// A column view over the pane's folder cache, reading from `v`.
    struct M {
        m: MillerListings,
        f: FolderListings,
        v: MemoryVfs,
    }

    fn fixture(dirs: &[(&str, &[&str])]) -> M {
        let v = MemoryVfs::new();
        for (dir, subdirs) in dirs {
            v.create_dir(dir);
            for name in *subdirs {
                v.upsert_subdir(dir, name, false, 1);
                v.create_dir(&format!("{dir}/{name}"));
            }
        }
        M {
            m: MillerListings::default(),
            f: FolderListings::default(),
            v,
        }
    }

    impl M {
        fn show(&mut self, paths: &[&str]) -> Vec<FolderLoad> {
            let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
            self.m.show(&paths, &mut self.f, Instant::now())
        }

        /// Runs `load` against the disk as it is now; whether it landed.
        fn read(&mut self, load: &FolderLoad) -> bool {
            let result = self
                .v
                .scan_dir(&load.path, &ScanOptions::default())
                .map(|(a, _)| Arc::new(a))
                .map_err(|e| e.to_string());
            let landed = self.f.apply(load, result);
            self.m.landed(&load.path, &self.f);
            landed
        }

        fn changed(&mut self, path: &str) -> Option<FolderLoad> {
            self.m.changed(path, &mut self.f, Instant::now())
        }

        fn names(&self, path: &str) -> Option<Vec<String>> {
            self.m
                .entries(path)
                .map(|es| es.iter().map(|e| e.name.clone()).collect())
        }
    }

    #[test]
    fn a_slow_listing_cannot_overwrite_the_newer_one() {
        let mut c = fixture(&[("/a", &["old"])]);
        let first = c.show(&["/a"]).remove(0);
        // A change re-reads while the first read is still out.
        c.v.remove_entry("/a", "old");
        c.v.upsert_subdir("/a", "new", false, 1);
        let second = c.changed("/a").unwrap();
        assert!(c.read(&second));
        c.v.upsert_subdir("/a", "old", false, 1);
        c.v.remove_entry("/a", "new");
        assert!(!c.read(&first), "superseded");
        assert_eq!(c.names("/a").unwrap(), ["new"]);
    }

    #[test]
    fn rows_are_the_folders_sorted_by_name_case_insensitively() {
        let mut c = fixture(&[("/a", &["b", "C", "a", "\u{c9}clair"])]);
        c.v.upsert_file("/a", "file.txt", 1, 1);
        let load = c.show(&["/a"]).remove(0);
        c.read(&load);
        assert_eq!(c.names("/a").unwrap(), ["a", "b", "C", "\u{c9}clair"]);
    }

    #[test]
    fn a_failed_read_keeps_what_the_column_showed() {
        let mut c = fixture(&[("/a", &["x"])]);
        let load = c.show(&["/a"]).remove(0);
        c.read(&load);
        let again = c.changed("/a").unwrap();
        c.f.apply(&again, Err("gone".into()));
        assert!(!c.m.landed("/a", &c.f));
        assert_eq!(c.names("/a").unwrap(), ["x"]);
    }

    #[test]
    fn a_returning_column_draws_its_cached_rows_while_it_rereads() {
        let mut c = fixture(&[("/a", &["x"]), ("/b", &[])]);
        let load = c.show(&["/a"]).remove(0);
        c.read(&load);
        assert_eq!(c.show(&["/b"]).len(), 1);
        assert_eq!(c.names("/a"), None, "hidden");
        let back = c.show(&["/a"]);
        assert_eq!(back.len(), 1, "re-reads on return");
        assert_eq!(c.names("/a").unwrap(), ["x"], "cached rows meanwhile");
    }

    #[test]
    fn a_column_leaving_with_a_refresh_due_is_forgotten() {
        let mut c = fixture(&[("/a", &["x"]), ("/b", &[])]);
        let load = c.show(&["/a"]).remove(0);
        c.read(&load);
        assert!(!c.m.mark_dirty("/a"), "shown: re-read after the debounce");
        c.show(&[]);
        assert!(c.f.listed("/a").is_none(), "its cache was stale");
        // A change heard for a hidden column lets the cache forget it.
        let load = c.show(&["/b"]).remove(0);
        c.read(&load);
        c.show(&[]);
        assert!(c.f.listed("/b").is_some());
        assert_eq!(c.changed("/b"), None);
        assert!(c.m.mark_dirty("/b"));
    }

    #[test]
    fn a_local_change_rereads_a_shown_column_at_once() {
        let mut c = fixture(&[("/a", &["x", "y"])]);
        let load = c.show(&["/a"]).remove(0);
        c.read(&load);
        c.v.remove_entry("/a", "x");
        let again = c.changed("/a").expect("shown: re-read");
        assert!(c.read(&again));
        assert_eq!(c.names("/a").unwrap(), ["y"]);
    }

    #[test]
    fn emptiness_is_per_hidden_setting_and_late_answers_are_dropped() {
        let mut c = fixture(&[("/a", &["x", "y"])]);
        let load = c.show(&["/a"]).remove(0);
        c.read(&load);
        let m = &mut c.m;
        let probe = m.probe("/a", false).unwrap();
        assert_eq!(probe.paths.len(), 2);
        assert_eq!(m.probe("/a", false), None, "already asked");
        // The question changes before the answer lands.
        m.forget_emptiness("/a/x");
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
        let mut c = fixture(&[("/a", &["locked"])]);
        let load = c.show(&["/a"]).remove(0);
        c.read(&load);
        let probe = c.m.probe("/a", false).unwrap();
        c.m.apply_probe(&probe, vec![("/a/locked".into(), false)]);
        assert_eq!(c.m.is_empty("/a/locked", false), Some(false), "kept");
        assert_eq!(c.m.probe("/a", false), None, "not asked again");
        // Until it changes.
        c.changed("/a/locked");
        assert_eq!(c.m.probe("/a", false).unwrap().paths, ["/a/locked"]);
    }
}

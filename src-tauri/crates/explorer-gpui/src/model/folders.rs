//! One pane's folder listings (SUB-6, USER-6): the single cache behind its
//! own folder, its Folder Peeks and its Miller columns.
//!
//! Every read of a folder takes a ticket here and only the newest read of a
//! folder settles, so a slow listing never overwrites the one that
//! superseded it (#1642), whichever view asked. A folder coming back into
//! view (Back, Forward, a reopened peek, a returning column) draws its last
//! listing at once and is read again; changes reach shown folders through
//! their watches, and a change heard for a folder nobody shows forgets it.
//! Bounded: folders in view stay, the rest are evicted oldest first.
//! GPUI-free; the view runs the reads and reports back.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use explorer_core::DirArena;

/// Listings kept beyond the folders in view (the peeks' #1509 cache, which
/// the Miller columns' 50 and the pane's history now share).
pub const CAPACITY: usize = 64;

/// A read to run: list `path`, then [`FolderListings::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderLoad {
    pub ticket: u64,
    pub path: String,
}

#[derive(Debug, Clone, Default)]
struct Listing {
    arena: Option<Arc<DirArena>>,
    /// The last read failed (the listing before it is kept).
    error: Option<String>,
    /// The read in flight and when it started; only it may settle.
    pending: Option<(u64, Instant)>,
    /// Needs a read: back in view, refreshed, or changed on disk.
    stale: bool,
    /// Last touched (eviction order).
    used: u64,
}

/// What a folder shows now.
#[derive(Debug, Clone, Copy)]
pub enum Level<'a> {
    Loaded(&'a Arc<DirArena>),
    /// Never listed, a read started at the instant given.
    Loading(Instant),
    Error(&'a str),
}

#[derive(Debug, Clone, Default)]
pub struct FolderListings {
    listings: HashMap<String, Listing>,
    next_ticket: u64,
    clock: u64,
}

impl FolderListings {
    fn slot(&mut self, path: &str) -> &mut Listing {
        self.clock += 1;
        let clock = self.clock;
        let slot = self.listings.entry(path.to_string()).or_default();
        slot.used = clock;
        slot
    }

    /// A read of `path` that supersedes any in flight: a local change, or
    /// the pane's own load.
    pub fn begin(&mut self, path: &str, now: Instant) -> FolderLoad {
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        let slot = self.slot(path);
        slot.pending = Some((ticket, now));
        slot.stale = false;
        FolderLoad {
            ticket,
            path: path.to_string(),
        }
    }

    /// A read of `path` unless it is listed and fresh, or one is in flight
    /// (a folder marked stale meanwhile is read again once it lands).
    pub fn want(&mut self, path: &str, now: Instant) -> Option<FolderLoad> {
        let slot = self.slot(path);
        let unread = slot.arena.is_none() && slot.error.is_none();
        if !(unread || slot.stale) || slot.pending.is_some() {
            return None;
        }
        Some(self.begin(path, now))
    }

    /// Settles a read. Only the newest read of `path` lands; a failure is
    /// recorded and keeps the listing before it. Returns whether it landed.
    pub fn apply(&mut self, load: &FolderLoad, result: Result<Arc<DirArena>, String>) -> bool {
        let Some(slot) = self.listings.get_mut(&load.path) else {
            return false;
        };
        if slot.pending.map(|(t, _)| t) != Some(load.ticket) {
            return false;
        }
        slot.pending = None;
        match result {
            Ok(arena) => {
                slot.arena = Some(arena);
                slot.error = None;
            }
            Err(e) => slot.error = Some(e),
        }
        true
    }

    /// `path`'s last listing, even if a later read failed.
    pub fn listed(&self, path: &str) -> Option<&Arc<DirArena>> {
        self.listings.get(path)?.arena.as_ref()
    }

    /// `path`'s last listing when its last read succeeded: what a folder
    /// coming back into view draws while it is read again.
    pub fn cached(&self, path: &str) -> Option<&Arc<DirArena>> {
        let slot = self.listings.get(path)?;
        slot.error
            .is_none()
            .then_some(slot.arena.as_ref())
            .flatten()
    }

    /// What `path` shows: a failed read wins over the listing before it.
    pub fn level(&self, path: &str) -> Option<Level<'_>> {
        let slot = self.listings.get(path)?;
        if let Some(e) = &slot.error {
            return Some(Level::Error(e));
        }
        if let Some(arena) = &slot.arena {
            return Some(Level::Loaded(arena));
        }
        slot.pending.map(|(_, since)| Level::Loading(since))
    }

    pub fn is_pending(&self, path: &str) -> bool {
        self.listings.get(path).is_some_and(|l| l.pending.is_some())
    }

    /// Whether `path` is being read with nothing to show meanwhile.
    pub fn is_loading(&self, path: &str) -> bool {
        matches!(self.level(path), Some(Level::Loading(_)))
    }

    pub fn mark_stale(&mut self, path: &str) {
        if let Some(l) = self.listings.get_mut(path) {
            l.stale = true;
        }
    }

    pub fn mark_all_stale(&mut self) {
        for l in self.listings.values_mut() {
            l.stale = true;
        }
    }

    /// Forgets `path` (a change heard while nobody shows it): a read in
    /// flight for it can no longer land.
    pub fn forget(&mut self, path: &str) {
        self.listings.remove(path);
    }

    /// Evicts the least recently used listings beyond [`CAPACITY`], never
    /// one `keep` names (in view). A read in flight for an evicted folder
    /// can no longer land, so a folder left mid-read holds no slot.
    pub fn trim(&mut self, keep: impl Fn(&str) -> bool) {
        let kept = self.listings.keys().filter(|p| keep(p)).count();
        let Some(excess) = self.listings.len().checked_sub(CAPACITY + kept) else {
            return;
        };
        let mut idle: Vec<(u64, String)> = self
            .listings
            .iter()
            .filter(|(p, _)| !keep(p))
            .map(|(p, l)| (l.used, p.clone()))
            .collect();
        idle.sort();
        for (_, path) in idle.into_iter().take(excess) {
            self.listings.remove(&path);
        }
    }

    pub fn len(&self) -> usize {
        self.listings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.listings.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arena(path: &str) -> Arc<DirArena> {
        Arc::new(DirArena::empty(path.to_string()))
    }

    #[test]
    fn only_the_newest_read_of_a_folder_lands() {
        let mut f = FolderListings::default();
        let now = Instant::now();
        let first = f.want("/a", now).expect("unread");
        assert_eq!(f.want("/a", now), None, "one read in flight");
        // A local change supersedes it.
        let second = f.begin("/a", now);
        assert!(f.apply(&second, Ok(arena("/a"))));
        assert!(!f.apply(&first, Ok(arena("/a"))), "superseded");
    }

    #[test]
    fn a_failed_read_keeps_the_listing_but_shows_the_error() {
        let mut f = FolderListings::default();
        let now = Instant::now();
        let load = f.begin("/a", now);
        f.apply(&load, Ok(arena("/a")));
        let again = f.begin("/a", now);
        assert!(f.apply(&again, Err("gone".into())));
        assert!(f.listed("/a").is_some(), "kept");
        assert!(f.cached("/a").is_none(), "not drawn on a return");
        assert!(matches!(f.level("/a"), Some(Level::Error("gone"))));
        let ok = f.begin("/a", now);
        f.apply(&ok, Ok(arena("/a")));
        assert!(matches!(f.level("/a"), Some(Level::Loaded(_))));
    }

    #[test]
    fn a_stale_folder_is_read_again_after_the_read_in_flight() {
        let mut f = FolderListings::default();
        let now = Instant::now();
        let load = f.want("/a", now).unwrap();
        f.mark_stale("/a");
        assert_eq!(f.want("/a", now), None, "in flight");
        f.apply(&load, Ok(arena("/a")));
        assert!(f.want("/a", now).is_some(), "the change after it is read");
        assert!(
            matches!(f.level("/a"), Some(Level::Loaded(_))),
            "drawn meanwhile"
        );
    }

    #[test]
    fn a_read_left_behind_is_evicted_like_any_other() {
        let mut f = FolderListings::default();
        let now = Instant::now();
        // The pane moved on mid-read: nobody shows the folder.
        let left = f.begin("/left", now);
        for i in 0..CAPACITY {
            let p = format!("/d{i}");
            let load = f.begin(&p, now);
            f.apply(&load, Ok(arena(&p)));
        }
        f.trim(|_| false);
        assert_eq!(f.len(), CAPACITY);
        assert!(!f.apply(&left, Ok(arena("/left"))), "dropped");
    }

    #[test]
    fn a_forgotten_folder_drops_its_late_read() {
        let mut f = FolderListings::default();
        let load = f.begin("/a", Instant::now());
        f.forget("/a");
        assert!(!f.apply(&load, Ok(arena("/a"))));
        assert!(f.level("/a").is_none());
    }

    #[test]
    fn the_cache_is_bounded_but_keeps_folders_in_view() {
        let mut f = FolderListings::default();
        let now = Instant::now();
        for i in 0..(CAPACITY + 10) {
            let p = format!("/d{i}");
            let load = f.begin(&p, now);
            f.apply(&load, Ok(arena(&p)));
        }
        f.begin("/d2", now);
        f.trim(|p| p == "/d0" || p == "/d2");
        assert_eq!(f.len(), CAPACITY + 2);
        assert!(f.listed("/d0").is_some(), "in view");
        assert!(f.is_pending("/d2"), "in view, being read");
        assert!(f.listed("/d1").is_none(), "oldest evicted");
        assert!(f.listed(&format!("/d{}", CAPACITY + 9)).is_some());
    }
}

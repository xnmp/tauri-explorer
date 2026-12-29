//! One pane's folder listings (SUB-6, USER-6): the single cache behind its
//! own folder, its Folder Peeks and its Miller columns.
//!
//! Every read takes a ticket and raises its folder's floor; only reads at
//! or above the floor settle, so a slow listing never overwrites the one
//! that superseded it (#1642). The pane's own read may be cancelled, so it
//! only raises the floor; the detached reads (peeks, columns, the press
//! prefetch) always land, so they alone mark a read in flight. A cancelled
//! read leaves nothing that blocks a later one.
//!
//! A folder coming back into view draws its last listing at once and is
//! read again; a change heard for a folder nobody shows forgets it. Bounded
//! by [`BYTE_BUDGET`], folders in view kept. GPUI-free.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use explorer_core::DirArena;

/// Heap the cached listings may hold together, measured by the arena itself
/// ([`DirArena::memory_bytes`]); folders in view are kept beyond it. An
/// entry costs about 50-100 bytes (27 fixed, the name, slack), so this is
/// roughly 200k entries per pane: half the WebView's 32 MB backend listing
/// cache, as every tab and split has its own; dozens of ordinary folders of
/// history; and a huge folder is let go as soon as it leaves view.
pub const BYTE_BUDGET: usize = 16 << 20;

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
    /// Reads with a lower ticket were superseded and cannot settle.
    floor: u64,
    /// A detached read in flight (it always lands) and when it started.
    reading: Option<(u64, Instant)>,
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
    /// These listings for another pane, which reads them anew: what is being
    /// read for this one does not land there.
    pub fn moved(&self) -> Self {
        let mut moved = self.clone();
        for listing in moved.listings.values_mut() {
            listing.reading = None;
            listing.stale = true;
        }
        moved
    }

    fn slot(&mut self, path: &str) -> &mut Listing {
        self.clock += 1;
        let clock = self.clock;
        let slot = self.listings.entry(path.to_string()).or_default();
        slot.used = clock;
        slot
    }

    /// The pane's own read of `path`, which supersedes any in flight. It
    /// may be cancelled, so it marks nothing in flight.
    pub fn begin(&mut self, path: &str) -> FolderLoad {
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        let slot = self.slot(path);
        slot.floor = ticket;
        slot.stale = false;
        FolderLoad {
            ticket,
            path: path.to_string(),
        }
    }

    /// A detached read of `path` that supersedes any in flight (a local
    /// change to a shown column). The caller must settle it.
    pub fn read(&mut self, path: &str, now: Instant) -> FolderLoad {
        let load = self.begin(path);
        self.slot(path).reading = Some((load.ticket, now));
        load
    }

    /// A detached read of `path` unless it is listed and fresh, or one is
    /// in flight (a folder marked stale meanwhile is read again once it
    /// lands).
    pub fn want(&mut self, path: &str, now: Instant) -> Option<FolderLoad> {
        let slot = self.slot(path);
        let unread = slot.arena.is_none() && slot.error.is_none();
        if !(unread || slot.stale) || slot.reading.is_some() {
            return None;
        }
        Some(self.read(path, now))
    }

    /// Settles a read. Only a read at or above the folder's floor lands; a
    /// failure is recorded and keeps the listing before it. Returns whether
    /// it landed.
    pub fn apply(&mut self, load: &FolderLoad, result: Result<Arc<DirArena>, String>) -> bool {
        let Some(slot) = self.listings.get_mut(&load.path) else {
            return false;
        };
        if slot.reading.is_some_and(|(t, _)| t == load.ticket) {
            slot.reading = None;
        }
        if load.ticket < slot.floor {
            return false;
        }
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
        slot.reading.map(|(_, since)| Level::Loading(since))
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

    /// Forgets `path` (a change heard while nobody shows it): a read in
    /// flight for it can no longer land.
    pub fn forget(&mut self, path: &str) {
        self.listings.remove(path);
    }

    /// Forgets `path` and every folder inside it (a change heard while
    /// nobody shows them: a rename, move or trash takes the subtree), unless
    /// `keep` names it (in view).
    pub fn forget_within(&mut self, path: &str, keep: impl Fn(&str) -> bool) {
        self.listings
            .retain(|p, _| keep(p) || !crate::domain::paths::is_within(p, path));
    }

    /// Lets go of folders out of view: those with nothing to draw at once,
    /// then the least recently used until the rest fit [`BYTE_BUDGET`].
    /// Never one `keep` names (in view) or one a detached read is settling.
    pub fn trim(&mut self, keep: impl Fn(&str) -> bool) {
        self.listings
            .retain(|p, l| l.arena.is_some() || l.reading.is_some() || keep(p));
        let mut idle: Vec<(u64, String, usize)> = self
            .listings
            .iter()
            .filter(|(p, l)| l.reading.is_none() && !keep(p))
            .map(|(p, l)| {
                (
                    l.used,
                    p.clone(),
                    l.arena.as_ref().map_or(0, |a| a.memory_bytes()),
                )
            })
            .collect();
        let mut total: usize = idle.iter().map(|(_, _, b)| b).sum();
        idle.sort();
        for (_, path, bytes) in idle {
            if total <= BYTE_BUDGET {
                break;
            }
            self.listings.remove(&path);
            total -= bytes;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arena(path: &str) -> Arc<DirArena> {
        Arc::new(DirArena::empty(path.to_string()))
    }

    /// A listing holding at least `bytes` of heap (the arena's own measure
    /// counts what it reserved).
    fn sized(path: &str, bytes: usize) -> Arc<DirArena> {
        // 51 bytes reserved per entry (names 24, columns 27).
        let b = explorer_core::DirArenaBuilder::with_capacity(path.to_string(), bytes.div_ceil(51));
        let arena = Arc::new(b.build());
        assert!(arena.memory_bytes() >= bytes);
        arena
    }

    fn listed(f: &mut FolderListings, path: &str, arena: Arc<DirArena>) {
        let load = f.begin(path);
        assert!(f.apply(&load, Ok(arena)));
    }

    #[test]
    fn only_the_newest_read_of_a_folder_lands() {
        let mut f = FolderListings::default();
        let now = Instant::now();
        let first = f.want("/a", now).expect("unread");
        assert_eq!(f.want("/a", now), None, "one read in flight");
        // The pane's own read supersedes it.
        let second = f.begin("/a");
        assert!(f.apply(&second, Ok(arena("/a"))));
        assert!(!f.apply(&first, Ok(arena("/a"))), "superseded");
    }

    #[test]
    fn a_cancelled_pane_read_blocks_no_later_read() {
        let mut f = FolderListings::default();
        let now = Instant::now();
        // The pane left mid-read: its read is dropped, never settled.
        let _cancelled = f.begin("/a");
        assert!(!f.is_loading("/a"), "nothing shown as loading for it");
        let peek = f.want("/a", now).expect("a peek still reads it");
        assert!(f.is_loading("/a"));
        assert!(f.apply(&peek, Ok(arena("/a"))));
        assert!(matches!(f.level("/a"), Some(Level::Loaded(_))));
    }

    #[test]
    fn a_superseded_detached_read_still_ends_its_wait() {
        let mut f = FolderListings::default();
        let now = Instant::now();
        let peek = f.want("/a", now).unwrap();
        let _pane = f.begin("/a");
        assert!(!f.apply(&peek, Ok(arena("/a"))), "superseded");
        // The pane's read was cancelled too: the next want reads again.
        assert!(f.want("/a", now).is_some());
    }

    #[test]
    fn a_failed_read_keeps_the_listing_but_shows_the_error() {
        let mut f = FolderListings::default();
        listed(&mut f, "/a", arena("/a"));
        let again = f.begin("/a");
        assert!(f.apply(&again, Err("gone".into())));
        assert!(f.listed("/a").is_some(), "kept");
        assert!(f.cached("/a").is_none(), "not drawn on a return");
        assert!(matches!(f.level("/a"), Some(Level::Error("gone"))));
        listed(&mut f, "/a", arena("/a"));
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
    fn a_forgotten_folder_takes_its_subtree_and_drops_late_reads() {
        let mut f = FolderListings::default();
        let now = Instant::now();
        let load = f.want("/p/a", now).unwrap();
        listed(&mut f, "/p/a/deep", arena("/p/a/deep"));
        listed(&mut f, "/p/ab", arena("/p/ab"));
        listed(&mut f, "/p/a/shown", arena("/p/a/shown"));
        f.forget_within("/p/a", |p| p == "/p/a/shown");
        assert!(!f.apply(&load, Ok(arena("/p/a"))), "dropped");
        assert!(f.level("/p/a").is_none());
        assert!(f.listed("/p/a/deep").is_none(), "inside it");
        assert!(f.listed("/p/ab").is_some(), "a sibling sharing the prefix");
        assert!(f.listed("/p/a/shown").is_some(), "in view");
    }

    #[test]
    fn folders_out_of_view_with_nothing_to_draw_are_let_go() {
        let mut f = FolderListings::default();
        let now = Instant::now();
        let _left = f.begin("/left");
        let peek = f.want("/reading", now).unwrap();
        f.trim(|_| false);
        assert!(f.want("/left", now).is_some(), "read afresh");
        assert!(
            f.apply(&peek, Ok(arena("/reading"))),
            "a read settling stays"
        );
    }

    #[test]
    fn the_cache_is_bounded_by_size_but_keeps_folders_in_view() {
        let mut f = FolderListings::default();
        listed(&mut f, "/here", sized("/here", BYTE_BUDGET));
        for i in 0..4 {
            let p = format!("/d{i}");
            listed(&mut f, &p, sized(&p, BYTE_BUDGET / 3));
        }
        listed(&mut f, "/small", sized("/small", 100));
        f.trim(|p| p == "/here");
        assert!(f.listed("/here").is_some(), "in view, however large");
        assert!(
            f.listed("/d0").is_none() && f.listed("/d1").is_none(),
            "oldest"
        );
        assert!(
            f.listed("/d2").is_some() && f.listed("/small").is_some(),
            "fit"
        );
        // Out of view, the large folder goes first by age, then the rest fit.
        f.trim(|_| false);
        assert!(f.listed("/here").is_none());
        assert!(f.listed("/small").is_some());
        let many: Vec<String> = (0..100).map(|i| format!("/m{i}")).collect();
        for p in &many {
            listed(&mut f, p, sized(p, 100));
        }
        f.trim(|_| false);
        assert!(many.iter().all(|p| f.listed(p).is_some()), "no count cap");
    }
}

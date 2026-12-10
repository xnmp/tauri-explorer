//! A pane's Folder Peek session: the expanded set, the open folders'
//! listings (ticketed, so a stale scan never lands), their List and Tiles
//! presentation memory, and the bounded listing walk the filter searches
//! (#1510). [`build_tree`] projects the pane's listing plus every reachable
//! open folder into the flat row model the views render (`domain::folder_peek`).
//! GPUI-free; the view layer runs the scans and reports back.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use explorer_core::{DirArena, PaneModel, RowRef, ScanOptions, SortSpec, Vfs};

use crate::domain::folder_peek::{
    self, Child, ExpandedPaths, Level, PeekCapability, PeekRow, PeekRows, ScanEntry,
    FILTER_MAX_DEPTH, FILTER_MAX_DIRECTORIES, FILTER_MAX_ENTRIES, LOADING_DELAY,
};
use crate::domain::list_flow::ListPeekMemory;
use crate::domain::spring_load::SpringState;
use crate::domain::tile_panels::BandSide;

/// Remembered listings of closed peeks kept for an instant reopen (#1509).
const LISTING_CACHE: usize = 64;

/// A peek folder scan the view must run and report back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeekLoad {
    pub ticket: u64,
    pub path: String,
}

#[derive(Debug, Clone, Default)]
struct PeekListing {
    arena: Option<Arc<DirArena>>,
    error: Option<String>,
    /// The scan in flight and when it started.
    pending: Option<(u64, Instant)>,
    /// Needs a rescan (reopened, refreshed or changed on disk).
    stale: bool,
    /// Last touched (for cache eviction).
    used: u64,
}

/// The filter's listing walk beneath one folder.
#[derive(Debug, Clone)]
struct FilterScan {
    root: String,
    ticket: u64,
    listings: Option<Arc<HashMap<String, Vec<ScanEntry>>>>,
}

#[derive(Debug, Clone, Default)]
pub struct PeekSession {
    pub expanded: ExpandedPaths,
    listings: HashMap<String, PeekListing>,
    next_ticket: u64,
    clock: u64,
    /// List stages and card heights (#1240, #1365).
    pub list: ListPeekMemory,
    /// Tiles panel sides kept while their folder stays open (§9.1).
    pub tile_sides: HashMap<String, BandSide>,
    /// Tiles band heights set by the grip, per folder.
    pub tile_heights: HashMap<String, f32>,
    filter_scan: Option<FilterScan>,
    /// Open folders reachable at the last `loads`.
    reachable: std::collections::HashSet<String>,
    /// Spring-loaded (temporary) peeks during a drag (#1242): projected into
    /// the tree and its loads, never into `expanded`, list memory or tile
    /// heights.
    pub spring: SpringState,
}

impl PeekSession {
    /// A session seeded with `expanded` (a restored tab, #1308).
    pub fn seeded(expanded: ExpandedPaths) -> Self {
        Self {
            expanded,
            ..Self::default()
        }
    }

    /// Opens or closes `path`. Opening a folder with a remembered listing
    /// shows it at once and revalidates it; closing forgets its List stage.
    pub fn toggle(&mut self, path: &str) -> bool {
        let open = self.expanded.toggle(path);
        if open {
            if let Some(l) = self.listings.get_mut(path) {
                l.stale = true;
            }
        } else {
            self.list.forget(path);
            self.tile_sides.remove(path);
        }
        open
    }

    /// The folders the tree shows open: the user's and the spring-loaded.
    pub fn open_folders(&self) -> std::borrow::Cow<'_, ExpandedPaths> {
        self.expanded.with_temporary(&self.spring.open)
    }

    pub fn collapse_all(&mut self) {
        self.expanded.clear();
        self.list.retain_open(|_| false);
        self.tile_sides.clear();
    }

    /// Every open folder's listing needs a rescan (F5, a mutation).
    pub fn mark_all_stale(&mut self) {
        for l in self.listings.values_mut() {
            l.stale = true;
        }
    }

    /// `path` changed on disk.
    pub fn mark_stale(&mut self, path: &str) {
        if let Some(l) = self.listings.get_mut(path) {
            l.stale = true;
        }
    }

    /// Scans to start for the `reachable` open folders: those never listed
    /// or stale, and not already scanning.
    pub fn loads(&mut self, reachable: &[String], now: Instant) -> Vec<PeekLoad> {
        let mut out = Vec::new();
        let previous = std::mem::take(&mut self.reachable);
        for path in reachable {
            self.clock += 1;
            let clock = self.clock;
            let listing = self.listings.entry(path.clone()).or_default();
            listing.used = clock;
            // A cached level that comes back into view (its parent reopened,
            // the view or setting changed back) went unwatched meanwhile:
            // paint it and revalidate.
            if !previous.contains(path) && listing.arena.is_some() {
                listing.stale = true;
            }
            let wanted = listing.arena.is_none() && listing.error.is_none() || listing.stale;
            if !wanted || listing.pending.is_some() {
                continue;
            }
            self.next_ticket += 1;
            listing.pending = Some((self.next_ticket, now));
            listing.stale = false;
            out.push(PeekLoad {
                ticket: self.next_ticket,
                path: path.clone(),
            });
        }
        self.reachable = reachable.iter().cloned().collect();
        self.evict();
        out
    }

    /// Applies a finished peek scan. Returns false for a superseded ticket.
    /// A listing proves which subfolders exist, so it prunes the open set.
    pub fn apply_load(
        &mut self,
        ticket: u64,
        path: &str,
        result: Result<DirArena, String>,
    ) -> bool {
        let Some(listing) = self.listings.get_mut(path) else {
            return false;
        };
        if listing.pending.map(|(t, _)| t) != Some(ticket) {
            return false;
        }
        listing.pending = None;
        match result {
            Ok(arena) => {
                let dirs = listed_dirs(&arena);
                listing.arena = Some(Arc::new(arena));
                listing.error = None;
                self.expanded.prune(path, &dirs);
            }
            Err(e) => {
                listing.arena = None;
                listing.error = Some(e);
            }
        }
        let expanded = &self.expanded;
        self.list.retain_open(|p| expanded.contains(p));
        true
    }

    /// The pane's own listing arrived: it prunes open folders that left it.
    pub fn prune_root(&mut self, root: &str, arena: &DirArena) {
        self.expanded.prune(root, &listed_dirs(arena));
        let expanded = &self.expanded;
        self.list.retain_open(|p| expanded.contains(p));
        self.tile_sides.retain(|p, _| expanded.contains(p));
    }

    fn evict(&mut self) {
        // Spring-loaded peeks are open too: their listings stay while shown.
        let (expanded, spring) = (&self.expanded, &self.spring);
        let is_open = |p: &str| expanded.contains(p) || spring.is_open(p);
        let open = expanded.len() + spring.open.iter().filter(|p| !expanded.contains(p)).count();
        if self.listings.len() <= LISTING_CACHE + open {
            return;
        }
        let mut closed: Vec<(u64, String)> = self
            .listings
            .iter()
            .filter(|(p, l)| !is_open(p) && l.pending.is_none())
            .map(|(p, l)| (l.used, p.clone()))
            .collect();
        closed.sort();
        let excess = self.listings.len() - (LISTING_CACHE + open);
        for (_, path) in closed.into_iter().take(excess) {
            self.listings.remove(&path);
        }
    }

    /// Whether any listing is scanning without one to show (it shows
    /// "Loading…" once [`LOADING_DELAY`] passes).
    pub fn loading_without_listing(&self) -> bool {
        self.listings
            .values()
            .any(|l| l.pending.is_some() && l.arena.is_none() && l.error.is_none())
    }

    /// Whether `path` is scanning without a listing to show (`peekStatus`
    /// "loading"): a reopened folder revalidating its remembered listing is
    /// not.
    pub fn is_loading(&self, path: &str) -> bool {
        self.listings
            .get(path)
            .is_some_and(|l| l.pending.is_some() && l.arena.is_none() && l.error.is_none())
    }

    /// When the next quiet "Loading…" row is due: the earliest pending scan
    /// without a listing whose delay has not passed by `now`.
    pub fn next_loading_reveal(&self, now: Instant) -> Option<Instant> {
        self.listings
            .values()
            .filter(|l| l.arena.is_none() && l.error.is_none())
            .filter_map(|l| l.pending.map(|(_, since)| since + LOADING_DELAY))
            .filter(|due| *due > now)
            .min()
    }

    fn level(&self, path: &str, now: Instant) -> Option<LevelSource<'_>> {
        let l = self.listings.get(path)?;
        if let Some(arena) = &l.arena {
            return Some(LevelSource::Loaded(arena));
        }
        if let Some(e) = &l.error {
            return Some(LevelSource::Error(e.clone()));
        }
        let (_, since) = l.pending?;
        Some(LevelSource::Loading {
            show: now.saturating_duration_since(since) >= LOADING_DELAY,
        })
    }

    // ── Filter scan (#1510) ──────────────────────────────────────────────

    /// The walk the filter needs beneath `root`, unless one ran or runs.
    pub fn filter_scan_request(&mut self, root: &str) -> Option<PeekLoad> {
        if self.filter_scan.as_ref().is_some_and(|s| s.root == root) {
            return None;
        }
        self.next_ticket += 1;
        self.filter_scan = Some(FilterScan {
            root: root.to_string(),
            ticket: self.next_ticket,
            listings: None,
        });
        Some(PeekLoad {
            ticket: self.next_ticket,
            path: root.to_string(),
        })
    }

    pub fn apply_filter_scan(
        &mut self,
        ticket: u64,
        listings: HashMap<String, Vec<ScanEntry>>,
    ) -> bool {
        match &mut self.filter_scan {
            Some(scan) if scan.ticket == ticket => {
                scan.listings = Some(Arc::new(listings));
                true
            }
            _ => false,
        }
    }

    /// Forget the walk (the filter closed, or the folder changed).
    pub fn drop_filter_scan(&mut self) {
        self.filter_scan = None;
    }

    fn filter_listings(&self, root: &str) -> Option<Arc<HashMap<String, Vec<ScanEntry>>>> {
        self.filter_scan
            .as_ref()
            .filter(|s| s.root == root)
            .and_then(|s| s.listings.clone())
    }
}

enum LevelSource<'a> {
    Loaded(&'a Arc<DirArena>),
    Loading { show: bool },
    Error(String),
}

fn listed_dirs(arena: &DirArena) -> HashSet<String> {
    (0..arena.len() as u32)
        .filter_map(|i| arena.row(i))
        .filter(|r| r.is_dir())
        .map(|r| r.path_wire())
        .collect()
}

/// A tree entry's source: listing level (0 = the pane's own) and arena row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub level: u32,
    pub idx: u32,
}

/// The projected peek tree a pane renders.
#[derive(Debug, Clone)]
pub struct Tree {
    pub rows: PeekRows<Slot>,
    arenas: Vec<Arc<DirArena>>,
    by_path: HashMap<String, usize>,
}

impl Tree {
    pub fn len(&self) -> usize {
        self.rows.entry_count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn entry_row(&self, pos: usize) -> Option<&PeekRow<Slot>> {
        self.rows.rows.get(*self.rows.entry_rows.get(pos)?)
    }

    pub fn row(&self, pos: usize) -> Option<RowRef<'_>> {
        match self.entry_row(pos)? {
            PeekRow::Entry { item, .. } => self.arenas.get(item.level as usize)?.row(item.idx),
            PeekRow::State { .. } => None,
        }
    }

    pub fn position_of(&self, path: &str) -> Option<usize> {
        self.by_path.get(path).copied()
    }

    pub fn depth(&self, pos: usize) -> usize {
        self.entry_row(pos).map_or(0, PeekRow::depth)
    }
}

/// Says whether a name in a folder (wire path, display name) is manually
/// hidden and so left out (`domain::manual_hidden`).
pub type ManuallyHidden<'a> = &'a dyn Fn(&str, &str) -> bool;

/// Visible arena indices of `arena` (the listing of `folder`): hidden rule
/// and manually hidden names, then the name filter (or a kept folder on the
/// path to a deeper match), then the sort.
fn project(
    arena: &DirArena,
    folder: &str,
    sort: SortSpec,
    show_hidden: bool,
    filter: &str,
    keeps: &HashSet<String>,
    hidden: ManuallyHidden<'_>,
) -> Vec<u32> {
    let mut order = arena.filter_indices(show_hidden, "");
    order.retain(|&i| {
        !hidden(
            folder,
            &crate::domain::wire::display(&arena.row_unchecked(i).name_wire()),
        )
    });
    if !filter.trim().is_empty() {
        let matches: HashSet<u32> = arena
            .filter_indices(show_hidden, filter)
            .into_iter()
            .collect();
        order.retain(|&i| {
            matches.contains(&i)
                || (!keeps.is_empty() && keeps.contains(&arena.row_unchecked(i).path_wire()))
        });
    }
    arena.sort_indices(sort, &mut order);
    order
}

fn children(arena: &DirArena, level: u32, order: &[u32]) -> Vec<Child<Slot>> {
    order
        .iter()
        .map(|&idx| {
            let row = arena.row_unchecked(idx);
            Child {
                item: Slot { level, idx },
                path: row.path_wire(),
                is_dir: row.is_dir(),
            }
        })
        .collect()
}

/// Projects the pane's listing (`root`) and every reachable open folder,
/// each level sorted like the pane, hidden by its rule and filtered by its
/// query (#1272, #1510).
#[allow(clippy::too_many_arguments)]
pub fn build_tree(
    root: &PaneModel,
    session: &PeekSession,
    capability: PeekCapability,
    sort: SortSpec,
    show_hidden: bool,
    filter: &str,
    now: Instant,
) -> Tree {
    build_tree_in(
        root,
        None,
        session,
        capability,
        sort,
        show_hidden,
        filter,
        now,
        &|_, _| false,
    )
}

/// [`build_tree`] with the root's rows in `root_order` (a metadata sort's
/// order of the listing's indices, already without manually hidden names)
/// when not filtering, and `hidden` leaving manually hidden names out of
/// every level (`MillerColumns`/`explorer.svelte.ts`'s `visibleEntriesFor`).
#[allow(clippy::too_many_arguments)]
pub fn build_tree_in(
    root: &PaneModel,
    root_order: Option<&[u32]>,
    session: &PeekSession,
    capability: PeekCapability,
    sort: SortSpec,
    show_hidden: bool,
    filter: &str,
    now: Instant,
    hidden: ManuallyHidden<'_>,
) -> Tree {
    let root_path = root.path_wire().to_string();
    let filtered = !filter.trim().is_empty();
    let keeps = match (filtered, session.filter_listings(&root_path)) {
        (true, Some(listings)) => {
            let arena = root.arena();
            let all = arena.filter_indices(show_hidden, "");
            let name_of =
                |path: &str| crate::domain::wire::display(crate::domain::paths::basename(path));
            // The listings the pane shows (`visibleEntriesFor`): a folder
            // whose only match is manually hidden is not kept.
            let top: Vec<(String, bool)> = all
                .iter()
                .map(|&i| {
                    let r = arena.row_unchecked(i);
                    (r.path_wire(), r.is_dir())
                })
                .filter(|(p, _)| !hidden(&root_path, &name_of(p)))
                .collect();
            let shown: HashMap<&str, Vec<ScanEntry>> = listings
                .iter()
                .map(|(folder, entries)| {
                    let kept = entries
                        .iter()
                        .filter(|e| !hidden(folder, &name_of(&e.path)))
                        .cloned()
                        .collect();
                    (folder.as_str(), kept)
                })
                .collect();
            let lookup = |p: &str| shown.get(p).map(Vec::as_slice);
            folder_peek::filter_keeps(
                top.iter().map(|(p, d)| (p.as_str(), *d)),
                &lookup,
                filter,
                show_hidden,
                FILTER_MAX_DEPTH,
            )
        }
        _ => HashSet::new(),
    };
    let root_order = if filtered {
        project(
            root.arena(),
            &root_path,
            sort,
            show_hidden,
            filter,
            &keeps,
            hidden,
        )
    } else {
        root_order.unwrap_or(root.visible_order()).to_vec()
    };
    let mut arenas = vec![Arc::clone(root.arena())];
    let root_children = children(root.arena(), 0, &root_order);
    let mut level_ids: HashMap<String, u32> = HashMap::new();
    let rows = folder_peek::flatten(
        &root_path,
        root_children,
        &session.open_folders(),
        capability,
        filtered,
        |path| {
            Some(match session.level(path, now)? {
                LevelSource::Loaded(arena) => {
                    let id = *level_ids.entry(path.to_string()).or_insert_with(|| {
                        arenas.push(Arc::clone(arena));
                        (arenas.len() - 1) as u32
                    });
                    let order = project(arena, path, sort, show_hidden, filter, &keeps, hidden);
                    Level::Loaded(children(arena, id, &order))
                }
                LevelSource::Loading { show } => Level::Loading { show },
                LevelSource::Error(e) => Level::Error(e),
            })
        },
    );
    let by_path = rows
        .rows
        .iter()
        .filter_map(|r| match r {
            PeekRow::Entry { path, entry, .. } => Some((path.clone(), *entry)),
            PeekRow::State { .. } => None,
        })
        .collect();
    Tree {
        rows,
        arenas,
        by_path,
    }
}

/// The bounded breadth-first walk beneath `root` the filter searches
/// (`peek-filter-scan.ts`): folders up to [`FILTER_MAX_DEPTH`] levels down,
/// at most [`FILTER_MAX_DIRECTORIES`] listings holding
/// [`FILTER_MAX_ENTRIES`] entries. Blocking; run it off the UI thread.
pub fn filter_walk(vfs: &dyn Vfs, root: &str) -> HashMap<String, Vec<ScanEntry>> {
    let mut out: HashMap<String, Vec<ScanEntry>> = HashMap::new();
    let mut queue: VecDeque<(String, usize)> = VecDeque::from([(root.to_string(), 0)]);
    let mut entries = 0usize;
    let options = ScanOptions::default();
    while let Some((dir, level)) = queue.pop_front() {
        if out.len() >= FILTER_MAX_DIRECTORIES || entries >= FILTER_MAX_ENTRIES {
            break;
        }
        let Ok((arena, _)) = vfs.scan_dir(&dir, &options) else {
            if level > 0 {
                out.insert(dir, Vec::new());
            }
            continue;
        };
        let listing: Vec<ScanEntry> = (0..arena.len() as u32)
            .filter_map(|i| arena.row(i))
            .map(|r| ScanEntry {
                path: r.path_wire(),
                name_lower: r.name_wire().to_lowercase(),
                is_dir: r.is_dir(),
                hidden: explorer_core::is_hidden_name(r.name_bytes()),
            })
            .collect();
        entries += listing.len();
        if level < FILTER_MAX_DEPTH {
            for child in listing.iter().filter(|c| c.is_dir) {
                queue.push_back((child.path.clone(), level + 1));
            }
        }
        // The pane's own listing is not a peek level.
        if level > 0 {
            out.insert(dir, listing);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use explorer_core::MemoryVfs;
    use std::time::Duration;

    fn vfs() -> MemoryVfs {
        let v = MemoryVfs::new();
        v.create_dir("/r");
        v.upsert_subdir("/r", "a", false, 1);
        v.upsert_subdir("/r", "b", false, 1);
        v.upsert_file("/r", "z.txt", 1, 1);
        v.create_dir("/r/a");
        v.upsert_subdir("/r/a", "n", false, 1);
        v.upsert_file("/r/a", "small.txt", 1, 1);
        v.upsert_file("/r/a", "big.txt", 900, 1);
        v.upsert_file("/r/a", ".dot", 0, 1);
        v.create_dir("/r/a/n");
        v.upsert_file("/r/a/n", "Modal.tsx", 1, 1);
        v.create_dir("/r/b");
        v
    }

    fn scan(v: &MemoryVfs, p: &str) -> DirArena {
        v.scan_dir(p, &ScanOptions::default()).unwrap().0
    }

    fn model(v: &MemoryVfs) -> PaneModel {
        PaneModel::new(
            Arc::new(scan(v, "/r")),
            SortSpec::default(),
            false,
            String::new(),
        )
    }

    fn paths(t: &Tree) -> Vec<String> {
        t.rows
            .rows
            .iter()
            .map(|r| match r {
                PeekRow::Entry { path, .. } => path.clone(),
                PeekRow::State { message, .. } => format!("[{message}]"),
            })
            .collect()
    }

    fn open_and_load(s: &mut PeekSession, v: &MemoryVfs, path: &str, now: Instant) {
        s.toggle(path);
        for load in s.loads(&[path.to_string()], now) {
            assert!(s.apply_load(load.ticket, &load.path, Ok(scan(v, &load.path))));
        }
    }

    #[test]
    fn tree_nests_loaded_levels_sorted_and_hidden_like_the_pane() {
        let v = vfs();
        let root = model(&v);
        let mut s = PeekSession::default();
        let now = Instant::now();
        open_and_load(&mut s, &v, "/r/a", now);
        let t = build_tree(
            &root,
            &s,
            PeekCapability::Tree,
            SortSpec::default(),
            false,
            "",
            now,
        );
        assert_eq!(
            paths(&t),
            [
                "/r/a",
                "/r/a/n",
                "/r/a/big.txt",
                "/r/a/small.txt",
                "/r/b",
                "/r/z.txt"
            ]
        );
        assert_eq!(t.position_of("/r/a/big.txt"), Some(2));
        assert_eq!(t.row(2).unwrap().size(), 900);
        assert_eq!(t.depth(2), 1);
        let by_size = SortSpec {
            field: explorer_core::SortField::Size,
            direction: explorer_core::SortDirection::Desc,
        };
        let t = build_tree(&root, &s, PeekCapability::Tree, by_size, true, "", now);
        assert_eq!(
            paths(&t)[1..5],
            ["/r/a/n", "/r/a/big.txt", "/r/a/small.txt", "/r/a/.dot"]
        );
    }

    #[test]
    fn loading_is_quiet_then_shown_and_stale_tickets_are_refused() {
        let v = vfs();
        let root = model(&v);
        let mut s = PeekSession::default();
        let t0 = Instant::now();
        s.toggle("/r/b");
        let loads = s.loads(&["/r/b".into()], t0);
        assert_eq!(loads.len(), 1);
        assert!(
            s.loads(&["/r/b".into()], t0).is_empty(),
            "one scan in flight"
        );
        let quiet = build_tree(
            &root,
            &s,
            PeekCapability::Tree,
            SortSpec::default(),
            false,
            "",
            t0,
        );
        assert_eq!(paths(&quiet), ["/r/a", "/r/b", "/r/z.txt"]);
        let late = build_tree(
            &root,
            &s,
            PeekCapability::Tree,
            SortSpec::default(),
            false,
            "",
            t0 + Duration::from_millis(150),
        );
        assert_eq!(paths(&late)[2], "[Loading\u{2026}]");
        assert!(!s.apply_load(loads[0].ticket + 7, "/r/b", Ok(scan(&v, "/r/b"))));
        assert!(s.apply_load(loads[0].ticket, "/r/b", Ok(scan(&v, "/r/b"))));
        let done = build_tree(
            &root,
            &s,
            PeekCapability::Tree,
            SortSpec::default(),
            false,
            "",
            t0,
        );
        assert_eq!(paths(&done)[2], "[Empty folder]");
        assert!(!s.loading_without_listing());
    }

    #[test]
    fn reopening_shows_the_remembered_listing_while_it_revalidates() {
        let v = vfs();
        let root = model(&v);
        let mut s = PeekSession::default();
        let now = Instant::now();
        open_and_load(&mut s, &v, "/r/a", now);
        s.toggle("/r/a");
        s.toggle("/r/a");
        let loads = s.loads(&["/r/a".into()], now);
        assert_eq!(loads.len(), 1, "a reopen revalidates");
        let t = build_tree(
            &root,
            &s,
            PeekCapability::Tree,
            SortSpec::default(),
            false,
            "",
            now + Duration::from_secs(1),
        );
        assert_eq!(paths(&t)[1], "/r/a/n", "no Loading row while revalidating");
    }

    #[test]
    fn a_renamed_open_folder_is_pruned_by_its_parents_listing() {
        let v = vfs();
        let mut s = PeekSession::default();
        let now = Instant::now();
        open_and_load(&mut s, &v, "/r/a", now);
        open_and_load(&mut s, &v, "/r/a/n", now);
        v.remove_entry("/r", "a");
        v.upsert_subdir("/r", "renamed", false, 1);
        s.prune_root("/r", &scan(&v, "/r"));
        assert!(s.expanded.is_empty(), "the old subtree is forgotten");
    }

    #[test]
    fn the_filter_keeps_paths_to_deeper_matches_inside_peeks() {
        let v = vfs();
        let mut root = model(&v);
        root.update_view(SortSpec::default(), false, "modal".into());
        let mut s = PeekSession::default();
        let now = Instant::now();
        let request = s.filter_scan_request("/r").expect("first walk");
        assert!(s.filter_scan_request("/r").is_none(), "one walk per folder");
        let walked = filter_walk(&v, "/r");
        assert!(walked.contains_key("/r/a/n") && !walked.contains_key("/r"));
        assert!(s.apply_filter_scan(request.ticket, walked));
        let t = build_tree(
            &root,
            &s,
            PeekCapability::Tree,
            SortSpec::default(),
            false,
            "modal",
            now,
        );
        assert_eq!(paths(&t), ["/r/a"], "a folder stays for its deeper match");
        open_and_load(&mut s, &v, "/r/a", now);
        open_and_load(&mut s, &v, "/r/b", now);
        let t = build_tree(
            &root,
            &s,
            PeekCapability::Tree,
            SortSpec::default(),
            false,
            "modal",
            now,
        );
        assert_eq!(paths(&t), ["/r/a", "/r/a/n"]);
        s.toggle("/r/a/n");
        for load in s.loads(&["/r/a/n".into()], now) {
            s.apply_load(load.ticket, &load.path, Ok(scan(&v, &load.path)));
        }
        let t = build_tree(
            &root,
            &s,
            PeekCapability::Tree,
            SortSpec::default(),
            false,
            "modal",
            now,
        );
        assert_eq!(paths(&t), ["/r/a", "/r/a/n", "/r/a/n/Modal.tsx"]);
    }

    #[test]
    fn closing_forgets_the_list_stage_and_collapse_all_empties() {
        let mut s = PeekSession::default();
        s.toggle("/r/a");
        s.list
            .set_stage("/r/a", Some(crate::domain::list_flow::ListStage::Full));
        s.toggle("/r/a");
        assert_eq!(s.list.stage("/r/a"), None);
        s.toggle("/r/a");
        s.toggle("/r/b");
        s.collapse_all();
        assert!(s.expanded.is_empty());
    }

    #[test]
    fn a_nested_level_that_comes_back_into_view_is_revalidated() {
        let v = vfs();
        let mut s = PeekSession::default();
        let now = Instant::now();
        open_and_load(&mut s, &v, "/r/a", now);
        s.toggle("/r/a/n");
        let both = ["/r/a".to_string(), "/r/a/n".to_string()];
        for load in s.loads(&both, now) {
            assert!(s.apply_load(load.ticket, &load.path, Ok(scan(&v, &load.path))));
        }
        assert!(
            s.loads(&both, now).is_empty(),
            "nothing to do while in view"
        );
        // Close the outer folder: the nested one is out of view, unwatched.
        s.toggle("/r/a");
        assert!(s.loads(&[], now).is_empty());
        s.toggle("/r/a");
        let paths: Vec<String> = s.loads(&both, now).into_iter().map(|l| l.path).collect();
        assert!(paths.contains(&"/r/a/n".to_string()), "{paths:?}");
    }

    #[test]
    fn every_quiet_scan_gets_its_own_loading_reveal() {
        let mut s = PeekSession::default();
        let t0 = Instant::now();
        s.toggle("/r/a");
        s.loads(&["/r/a".to_string()], t0);
        s.toggle("/r/b");
        let t1 = t0 + Duration::from_millis(100);
        s.loads(&["/r/a".to_string(), "/r/b".to_string()], t1);
        assert_eq!(s.next_loading_reveal(t0), Some(t0 + LOADING_DELAY));
        // After the first reveal the second is still due.
        let after = t0 + LOADING_DELAY;
        assert_eq!(s.next_loading_reveal(after), Some(t1 + LOADING_DELAY));
        assert_eq!(s.next_loading_reveal(t1 + LOADING_DELAY), None);
    }
}

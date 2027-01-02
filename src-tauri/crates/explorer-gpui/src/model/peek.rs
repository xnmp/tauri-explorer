//! A pane's Folder Peek session: the expanded set, which open folders are
//! in view, their List and Tiles presentation memory, and the bounded
//! listing walk the filter searches (#1510). The open folders' listings are
//! the pane's folder cache's (`model::folders`). [`build_tree`] projects the
//! pane's listing plus every reachable open folder into the flat row model
//! the views render (`domain::folder_peek`). GPUI-free; the view layer runs
//! the scans and reports back.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use explorer_core::{DirArena, PaneModel, RowRef, ScanOptions, SortSpec, Vfs};

use crate::domain::distinct_name::diff_points;
use crate::domain::folder_peek::{
    self, Child, ExpandedPaths, Level, PeekCapability, PeekRow, PeekRows, ScanEntry,
    FILTER_MAX_DEPTH, FILTER_MAX_DIRECTORIES, FILTER_MAX_ENTRIES, LOADING_DELAY,
};
use crate::domain::list_flow::ListPeekMemory;
use crate::domain::spring_load::SpringState;
use crate::domain::tile_panels::BandSide;
use crate::model::folders::{self, FolderListings, FolderLoad};

mod results;
pub use results::build_results;

/// The filter's walk the view must run and report back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeekLoad {
    pub ticket: u64,
    pub path: String,
}

/// The filter's listing walk beneath one folder.
#[derive(Debug, Clone)]
struct FilterScan {
    root: String,
    ticket: u64,
    listings: Option<Arc<Walk>>,
    /// The folders may have changed since: walk them again, showing these
    /// listings until that lands.
    stale: bool,
}

/// A folder's listing as the filter's walk read it.
#[derive(Debug, Clone)]
pub struct Scanned {
    entries: Vec<ScanEntry>,
    arena: Arc<DirArena>,
}

/// The listings of one walk, by folder.
pub type Walk = HashMap<String, Scanned>;

#[derive(Debug, Clone, Default)]
pub struct PeekSession {
    pub expanded: ExpandedPaths,
    next_ticket: u64,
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

    /// The user's peeks and how they are laid out, for a pane in another
    /// window.
    pub fn moved(&self) -> Self {
        Self {
            list: self.list.clone(),
            tile_sides: self.tile_sides.clone(),
            tile_heights: self.tile_heights.clone(),
            ..Self::seeded(self.expanded.clone())
        }
    }

    /// Opens or closes `path`. Opening a folder with a remembered listing
    /// shows it at once and revalidates it; closing forgets its List stage.
    pub fn toggle(&mut self, folders: &mut FolderListings, path: &str) -> bool {
        let open = self.expanded.toggle(path);
        if open {
            folders.mark_stale(path);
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

    /// Every open folder's listing needs a rescan (F5, a mutation, a
    /// return to the folder).
    pub fn mark_open_stale(&self, folders: &mut FolderListings) {
        for path in self.open_folders().paths() {
            folders.mark_stale(&path);
        }
    }

    /// Scans to start for the `reachable` open folders: those never listed
    /// or stale, and not already scanning.
    pub fn loads(
        &mut self,
        folders: &mut FolderListings,
        reachable: &[String],
        now: Instant,
    ) -> Vec<FolderLoad> {
        let previous = std::mem::take(&mut self.reachable);
        let mut out = Vec::new();
        for path in reachable {
            // A cached level that comes back into view (its parent reopened,
            // the view or setting changed back) went unwatched meanwhile:
            // paint it and revalidate.
            if !previous.contains(path) && folders.listed(path).is_some() {
                folders.mark_stale(path);
            }
            out.extend(folders.want(path, now));
        }
        self.reachable = reachable.iter().cloned().collect();
        out
    }

    /// A listing of `path` landed (whichever view read it): it proves which
    /// subfolders exist, so it prunes the open set.
    pub fn landed(&mut self, path: &str, arena: &DirArena) {
        self.expanded
            .prune(path, |p| arena.index_of_path(p).is_some());
        let expanded = &self.expanded;
        self.list.retain_open(|p| expanded.contains(p));
    }

    /// The pane's own listing arrived: it prunes open folders that left it.
    pub fn prune_root(&mut self, root: &str, arena: &DirArena) {
        self.expanded
            .prune(root, |p| arena.index_of_path(p).is_some());
        let expanded = &self.expanded;
        self.list.retain_open(|p| expanded.contains(p));
        self.tile_sides.retain(|p, _| expanded.contains(p));
    }

    /// Whether `path` is an open folder (the user's or spring-loaded).
    pub fn is_open(&self, path: &str) -> bool {
        self.expanded.contains(path) || self.spring.is_open(path)
    }

    /// When the next quiet "Loading…" row is due: the earliest scan of a
    /// folder in view without a listing whose delay has not passed by `now`.
    pub fn next_loading_reveal(&self, folders: &FolderListings, now: Instant) -> Option<Instant> {
        self.reachable
            .iter()
            .filter_map(|p| match folders.level(p)? {
                folders::Level::Loading(since) => Some(since + LOADING_DELAY),
                _ => None,
            })
            .filter(|due| *due > now)
            .min()
    }

    // ── Filter scan (#1510) ──────────────────────────────────────────────

    /// The walk the filter needs beneath `root`, unless one ran or runs.
    pub fn filter_scan_request(&mut self, root: &str) -> Option<PeekLoad> {
        let known = self.filter_scan.take().filter(|s| s.root == root);
        if known.as_ref().is_some_and(|s| !s.stale) {
            self.filter_scan = known;
            return None;
        }
        self.next_ticket += 1;
        self.filter_scan = Some(FilterScan {
            root: root.to_string(),
            ticket: self.next_ticket,
            listings: known.and_then(|s| s.listings),
            stale: false,
        });
        Some(PeekLoad {
            ticket: self.next_ticket,
            path: root.to_string(),
        })
    }

    pub fn apply_filter_scan(&mut self, ticket: u64, listings: Walk) -> bool {
        match &mut self.filter_scan {
            Some(scan) if scan.ticket == ticket => {
                scan.listings = Some(Arc::new(listings));
                true
            }
            _ => false,
        }
    }

    /// The walked folders may have changed (F5, a mutation).
    pub fn mark_filter_scan_stale(&mut self) {
        if let Some(scan) = &mut self.filter_scan {
            scan.stale = true;
        }
    }

    /// Forget the walk (the filter closed, or the folder changed).
    pub fn drop_filter_scan(&mut self) {
        self.filter_scan = None;
    }

    fn filter_listings(&self, root: &str) -> Option<Arc<Walk>> {
        self.filter_scan
            .as_ref()
            .filter(|s| s.root == root)
            .and_then(|s| s.listings.clone())
    }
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
    /// `distinct_name::diff_points` of each arena, once asked.
    diff_points: Vec<OnceCell<Vec<u32>>>,
    by_path: HashMap<String, usize>,
}

impl Tree {
    fn new(rows: PeekRows<Slot>, arenas: Vec<Arc<DirArena>>) -> Self {
        let by_path = (rows.rows.iter())
            .filter_map(|r| match r {
                PeekRow::Entry { path, entry, .. } => Some((path.clone(), *entry)),
                PeekRow::LineageGroup { .. } | PeekRow::State { .. } => None,
            })
            .collect();
        Tree {
            rows,
            diff_points: vec![OnceCell::new(); arenas.len()],
            arenas,
            by_path,
        }
    }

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
        let slot = self.slot(pos)?;
        self.arenas.get(slot.level as usize)?.row(slot.idx)
    }

    pub fn slot(&self, pos: usize) -> Option<Slot> {
        match self.entry_row(pos)? {
            PeekRow::Entry { item, .. } => Some(*item),
            PeekRow::LineageGroup { .. } | PeekRow::State { .. } => None,
        }
    }

    pub fn diff_point(&self, slot: Slot) -> Option<u32> {
        let arena = self.arenas.get(slot.level as usize)?;
        self.diff_points[slot.level as usize]
            .get_or_init(|| diff_points(arena.len(), |i| arena.name_bytes(i)))
            .get(slot.idx as usize)
            .copied()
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

/// [`visible`], sorted.
fn project(
    arena: &DirArena,
    folder: &str,
    sort: SortSpec,
    show_hidden: bool,
    filter: &str,
    keeps: &HashSet<String>,
    hidden: ManuallyHidden<'_>,
) -> Vec<u32> {
    let mut order = visible(arena, folder, show_hidden, filter, keeps, hidden);
    arena.sort_indices(sort, &mut order);
    order
}

/// Visible arena indices of `arena` (the listing of `folder`): hidden rule
/// and manually hidden names, then the name filter (or a kept folder on the
/// path to a deeper match).
fn visible(
    arena: &DirArena,
    folder: &str,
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
/// query (#1272, #1510). The root's rows come in `root_order` (a metadata
/// sort's order of the listing's indices, already without manually hidden
/// names) when not filtering, `hidden` leaves manually hidden names out of
/// every level (`MillerColumns`/`explorer.svelte.ts`'s `visibleEntriesFor`)
/// and `lineage` groups the root's rows (#1431).
#[allow(clippy::too_many_arguments)]
pub fn build_tree(
    root: &PaneModel,
    root_order: Option<&[u32]>,
    session: &PeekSession,
    folders: &FolderListings,
    capability: PeekCapability,
    sort: SortSpec,
    show_hidden: bool,
    filter: &str,
    now: Instant,
    hidden: ManuallyHidden<'_>,
    lineage: Option<&crate::domain::entry_lineage::GroupedLineage>,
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
                .map(|(folder, scanned)| {
                    let kept = (scanned.entries.iter())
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
        (!filtered).then_some(lineage).flatten(),
        |path| {
            Some(match folders.level(path)? {
                folders::Level::Loaded(arena) => {
                    let id = *level_ids.entry(path.to_string()).or_insert_with(|| {
                        arenas.push(Arc::clone(arena));
                        (arenas.len() - 1) as u32
                    });
                    let order = project(arena, path, sort, show_hidden, filter, &keeps, hidden);
                    Level::Loaded(children(arena, id, &order))
                }
                folders::Level::Loading(since) => Level::Loading {
                    show: now.saturating_duration_since(since) >= LOADING_DELAY,
                },
                folders::Level::Error(e) => Level::Error(e.to_string()),
            })
        },
    );
    Tree::new(rows, arenas)
}

/// The bounded breadth-first walk beneath `root` the filter searches
/// (`peek-filter-scan.ts`): folders up to [`FILTER_MAX_DEPTH`] levels down,
/// at most [`FILTER_MAX_DIRECTORIES`] listings holding
/// [`FILTER_MAX_ENTRIES`] entries. Blocking; run it off the UI thread.
pub fn filter_walk(vfs: &dyn Vfs, root: &str) -> Walk {
    let mut out = Walk::new();
    let mut queue: VecDeque<(String, usize)> = VecDeque::from([(root.to_string(), 0)]);
    let mut entries = 0usize;
    let options = ScanOptions::default();
    while let Some((dir, level)) = queue.pop_front() {
        if out.len() >= FILTER_MAX_DIRECTORIES || entries >= FILTER_MAX_ENTRIES {
            break;
        }
        let Ok((arena, _)) = vfs.scan_dir(&dir, &options) else {
            if level > 0 {
                let (entries, arena) = (Vec::new(), Arc::new(DirArena::empty(dir.clone())));
                out.insert(dir, Scanned { entries, arena });
            }
            continue;
        };
        crate::model::pane::listing_read(arena.len());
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
            let (entries, arena) = (listing, Arc::new(arena));
            out.insert(dir, Scanned { entries, arena });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use explorer_core::MemoryVfs;
    use std::time::Duration;

    /// A session with the pane's folder cache beside it.
    #[derive(Default)]
    struct S {
        s: PeekSession,
        f: FolderListings,
    }

    impl std::ops::Deref for S {
        type Target = PeekSession;
        fn deref(&self) -> &PeekSession {
            &self.s
        }
    }

    impl std::ops::DerefMut for S {
        fn deref_mut(&mut self) -> &mut PeekSession {
            &mut self.s
        }
    }

    impl S {
        fn toggle(&mut self, path: &str) -> bool {
            self.s.toggle(&mut self.f, path)
        }

        fn loads(&mut self, reachable: &[String], now: Instant) -> Vec<FolderLoad> {
            self.s.loads(&mut self.f, reachable, now)
        }

        /// As the pane applies a read (`PaneState::folder_landed`).
        fn apply_load(
            &mut self,
            ticket: u64,
            path: &str,
            result: Result<DirArena, String>,
        ) -> bool {
            let load = FolderLoad {
                ticket,
                path: path.to_string(),
            };
            let result = result.map(Arc::new);
            let arena = result.as_ref().ok().cloned();
            if !self.f.apply(&load, result) {
                return false;
            }
            if let Some(arena) = arena {
                self.s.landed(path, &arena);
            }
            true
        }

        fn next_loading_reveal(&self, now: Instant) -> Option<Instant> {
            self.s.next_loading_reveal(&self.f, now)
        }
    }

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

    fn tree(
        root: &PaneModel,
        s: &S,
        sort: SortSpec,
        show_hidden: bool,
        filter: &str,
        now: Instant,
    ) -> Tree {
        build_tree(
            root,
            None,
            &s.s,
            &s.f,
            PeekCapability::Tree,
            sort,
            show_hidden,
            filter,
            now,
            &|_, _| false,
            None,
        )
    }

    fn paths(t: &Tree) -> Vec<String> {
        t.rows
            .rows
            .iter()
            .map(|r| match r {
                PeekRow::Entry { path, .. } => path.clone(),
                PeekRow::LineageGroup { label, .. } => format!("<{label}>"),
                PeekRow::State { message, .. } => format!("[{message}]"),
            })
            .collect()
    }

    fn open_and_load(s: &mut S, v: &MemoryVfs, path: &str, now: Instant) {
        s.toggle(path);
        for load in s.loads(&[path.to_string()], now) {
            assert!(s.apply_load(load.ticket, &load.path, Ok(scan(v, &load.path))));
        }
    }

    #[test]
    fn tree_nests_loaded_levels_sorted_and_hidden_like_the_pane() {
        let v = vfs();
        let root = model(&v);
        let mut s = S::default();
        let now = Instant::now();
        open_and_load(&mut s, &v, "/r/a", now);
        let t = tree(&root, &s, SortSpec::default(), false, "", now);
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
        let t = tree(&root, &s, by_size, true, "", now);
        assert_eq!(
            paths(&t)[1..5],
            ["/r/a/n", "/r/a/big.txt", "/r/a/small.txt", "/r/a/.dot"]
        );
    }

    #[test]
    fn loading_is_quiet_then_shown_and_stale_tickets_are_refused() {
        let v = vfs();
        let root = model(&v);
        let mut s = S::default();
        let t0 = Instant::now();
        s.toggle("/r/b");
        let loads = s.loads(&["/r/b".into()], t0);
        assert_eq!(loads.len(), 1);
        assert!(
            s.loads(&["/r/b".into()], t0).is_empty(),
            "one scan in flight"
        );
        let quiet = tree(&root, &s, SortSpec::default(), false, "", t0);
        assert_eq!(paths(&quiet), ["/r/a", "/r/b", "/r/z.txt"]);
        let late = tree(
            &root,
            &s,
            SortSpec::default(),
            false,
            "",
            t0 + Duration::from_millis(150),
        );
        assert_eq!(paths(&late)[2], "[Loading\u{2026}]");
        assert!(!s.apply_load(loads[0].ticket - 1, "/r/b", Ok(scan(&v, "/r/b"))));
        assert!(s.apply_load(loads[0].ticket, "/r/b", Ok(scan(&v, "/r/b"))));
        let done = tree(&root, &s, SortSpec::default(), false, "", t0);
        assert_eq!(paths(&done)[2], "[Empty folder]");
        assert!(!s.f.is_loading("/r/b"));
    }

    #[test]
    fn reopening_shows_the_remembered_listing_while_it_revalidates() {
        let v = vfs();
        let root = model(&v);
        let mut s = S::default();
        let now = Instant::now();
        open_and_load(&mut s, &v, "/r/a", now);
        s.toggle("/r/a");
        s.toggle("/r/a");
        let loads = s.loads(&["/r/a".into()], now);
        assert_eq!(loads.len(), 1, "a reopen revalidates");
        let t = tree(
            &root,
            &s,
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
        let mut s = S::default();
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
        let mut s = S::default();
        let now = Instant::now();
        let request = s.filter_scan_request("/r").expect("first walk");
        assert!(s.filter_scan_request("/r").is_none(), "one walk per folder");
        let walked = filter_walk(&v, "/r");
        assert!(walked.contains_key("/r/a/n") && !walked.contains_key("/r"));
        assert!(s.apply_filter_scan(request.ticket, walked));
        let t = tree(&root, &s, SortSpec::default(), false, "modal", now);
        assert_eq!(paths(&t), ["/r/a"], "a folder stays for its deeper match");
        open_and_load(&mut s, &v, "/r/a", now);
        open_and_load(&mut s, &v, "/r/b", now);
        let t = tree(&root, &s, SortSpec::default(), false, "modal", now);
        assert_eq!(paths(&t), ["/r/a", "/r/a/n"]);
        s.toggle("/r/a/n");
        for load in s.loads(&["/r/a/n".into()], now) {
            s.apply_load(load.ticket, &load.path, Ok(scan(&v, &load.path)));
        }
        let t = tree(&root, &s, SortSpec::default(), false, "modal", now);
        assert_eq!(paths(&t), ["/r/a", "/r/a/n", "/r/a/n/Modal.tsx"]);
    }

    #[test]
    fn closing_forgets_the_list_stage_and_collapse_all_empties() {
        let mut s = S::default();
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
        let mut s = S::default();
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
        let mut s = S::default();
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

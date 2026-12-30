//! One explorer pane: location, history, listing, view options, selection and
//! inline edit state. GPUI-free; the view layer scans directories off-thread
//! and hands results back through ticketed [`PaneState::apply_load`] calls,
//! so a slow scan for an old location can never overwrite a newer one.

mod moved;

use std::cell::{Cell, OnceCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use explorer_core::{DirArena, PaneModel, RowRef, ScanOptions, SortDirection, SortField, SortSpec};
use explorer_platform::files::photo_info::PhotoInfo;

use crate::domain::distinct_name::diff_points;
use crate::domain::folder_peek::{self, ExpandedPaths, PeekCapability, PeekRow, TreePlace};
use crate::domain::folder_views;
use crate::domain::history::NavHistory;
use crate::domain::image_resolution::Key;
use crate::domain::manual_hidden::ManualHidden;
use crate::domain::meta_sort::{order as meta_order, MetaField, Row as MetaRow, SortValue};
use crate::domain::miller::{self, NavKind};
use crate::domain::navigation::ViewMode;
use crate::domain::paths;
use crate::domain::photo_rows::Photo;
use crate::domain::preview::sibling_file_index;
use crate::domain::row_thumbnails::RowMetrics;
use crate::domain::selection::{Selection, VisibleRows};
use crate::domain::sort_prefs::{SortKey, SortPref};
use crate::domain::spring_load::{self, SpringEvent, SpringState};
use crate::domain::status::KindCounts;
use crate::domain::thumbnails::TileLayout;
use crate::model::folders::{FolderListings, FolderLoad};
use crate::model::peek::{self, PeekSession, Tree};
use crate::model::photos::Photos;
use crate::model::preview::{PaneSelection, PreviewSubject};

/// Display names by entry name ([`PaneState::apply_labeled_load`]).
pub type Labels = HashMap<String, String>;

/// A labeled listing's shown order (`sortEntries` and the filter over the
/// entries' names, which are the labels): `base` without hidden labels
/// unless shown, keeping labels that contain `filter` (case-insensitive),
/// folders first, by `spec` with ties by label. Its Type sort is by label:
/// the type column of such a listing is no file type.
fn labeled_order(
    arena: &DirArena,
    base: &[u32],
    labels: &Labels,
    spec: SortSpec,
    filter: &str,
    show_hidden: bool,
) -> Vec<u32> {
    let needle = filter.trim().to_lowercase();
    let label = |i: u32| {
        let name = arena.row_unchecked(i).name_wire();
        labels
            .get(name.as_ref())
            .cloned()
            .unwrap_or_else(|| name.into_owned())
    };
    let mut rows: Vec<(u32, String)> = base
        .iter()
        .map(|&i| (i, label(i)))
        .filter(|(_, l)| show_hidden || !l.starts_with('.'))
        .filter(|(_, l)| needle.is_empty() || l.to_lowercase().contains(&needle))
        .collect();
    rows.sort_by(|(a, la), (b, lb)| {
        let (ra, rb) = (arena.row_unchecked(*a), arena.row_unchecked(*b));
        let directed = |ord: std::cmp::Ordering| match spec.direction {
            SortDirection::Asc => ord,
            SortDirection::Desc => ord.reverse(),
        };
        // As `DirArena::sort_indices`: ties go by name, ascending.
        let by_name = || explorer_core::collation::cmp_wire_names(la, lb);
        let ord = match spec.field {
            SortField::Size => directed(ra.size().cmp(&rb.size())).then_with(by_name),
            SortField::Modified => {
                directed(ra.mtime_secs().cmp(&rb.mtime_secs())).then_with(by_name)
            }
            SortField::Name | SortField::Type => directed(by_name()),
        };
        rb.is_dir().cmp(&ra.is_dir()).then(ord)
    });
    rows.into_iter().map(|(i, _)| i).collect()
}

/// Type-ahead buffer idle reset (`use-type-ahead.svelte.ts`).
pub const TYPE_AHEAD_RESET: Duration = Duration::from_millis(800);

/// The nearest folder at or above `path` that still exists, unless that is
/// `path` itself (A:153): where a pane whose folder vanished goes. Reads the
/// filesystem, so callers run it off the UI thread.
pub fn vanished_fallback(path: &str) -> Option<String> {
    if crate::domain::wire::native(path).is_dir() {
        return None;
    }
    let mut current = paths::parent(path);
    while let Some(dir) = current {
        if crate::domain::wire::native(&dir).is_dir() {
            return Some(dir);
        }
        current = paths::parent(&dir);
    }
    None
}

/// A listing's scan options (`dir_listing.rs`): a `.git` marker counts
/// only when libgit2 opens it (L:609), and a network or WSL share or a
/// remote mount is not probed at all, since each child's stat is a remote
/// round trip and the mark only decorates an icon (L:480,
/// `should_probe_git_repos`).
pub fn listing_scan_options(dir: &str) -> ScanOptions {
    use explorer_platform::files::{is_network_share, is_remote_mount};
    let native = crate::domain::wire::native(dir);
    let probe = !is_network_share(&native) && !is_remote_mount(&native);
    ScanOptions {
        probe_git_repos: probe,
        git_repo_validator: probe.then(|| {
            Arc::new(|p: &std::path::Path| git2::Repository::open(p).is_ok())
                as explorer_core::GitRepoValidator
        }),
        ..ScanOptions::default()
    }
}

/// Lists `dir` from disk for a pane, a peek or a Miller column
/// (blocking), with [`listing_scan_options`].
pub fn read_listing(dir: &str) -> Result<DirArena, explorer_core::CoreError> {
    use explorer_core::{OsVfs, Vfs as _};
    let (arena, _) = OsVfs.scan_dir(dir, &listing_scan_options(dir))?;
    listing_read(arena.len());
    Ok(arena)
}

/// How a pane shows a folder's entries: its order, dot-files or not, and
/// the filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingView {
    pub sort: SortSpec,
    pub show_hidden: bool,
    pub filter: String,
}

impl ListingView {
    /// `arena` in this view, ready for a pane to show and look names up in:
    /// sorting and indexing a big folder takes longer than a frame.
    pub fn prepare(self, arena: Arc<DirArena>) -> PaneModel {
        arena.prepare_lookups();
        PaneModel::new(arena, self.sort, self.show_hidden, self.filter)
    }
}

/// Reports a listing of `entries` entries read from disk, on the thread that
/// read it, so a large one's transient scan memory goes back to the OS
/// (L:1416). The app reports each encoded listing reply (`directory_wire`);
/// this shell has no reply, so the read is the point it is consumed.
/// glibc only, as `explorer_platform::memory_release` is.
pub fn listing_read(entries: usize) {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    explorer_platform::memory_release::listing_encoded(entries);
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    let _ = entries;
}

/// A scan the view layer must run and report back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadRequest {
    pub ticket: u64,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    NotFound,
    Other(String),
}

impl LoadError {
    pub fn title(&self) -> &'static str {
        "Unable to access folder"
    }
}

/// Inline editor occupying a row (rename) or a sentinel first row (create).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineEdit {
    Rename {
        path: String,
        original: String,
        is_dir: bool,
        error: Option<String>,
    },
    Create {
        is_dir: bool,
        error: Option<String>,
    },
}

impl InlineEdit {
    pub fn set_error(&mut self, message: Option<String>) {
        match self {
            InlineEdit::Rename { error, .. } | InlineEdit::Create { error, .. } => *error = message,
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            InlineEdit::Rename { error, .. } | InlineEdit::Create { error, .. } => error.as_deref(),
        }
    }
}

/// What a folder's listing shows of its entries: dot-files when hidden
/// files are shown, and manually hidden names unless those are shown too
/// (`visibleEntriesFor`). Cheap to clone onto the blocking pool.
#[derive(Clone)]
pub struct EntryVisibility {
    pub show_hidden: bool,
    manual: Option<Arc<ManualHidden>>,
}

impl EntryVisibility {
    /// Whether `name` in `folder` survives the manual hide.
    pub fn shows_name(&self, folder: &str, name: &str) -> bool {
        self.manual
            .as_ref()
            .is_none_or(|m| !m.is_hidden(folder, name))
    }
}

/// An entry the pane does not show, in [`PaneState::positions`].
const HIDDEN: u32 = u32::MAX;

#[derive(Debug, Clone)]
pub struct PaneState {
    history: NavHistory,
    listing: Option<PaneModel>,
    /// Display names by entry name, for a listing whose names are
    /// identities: the Recycle Bin's opaque IDs (`trash://<id>`, L:863).
    /// The views, the order, the filter, hidden entries and type-ahead read
    /// these; `None` for a folder.
    labels: Option<Arc<Labels>>,
    /// The listing was drawn from [`Self::folders`] on a return to its
    /// folder and the folder's own read has not landed yet.
    from_cache: bool,
    /// The folder cache behind this pane's own folder, its peeks and its
    /// Miller columns (`model::folders`, SUB-6).
    pub folders: FolderListings,
    /// [`Self::has_media_entries`] of the listing's arena, once asked.
    has_media: OnceCell<bool>,
    /// Where each name of the listing starts to differ from its neighbours'
    /// (`distinct_name`), once asked.
    diff_points: OnceCell<Vec<u32>>,
    /// Each listed entry's visible position ([`HIDDEN`] for none), by its
    /// index in the listing.
    positions: Vec<u32>,
    pending: Option<LoadRequest>,
    /// A navigation to the folder already shown: its load's ticket and the
    /// selection it started with. The listing it lands selects the first
    /// entry again, unless the selection changed meanwhile (`isSeeded` in
    /// `navigateInternal`).
    reselect: Option<(u64, Selection)>,
    next_ticket: u64,
    error: Option<LoadError>,
    /// Each sorted folder's sort, which Details shows.
    sorts: HashMap<String, SortPref>,
    /// The sort the pane shows now, carried into a folder with no saved
    /// sort (the WebView's one `sortBy`/`sortAscending`, which a load
    /// overrides only from `getSortPref`; DV2-R1).
    carried: SortPref,
    /// The listing's indices in that order, once the pane supplied the
    /// values ([`Self::set_meta_values`]); `None` shows the listing's own.
    meta_order: Option<Vec<u32>>,
    /// Manually hidden names (`domain::manual_hidden`), and whether they
    /// are shown (ghosted) anyway.
    manual_hidden: Arc<ManualHidden>,
    show_manually_hidden: bool,
    /// A file picker's request: the listing shows only what it can choose
    /// or navigate (`setEntryFilter(pickerEntryFilter)`, #2087), whatever
    /// the folder, under the Ctrl+F filter.
    picking: Option<Arc<crate::domain::file_picker::PickerRequest>>,
    /// The shown order with this folder's manually hidden entries left
    /// out; `None` when none is hidden here.
    shown: Option<Vec<u32>>,
    /// The Images view draws this listing: it has images (#2442).
    images: bool,
    /// What that view knows of its photos, and their order.
    photos: Photos,
    show_hidden: bool,
    filter: String,
    pub filter_open: bool,
    /// The AI filter (#1506): while it owns the listing it replaces the
    /// substring filter, showing everything while it loads and only its
    /// matches once applied.
    ai: crate::domain::ai_filter::State,
    pub view: ViewMode,
    /// The pane's own view, while the listed folder shows another: its
    /// remembered one, or Images for a folder of photos (#2493).
    pane_view: Option<ViewMode>,
    /// The view remembered for the folder being opened.
    folder_view: Option<ViewMode>,
    pub selection: Selection,
    /// A folder the context menu was opened on from outside the listing
    /// (a Miller column entry): while it alone is selected, file commands
    /// act on it (`contextMenuExternalEntry`, `withExternalEntry`).
    context_entry: Option<String>,
    pub edit: Option<InlineEdit>,
    type_ahead: String,
    type_ahead_at: Option<Instant>,
    /// Folder Peek: the expanded set, peek listings and their memory.
    pub peek: PeekSession,
    /// Declarative entry lineage providers, user toggles, and loaded graph (#1431).
    pub lineage: crate::model::entry_lineage::PaneLineage,
    /// The lineage grouping `tree` was built with, if any.
    grouped: Option<crate::domain::entry_lineage::GroupedLineage>,
    /// The lineage group row last clicked, which the Preview shows in place
    /// of a file (`previewTarget`): the folder it was clicked in, so a
    /// navigation drops it.
    preview_target: Option<(String, crate::domain::entry_lineage::LineagePreviewTarget)>,
    /// Path explicitly revealed while waiting for lineage grouping (#1443).
    pub revealed_path: Option<String>,
    /// The row a keyboard move last landed on. A lineage merge output is
    /// listed under each parent, so its path names several rows (#1431); the
    /// cursor keeps the one the user reached. Ignored once it names another
    /// path.
    pub cursor_pos: Option<usize>,
    /// Bumped by every navigation: spring delays armed before it are void.
    pub spring_epoch: u64,
    capability: PeekCapability,
    /// The projected tree while a peek is open or the filter is on, else
    /// `None` (the flat listing is the tree).
    tree: Option<Tree>,
    /// The clock the last peek update saw (decides "Loading…").
    peek_now: Instant,
    /// While a marquee drags, the selection content loaders (the preview)
    /// keep seeing: the one from before the drag (#1169).
    settled: Option<PaneSelection>,
    /// This pane's Miller layer count, or `None` while it follows Settings
    /// (`millerLayersOverride`, #229, #1964).
    pub miller: Option<u8>,
    /// Expanded folders in this pane's Miller folder tree, separate from
    /// Folder Peek in the file list (#2625).
    pub miller_expanded: ExpandedPaths,
    /// Whether this pane shows its address bar (#2387), or `None` while it
    /// follows Settings.
    pub address_bar: Option<bool>,
    /// The Details and List row geometry, from Settings (row thumbnails,
    /// #1465): every row height, cursor reveal and List slot reads it.
    pub row_metrics: RowMetrics,
    /// The Tiles geometry, from the Thumbnail Size setting.
    pub tile_layout: TileLayout,
    /// The plugin file view chosen for this pane, by its manifest id; shown
    /// in the folders its plugin has something for (ADR 0035).
    pub file_view_choice: Option<String>,
    /// The file view shown now.
    pub file_view: Option<crate::model::file_view::FileView>,
    /// Bumped whenever the shown entries or their order change, and when the
    /// peek tree is built again: a position names the same entry while it
    /// stays.
    projection: u64,
    /// [`Self::selection_counts`] for a selection and projection: the
    /// status bar reads them every frame.
    counted: Cell<Option<((u64, u64), KindCounts)>>,
}

impl PaneState {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            history: NavHistory::new(path),
            listing: None,
            labels: None,
            from_cache: false,
            folders: FolderListings::default(),
            has_media: OnceCell::new(),
            diff_points: OnceCell::new(),
            positions: Vec::new(),
            pending: None,
            reselect: None,
            next_ticket: 1,
            error: None,
            sorts: HashMap::new(),
            carried: SortPref::default(),
            meta_order: None,
            manual_hidden: Arc::default(),
            show_manually_hidden: false,
            picking: None,
            shown: None,
            images: false,
            photos: Photos::default(),
            show_hidden: false,
            filter: String::new(),
            filter_open: false,
            ai: Default::default(),
            view: ViewMode::Details,
            pane_view: None,
            folder_view: None,
            selection: Selection::default(),
            context_entry: None,
            edit: None,
            type_ahead: String::new(),
            type_ahead_at: None,
            peek: PeekSession::default(),
            lineage: crate::model::entry_lineage::PaneLineage::default(),
            grouped: None,
            preview_target: None,
            revealed_path: None,
            cursor_pos: None,
            spring_epoch: 0,
            capability: PeekCapability::None,
            tree: None,
            peek_now: Instant::now(),
            settled: None,
            miller: None,
            miller_expanded: ExpandedPaths::default(),
            address_bar: None,
            row_metrics: RowMetrics::default(),
            tile_layout: TileLayout::default(),
            file_view_choice: None,
            file_view: None,
            projection: 0,
            counted: Cell::new(None),
        }
    }

    /// A pane at `path` with `source`'s view options.
    pub fn split_at(source: &PaneState, path: &str) -> Self {
        let mut pane = Self::new(path);
        pane.show_hidden = source.show_hidden;
        pane.view = source.pane_view();
        pane.sorts = source.sorts.clone();
        pane.carried = source.carried;
        pane.miller = source.miller;
        pane.address_bar = source.address_bar;
        pane.row_metrics = source.row_metrics;
        pane.tile_layout = source.tile_layout;
        pane.file_view_choice = source.file_view_choice.clone();
        pane
    }

    /// A new tab's state seeded from this pane (`createAndRegisterExplorer`'s
    /// `canSeed`): only when it opens on this pane's own folder (compared as
    /// directory keys) and this pane has its listing. The seeded pane keeps
    /// no selection of the source's: it selects the row its listing will
    /// pick, the first displayed.
    pub fn clone_seed(&self, path: &str) -> Option<Self> {
        use crate::domain::paths::directory_key;
        (self.listing.is_some() && directory_key(self.path()) == directory_key(path))
            .then(|| Self::split_from(self))
    }

    /// A folder just listed selects its first displayed entry, cursor and
    /// anchor on it, unless the user already chose something while it
    /// loaded (`explorer.svelte.ts`: "ordinary navigation still selects the
    /// first item"; a seeded pane does the same, `selectFirstDisplayed`).
    /// An empty folder selects nothing.
    fn select_first_unless_chosen(&mut self) {
        if !self.selection.is_empty() || self.is_empty() {
            return;
        }
        let first = self.path_at(0);
        self.selection.select_default(first);
    }

    // ── Location & loading ────────────────────────────────────────────────

    pub fn path(&self) -> &str {
        self.history.current()
    }

    /// The Miller tree root active for the current history slot (#2625).
    pub fn miller_root(&self) -> Option<&str> {
        self.history.current_root()
    }

    /// Updates the current history slot's Miller tree root in place (#2625).
    pub fn set_miller_root(&mut self, root: Option<String>) {
        self.history.set_current_root(root);
        self.expand_miller_ancestors();
    }

    /// Expands the current folder's parents inside the active Miller tree root
    /// so it is visible in the tree.
    pub fn expand_miller_ancestors(&mut self) {
        let Some(root) = self.history.current_root() else {
            return;
        };
        for ancestor in miller::ancestors_in_root(root, self.history.current()) {
            self.miller_expanded.open(&ancestor);
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.history.can_go_back()
    }

    pub fn can_go_forward(&self) -> bool {
        self.history.can_go_forward()
    }

    pub fn can_go_up(&self) -> bool {
        paths::parent(self.path()).is_some()
    }

    pub fn is_loading(&self) -> bool {
        self.pending.is_some()
    }

    pub fn error(&self) -> Option<&LoadError> {
        self.error.as_ref()
    }

    /// The scan for the current location (first load and refresh).
    pub fn reload(&mut self) -> LoadRequest {
        let request = LoadRequest {
            ticket: self.next_ticket,
            path: self.path().to_string(),
        };
        self.next_ticket += 1;
        self.pending = Some(request.clone());
        request
    }

    /// How many scans this pane has asked for (every load, refresh and
    /// navigation takes a ticket).
    pub fn loads_requested(&self) -> u64 {
        self.next_ticket - 1
    }

    /// Navigates as a jump (rebuilding the Miller tree root around `path`).
    pub fn navigate(&mut self, path: &str) -> LoadRequest {
        self.navigate_with(path, NavKind::Jump)
    }

    /// Navigates to `path` with explicit [`NavKind`] for Miller tree root rules.
    pub fn navigate_with(&mut self, path: &str, kind: NavKind) -> LoadRequest {
        let root = miller::next_root(self.history.current_root(), path, kind);
        if path != self.path() || self.history.at_home().is_some() {
            self.history.push_with_root(path, root);
            self.expand_miller_ancestors();
            self.leave_location();
            return self.reload();
        }
        // The folder already shown: update the root in place (e.g. clicking the
        // current breadcrumb) and take a fresh look at it, unfiltered.
        self.history.set_current_root(root);
        self.expand_miller_ancestors();
        self.close_filter();
        let request = self.reload();
        self.reselect = Some((request.ticket, self.selection.clone()));
        request
    }

    pub fn back(&mut self) -> Option<LoadRequest> {
        self.history.back()?;
        self.expand_miller_ancestors();
        self.leave_location();
        Some(self.reload())
    }

    pub fn forward(&mut self) -> Option<LoadRequest> {
        self.history.forward()?;
        self.expand_miller_ancestors();
        self.leave_location();
        Some(self.reload())
    }

    /// Has this pane start on the home screen, which stands at `at` and was
    /// opened from the folder `from`.
    pub fn start_at_home(&mut self, at: &str, from: String) {
        self.history.start_at_home(at, from);
    }

    /// The folder the home screen was opened from, while it shows.
    pub fn at_home(&self) -> Option<&str> {
        self.history.at_home()
    }

    /// Whether history slot `index`, or without one the slot Back leads to,
    /// is the home screen.
    pub fn leads_home(&self, index: Option<usize>) -> bool {
        (index.or(self.history.back_slot())).is_some_and(|i| self.history.is_home(i))
    }

    /// A pane back on the home screen this one started on: as new, but that
    /// Forward leads to where this one has been.
    pub fn back_at_home(&self) -> Self {
        let mut history = self.history.clone();
        history.go_to(0);
        let mut pane = Self::split_at(self, history.current());
        pane.history = history;
        pane
    }

    /// The history popup's rows, newest first.
    pub fn history_menu(&self) -> Vec<crate::domain::history::HistoryItem> {
        self.history.menu()
    }

    /// Jumps to history slot `index` (`goToHistoryIndex`); `None` for the
    /// current slot or one that no longer exists.
    pub fn go_to_history(&mut self, index: usize) -> Option<LoadRequest> {
        self.history.go_to(index)?;
        self.expand_miller_ancestors();
        self.leave_location();
        Some(self.reload())
    }

    pub fn up(&mut self) -> Option<LoadRequest> {
        let parent = paths::parent(self.path())?;
        Some(self.navigate_with(&parent, NavKind::Browse))
    }

    fn leave_location(&mut self) {
        self.selection.reset();
        self.context_entry = None;
        self.edit = None;
        self.filter.clear();
        self.filter_open = false;
        self.ai = Default::default();
        self.type_ahead.clear();
        // Expansions outlive navigation (paths are absolute); their listings
        // are re-read on return. Spring-loaded peeks do not (lesson 1242).
        self.peek.spring = SpringState::default();
        self.spring_epoch += 1;
        self.peek.drop_filter_scan();
        self.peek.mark_open_stale(&mut self.folders);
        self.tree = None;
    }

    /// The current location vanished: move to `ancestor` in place of it
    /// (no new history step) when scan `ticket` is still the current one.
    pub fn fall_back(&mut self, ticket: u64, ancestor: &str) -> Option<LoadRequest> {
        if self.pending.as_ref().map(|p| p.ticket) != Some(ticket) {
            return None;
        }
        self.history.replace_current(ancestor);
        self.expand_miller_ancestors();
        self.leave_location();
        Some(self.reload())
    }

    /// Draws the current folder's last listing from the folder cache while
    /// its read runs (Back, Forward, a recent folder: USER-6); the read
    /// reconciles it when it lands. Nothing to draw, a listing of this
    /// folder already shown, or a last read that failed: false.
    pub fn show_cached(&mut self) -> bool {
        if !self.awaiting_first_listing() {
            return false;
        }
        let Some(arena) = self.folders.cached(self.path()).cloned() else {
            return false;
        };
        self.error = None;
        // A cached folder is never labeled: the bin is not cached.
        self.labels = None;
        self.choose_view(Some(&arena));
        self.install(self.listing_view().prepare(arena));
        self.from_cache = true;
        self.rebuild_tree();
        self.select_first_unless_chosen();
        true
    }

    /// Whether the listing shown came from the folder cache and its read
    /// has not landed yet.
    pub fn drawn_from_cache(&self) -> bool {
        self.from_cache
    }

    /// Bounds the folder cache, keeping this pane's folder, its open peeks
    /// and whatever else `in_view` names (the Miller columns).
    pub fn trim_folders(&mut self, in_view: impl Fn(&str) -> bool) {
        let (here, peek) = (self.history.current(), &self.peek);
        self.folders
            .trim(|p| p == here || peek.is_open(p) || in_view(p));
    }

    /// Every open peek is read again (F5, a mutation).
    pub fn mark_peeks_stale(&mut self) {
        self.peek.mark_open_stale(&mut self.folders);
    }

    /// The view the listing takes now, for the thread that reads it to
    /// prepare ([`Self::apply_prepared`]).
    pub fn listing_view(&self) -> ListingView {
        ListingView {
            sort: self.sort(),
            show_hidden: self.show_hidden,
            filter: self.effective_filter(),
        }
    }

    /// Applies a finished scan. Returns false for a stale ticket (superseded
    /// by a later navigation or refresh) or a scan of another directory.
    pub fn apply_load(&mut self, ticket: u64, result: Result<Arc<DirArena>, LoadError>) -> bool {
        let view = self.listing_view();
        self.apply_prepared(ticket, result.map(|arena| view.prepare(arena)))
    }

    /// [`Self::apply_load`] for a listing the reading thread already put in
    /// this pane's view; one changed since is applied here.
    pub fn apply_prepared(&mut self, ticket: u64, result: Result<PaneModel, LoadError>) -> bool {
        self.land(ticket, result, None)
    }

    /// [`Self::apply_load`] for a listing whose entry names are identities,
    /// shown by `labels` (the Recycle Bin).
    pub fn apply_labeled_load(
        &mut self,
        ticket: u64,
        arena: Arc<DirArena>,
        labels: Arc<Labels>,
    ) -> bool {
        let view = ListingView {
            filter: String::new(),
            ..self.listing_view()
        };
        self.land(ticket, Ok(view.prepare(arena)), Some(labels))
    }

    fn land(
        &mut self,
        ticket: u64,
        result: Result<PaneModel, LoadError>,
        labels: Option<Arc<Labels>>,
    ) -> bool {
        match &self.pending {
            Some(p) if p.ticket == ticket => {}
            _ => return false,
        }
        let request = self.pending.take().expect("checked above");
        let was_cached = std::mem::take(&mut self.from_cache);
        match result {
            Err(e) => {
                self.error = Some(e);
                self.labels = None;
                self.listing = None;
                self.choose_view(None);
                self.rebuild_positions();
                self.tree = None;
            }
            Ok(mut next) => {
                if next.path_wire() != request.path {
                    self.pending = Some(request);
                    self.from_cache = was_cached;
                    return false;
                }
                let reselect = self
                    .reselect
                    .take()
                    .is_some_and(|(t, before)| t == request.ticket && before == self.selection);
                self.error = None;
                self.labels = labels;
                let same_dir = self
                    .listing
                    .as_ref()
                    .is_some_and(|l| l.path_wire() == request.path);
                if !same_dir {
                    self.choose_view(Some(next.arena()));
                }
                let view = self.listing_view();
                next.update_view(view.sort, view.show_hidden, view.filter);
                // A cached draw's selection is not the user's.
                let heir = (same_dir && !was_cached)
                    .then(|| self.selections_heir(next.arena()))
                    .flatten();
                if same_dir {
                    let listing = self.listing.as_mut().expect("checked above");
                    self.has_media.take();
                    self.diff_points.take();
                    // Entries not shown can move the shown ones' indices.
                    let moved = listing.visible_order() != next.visible_order();
                    if listing.replace(next) || moved {
                        self.rebuild_positions();
                    }
                } else {
                    self.install(next);
                }
                if let Some(listing) = &self.listing {
                    let arena = Arc::clone(listing.arena());
                    self.peek.prune_root(&request.path, &arena);
                }
                self.rebuild_tree();
                self.select_heir(heir);
                if reselect {
                    self.selection.reset();
                }
                // A cached draw's selection may name an entry the read
                // proved gone: the first entry is selected then.
                if !same_dir || reselect || was_cached {
                    self.select_first_unless_chosen();
                }
            }
        }
        true
    }

    /// Where the selection goes when `arena`, a newer read of a folder, has
    /// none of it any more (deleted, moved away): the row after the last of
    /// it, else the one before, so the place in the folder is kept (#2491).
    fn selections_heir(&self, arena: &DirArena) -> Option<String> {
        // Of a folder that went, what is in it too.
        let gone = |path: &str| {
            let below = path.strip_prefix(arena.path_prefix());
            let entry = below.and_then(|p| p.split(std::path::is_separator).next());
            entry.is_some_and(|name| arena.index_of(name).is_none())
        };
        if self.selection.is_empty() || !self.selection.iter().all(gone) {
            return None;
        }
        let last = (self.selection.iter())
            .filter_map(|p| self.position_of(p))
            .max()?;
        (last + 1..self.len())
            .chain((0..last).rev())
            .map(|pos| self.path_at(pos))
            .find(|path| !gone(path))
    }

    fn select_heir(&mut self, heir: Option<String>) {
        if let Some(path) = heir.filter(|p| self.position_of(p).is_some()) {
            self.selection.select_only(path);
        }
    }

    fn install(&mut self, model: PaneModel) {
        self.has_media.take();
        self.diff_points.take();
        self.photos.trim();
        self.listing = Some(model);
        self.rebuild_positions();
    }

    /// The listing's shown indices in display order.
    fn order(&self) -> &[u32] {
        if let Some(shown) = &self.shown {
            return shown;
        }
        match (&self.meta_order, &self.listing) {
            (Some(order), _) => order,
            (None, Some(listing)) => listing.visible_order(),
            (None, None) => &[],
        }
    }

    fn rebuild_positions(&mut self) {
        self.projection += 1;
        self.positions.clear();
        // A changed listing outdates the metadata order until the pane
        // supplies the values again (before it next draws).
        if let (Some(order), Some(listing)) = (&self.meta_order, &self.listing) {
            let shown: std::collections::HashSet<u32> =
                listing.visible_order().iter().copied().collect();
            if order.len() != shown.len() || !order.iter().all(|i| shown.contains(i)) {
                self.meta_order = None;
            }
        }
        self.shown = None;
        self.images = self.view == ViewMode::Images && self.has_images();
        if let Some(listing) = &self.listing {
            let arena = listing.arena();
            let order = match &self.meta_order {
                Some(order) => order.as_slice(),
                None => listing.visible_order(),
            };
            if let Some(labels) = &self.labels {
                self.shown = Some(labeled_order(
                    arena,
                    order,
                    labels,
                    self.sort(),
                    &self.filter,
                    self.show_hidden,
                ));
            }
            let hidden = (!self.show_manually_hidden)
                .then(|| self.manual_hidden.names_in(listing.path_wire()))
                .flatten()
                .filter(|names| !names.is_empty());
            if let Some(names) = hidden {
                self.shown = Some(
                    self.shown
                        .as_deref()
                        .unwrap_or(order)
                        .iter()
                        .copied()
                        .filter(|&i| {
                            !names.contains(&crate::domain::wire::display(
                                &arena.row_unchecked(i).name_wire(),
                            ))
                        })
                        .collect(),
                );
            }
            if let Some(request) = &self.picking {
                let base = self.shown.as_deref().unwrap_or(order);
                self.shown = Some(
                    base.iter()
                        .copied()
                        .filter(|&i| {
                            let row = arena.row_unchecked(i);
                            request.lists(
                                &crate::domain::wire::display(&row.name_wire()),
                                row.is_dir(),
                            )
                        })
                        .collect(),
                );
            }
            if self.images {
                let base = self.shown.as_deref().unwrap_or(order);
                let row = |i: u32| arena.row_unchecked(i);
                let (mut shown, files): (Vec<u32>, Vec<u32>) =
                    base.iter().partition(|&&i| row(i).is_dir());
                let mut images = files;
                images.retain(|&i| self.is_image(&row(i)));
                let name = |i| self.display_name(&row(i));
                (self.photos).order(&mut images, arena, listing.path_wire(), name);
                shown.append(&mut images);
                self.shown = Some(shown);
            }
            if let Some(names) = self.ai.names() {
                let base = self.shown.as_deref().unwrap_or(order);
                self.shown = Some(
                    base.iter()
                        .copied()
                        .filter(|&i| {
                            names.contains(&crate::domain::wire::display(
                                &arena.row_unchecked(i).name_wire(),
                            ))
                        })
                        .collect(),
                );
            }
            let order = self.shown.as_deref().unwrap_or(order);
            self.positions.resize(arena.len(), HIDDEN);
            for (pos, &idx) in order.iter().enumerate() {
                self.positions[idx as usize] = pos as u32;
            }
        }
    }

    // ── View options ──────────────────────────────────────────────────────

    /// The listing's sort: by name while a metadata sort orders the folder
    /// (its ties go by name, and peeked folders list by name). Only Details
    /// has sort headers, so List and Tiles always list by name, ascending,
    /// whatever the folder's saved sort (`peekSort`).
    pub fn sort(&self) -> SortSpec {
        match self.sort_pref() {
            SortPref {
                key: SortKey::Field(field),
                direction,
            } => SortSpec { field, direction },
            _ => SortSpec::default(),
        }
    }

    /// The folder's Length or Date opened sort, if it has one and the view
    /// sorts (Details).
    pub fn meta_sort(&self) -> Option<(MetaField, SortDirection)> {
        match self.sort_pref() {
            SortPref {
                key: SortKey::Meta(field),
                direction,
            } => Some((field, direction)),
            _ => None,
        }
    }

    /// The sort the view shows, as the persisted preference records it
    /// (`domain::sort_prefs`, RM-21): the folder's saved one in Details.
    pub fn sort_pref(&self) -> SortPref {
        if self.view == ViewMode::Details {
            self.saved_sort()
        } else {
            SortPref::default()
        }
    }

    /// The folder's saved sort, which Details shows.
    fn saved_sort(&self) -> SortPref {
        self.sorts.get(self.path()).copied().unwrap_or_default()
    }

    /// Switches the view; leaving or entering Details reorders the listing
    /// by the sort the new view uses.
    pub fn set_view(&mut self, view: ViewMode) {
        let before = (self.sort_pref(), self.view == ViewMode::Images);
        // Images chosen by hand is this folder's: the pane takes the view it
        // had to the next one, whatever pictures are there (#2579).
        if view == ViewMode::Images && !before.1 {
            self.pane_view.get_or_insert(self.view);
        }
        self.view = view;
        if (self.sort_pref(), view == ViewMode::Images) != before {
            self.reproject_all();
        }
        if before.1 != (view == ViewMode::Images) {
            self.reselect_first();
        }
    }

    /// The view this pane takes to the next folder.
    pub fn pane_view(&self) -> ViewMode {
        self.pane_view.unwrap_or(self.view)
    }

    /// The folder whose own view is shown: a view chosen by hand is the
    /// folder's then, and the pane keeps its own for elsewhere.
    pub fn folder_with_view(&self) -> Option<&str> {
        self.pane_view.and(self.drawn_folder())
    }

    /// The view remembered for the folder about to load.
    pub fn adopt_folder_view(&mut self, view: Option<ViewMode>) {
        self.folder_view = view;
    }

    /// Picks the view for the folder whose first listing is `arena`, from
    /// its names alone; later listings of it change nothing (#2493). None
    /// for a folder that could not be read.
    fn choose_view(&mut self, arena: Option<&DirArena>) {
        let pane = self.pane_view();
        let plain = self.labels.is_none() && self.picking.is_none();
        let own = arena.filter(|_| plain).and_then(|arena| {
            let photos = || folder_views::holds_photos(arena).then_some(ViewMode::Images);
            self.folder_view.or_else(photos)
        });
        self.pane_view = own.map(|_| pane);
        self.view = own.unwrap_or(pane);
    }

    /// Header click: same column toggles direction, another column sorts
    /// ascending. Persisted per directory.
    pub fn click_sort(&mut self, field: SortField) {
        self.click(SortKey::Field(field));
    }

    /// [`Self::click_sort`] for Length or Date opened. The order follows
    /// once the pane supplies the values ([`Self::set_meta_values`]).
    pub fn click_meta_sort(&mut self, field: MetaField) {
        self.click(SortKey::Meta(field));
    }

    fn click(&mut self, key: SortKey) {
        let ascending = SortPref {
            key,
            direction: SortDirection::Asc,
        };
        let direction = if self.saved_sort() == ascending {
            SortDirection::Desc
        } else {
            SortDirection::Asc
        };
        self.save_sort(SortPref { key, direction });
    }

    fn save_sort(&mut self, pref: SortPref) {
        self.sorts.insert(self.path().to_string(), pref);
        self.carried = pref;
        self.reproject_all();
    }

    /// Adopts the folder's remembered sort (`getSortPref` as a listing
    /// lands). The listing on screen re-sorts only when it is this folder's.
    pub fn restore_sort(&mut self, pref: SortPref) {
        self.carried = pref;
        if self.sort_pref() == pref {
            return;
        }
        let path = self.path().to_string();
        let shown = self.listing.as_ref().is_some_and(|l| l.path_wire() == path);
        self.sorts.insert(path, pref);
        if shown {
            self.reproject_all();
        }
    }

    /// The sort a listing of this folder takes as it lands: its saved one,
    /// else the pane's current sort (DV2-R1, `getSortPref` misses).
    pub fn adopt_sort(&mut self, saved: Option<SortPref>) {
        self.restore_sort(saved.unwrap_or(self.carried));
    }

    /// Orders the folder by its metadata sort with `value` per row; `None`
    /// while unknown. True when the order changed.
    pub fn set_meta_values(&mut self, value: impl Fn(&RowRef<'_>) -> Option<SortValue>) -> bool {
        let Some((field, direction)) = self.meta_sort() else {
            return false;
        };
        let Some(listing) = &self.listing else {
            return false;
        };
        let arena = listing.arena();
        let rows: Vec<MetaRow> = listing
            .visible_order()
            .iter()
            .enumerate()
            // The listing is in name order while a metadata sort is on
            // (`sort`): its position is the tie-break.
            .filter_map(|(name_rank, &index)| {
                let row = arena.row(index)?;
                Some(MetaRow {
                    index,
                    is_dir: row.is_dir(),
                    name_rank,
                    value: value(&row),
                })
            })
            .collect();
        let order = meta_order(rows, field, direction);
        if self.meta_order.as_ref() == Some(&order) {
            return false;
        }
        self.meta_order = Some(order);
        self.rebuild_positions();
        self.rebuild_tree();
        true
    }

    /// Sorts the photos in the Images view by `key` (`Photos::clicked`);
    /// returns the folder and its new sort.
    pub fn click_photo_sort(&mut self, key: SortKey) -> (String, SortPref) {
        let folder = self.drawn_folder().unwrap_or(self.path()).to_string();
        let pref = self.photos.clicked(&folder, key);
        self.restore_photo_sort(&folder, pref);
        (folder, pref)
    }

    pub fn photo_sort(&self) -> SortPref {
        self.photos.sort(self.drawn_folder().unwrap_or_default())
    }

    /// Adopts the sort remembered for the photos in `folder`.
    pub fn restore_photo_sort(&mut self, folder: &str, pref: SortPref) {
        if self.photos.sort(folder) != pref {
            self.photos.set_sort(folder, pref);
            self.reorder_photos();
        }
    }

    /// The first `most` shown photos whose headers were not read yet.
    pub fn unread_photos(&self, most: usize) -> Vec<Key> {
        (self.shown_photos())
            .filter_map(|row| self.photos.unread(row))
            .take(most)
            .collect()
    }

    /// Takes in what the headers of photos told.
    pub fn photos_read(&mut self, read: impl IntoIterator<Item = (Key, PhotoInfo)>) {
        self.photos.insert(read);
        self.reorder_photos();
    }

    fn reorder_photos(&mut self) {
        if self.images {
            self.rebuild_positions();
            self.rebuild_tree();
            self.reselect_first();
        }
    }

    /// A first entry nobody picked follows a new order to the entry that is
    /// first now: left behind it would be selected out of sight.
    fn reselect_first(&mut self) {
        if self.selection.is_default() {
            self.selection.clear();
            self.select_first_unless_chosen();
        }
    }

    /// The rows of the photos the Images view shows, after its folders.
    fn shown_photos(&self) -> impl Iterator<Item = RowRef<'_>> {
        (0..self.len())
            .filter_map(|pos| self.row(pos))
            .skip_while(|row| row.is_dir())
    }

    /// The Images view's photos, in order.
    pub fn photos(&self) -> Vec<Photo> {
        let folder = self.drawn_folder().unwrap_or_default();
        (self.shown_photos())
            .map(|row| self.photos.photo(row, folder))
            .collect()
    }

    /// The photo at `pos`, as it is laid out.
    pub fn photo(&self, pos: usize) -> Option<Photo> {
        let folder = self.drawn_folder()?;
        Some(self.photos.photo(self.row(pos)?, folder))
    }

    /// The Images view's folders, which come before its photos.
    pub fn photo_folders(&self) -> Vec<String> {
        (0..self.len())
            .map_while(|pos| self.row(pos).filter(|row| row.is_dir()))
            .map(|row| row.path_wire())
            .collect()
    }

    /// Whether the entry at `pos` is drawn as a photo: in the Images view,
    /// and no folder.
    pub fn is_photo(&self, pos: usize) -> bool {
        self.shows_images() && self.row(pos).is_some_and(|row| !row.is_dir())
    }

    /// Whether the photos sit under day headings.
    pub fn groups_photos_by_day(&self) -> bool {
        (self.drawn_folder()).is_some_and(|folder| self.photos.groups_by_day(folder))
    }

    /// Counts up whenever the shown entries or their order may have changed.
    pub fn projection(&self) -> u64 {
        self.projection
    }

    /// The manually hidden names and whether they show. Re-projects only
    /// when either changed.
    pub fn set_manual_hidden(&mut self, hidden: &Arc<ManualHidden>, show: bool) {
        if Arc::ptr_eq(&self.manual_hidden, hidden) && self.show_manually_hidden == show {
            return;
        }
        let cursor_at = self.cursor();
        let cursor_path = cursor_at.map(|i| self.path_at(i));
        self.manual_hidden = Arc::clone(hidden);
        self.show_manually_hidden = show;
        self.rebuild_positions();
        self.rebuild_tree();
        self.change_selection(|sel, rows| {
            // A hidden cursor row hands the cursor to the row now in its
            // place, so the keyboard carries on from there.
            let unlisted = cursor_path.is_some_and(|c| rows.index_of(&c).is_none());
            sel.retain_listed(&SelectableRows(rows.0));
            if unlisted {
                match cursor_at.map(|i| i.min(rows.len().saturating_sub(1))) {
                    Some(i) if !rows.is_empty() => sel.set_cursor(rows.path(i)),
                    _ => sel.reset(),
                }
            }
        });
    }

    /// Lists only what file picker `request` can choose or navigate.
    pub fn set_picking(&mut self, request: crate::domain::file_picker::PickerRequest) {
        self.picking = Some(Arc::new(request));
        self.rebuild_positions();
        self.rebuild_tree();
    }

    /// The file picker request this pane lists for, if any.
    pub fn picking(&self) -> Option<&crate::domain::file_picker::PickerRequest> {
        self.picking.as_deref()
    }

    /// Whether `name` in `folder` is manually hidden (shown ghosted).
    pub fn is_manually_hidden(&self, folder: &str, name: &str) -> bool {
        self.manual_hidden.is_hidden(folder, name)
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    pub fn entry_visibility(&self) -> EntryVisibility {
        EntryVisibility {
            show_hidden: self.show_hidden,
            manual: (!self.show_manually_hidden).then(|| Arc::clone(&self.manual_hidden)),
        }
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        self.show_hidden = show;
        self.reproject();
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// The substring the listing matches: none while the AI filter owns it
    /// (its query is in the box, not a name fragment).
    fn effective_filter(&self) -> String {
        // A labeled listing filters by its labels (`rebuild_positions`).
        if self.ai.owns_listing() || self.labels.is_some() {
            String::new()
        } else {
            self.filter.clone()
        }
    }

    pub fn ai_filter(&self) -> &crate::domain::ai_filter::State {
        &self.ai
    }

    /// Starts an AI filter request: the whole folder shows until it settles.
    pub fn begin_ai_filter(&mut self, target: crate::domain::ai_filter::Target) {
        self.ai = crate::domain::ai_filter::State::Loading(target);
        self.reproject_all();
    }

    /// Settles request `request_id`; `None` when it is stale (superseded,
    /// cleared or for another folder). Applied matches select the first one.
    pub fn settle_ai_filter(
        &mut self,
        request_id: &str,
        outcome: crate::domain::ai_filter::Outcome,
    ) -> Option<crate::domain::ai_filter::State> {
        let next = self.ai.settle(request_id, self.path(), outcome)?;
        self.ai = next.clone();
        self.reproject_all();
        if self.ai.names().is_some_and(|n| !n.is_empty()) {
            let first = self.path_at(0);
            self.selection.select_only(first);
        }
        Some(next)
    }

    /// Ends the AI filter, returning the listing to the box's text. Gives
    /// the request id still loading, for the caller to cancel.
    pub fn clear_ai_filter(&mut self) -> Option<String> {
        let loading = match &self.ai {
            crate::domain::ai_filter::State::Loading(t) => Some(t.request_id.clone()),
            _ => None,
        };
        if self.ai != crate::domain::ai_filter::State::Idle {
            let owned = self.ai.owns_listing();
            self.ai = Default::default();
            if owned {
                self.reproject_all();
            }
        }
        loading
    }

    /// The folder's shown entries in display order, as the AI filter's
    /// prompt describes them.
    pub fn ai_filter_entries(&self) -> Vec<crate::domain::ai_filter::Entry> {
        let Some(listing) = &self.listing else {
            return Vec::new();
        };
        self.order()
            .iter()
            .filter_map(|&idx| listing.arena().row(idx))
            .map(|row| crate::domain::ai_filter::Entry {
                name: crate::domain::wire::display(&row.name_wire()),
                is_dir: row.is_dir(),
                size: row.size(),
                modified: row
                    .mtime_secs()
                    .map(|s| explorer_core::format_local_iso(s).replace('T', " "))
                    .map(|s| s.chars().take(16).collect())
                    .unwrap_or_default(),
            })
            .collect()
    }

    /// Re-projects after the AI filter changed what the listing matches.
    fn reproject_all(&mut self) {
        let (sort, hidden, filter) = (self.sort(), self.show_hidden, self.effective_filter());
        if let Some(listing) = &mut self.listing {
            listing.update_view(sort, hidden, filter);
        }
        self.meta_order = None;
        self.rebuild_positions();
        self.rebuild_tree();
    }

    /// Live substring filter; re-selects the first displayed entry.
    /// Filters the listing (`filter-auto-select`): a non-empty query selects
    /// the first match; clearing it, or matching nothing, clears selection.
    pub fn set_filter(&mut self, filter: &str) {
        self.filter = filter.to_string();
        // Editing the query returns to the ordinary substring filter.
        if self.ai != crate::domain::ai_filter::State::Idle {
            self.ai = Default::default();
        }
        self.reproject();
        if self.filter.is_empty() || self.is_empty() {
            self.selection.clear();
        } else {
            let first = self.path_at(0);
            self.selection.select_only(first);
        }
    }

    /// The filter bar closed: the query, any AI filter and the peek filter's
    /// deeper scan go, and the full listing returns.
    pub fn close_filter(&mut self) {
        self.filter_open = false;
        self.peek.drop_filter_scan();
        let ai = self.ai.owns_listing();
        self.ai = Default::default();
        if !self.filter.is_empty() || ai {
            self.filter.clear();
            self.reproject_all();
        }
    }

    fn reproject(&mut self) {
        let (sort, hidden, filter) = (self.sort(), self.show_hidden, self.effective_filter());
        if let Some(listing) = &mut self.listing {
            // The core's view of a labeled listing need not change for its
            // filter to (`effective_filter`).
            if listing.update_view(sort, hidden, filter) || self.labels.is_some() {
                self.meta_order = None;
                self.rebuild_positions();
                self.rebuild_tree();
            }
        }
    }

    // ── Folder Peek ───────────────────────────────────────────────────────

    pub fn capability(&self) -> PeekCapability {
        self.capability
    }

    /// The setting, the view or the location changed what may peek.
    pub fn set_capability(&mut self, capability: PeekCapability) {
        if self.capability != capability {
            self.capability = capability;
            self.rebuild_tree();
        }
    }

    /// Clicking lineage group row `key` previews it (`showLineageGroupPreview`):
    /// the selection clears and the Preview shows the group's parents and
    /// size until a file is selected.
    pub fn show_lineage_group_preview(&mut self, key: &str) {
        let Some(tree) = &self.tree else { return };
        let Some(target) = tree.rows.rows.iter().find_map(|row| match row {
            PeekRow::LineageGroup {
                id,
                key: k,
                label,
                thumbnail_path,
                co_parents,
                count,
                ..
            } if k == key => Some(crate::domain::entry_lineage::lineage_group_preview_target(
                id,
                k,
                label,
                thumbnail_path.as_deref(),
                co_parents,
                *count,
            )),
            _ => None,
        }) else {
            return;
        };
        self.selection.clear();
        self.preview_target = Some((self.path().to_string(), target));
    }

    /// The target the Preview shows now. A file selection takes precedence
    /// and ends it for good, as does leaving the folder.
    pub fn preview_target(&mut self) -> Option<crate::domain::entry_lineage::LineagePreviewTarget> {
        let here = self.path().to_string();
        if self.selection.count() > 0
            || self
                .preview_target
                .as_ref()
                .is_some_and(|(dir, _)| *dir != here)
        {
            self.preview_target = None;
        }
        self.preview_target.as_ref().map(|(_, t)| t.clone())
    }

    pub fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    /// Entry `pos`'s 1-based position among its siblings and their count
    /// (`peekTreePositionLookup`): its place in the open peeks' tree, or,
    /// with none open, in the listing.
    pub fn sibling_position(&self, pos: usize) -> Option<(usize, usize)> {
        match &self.tree {
            Some(tree) => match tree.rows.rows.get(*tree.rows.entry_rows.get(pos)?)? {
                PeekRow::Entry { set, .. } => Some(*set),
                PeekRow::LineageGroup { .. } | PeekRow::State { .. } => None,
            },
            None => (pos < self.len()).then(|| (pos + 1, self.len())),
        }
    }

    /// Re-projects the peek tree and drops selected rows it no longer
    /// shows. Remembered membership survives a capability of "none".
    fn rebuild_tree(&mut self) {
        self.projection += 1;
        self.grouped = None;
        let filtered = !self.effective_filter().trim().is_empty();
        let grouped = match (
            &self.listing,
            self.capability != PeekCapability::None && !filtered && !self.images,
        ) {
            (Some(listing), true)
                if listing.path_wire() == self.path() && self.lineage.current().is_some() =>
            {
                let order = self
                    .shown
                    .as_deref()
                    .or(self.meta_order.as_deref())
                    .unwrap_or(listing.visible_order());
                let items: Vec<crate::domain::entry_lineage::ListingItem> = order
                    .iter()
                    .filter_map(|&idx| {
                        let row = listing.arena().row(idx)?;
                        Some(crate::domain::entry_lineage::ListingItem {
                            path: row.path_wire(),
                            name: crate::domain::wire::display(&row.name_wire()),
                            is_dir: row.is_dir(),
                        })
                    })
                    .collect();
                match self.lineage.projection(&items, cfg!(windows)) {
                    Some(crate::domain::entry_lineage::LineageProjection::Grouped(g)) => Some(*g),
                    _ => None,
                }
            }
            _ => None,
        };
        // The reveal lasts until the selection moves away from it.
        if !self.selection.is_empty()
            && self
                .revealed_path
                .as_deref()
                .is_some_and(|r| !self.selection.is_selected(r))
        {
            self.revealed_path = None;
        }
        // Late-reveal race (#1443): if the revealed file sat at depth 0 before
        // grouping arrived, open its reveal chain so grouping never hides it.
        if let (Some(grouped), Some(revealed)) = (grouped.as_ref(), self.revealed_path.as_deref()) {
            let was_depth_zero = self
                .tree
                .as_ref()
                .and_then(|t| t.position_of(revealed).map(|p| t.depth(p) == 0))
                .unwrap_or(true);
            if let Some(chain) =
                crate::model::entry_lineage::late_reveal_chain(revealed, was_depth_zero, grouped)
            {
                for key in chain {
                    self.peek.expanded.open(&key);
                }
            }
        }
        // The Images view's rows have no place for an open panel.
        let active = self.capability != PeekCapability::None
            && !self.images
            && (grouped.is_some()
                || !self.peek.expanded.is_empty()
                || !self.peek.spring.open.is_empty()
                || filtered);
        self.tree = match (&self.listing, active) {
            (Some(listing), true) if listing.path_wire() == self.path() => {
                let manual = &self.manual_hidden;
                let hidden = |folder: &str, name: &str| {
                    !self.show_manually_hidden && manual.is_hidden(folder, name)
                };
                Some(peek::build_tree(
                    listing,
                    self.shown.as_deref().or(self.meta_order.as_deref()),
                    &self.peek,
                    &self.folders,
                    self.capability,
                    self.sort(),
                    self.show_hidden,
                    &self.effective_filter(),
                    self.peek_now,
                    &hidden,
                    grouped.as_ref(),
                ))
            }
            _ => None,
        };
        self.grouped = grouped;
        let mut selection = std::mem::take(&mut self.selection);
        selection.retain_listed(&SelectableRows(self));
        selection.lift_to_listed(&SelectableRows(self));
        self.selection = selection;
    }

    pub fn lineage_labels(&self) -> Option<crate::domain::entry_lineage::LineageLabels> {
        self.lineage.labels(cfg!(windows))
    }

    pub fn set_lineage_providers(
        &mut self,
        providers: Vec<crate::model::entry_lineage::EntryLineageProvider>,
    ) {
        self.lineage.set_providers(providers);
        self.rebuild_tree();
    }

    pub fn apply_lineage(
        &mut self,
        directory: &str,
        provider_id: &str,
        lineage: crate::domain::entry_lineage::EntryLineage,
    ) -> bool {
        if self.lineage.apply_loaded(directory, provider_id, lineage) {
            self.rebuild_tree();
            true
        } else {
            false
        }
    }

    /// Shows every offered lineage, or hides them when all are shown
    /// already. Returns whether they are now shown.
    pub fn toggle_all_lineage(&mut self) -> bool {
        let shown = self.lineage.toggle_all();
        self.rebuild_tree();
        shown
    }

    /// "Select with Edits" would add something (`canSelectWithEdits`).
    pub fn selection_has_edits(&self) -> bool {
        !self.selection.is_empty()
            && self
                .grouped
                .as_ref()
                .is_some_and(|g| g.has_edits(|p| self.selection.is_selected(p)))
    }

    /// `selectWithEdits`: adds every lineage descendant of the selected
    /// files, opening their lineages. One the view cannot show stays
    /// unselected, so no command acts on a file out of sight.
    pub fn select_with_edits(&mut self) {
        let Some(grouped) = &self.grouped else {
            return;
        };
        let selected = self.selection.ordered(&self.rows());
        let mut edits = grouped.descendants(&selected);
        for key in grouped.edit_peeks(&selected, &edits, &self.peek.expanded.paths()) {
            self.peek.expanded.open(&key);
        }
        self.rebuild_tree();
        edits.retain(|p| self.position_of(p).is_some());
        self.selection.add_paths(edits);
    }

    pub fn toggle_lineage_provider(&mut self, id: &str) -> bool {
        let shown = self.lineage.toggle_provider(id);
        self.rebuild_tree();
        shown
    }

    /// Opens or closes the peek of `path`. Closing moves a cursor inside it
    /// to the folder (#1365's header keeps focus). Returns whether it opened.
    pub fn toggle_peek(&mut self, path: &str) -> bool {
        if self.capability == PeekCapability::None {
            return false;
        }
        let open = self.peek.toggle(&mut self.folders, path);
        self.rebuild_tree();
        if !open
            && self
                .selection
                .cursor()
                .is_some_and(|c| c != path && paths::is_within(c, path))
        {
            self.selection.set_cursor(path.to_string());
        }
        open
    }

    pub fn collapse_all_peeks(&mut self) {
        let cursor_top = self
            .selection
            .cursor()
            .and_then(|c| self.place_of(c))
            .and_then(|place| self.top_level_ancestor(&place.path));
        self.peek.collapse_all();
        self.rebuild_tree();
        if let Some(top) = cursor_top {
            self.selection.set_cursor(top);
        }
    }

    fn top_level_ancestor(&self, path: &str) -> Option<String> {
        let root = self.path();
        let mut current = path.to_string();
        loop {
            let parent = paths::parent(&current)?;
            if parent == root {
                return Some(current);
            }
            current = parent;
        }
    }

    /// Advances the peek clock (a "Loading…" row appears once its delay
    /// passes).
    pub fn peek_tick(&mut self, now: Instant) {
        self.peek_now = now;
        if self.tree.is_some() {
            self.rebuild_tree();
        }
    }

    /// Scans to start for reachable open folders.
    pub fn peek_loads(&mut self, now: Instant) -> Vec<FolderLoad> {
        self.peek_now = now;
        let reachable = self
            .tree
            .as_ref()
            .map(|t| t.rows.open.clone())
            .unwrap_or_default();
        let loads = self.peek.loads(&mut self.folders, &reachable, now);
        if !loads.is_empty() {
            self.rebuild_tree();
        }
        loads
    }

    /// Settles a read of a peek or a Miller column. Only the newest read of
    /// a folder lands; a listing prunes the open peeks it proves gone.
    pub fn folder_landed(
        &mut self,
        load: &FolderLoad,
        result: Result<Arc<DirArena>, String>,
    ) -> bool {
        let arena = result.as_ref().ok().cloned();
        let heir = (arena.as_ref()).and_then(|arena| self.selections_heir(arena));
        if !self.folders.apply(load, result) {
            return false;
        }
        if let Some(arena) = arena {
            self.peek.landed(&load.path, &arena);
        }
        self.rebuild_tree();
        self.select_heir(heir);
        true
    }

    pub fn apply_filter_scan(
        &mut self,
        ticket: u64,
        listings: HashMap<String, Vec<folder_peek::ScanEntry>>,
    ) -> bool {
        if !self.peek.apply_filter_scan(ticket, listings) {
            return false;
        }
        self.rebuild_tree();
        true
    }

    /// Open folders to watch, newest first, at most [`folder_peek::PEEK_WATCH_CAP`].
    /// A watcher refresh of the pane's own folder reaches every open peek
    /// that holds no watch of its own (past [`folder_peek::PEEK_WATCH_CAP`]):
    /// no lease does not mean no refresh (#1260, `pane-peek-watch.ts`
    /// `refresh(false)`). Watched peeks re-list on their own notifications.
    pub fn refresh_unwatched_peeks(&mut self) {
        let watched = self.peek_watch_targets();
        let reachable = self
            .tree
            .as_ref()
            .map(|t| t.rows.open.clone())
            .unwrap_or_default();
        for path in reachable {
            if !watched.contains(&path) {
                self.folders.mark_stale(&path);
            }
        }
    }

    pub fn peek_watch_targets(&self) -> Vec<String> {
        let reachable = self
            .tree
            .as_ref()
            .map(|t| t.rows.open.clone())
            .unwrap_or_default();
        // Spring-loaded peeks have no ordinal: they never take a user
        // peek's watch (lesson 1242).
        folder_peek::choose_peek_watches(
            &reachable,
            &self.peek.expanded,
            folder_peek::PEEK_WATCH_CAP,
        )
    }

    /// An entry's tree place (depth 0 under the pane's folder when flat).
    pub fn place_of(&self, path: &str) -> Option<TreePlace> {
        let pos = self.position_of(path)?;
        self.place(pos)
    }

    pub fn place(&self, pos: usize) -> Option<TreePlace> {
        match &self.tree {
            Some(tree) => match tree.entry_row(pos)? {
                PeekRow::Entry {
                    path,
                    parent,
                    depth,
                    is_dir,
                    ..
                } => Some(TreePlace {
                    path: path.clone(),
                    parent: parent.clone(),
                    depth: *depth,
                    is_dir: *is_dir,
                }),
                PeekRow::LineageGroup { .. } | PeekRow::State { .. } => None,
            },
            None => {
                let row = self.row(pos)?;
                Some(TreePlace {
                    path: row.path_wire(),
                    parent: self.path().to_string(),
                    depth: 0,
                    is_dir: row.is_dir(),
                })
            }
        }
    }

    /// Steps the pane's spring-loaded peeks (#1242). Returns whether the
    /// open temporary peeks changed (the tree was rebuilt).
    pub fn spring(&mut self, event: SpringEvent) -> bool {
        let next = spring_load::step(&self.peek.spring, event);
        let changed = next.open != self.peek.spring.open;
        self.peek.spring = next;
        if changed {
            self.rebuild_tree();
        }
        changed
    }

    /// The folder whose spring delay runs, and the location epoch it runs
    /// in (a navigation starts a new one, so a delay armed before it can
    /// never complete after it).
    pub fn spring_pending(&self) -> Option<(&str, u64)> {
        self.peek
            .spring
            .pending
            .as_deref()
            .map(|p| (p, self.spring_epoch))
    }

    /// Whether `path` shows open: a user peek or a spring-loaded one.
    pub fn is_open(&self, path: &str) -> bool {
        self.is_expanded(path)
            || (self.capability != PeekCapability::None && self.peek.spring.is_open(path))
    }

    /// Whether `path` is a spring-loaded (temporary) peek.
    pub fn is_spring_open(&self, path: &str) -> bool {
        self.peek.spring.is_open(path)
    }

    pub fn is_expanded(&self, path: &str) -> bool {
        self.capability != PeekCapability::None && self.peek.expanded.contains(path)
    }

    /// The folder "Peek into Folder" toggles for the cursor.
    pub fn peek_command_target(&self) -> Option<String> {
        let place = self.cursor().and_then(|c| self.place(c));
        folder_peek::resolve_peek_command_target(self.capability, place.as_ref())
    }

    /// The peek a second Escape closes: the one holding the cursor.
    pub fn peek_escape_target(&self) -> Option<String> {
        if self.capability == PeekCapability::None {
            return None;
        }
        let cursor = self.selection.cursor().and_then(|c| self.place_of(c));
        folder_peek::resolve_peek_escape(cursor.as_ref())
    }

    /// Ctrl+A: the folder's own items, never peeked children.
    pub fn select_all(&mut self) {
        let paths: Vec<String> = (0..self.len())
            .filter(|&i| self.tree.as_ref().is_none_or(|t| t.depth(i) == 0))
            .map(|i| self.path_at(i))
            .collect();
        self.selection.set_selected(paths);
    }

    /// The selection reduced to operation roots: a child inside a selected
    /// folder moves with it.
    pub fn operation_roots(&self) -> Vec<String> {
        folder_peek::operation_roots(&self.selected_paths())
    }

    /// Selects `folder`, which the context menu opens on from outside the
    /// listing (a Miller column entry, `MillerColumns.svelte`'s
    /// `openContextMenu(x, y, entry)`): unless it is already selected, it
    /// alone is, and the file commands act on it while it stays so.
    pub fn select_context_folder(&mut self, folder: &str) {
        if !self.selection.is_selected(folder) {
            self.selection.select_only(folder.to_string());
        }
        self.context_entry = (self.position_of(folder).is_none()).then(|| folder.to_string());
    }

    /// The selected paths in row order, then the context folder while it
    /// is selected and not listed (`withExternalEntry`).
    pub fn selected_paths(&self) -> Vec<String> {
        let mut paths = self.selection.ordered(&self.rows());
        paths.extend(self.context_folder());
        paths
    }

    /// The context folder, while it is selected and not listed.
    pub fn context_folder(&self) -> Option<String> {
        self.context_entry
            .as_ref()
            .filter(|p| self.selection.is_selected(p) && self.position_of(p).is_none())
            .cloned()
    }

    // ── Rows ──────────────────────────────────────────────────────────────

    pub fn listing(&self) -> Option<&PaneModel> {
        self.listing.as_ref()
    }

    /// Whether the listing, before any filter, has an image to show.
    pub fn has_images(&self) -> bool {
        let Some(arena) = self.listing.as_ref().map(|l| l.arena()) else {
            return false;
        };
        let hidden =
            |name: &str| !self.show_hidden && explorer_core::is_hidden_name(name.as_bytes());
        (0..arena.len() as u32).any(|i| {
            let row = arena.row_unchecked(i);
            !hidden(&row.name_wire()) && self.is_image(&row)
        })
    }

    fn is_image(&self, row: &RowRef<'_>) -> bool {
        !row.is_dir() && crate::domain::file_types::is_image_name(&self.display_name(row))
    }

    /// Whether the listed folder's own unfiltered entries contain any image or
    /// video (`showsTileNames`, #2262): typing a filter must not toggle names.
    pub fn has_media_entries(&self) -> bool {
        let Some(listing) = self.listing.as_ref() else {
            return false;
        };
        let arena = listing.arena();
        *self.has_media.get_or_init(|| {
            (0..arena.len()).any(|i| {
                let Some(row) = arena.row(i as u32) else {
                    return false;
                };
                if row.is_dir() {
                    return false;
                }
                let name = crate::domain::wire::display(&row.name_wire());
                crate::domain::file_types::is_image_name(&name)
                    || crate::domain::thumbnails::is_video(&name)
            })
        })
    }

    /// The name `row` is shown by: its label in a labeled listing, else its
    /// file name.
    pub fn display_name(&self, row: &RowRef<'_>) -> String {
        let name = row.name_wire();
        self.labels
            .as_ref()
            .and_then(|labels| labels.get(name.as_ref()).cloned())
            .unwrap_or_else(|| crate::domain::wire::display(&name))
    }

    /// Where the name at `pos` starts to differ from its neighbours' in name
    /// order, in bytes (`distinct_name`).
    pub fn diff_point(&self, pos: usize) -> usize {
        let slot = self.tree.as_ref().map(|tree| (tree, tree.slot(pos)));
        let at = match slot {
            Some((_, None)) => None,
            Some((tree, Some(slot))) if slot.level > 0 => tree.diff_point(slot),
            Some((_, Some(slot))) => self.listed_diff_points().get(slot.idx as usize).copied(),
            None => (self.order().get(pos))
                .and_then(|&idx| self.listed_diff_points().get(idx as usize).copied()),
        };
        at.unwrap_or(0) as usize
    }

    fn listed_diff_points(&self) -> &[u32] {
        let Some(listing) = &self.listing else {
            return &[];
        };
        self.diff_points.get_or_init(|| {
            let arena = listing.arena();
            if self.labels.is_none() {
                return diff_points(arena.len(), |i| arena.name_bytes(i));
            }
            let name = |i| self.display_name(&arena.row_unchecked(i));
            let names: Vec<String> = (0..arena.len() as u32).map(name).collect();
            diff_points(names.len(), |i| names[i].as_bytes())
        })
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> usize {
        if let Some(tree) = &self.tree {
            return tree.len();
        }
        self.listing.as_ref().map_or(0, |_| self.order().len())
    }

    pub fn row(&self, pos: usize) -> Option<RowRef<'_>> {
        if let Some(tree) = &self.tree {
            return tree.row(pos);
        }
        let listing = self.listing.as_ref()?;
        let idx = *self.order().get(pos)?;
        listing.arena().row(idx)
    }

    pub fn path_at(&self, pos: usize) -> String {
        self.row(pos).map(|r| r.path_wire()).unwrap_or_default()
    }

    /// Whether the folder's listing has `path`, drawn or not.
    pub fn lists(&self, path: &str) -> bool {
        self.listing
            .as_ref()
            .is_some_and(|l| l.arena().index_of_path(path).is_some())
    }

    pub fn position_of(&self, path: &str) -> Option<usize> {
        if let Some(tree) = &self.tree {
            return tree.position_of(path);
        }
        let arena = self.listing.as_ref()?.arena();
        let entry = arena.index_of_path(path)?;
        let position = *self.positions.get(entry as usize)?;
        (position != HIDDEN).then_some(position as usize)
    }

    /// The folder's own shown entries (hidden and filter rules applied, no
    /// peek rows): Quick Open matches them at once (`ownDisplayEntries`).
    pub fn own_entries(&self) -> Vec<crate::domain::quick_open::PaneEntry> {
        let Some(listing) = &self.listing else {
            return Vec::new();
        };
        self.order()
            .iter()
            .filter_map(|&idx| listing.arena().row(idx))
            .map(|row| crate::domain::quick_open::PaneEntry {
                name: self.display_name(&row),
                path: row.path_wire(),
                is_dir: row.is_dir(),
            })
            .collect()
    }

    /// Changes the selection over the shown rows.
    pub fn change_selection(&mut self, change: impl FnOnce(&mut Selection, &RowsView<'_>)) {
        // No row lookup reads the selection it is taken from.
        let mut selection = std::mem::take(&mut self.selection);
        change(&mut selection, &RowsView(self));
        self.selection = selection;
    }

    /// Borrowed [`VisibleRows`] adapter for selection operations.
    pub fn rows(&self) -> RowsView<'_> {
        RowsView(self)
    }

    pub fn listing_counts(&self) -> KindCounts {
        self.listing.as_ref().map_or_else(KindCounts::default, |l| {
            let t = l.totals();
            KindCounts {
                folders: t.dir_count,
                files: t.file_count,
                file_bytes: t.total_bytes,
            }
        })
    }

    /// What is selected, by kind.
    pub fn selection_counts(&self) -> KindCounts {
        // A file view's own files change apart from the rows.
        if self.file_view.is_some() {
            return self.count_selection();
        }
        let key = (self.selection.revision(), self.projection);
        if let Some((counted, counts)) = self.counted.get() {
            if counted == key {
                return counts;
            }
        }
        let counts = self.count_selection();
        self.counted.set(Some((key, counts)));
        counts
    }

    fn count_selection(&self) -> KindCounts {
        let mut counts = KindCounts::default();
        for path in self.selection.iter() {
            if let Some(file) = self.loose_file(path) {
                counts.files += 1;
                counts.file_bytes += file.version.map_or(0, |v| v.size);
            } else if let Some(row) = self.position_of(path).and_then(|p| self.row(p)) {
                if row.is_dir() {
                    counts.folders += 1;
                } else {
                    counts.files += 1;
                    counts.file_bytes = counts.file_bytes.saturating_add(row.size());
                }
            }
        }
        counts
    }

    /// Selected entries in display order as `(path, is_dir)`.
    pub fn selected_entries(&self) -> Vec<(String, bool)> {
        self.selection
            .ordered(&self.rows())
            .into_iter()
            .filter_map(|p| {
                let is_dir = self.position_of(&p).and_then(|i| self.row(i))?.is_dir();
                Some((p, is_dir))
            })
            .chain(self.context_folder().map(|p| (p, true)))
            .collect()
    }

    /// Starts a selection gesture (a marquee drag): until it ends, the
    /// preview keeps the selection from before it, so a band crossing one
    /// file on its way loads nothing (#1169). The live selection, its
    /// highlight and the status bar count still update every move.
    pub fn begin_selection_gesture(&mut self) {
        if self.settled.is_none() {
            self.settled = Some(self.live_preview_selection());
        }
    }

    /// Ends the gesture: the preview follows the settled selection.
    pub fn end_selection_gesture(&mut self) {
        self.settled = None;
    }

    /// The selection as the preview sees it (cheap for large selections):
    /// the pre-gesture one while a marquee drags.
    pub fn preview_selection(&self) -> PaneSelection {
        match &self.settled {
            Some(settled) => settled.clone(),
            None => self.live_preview_selection(),
        }
    }

    fn live_preview_selection(&self) -> PaneSelection {
        match self.selection.count() {
            0 => PaneSelection::Nothing,
            1 => self
                .selection
                .ordered(&self.rows())
                .into_iter()
                .next()
                .or_else(|| self.selection.iter().next().map(str::to_string))
                .and_then(|p| {
                    if let Some(file) = self.loose_file(&p) {
                        let version = file.version.unwrap_or_default();
                        return Some(PaneSelection::One(PreviewSubject {
                            name: crate::domain::paths::basename(&p).to_string(),
                            is_dir: false,
                            size: version.size,
                            mtime_secs: Some(version.modified.div_euclid(1000)),
                            mtime_nanos: version.modified.rem_euclid(1000) as u32 * 1_000_000,
                            path: p,
                        }));
                    }
                    let row = self.position_of(&p).and_then(|i| self.row(i))?;
                    Some(PaneSelection::One(PreviewSubject {
                        name: row.name_wire().into_owned(),
                        is_dir: row.is_dir(),
                        size: row.size(),
                        mtime_secs: row.mtime_secs(),
                        mtime_nanos: row.mtime_subsec_nanos(),
                        path: p,
                    }))
                })
                .unwrap_or(PaneSelection::Nothing),
            _ => PaneSelection::Many,
        }
    }

    /// True until the listing for the current location has arrived (a new
    /// tab or split, or a navigation in flight).
    pub fn awaiting_first_listing(&self) -> bool {
        self.listing
            .as_ref()
            .is_none_or(|l| l.path_wire() != self.path())
    }

    /// Selects the previous/next file (skipping folders, wrapping) from
    /// `path`. Returns the newly selected path.
    pub fn select_sibling_file(&mut self, path: &str, delta: i32) -> Option<String> {
        let from = self.position_of(path)?;
        let is_dir: Vec<bool> = (0..self.len())
            .map(|i| self.row(i).is_some_and(|r| r.is_dir()))
            .collect();
        let next = self.path_at(sibling_file_index(&is_dir, from, delta)?);
        self.selection.select_only(next.clone());
        Some(next)
    }

    pub fn cursor(&self) -> Option<usize> {
        let at = self.cursor_pos.filter(|&p| {
            p < self.len() && self.selection.cursor() == Some(self.path_at(p).as_str())
        });
        at.or_else(|| self.selection.cursor_index(&self.rows()))
    }

    // ── Type-ahead ────────────────────────────────────────────────────────

    /// Appends `ch` to the type-ahead buffer and selects the first entry
    /// whose lowercased name starts with it. Space only extends a non-empty
    /// buffer. Returns the selected position.
    pub fn type_ahead(&mut self, ch: char, now: Instant) -> Option<usize> {
        if self
            .type_ahead_at
            .is_some_and(|t| now.duration_since(t) > TYPE_AHEAD_RESET)
        {
            self.type_ahead.clear();
        }
        if ch == ' ' && self.type_ahead.is_empty() {
            return None;
        }
        self.type_ahead_at = Some(now);
        self.type_ahead.extend(ch.to_lowercase());
        // Type-ahead stays at the folder's own level, never a peeked child.
        let found = (0..self.len()).find(|&i| {
            self.tree.as_ref().is_none_or(|t| t.depth(i) == 0)
                && self.row(i).is_some_and(|r| {
                    self.display_name(&r)
                        .to_lowercase()
                        .starts_with(&self.type_ahead)
                })
        })?;
        let path = self.path_at(found);
        self.selection.select_only(path);
        Some(found)
    }

    pub fn type_ahead_active(&self, now: Instant) -> bool {
        !self.type_ahead.is_empty()
            && self
                .type_ahead_at
                .is_some_and(|t| now.duration_since(t) <= TYPE_AHEAD_RESET)
    }
}

/// The rows, and the files a file view shows besides them: what a selection
/// may hold. Only says whether a path is there.
struct SelectableRows<'a>(&'a PaneState);

impl VisibleRows for SelectableRows<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn path(&self, index: usize) -> String {
        self.0.path_at(index)
    }
    fn index_of(&self, path: &str) -> Option<usize> {
        self.0
            .position_of(path)
            .or_else(|| self.0.loose_file(path).map(|_| usize::MAX))
    }
}

impl PaneState {
    // ── Plugin file views (ADR 0035) ──────────────────────────────────────

    /// `path` as a file the file view shows and the listing does not have.
    pub fn loose_file(&self, path: &str) -> Option<crate::model::file_view::LooseFile> {
        let view = self.file_view.as_ref()?;
        (self.position_of(path).is_none())
            .then(|| view.file(path))
            .flatten()
    }

    /// The folder whose listing is drawn, which a file view is of.
    pub fn drawn_folder(&self) -> Option<&str> {
        self.listing().map(|l| l.path_wire())
    }

    /// Whether the pane draws its file view. One without groups would be a
    /// plain listing, so the pane's own view stays.
    pub fn shows_file_view(&self) -> bool {
        self.file_view.as_ref().is_some_and(|v| {
            v.loaded && !v.groups.is_empty() && self.drawn_folder() == Some(&v.directory)
        })
    }

    /// The id of the plugin view shown.
    pub fn shown_file_view(&self) -> Option<&str> {
        let view = self.file_view.as_ref().filter(|_| self.shows_file_view())?;
        Some(&view.view_id)
    }

    /// The view whose rows are on screen: a file view's grid is the Tiles
    /// view's.
    pub fn drawn_view(&self) -> ViewMode {
        if self.shows_file_view() || self.view == ViewMode::Images {
            ViewMode::Tiles
        } else {
            self.view
        }
    }

    /// Whether the Images view is on screen, not a file view or, in a folder
    /// without images, plain Tiles.
    pub fn shows_images(&self) -> bool {
        self.images && !self.shows_file_view()
    }

    /// Replaces the shown file view (or shows none), dropping selected files
    /// only the old one had.
    pub fn set_file_view(&mut self, view: Option<crate::model::file_view::FileView>) {
        self.file_view = view;
        self.drop_unshown_picks();
    }

    /// Selected files a changed file view no longer shows leave the
    /// selection.
    pub fn drop_unshown_picks(&mut self) {
        let mut selection = std::mem::take(&mut self.selection);
        selection.retain_listed(&SelectableRows(self));
        self.selection = selection;
    }

    /// The file view laid out in `sizes`, made again only when the listing,
    /// the groups or the sizes changed.
    pub fn file_view_layout(
        &mut self,
        sizes: &crate::domain::file_view::Sizes,
    ) -> Option<std::rc::Rc<crate::domain::file_view::Layout>> {
        use crate::domain::file_view::{cells, Layout};
        let mut view = self.file_view.take()?;
        let creating = matches!(self.edit, Some(InlineEdit::Create { .. }));
        let filtered = !self.effective_filter().trim().is_empty() || self.ai.owns_listing();
        let key = crate::model::file_view::LayoutKey {
            projection: self.projection,
            groups: view.groups.revision(),
            creating,
            filtered,
            sizes: *sizes,
        };
        let layout = view.layout_for(key, |groups, memory| {
            let listing = (0..self.len()).map(|i| (i, self.path_at(i)));
            let cells = cells(listing, groups, creating, filtered);
            Layout::build(cells, groups, |i| self.path_at(i), sizes, memory)
        });
        self.file_view = Some(view);
        Some(layout)
    }

    /// The selection as what a plugin acts on: listed entries, then files
    /// only the file view shows, each with when it was picked.
    pub fn picked_entries(&self) -> Vec<(u64, String, bool)> {
        let listed = self.selected_entries().into_iter();
        let mut loose: Vec<String> = self
            .selection
            .iter()
            .filter(|p| self.loose_file(p).is_some())
            .map(str::to_string)
            .collect();
        loose.sort_unstable();
        listed
            .chain(loose.into_iter().map(|p| (p, false)))
            .map(|(p, is_dir)| (self.selection.picked_at(&p).unwrap_or(0), p, is_dir))
            .collect()
    }
}

/// [`VisibleRows`] over a pane's current projection.
pub struct RowsView<'a>(&'a PaneState);

impl VisibleRows for RowsView<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn path(&self, index: usize) -> String {
        self.0.path_at(index)
    }
    fn index_of(&self, path: &str) -> Option<usize> {
        self.0.position_of(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use explorer_core::{MemoryVfs, Vfs};

    fn vfs() -> MemoryVfs {
        let v = MemoryVfs::new();
        v.create_dir("/root");
        v.upsert_subdir("/root", "docs", false, 10);
        v.upsert_subdir("/root", "src", false, 10);
        v.upsert_file("/root", "b.txt", 2048, 10);
        v.upsert_file("/root", "a.txt", 10, 20);
        v.upsert_file("/root", ".hidden", 1, 30);
        v.create_dir("/root/docs");
        v.upsert_file("/root/docs", "readme.md", 5, 1);
        v
    }

    fn scan(v: &MemoryVfs, path: &str) -> Result<Arc<DirArena>, LoadError> {
        v.scan_dir(path, &ScanOptions::default())
            .map(|(a, _)| Arc::new(a))
            .map_err(|_| LoadError::NotFound)
    }

    fn load(pane: &mut PaneState, v: &MemoryVfs, req: LoadRequest) {
        let result = scan(v, &req.path);
        assert!(pane.apply_load(req.ticket, result));
    }

    fn names(p: &PaneState) -> Vec<String> {
        (0..p.len())
            .map(|i| p.row(i).unwrap().name_wire().into_owned())
            .collect()
    }

    /// A labeled listing (the Recycle Bin's `trash://<id>` rows) is shown,
    /// sorted, filtered, hidden and typed-ahead by its labels, never by the
    /// identities its paths carry; two rows may share a label; a folder
    /// loaded after it is shown by its own names again.
    #[test]
    fn a_labeled_listing_reads_its_labels_not_its_identities() {
        let mut b = explorer_core::DirArenaBuilder::with_capacity("trash://".into(), 4);
        // (id, label, is_dir, size)
        let rows = [
            ("c1", "zeta.md", false, 5),
            ("a9", "Beta.txt", false, 7),
            ("b2", "alpha.txt", false, 1),
            ("f0", "folder", true, 0),
            ("e3", ".dot", false, 1),
        ];
        for (id, _, dir, size) in rows {
            b.push(
                id.as_bytes(),
                dir,
                false,
                false,
                true,
                None,
                size,
                None,
                0,
                None,
            );
        }
        let labels: Labels = rows
            .iter()
            .map(|(id, l, ..)| (id.to_string(), l.to_string()))
            .collect();
        let mut p = PaneState::new("trash://");
        let req = p.reload();
        assert!(p.apply_labeled_load(req.ticket, Arc::new(b.build()), Arc::new(labels)));
        let shown = |p: &PaneState| -> Vec<String> {
            (0..p.len())
                .map(|i| p.display_name(&p.row(i).unwrap()))
                .collect()
        };
        assert_eq!(shown(&p), ["folder", "alpha.txt", "Beta.txt", "zeta.md"]);
        assert_eq!(p.path_at(1), "trash://b2", "the path keeps the identity");
        p.click_sort(SortField::Name);
        assert_eq!(shown(&p), ["folder", "zeta.md", "Beta.txt", "alpha.txt"]);
        p.click_sort(SortField::Size);
        assert_eq!(shown(&p), ["folder", "alpha.txt", "zeta.md", "Beta.txt"]);
        p.click_sort(SortField::Name);
        p.set_show_hidden(true);
        assert!(shown(&p).contains(&".dot".to_string()));
        p.set_filter("TXT");
        assert_eq!(shown(&p), ["alpha.txt", "Beta.txt"]);
        p.set_filter("");
        let now = Instant::now();
        let at = p.type_ahead('z', now).expect("a label starting with z");
        assert_eq!(p.display_name(&p.row(at).unwrap()), "zeta.md");
        assert_eq!(p.own_entries()[at].name, "zeta.md");

        let v = vfs();
        let req = p.navigate("/root");
        load(&mut p, &v, req);
        assert_eq!(shown(&p), ["docs", "src", ".hidden", "a.txt", "b.txt"]);

        // Back to the bin, then to the cached folder: shown from the cache
        // before its read lands, it is read by its own names (and filtered
        // by them) at once.
        let req = p.navigate("trash://");
        let arena = {
            let mut b = explorer_core::DirArenaBuilder::with_capacity("trash://".into(), 1);
            // An identity that is also a name in /root.
            b.push(b"a.txt", false, false, false, true, None, 5, None, 0, None);
            b.build()
        };
        let labels: Labels = [("a.txt".to_string(), "zeta.md".to_string())].into();
        assert!(p.apply_labeled_load(req.ticket, Arc::new(arena), Arc::new(labels)));
        // As a peek or a Miller column caches it.
        let cached = p.folders.begin("/root");
        let arena = v.scan_dir("/root", &ScanOptions::default()).unwrap().0;
        assert!(p.folders.apply(&cached, Ok(Arc::new(arena))));
        p.navigate("/root");
        assert!(p.show_cached(), "the folder is cached");
        p.set_filter("a.");
        assert_eq!(shown(&p), ["a.txt"]);
    }

    #[test]
    fn lists_directories_first_and_hides_dotfiles() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        assert_eq!(names(&p), ["docs", "src", "a.txt", "b.txt"]);
        p.set_show_hidden(true);
        assert_eq!(names(&p), ["docs", "src", ".hidden", "a.txt", "b.txt"]);
    }

    #[test]
    fn a_selection_gesture_keeps_the_preview_on_the_settled_selection() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        p.selection.select_only("/root/a.txt".into());
        p.begin_selection_gesture();
        // The band crosses b.txt alone, then both files.
        p.selection.apply_band(vec!["/root/b.txt".into()], false);
        assert_eq!(
            p.selection.count(),
            1,
            "the live selection follows the band"
        );
        assert!(matches!(p.preview_selection(), PaneSelection::One(s) if s.name == "a.txt"));
        p.selection
            .apply_band(vec!["/root/a.txt".into(), "/root/b.txt".into()], false);
        p.selection.apply_band(vec!["/root/b.txt".into()], false);
        assert!(matches!(p.preview_selection(), PaneSelection::One(s) if s.name == "a.txt"));
        p.end_selection_gesture();
        assert!(matches!(p.preview_selection(), PaneSelection::One(s) if s.name == "b.txt"));
    }

    #[test]
    fn media_entries_follow_the_listing() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        assert!(!p.has_media_entries(), "nothing listed yet");
        let req = p.reload();
        load(&mut p, &v, req);
        assert!(!p.has_media_entries());
        // Hidden, so the shown rows do not change.
        v.upsert_file("/root", ".photo.png", 1, 1);
        let req = p.reload();
        load(&mut p, &v, req);
        assert!(p.has_media_entries(), "a reload brought a picture");
        let req = p.navigate("/root/docs");
        load(&mut p, &v, req);
        assert!(!p.has_media_entries(), "another folder has none");
    }

    #[test]
    fn preview_subjects_awaiting_listing_and_sibling_files() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        assert!(p.awaiting_first_listing());
        let req = p.reload();
        load(&mut p, &v, req);
        assert!(!p.awaiting_first_listing());
        p.selection.select_only("/root/a.txt".into());
        let PaneSelection::One(subject) = p.preview_selection() else {
            panic!("one entry selected");
        };
        assert_eq!(
            (subject.name.as_str(), subject.is_dir, subject.size),
            ("a.txt", false, 10)
        );
        // docs, src, a.txt, b.txt: stepping skips folders and wraps.
        assert_eq!(
            p.select_sibling_file("/root/a.txt", 1).as_deref(),
            Some("/root/b.txt")
        );
        assert_eq!(
            p.select_sibling_file("/root/b.txt", 1).as_deref(),
            Some("/root/a.txt")
        );
        assert!(matches!(p.preview_selection(), PaneSelection::One(s) if s.name == "a.txt"));
        p.selection
            .select_paths(vec!["/root/a.txt".into(), "/root/b.txt".into()]);
        assert_eq!(p.preview_selection(), PaneSelection::Many);
        assert_eq!(p.select_sibling_file("/root/docs", 1), None);
        p.navigate("/root/docs");
        assert!(p.awaiting_first_listing(), "a navigation in flight");
    }

    #[test]
    fn header_clicks_toggle_and_persist_per_directory() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        p.click_sort(SortField::Size);
        assert_eq!(names(&p), ["docs", "src", "a.txt", "b.txt"]);
        p.click_sort(SortField::Size);
        assert_eq!(p.sort().direction, SortDirection::Desc);
        assert_eq!(names(&p)[2..], ["b.txt", "a.txt"]);
        let req = p.navigate("/root/docs");
        load(&mut p, &v, req);
        assert_eq!(p.sort(), SortSpec::default(), "sort is per directory");
        let req = p.back().unwrap();
        load(&mut p, &v, req);
        assert_eq!(p.sort().field, SortField::Size);
    }

    /// A folder has one sort: Length or Date opened and a listing field
    /// replace each other, each starting ascending, and only Details
    /// shows it.
    #[test]
    fn a_metadata_sort_and_a_field_sort_replace_each_other() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        let (asc, desc) = (SortDirection::Asc, SortDirection::Desc);
        p.click_sort(SortField::Size);
        p.click_meta_sort(MetaField::Length);
        assert_eq!(p.meta_sort(), Some((MetaField::Length, asc)));
        assert_eq!(p.sort(), SortSpec::default(), "ties go by name");
        p.click_meta_sort(MetaField::Length);
        assert_eq!(p.meta_sort(), Some((MetaField::Length, desc)));
        p.set_view(ViewMode::List);
        assert_eq!(p.sort_pref(), SortPref::default(), "List goes by name");
        p.set_view(ViewMode::Details);
        assert_eq!(p.sort_pref(), SortPref::meta(MetaField::Length, desc));
        p.click_sort(SortField::Size);
        assert_eq!(p.meta_sort(), None);
        assert_eq!((p.sort().field, p.sort().direction), (SortField::Size, asc));
    }

    #[test]
    fn stale_scans_are_ignored() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let first = p.reload();
        let second = p.navigate("/root/docs");
        assert!(
            !p.apply_load(first.ticket, scan(&v, "/root")),
            "superseded ticket"
        );
        assert!(p.listing().is_none());
        load(&mut p, &v, second);
        assert_eq!(names(&p), ["readme.md"]);
    }

    #[test]
    fn a_folder_just_listed_selects_its_first_entry() {
        let v = vfs();
        v.create_dir("/root/src");
        v.create_dir("/empty");
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        assert_eq!(p.selection.ordered(&p.rows()), ["/root/docs"]);
        assert_eq!(p.selection.cursor(), Some("/root/docs"));
        assert_eq!(p.selection.anchor(), Some("/root/docs"));
        // A refresh of the same folder keeps what the user chose.
        p.selection.select_only("/root/a.txt".into());
        let req = p.reload();
        load(&mut p, &v, req);
        assert_eq!(p.selection.ordered(&p.rows()), ["/root/a.txt"]);
        // Navigation selects the new folder's first entry.
        let req = p.navigate("/root/docs");
        load(&mut p, &v, req);
        assert_eq!(p.selection.ordered(&p.rows()), ["/root/docs/readme.md"]);
        // A choice made while the folder loaded is kept.
        let req = p.back().unwrap();
        p.selection.select_only("/root/b.txt".into());
        load(&mut p, &v, req);
        assert_eq!(p.selection.ordered(&p.rows()), ["/root/b.txt"]);
        // An empty folder, or one that fails, selects nothing.
        let req = p.navigate("/empty");
        load(&mut p, &v, req);
        assert!(p.selection.is_empty());
        let req = p.navigate("/missing");
        assert!(p.apply_load(req.ticket, scan(&v, "/missing")));
        assert!(p.selection.is_empty());
        // A split pane, seeded from this one's listing, selects too.
        let req = p.navigate("/root");
        load(&mut p, &v, req);
        p.selection.select_only("/root/src".into());
        let split = PaneState::split_from(&p);
        assert_eq!(split.selection.ordered(&split.rows()), ["/root/docs"]);
    }

    #[test]
    fn refresh_keeps_selection_and_drops_deleted_entries() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        p.selection
            .select_paths(["/root/a.txt".to_string(), "/root/b.txt".to_string()]);
        v.remove_entry("/root", "b.txt");
        v.upsert_file("/root", "c.txt", 1, 1);
        let req = p.reload();
        load(&mut p, &v, req);
        assert_eq!(names(&p), ["docs", "src", "a.txt", "c.txt"]);
        assert_eq!(p.selection.ordered(&p.rows()), ["/root/a.txt"]);
    }

    /// #2491: once all that is selected has gone, the row in its place is.
    #[test]
    fn the_selection_passes_to_what_takes_its_place() {
        let v = vfs();
        for name in ["c.txt", "d.txt", "e.txt"] {
            v.upsert_file("/root", name, 1, 1);
        }
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        assert_eq!(
            names(&p),
            ["docs", "src", "a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]
        );
        let remove = |p: &mut PaneState, selected: &[&str], gone: &[&str]| {
            let paths = selected.iter().map(|n| format!("/root/{n}"));
            p.selection.select_paths(paths);
            for name in gone {
                v.remove_entry("/root", name);
            }
            let req = p.reload();
            load(p, &v, req);
            p.selected_paths()
        };
        // The next one, past others that went with it.
        assert_eq!(
            remove(&mut p, &["a.txt"], &["a.txt", "b.txt"]),
            ["/root/c.txt"]
        );
        // What is still there stays selected, alone.
        assert_eq!(
            remove(&mut p, &["c.txt", "d.txt"], &["d.txt"]),
            ["/root/c.txt"]
        );
        // Not what went, so nothing moves.
        assert_eq!(remove(&mut p, &["src"], &["c.txt"]), ["/root/src"]);
        // The last: the one before.
        assert_eq!(remove(&mut p, &["e.txt"], &["e.txt"]), ["/root/src"]);
        // All of them: nothing is left to select.
        assert!(remove(&mut p, &["docs", "src"], &["docs", "src"]).is_empty());
    }

    #[test]
    fn the_ai_filter_shows_everything_while_loading_then_only_its_matches() {
        use crate::domain::ai_filter::{Outcome, State, Target};
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        p.filter_open = true;
        // The box holds the request, which matches no name as a substring.
        p.set_filter("text files");
        assert!(names(&p).is_empty());
        let target = |id: &str| Target {
            request_id: id.into(),
            query: "text files".into(),
            path: "/root".into(),
        };
        p.begin_ai_filter(target("r1"));
        assert_eq!(names(&p).len(), 4, "a pending request shows the folder");
        let sent: Vec<String> = p.ai_filter_entries().into_iter().map(|e| e.name).collect();
        assert_eq!(sent, ["docs", "src", "a.txt", "b.txt"]);
        let matched = |names: &[&str]| Outcome::Matched {
            names: names.iter().map(|n| n.to_string()).collect(),
            sent: 4,
            total: 4,
            truncated: false,
        };
        assert!(p.settle_ai_filter("stale", matched(&["a.txt"])).is_none());
        p.settle_ai_filter("r1", matched(&["b.txt", "a.txt"]))
            .unwrap();
        assert_eq!(names(&p), ["a.txt", "b.txt"]);
        assert_eq!(p.selection.ordered(&p.rows()), ["/root/a.txt"]);
        // Typing returns to the substring filter.
        p.set_filter("b");
        assert_eq!(p.ai_filter(), &State::Idle);
        assert_eq!(names(&p), ["b.txt"]);
        // A pending request is handed back for cancelling, and closing the
        // box restores the folder.
        p.begin_ai_filter(Target {
            query: "b".into(),
            ..target("r2")
        });
        assert_eq!(p.clear_ai_filter().as_deref(), Some("r2"));
        p.begin_ai_filter(target("r3"));
        p.settle_ai_filter("r3", matched(&["docs"])).unwrap();
        p.close_filter();
        assert_eq!(names(&p).len(), 4);
        // A result for a folder the pane left is dropped.
        p.begin_ai_filter(target("r4"));
        let req = p.navigate("/root/docs");
        load(&mut p, &v, req);
        assert!(p.settle_ai_filter("r4", matched(&["readme.md"])).is_none());
        assert_eq!(names(&p), ["readme.md"]);
    }

    #[test]
    fn navigation_resets_selection_filter_and_reports_errors() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        p.filter_open = true;
        p.set_filter("txt");
        assert_eq!(names(&p), ["a.txt", "b.txt"]);
        assert_eq!(
            p.selection.ordered(&p.rows()),
            ["/root/a.txt"],
            "filter re-selects the first row"
        );
        p.set_filter("zzz");
        assert!(p.selection.is_empty(), "no match clears the selection");
        p.set_filter("txt");
        p.set_filter("");
        assert!(
            p.selection.is_empty(),
            "clearing the query clears the selection"
        );
        assert_eq!(names(&p).len(), 4);
        let req = p.navigate("/missing");
        assert!(p.apply_load(req.ticket, scan(&v, "/missing")));
        assert_eq!(p.error(), Some(&LoadError::NotFound));
        assert!(p.selection.is_empty() && p.filter().is_empty() && !p.filter_open);
        let req = p.up().unwrap();
        assert_eq!(req.path, "/");
    }

    #[test]
    fn status_counts() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        assert_eq!(
            p.listing_counts(),
            KindCounts {
                folders: 2,
                files: 2,
                file_bytes: 2058
            }
        );
        p.selection
            .select_paths(["/root/docs".to_string(), "/root/b.txt".to_string()]);
        assert_eq!(
            p.selection_counts(),
            KindCounts {
                folders: 1,
                files: 1,
                file_bytes: 2048
            }
        );
    }

    /// The totals the status bar asks for every frame follow everything that
    /// changes them: the picks, a selected file that grew, a filter.
    #[test]
    fn status_counts_follow_the_selection_and_the_listing() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        let counts = |p: &PaneState| {
            let c = p.selection_counts();
            (c.folders, c.files, c.file_bytes)
        };
        p.selection.select_only("/root/a.txt".into());
        assert_eq!(counts(&p), (0, 1, 10));
        p.selection.select_only("/root/b.txt".into());
        assert_eq!(counts(&p), (0, 1, 2048));
        v.upsert_file("/root", "b.txt", 4096, 11);
        let req = p.reload();
        load(&mut p, &v, req);
        assert_eq!(counts(&p), (0, 1, 4096));
        p.select_all();
        assert_eq!(counts(&p), (2, 2, 4106));
        p.set_filter("a.txt");
        assert_eq!(counts(&p).2, 10);
        p.selection.clear();
        assert_eq!(counts(&p), (0, 0, 0));
        // A folder that no longer loads has nothing in it to count.
        p.selection.select_only("/root/a.txt".into());
        assert_eq!(counts(&p), (0, 1, 10));
        let req = p.reload();
        assert!(p.apply_load(req.ticket, Err(LoadError::NotFound)));
        assert_eq!(counts(&p), (0, 0, 0));
    }

    /// A listing is prepared in the view the pane had when its read began:
    /// one the user changed meanwhile is the view it lands in.
    #[test]
    fn a_view_changed_during_a_read_is_the_one_it_lands_in() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        for _ in 0..2 {
            let req = p.reload();
            let prepared = p.listing_view().prepare(scan(&v, "/root").unwrap());
            p.set_show_hidden(true);
            p.click_sort(SortField::Size);
            p.set_filter("t");
            let wanted = {
                let mut other = PaneState::new("/root");
                other.set_show_hidden(true);
                other.click_sort(SortField::Size);
                while other.sort() != p.sort() {
                    other.click_sort(SortField::Size);
                }
                let req = other.reload();
                load(&mut other, &v, req);
                other.set_filter("t");
                names(&other)
            };
            assert!(p.apply_prepared(req.ticket, Ok(prepared)));
            assert_eq!(names(&p), wanted);
            for (i, name) in wanted.iter().enumerate() {
                assert_eq!(p.position_of(&format!("/root/{name}")), Some(i));
            }
            p.set_show_hidden(false);
            p.set_filter("");
        }
    }

    /// A dot-file nobody sees still moves the entries listed after it: rows
    /// kept across the refresh must name the same files.
    #[test]
    fn a_hidden_newcomer_leaves_every_row_its_own_file() {
        let arena = |names: &[&str]| {
            let mut b = explorer_core::DirArenaBuilder::with_capacity("/root".into(), 4);
            for name in names {
                let dot = name.starts_with('.');
                b.push(
                    name.as_bytes(),
                    false,
                    false,
                    dot,
                    true,
                    None,
                    1,
                    None,
                    0,
                    None,
                );
            }
            Arc::new(b.build())
        };
        let mut p = PaneState::new("/root");
        let mut hidden = ManualHidden::default();
        hidden.hide("/root", ["a.txt"]);
        p.set_manual_hidden(&Arc::new(hidden), false);
        let req = p.reload();
        assert!(p.apply_load(req.ticket, Ok(arena(&["a.txt", "b.txt", "c.txt"]))));
        assert_eq!(names(&p), ["b.txt", "c.txt"]);
        let req = p.reload();
        assert!(p.apply_load(req.ticket, Ok(arena(&[".new", "a.txt", "b.txt", "c.txt"]))));
        assert_eq!(names(&p), ["b.txt", "c.txt"]);
        assert_eq!(p.position_of("/root/c.txt"), Some(1));
        assert_eq!(p.position_of("/root/a.txt"), None);
    }

    #[test]
    fn type_ahead_prefix_and_idle_reset() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        let t0 = Instant::now();
        assert_eq!(p.type_ahead(' ', t0), None, "space cannot start a search");
        assert_eq!(p.type_ahead('S', t0), Some(1));
        assert_eq!(p.type_ahead('x', t0 + Duration::from_millis(100)), None);
        assert_eq!(
            p.type_ahead('b', t0 + Duration::from_secs(2)),
            Some(3),
            "buffer reset after idle"
        );
    }

    #[test]
    fn split_copies_location_and_listing() {
        let v = vfs();
        let mut p = PaneState::new("/root");
        let req = p.reload();
        load(&mut p, &v, req);
        p.view = ViewMode::Tiles;
        let q = PaneState::split_from(&p);
        assert_eq!(q.path(), "/root");
        assert_eq!(names(&q), names(&p));
        assert_eq!(q.view, ViewMode::Tiles);
        assert!(!q.can_go_back());
    }
}

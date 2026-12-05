//! One explorer pane: location, history, listing, view options, selection and
//! inline edit state. GPUI-free; the view layer scans directories off-thread
//! and hands results back through ticketed [`PaneState::apply_load`] calls,
//! so a slow scan for an old location can never overwrite a newer one.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use explorer_core::{
    DirArena, PaneModel, ReconcileOutcome, RowRef, SortDirection, SortField, SortSpec,
};

use crate::domain::history::NavHistory;
use crate::domain::navigation::ViewMode;
use crate::domain::paths;
use crate::domain::preview::sibling_file_index;
use crate::domain::selection::{Selection, VisibleRows};
use crate::domain::status::KindCounts;
use crate::model::preview::{PaneSelection, PreviewSubject};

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

#[derive(Debug, Clone)]
pub struct PaneState {
    history: NavHistory,
    listing: Option<PaneModel>,
    /// Visible position by entry name for the current projection.
    positions: HashMap<String, u32>,
    pending: Option<LoadRequest>,
    next_ticket: u64,
    error: Option<LoadError>,
    sort_by_dir: HashMap<String, SortSpec>,
    show_hidden: bool,
    filter: String,
    pub filter_open: bool,
    pub view: ViewMode,
    pub selection: Selection,
    pub edit: Option<InlineEdit>,
    type_ahead: String,
    type_ahead_at: Option<Instant>,
}

impl PaneState {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            history: NavHistory::new(path),
            listing: None,
            positions: HashMap::new(),
            pending: None,
            next_ticket: 1,
            error: None,
            sort_by_dir: HashMap::new(),
            show_hidden: false,
            filter: String::new(),
            filter_open: false,
            view: ViewMode::Details,
            selection: Selection::default(),
            edit: None,
            type_ahead: String::new(),
            type_ahead_at: None,
        }
    }

    /// A pane opened from `source`: same location and view options.
    pub fn split_from(source: &PaneState) -> Self {
        let mut pane = Self::new(source.path());
        pane.show_hidden = source.show_hidden;
        pane.view = source.view;
        pane.sort_by_dir = source.sort_by_dir.clone();
        if let Some(listing) = &source.listing {
            pane.install(PaneModel::new(
                Arc::clone(listing.arena()),
                source.sort(),
                source.show_hidden,
                String::new(),
            ));
        }
        pane
    }

    // ── Location & loading ────────────────────────────────────────────────

    pub fn path(&self) -> &str {
        self.history.current()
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

    pub fn navigate(&mut self, path: &str) -> LoadRequest {
        if path != self.path() {
            self.history.push(path);
            self.leave_location();
        }
        self.reload()
    }

    pub fn back(&mut self) -> Option<LoadRequest> {
        self.history.back()?;
        self.leave_location();
        Some(self.reload())
    }

    pub fn forward(&mut self) -> Option<LoadRequest> {
        self.history.forward()?;
        self.leave_location();
        Some(self.reload())
    }

    pub fn up(&mut self) -> Option<LoadRequest> {
        let parent = paths::parent(self.path())?;
        Some(self.navigate(&parent))
    }

    fn leave_location(&mut self) {
        self.selection.reset();
        self.edit = None;
        self.filter.clear();
        self.filter_open = false;
        self.type_ahead.clear();
    }

    /// The current location vanished: move to `ancestor` in place of it
    /// (no new history step) when scan `ticket` is still the current one.
    pub fn fall_back(&mut self, ticket: u64, ancestor: &str) -> Option<LoadRequest> {
        if self.pending.as_ref().map(|p| p.ticket) != Some(ticket) {
            return None;
        }
        self.history.replace_current(ancestor);
        self.leave_location();
        Some(self.reload())
    }

    /// Applies a finished scan. Returns false for a stale ticket (superseded
    /// by a later navigation or refresh) or a scan of another directory.
    pub fn apply_load(&mut self, ticket: u64, result: Result<DirArena, LoadError>) -> bool {
        match &self.pending {
            Some(p) if p.ticket == ticket => {}
            _ => return false,
        }
        let request = self.pending.take().expect("checked above");
        match result {
            Err(e) => {
                self.error = Some(e);
                self.listing = None;
                self.positions.clear();
            }
            Ok(arena) => {
                if arena.dir_path_wire() != request.path {
                    self.pending = Some(request);
                    return false;
                }
                self.error = None;
                let arena = Arc::new(arena);
                let same_dir = self
                    .listing
                    .as_ref()
                    .is_some_and(|l| l.path_wire() == request.path);
                if same_dir {
                    let listing = self.listing.as_mut().expect("checked above");
                    if listing.reconcile_arena(arena, usize::MAX) != ReconcileOutcome::Unchanged {
                        self.rebuild_positions();
                    }
                } else {
                    self.install(PaneModel::new(
                        arena,
                        self.sort(),
                        self.show_hidden,
                        self.filter.clone(),
                    ));
                }
                let mut selection = std::mem::take(&mut self.selection);
                selection.retain_listed(&RowsView(self));
                self.selection = selection;
            }
        }
        true
    }

    fn install(&mut self, model: PaneModel) {
        self.listing = Some(model);
        self.rebuild_positions();
    }

    fn rebuild_positions(&mut self) {
        self.positions.clear();
        if let Some(listing) = &self.listing {
            let arena = listing.arena();
            self.positions.reserve(listing.visible_order().len());
            for (pos, &idx) in listing.visible_order().iter().enumerate() {
                self.positions.insert(
                    arena.row_unchecked(idx).name_wire().into_owned(),
                    pos as u32,
                );
            }
        }
    }

    // ── View options ──────────────────────────────────────────────────────

    pub fn sort(&self) -> SortSpec {
        self.sort_by_dir
            .get(self.path())
            .copied()
            .unwrap_or_default()
    }

    /// Header click: same column toggles direction, another column sorts
    /// ascending. Persisted per directory.
    pub fn click_sort(&mut self, field: SortField) {
        let current = self.sort();
        let direction = if current.field == field && current.direction == SortDirection::Asc {
            SortDirection::Desc
        } else {
            SortDirection::Asc
        };
        self.set_sort(SortSpec { field, direction });
    }

    pub fn set_sort(&mut self, spec: SortSpec) {
        self.sort_by_dir.insert(self.path().to_string(), spec);
        self.reproject();
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        self.show_hidden = show;
        self.reproject();
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Live substring filter; re-selects the first displayed entry.
    /// Filters the listing (`filter-auto-select`): a non-empty query selects
    /// the first match; clearing it, or matching nothing, clears selection.
    pub fn set_filter(&mut self, filter: &str) {
        self.filter = filter.to_string();
        self.reproject();
        if self.filter.is_empty() || self.is_empty() {
            self.selection.clear();
        } else {
            let first = self.path_at(0);
            self.selection.select_only(first);
        }
    }

    pub fn close_filter(&mut self) {
        self.filter_open = false;
        if !self.filter.is_empty() {
            self.filter.clear();
            self.reproject();
        }
    }

    fn reproject(&mut self) {
        let (sort, hidden, filter) = (self.sort(), self.show_hidden, self.filter.clone());
        if let Some(listing) = &mut self.listing {
            if listing.update_view(sort, hidden, filter) {
                self.rebuild_positions();
                let mut selection = std::mem::take(&mut self.selection);
                selection.retain_listed(&RowsView(self));
                self.selection = selection;
            }
        }
    }

    // ── Rows ──────────────────────────────────────────────────────────────

    pub fn listing(&self) -> Option<&PaneModel> {
        self.listing.as_ref()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> usize {
        self.listing.as_ref().map_or(0, |l| l.visible_order().len())
    }

    pub fn row(&self, pos: usize) -> Option<RowRef<'_>> {
        let listing = self.listing.as_ref()?;
        let idx = *listing.visible_order().get(pos)?;
        listing.arena().row(idx)
    }

    pub fn path_at(&self, pos: usize) -> String {
        self.row(pos).map(|r| r.path_wire()).unwrap_or_default()
    }

    pub fn position_of(&self, path: &str) -> Option<usize> {
        let listing = self.listing.as_ref()?;
        let name = path.strip_prefix(listing.arena().path_prefix())?;
        self.positions.get(name).map(|&p| p as usize)
    }

    pub fn position_of_name(&self, name: &str) -> Option<usize> {
        self.positions.get(name).map(|&p| p as usize)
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

    pub fn selection_counts(&self) -> KindCounts {
        let mut counts = KindCounts::default();
        for path in self.selection.ordered(&self.rows()) {
            if let Some(row) = self.position_of(&path).and_then(|p| self.row(p)) {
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
            .collect()
    }

    /// The selection as the preview sees it (cheap for large selections).
    pub fn preview_selection(&self) -> PaneSelection {
        match self.selection.count() {
            0 => PaneSelection::Nothing,
            1 => self
                .selection
                .ordered(&self.rows())
                .into_iter()
                .next()
                .and_then(|p| {
                    let row = self.position_of(&p).and_then(|i| self.row(i))?;
                    Some(PaneSelection::One(PreviewSubject {
                        name: row.name_wire().into_owned(),
                        is_dir: row.is_dir(),
                        size: row.size(),
                        mtime_secs: row.mtime_secs(),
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
        self.selection.cursor_index(&self.rows())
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
        let found = (0..self.len()).find(|&i| {
            self.row(i)
                .is_some_and(|r| r.name_wire().to_lowercase().starts_with(&self.type_ahead))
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
    use explorer_core::{MemoryVfs, ScanOptions, Vfs};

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

    fn scan(v: &MemoryVfs, path: &str) -> Result<DirArena, LoadError> {
        v.scan_dir(path, &ScanOptions::default())
            .map(|(a, _)| a)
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

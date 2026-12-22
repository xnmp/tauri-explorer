//! The commit graph behind a pane: history pages, refs, the working-tree
//! row, selection and the selected commit's changed files. GPUI-free.
//!
//! Loads run off the UI thread, each owned by a task of the view: a reload
//! (repository change, filter change, mutation) or a newer read drops the
//! task it supersedes, so a slow result for an earlier repository or filter
//! never overwrites a newer one. There is no private refresh stack: reloads
//! follow the repository's watch lease (`ui::git_graph::lease_cached_repos`,
//! #431/#432).

use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use explorer_platform::git_branch_status::{self, DEFAULT_LIMITS};
use explorer_platform::git_common::open_repo_at;
use explorer_platform::git_history::{self, GitLogOptions, GitLogPage, GitRefs, STALE_CURSOR_CODE};
use explorer_platform::git_scm;

use crate::domain::diff::{parse_unified_diff, ParsedDiff};
use crate::domain::git::{letter, Section};
use crate::domain::git_graph::{
    assign_layout, base_update_merge_oids, branch_status_badge, branch_walk_query, palette_targets,
    row_geometry, step_on_branch_line, trace_branch_lineage, uncommitted_connector,
    with_uncommitted_row, BranchEntry, BranchStatus, BranchStatusBadge, DateLocale, GraphCommit,
    GraphLayout, LineDirection, LineageTrace, OpenPrBase, PaletteTarget, RefDecoration, RefKind,
    RowGeometry, UNCOMMITTED_OID,
};
use crate::domain::weighted_lru::WeightedLru;

/// Commits per page (`git-graph-cache.ts` `PAGE_SIZE`).
pub const PAGE_SIZE: usize = 300;
/// Capacity of the session-wide graph snapshot cache (`GRAPH_CACHE_MAX`, #505).
pub const GRAPH_CACHE_MAX: usize = 16;

/// What history the graph walks (the branch filter popover's state).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct GraphFilter {
    /// Explicit branch subset; `None` = every branch (#342).
    pub branches: Option<Vec<String>>,
    /// Subtract remote-tracking branches no local branch tracks (#515).
    pub hide_remote_only: bool,
    /// Seed only HEAD and local branches (#381).
    pub local_only: bool,
    /// Repository-relative path whose commits are shown (#529).
    pub file_path: String,
}

/// One page of history in graph terms.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub commits: Vec<GraphCommit>,
    pub decorations: HashMap<String, Vec<RefDecoration>>,
    pub has_more: bool,
    pub next_cursor: Option<String>,
    pub head_branch: Option<String>,
    pub detached: bool,
}

/// One changed file of a commit (or of the working tree).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    /// Repo-relative wire path.
    pub path: String,
    /// Porcelain letter: A, M, D, R, C, T (U, ? for the working tree).
    pub status: String,
    /// Set for working-tree files on the Uncommitted Changes row (#466).
    pub section: Option<Section>,
}

/// Trunk-aware branch-status snapshot (#1081).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BranchStatusSnapshot {
    pub trunk: Option<String>,
    pub statuses: HashMap<String, BranchStatus>,
}

/// Everything a reload reads at once.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub page: Page,
    pub refs: Refs,
    /// The working tree's changed files (staged, changes, untracked,
    /// merge); `None` until the status scan, which runs after the history
    /// has painted (A:013).
    pub working: Option<Vec<ChangedFile>>,
}

/// Bounded LRU snapshot cache across graph remounts (`git-graph-cache.ts`, #505),
/// by repository and filter. External watcher changes and local mutations
/// evict every variant of that repository.
#[derive(Debug)]
pub struct GraphSnapshotCache {
    entries: WeightedLru<(String, GraphFilter), Snapshot>,
    /// Reads in progress whose repository has not changed since they began.
    reads: Vec<Weak<str>>,
    /// Count of backend `load_history` invocations (test probe for #505).
    pub log_loads: u64,
}

/// A history read in progress, named by its repository. A change seen while
/// it runs ends it: what it read may predate the change, so
/// [`GraphSnapshotCache::put`] refuses it.
#[derive(Debug)]
pub struct CacheRead(Rc<str>);

impl Default for GraphSnapshotCache {
    fn default() -> Self {
        Self {
            entries: WeightedLru::new(GRAPH_CACHE_MAX, 0),
            reads: Vec::new(),
            log_loads: 0,
        }
    }
}

fn cache_key(root: &str, filter: &GraphFilter) -> (String, GraphFilter) {
    let file_path = filter.file_path.trim().to_string();
    let filter = GraphFilter {
        file_path,
        ..filter.clone()
    };
    (root.to_string(), filter)
}

impl GraphSnapshotCache {
    pub fn get(&mut self, root: &str, filter: &GraphFilter) -> Option<Snapshot> {
        self.entries.get(&cache_key(root, filter)).cloned()
    }

    /// A load of `root` starts reading; pass the token to [`Self::put`].
    pub fn begin_read(&mut self, root: &str) -> CacheRead {
        let read: Rc<str> = root.into();
        self.reads.retain(|r| r.strong_count() > 0);
        self.reads.push(Rc::downgrade(&read));
        CacheRead(read)
    }

    /// Keeps the `snapshot` that `read` got under `filter`, unless its
    /// repository changed meanwhile. Returns whether it was kept.
    pub fn put(&mut self, read: &CacheRead, filter: &GraphFilter, snapshot: Snapshot) -> bool {
        let current = self
            .reads
            .iter()
            .any(|r| r.upgrade().is_some_and(|r| Rc::ptr_eq(&r, &read.0)));
        if current {
            self.entries.insert(cache_key(&read.0, filter), snapshot, 0);
        }
        current
    }

    /// Drops every cached variant of `root` (all filters and local-only
    /// modes) and ends its reads in progress.
    pub fn evict_repo(&mut self, root: &str) {
        self.reads
            .retain(|r| r.upgrade().is_some_and(|r| &*r != root));
        self.entries.remove_if(|(r, _), _| r == root);
    }

    /// The repositories with a read in progress.
    pub fn reading(&self) -> impl Iterator<Item = String> + '_ {
        self.reads
            .iter()
            .filter_map(|r| r.upgrade().map(|r| r.to_string()))
    }

    /// The repositories with a cached snapshot.
    pub fn roots(&self) -> HashSet<String> {
        self.entries
            .iter()
            .map(|((root, _), _)| root.clone())
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Entries the commit-file cache keeps (`git-commit-files-cache.ts`, #431).
pub const COMMIT_FILES_MAX: usize = 50;

/// The changed files of commits already opened, by repository and OID
/// (#431, A:203): a commit's files never change, so reopening one needs no
/// second read. The Uncommitted Changes row is never cached here.
#[derive(Debug)]
pub struct CommitFilesCache {
    entries: WeightedLru<(String, String), Vec<ChangedFile>>,
    /// Reads that went to git (test probe).
    pub loads: u64,
}

impl Default for CommitFilesCache {
    fn default() -> Self {
        Self {
            entries: WeightedLru::new(COMMIT_FILES_MAX, 0),
            loads: 0,
        }
    }
}

impl CommitFilesCache {
    pub fn get(&mut self, root: &str, oid: &str) -> Option<Vec<ChangedFile>> {
        self.entries.get(&(root.into(), oid.into())).cloned()
    }

    pub fn put(&mut self, root: &str, oid: &str, files: Vec<ChangedFile>) {
        if oid != UNCOMMITTED_OID {
            self.entries.insert((root.into(), oid.into()), files, 0);
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refs {
    pub local: Vec<String>,
    pub remote: Vec<String>,
    pub tags: Vec<String>,
    /// HEAD's commit (`None` on an unborn branch).
    pub head: Option<String>,
}

impl Refs {
    pub fn branch_entries(&self) -> Vec<BranchEntry> {
        let local = self.local.iter().map(|n| BranchEntry {
            name: n.clone(),
            remote: false,
        });
        let remote = self.remote.iter().map(|n| BranchEntry {
            name: n.clone(),
            remote: true,
        });
        local.chain(remote).collect()
    }
}

fn to_page(p: GitLogPage) -> Page {
    Page {
        commits: p.commits,
        decorations: p.refs,
        has_more: p.has_more,
        next_cursor: p.next_cursor,
        head_branch: p.head_branch,
        detached: p.detached,
    }
}

fn to_refs(r: GitRefs) -> Refs {
    Refs {
        local: r.local_branches.into_iter().map(|b| b.name).collect(),
        remote: r.remote_branches.into_iter().map(|b| b.name).collect(),
        tags: r.tags.into_iter().map(|t| t.name).collect(),
        head: r.head,
    }
}

fn log_options(filter: &GraphFilter, refs: &Refs) -> GitLogOptions {
    let query = branch_walk_query(
        &refs.branch_entries(),
        filter.branches.as_deref(),
        filter.hide_remote_only,
    );
    let file_path = filter.file_path.trim();
    GitLogOptions {
        branches: query.branches,
        exclude_branches: query.exclude,
        local_only: filter.local_only,
        file_path: (!file_path.is_empty()).then(|| file_path.to_string()),
        ..Default::default()
    }
}

/// Blocking: the working tree's changed files, a full status scan that
/// started at or after `floor`, shared with the Source Control panel (A:203).
/// It costs seconds on a big repository where the revwalk costs milliseconds,
/// so the graph paints [`load_history`] first and adds these after (A:013).
pub fn load_working_shared(
    scans: &crate::model::status_scan::StatusScans,
    root: &str,
    floor: std::time::Instant,
) -> Vec<ChangedFile> {
    match scans.scan(root, floor).as_ref() {
        Ok(summary) => working_files(summary),
        Err(_) => Vec::new(),
    }
}

/// The order the Uncommitted Changes details list their groups in.
pub const WORKING_SECTIONS: [Section; 4] = [
    Section::Staged,
    Section::Changes,
    Section::Untracked,
    Section::Merge,
];

/// The Uncommitted Changes row's files, from a status summary.
pub fn working_files(summary: &git_scm::GitStatusSummary) -> Vec<ChangedFile> {
    WORKING_SECTIONS
        .into_iter()
        .flat_map(|section| section.rows(summary).iter().map(move |e| (section, e)))
        .map(|(section, e)| ChangedFile {
            path: e.path.clone(),
            status: letter(e.status).to_string(),
            section: Some(section),
        })
        .collect()
}

/// Blocking: trunk-aware branch-status classifications (#1081).
pub fn load_branch_statuses(root: &str) -> BranchStatusSnapshot {
    let Ok(repo) = open_repo_at(root) else {
        return BranchStatusSnapshot::default();
    };
    let Ok(res) = git_branch_status::classify_branches(&repo, DEFAULT_LIMITS) else {
        return BranchStatusSnapshot::default();
    };
    let statuses = res
        .statuses
        .into_iter()
        .map(|entry| (entry.name, entry.status))
        .collect();
    BranchStatusSnapshot {
        trunk: res.trunk,
        statuses,
    }
}

/// Reads the process UI locale once (env vars first as WebKitGTK does, then OS
/// region fallback on macOS/Windows when env is unset) and parses it via the
/// pure domain parser [`DateLocale::of_locale`].
pub fn system_date_locale() -> DateLocale {
    static LOCALE: std::sync::OnceLock<DateLocale> = std::sync::OnceLock::new();
    *LOCALE.get_or_init(|| {
        let read = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let pick = read("LANGUAGE")
            .map(|v| v.split(':').next().unwrap_or("").to_string())
            .or_else(|| read("LC_ALL"))
            .or_else(|| read("LC_MESSAGES"))
            .or_else(|| read("LANG"))
            .or_else(system_region_locale)
            .unwrap_or_default();
        DateLocale::of_locale(&pick)
    })
}

#[cfg(target_os = "macos")]
fn system_region_locale() -> Option<String> {
    let out = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLocale"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!s.is_empty()).then_some(s)
}

#[cfg(target_os = "windows")]
fn system_region_locale() -> Option<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultLocaleName(lp_locale_name: *mut u16, cch_locale_name: i32) -> i32;
    }
    let mut buf = [0u16; 85];
    // SAFETY: `buf` is valid for `buf.len()` UTF-16 code units.
    let len = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 1 {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
    (!s.is_empty()).then_some(s)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn system_region_locale() -> Option<String> {
    None
}

/// Blocking: branch-creator names for the Authors section of the filter
/// popover (`git_history::branch_authors`, #376, #412).
pub fn load_branch_authors(root: &str) -> HashMap<String, String> {
    git_history::branch_authors(root)
        .map(|list| list.into_iter().map(|a| (a.name, a.author)).collect())
        .unwrap_or_default()
}

/// Blocking: common ancestor of two exact `refs/heads/` or `refs/remotes/`
/// references (`git_history::merge_base`, #1083, R:gg-02).
pub fn find_merge_base(
    root: &str,
    first_ref: &str,
    second_ref: &str,
) -> Result<Option<String>, String> {
    git_history::merge_base(root, first_ref, second_ref).map_err(|e| e.to_string())
}

/// Blocking: unified diff for one changed file of commit `oid` (#221).
pub fn load_commit_file_diff(root: &str, oid: &str, file_path: &str) -> Result<ParsedDiff, String> {
    git_history::commit_file_diff_at(root, oid, file_path)
        .map(|text| parse_unified_diff(&text))
        .map_err(|e| e.to_string())
}

/// Blocking: unified diff for one working-tree file (staged or unstaged, #221).
pub fn load_working_file_diff(
    root: &str,
    file_path: &str,
    staged: bool,
) -> Result<ParsedDiff, String> {
    let text = futures::executor::block_on(crate::model::platform::spawn(
        explorer_platform::git::git_diff(
            root.to_string(),
            file_path.to_string(),
            Some(explorer_platform::git::GitDiffOptions { staged }),
        ),
    ))
    .map_err(|e| e.to_string())?;
    Ok(parse_unified_diff(&text))
}

/// Blocking: refs and the first `limit` commits under `filter`, without the
/// working tree (see [`load_working_shared`]).
pub fn load_history(
    root: &str,
    filter: &GraphFilter,
    limit: usize,
    cancelled: &AtomicBool,
) -> Result<Snapshot, String> {
    let refs = to_refs(git_history::load_refs(root).map_err(|e| e.to_string())?);
    let opts = GitLogOptions {
        limit: Some(limit),
        ..log_options(filter, &refs)
    };
    let page = to_page(git_history::load_log(root, &opts, cancelled).map_err(|e| e.to_string())?);
    Ok(Snapshot {
        page,
        refs,
        working: None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoreError {
    /// The cursor is no longer in the walk (rebase, gc, branch delete):
    /// reload from the top instead of paging on (#1596).
    StaleCursor,
    Other(String),
}

/// Blocking: the page after `cursor`.
pub fn load_more(
    root: &str,
    filter: &GraphFilter,
    refs: &Refs,
    cursor: &str,
    cancelled: &AtomicBool,
) -> Result<Page, MoreError> {
    let opts = GitLogOptions {
        limit: Some(PAGE_SIZE),
        cursor: Some(cursor.to_string()),
        ..log_options(filter, refs)
    };
    match git_history::load_log(root, &opts, cancelled) {
        Ok(page) => Ok(to_page(page)),
        Err(explorer_platform::error::AppError::Service { code, .. })
            if code == STALE_CURSOR_CODE =>
        {
            Err(MoreError::StaleCursor)
        }
        Err(e) => Err(MoreError::Other(e.to_string())),
    }
}

/// Blocking: files changed by `oid` against its first parent.
pub fn load_commit_files(root: &str, oid: &str) -> Result<Vec<ChangedFile>, String> {
    git_history::commit_files(root, oid)
        .map(|files| {
            files
                .into_iter()
                .map(|f| ChangedFile {
                    path: f.path,
                    status: f.status,
                    section: None,
                })
                .collect()
        })
        .map_err(|e| e.to_string())
}

/// Inline per-file diff state inside an open commit detail (#221).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiffState {
    pub path: String,
    pub staged: bool,
    /// `None` while loading.
    pub content: Option<Result<ParsedDiff, String>>,
}

/// The commit detail panel's content.
#[derive(Debug, Clone, PartialEq)]
pub struct Detail {
    pub oid: String,
    /// `None` while loading.
    pub files: Option<Result<Vec<ChangedFile>, String>>,
    /// Currently expanded inline per-file diff (#221).
    pub open_diff: Option<FileDiffState>,
}

/// What [`GraphState::apply_more`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreOutcome {
    Appended,
    /// The cursor went stale: the caller reloads from the top.
    ReloadNeeded,
    Failed,
}

/// One pane's commit graph.
#[derive(Debug)]
pub struct GraphState {
    root: String,
    pub filter: GraphFilter,
    snapshot: Option<Snapshot>,
    load_error: Option<String>,
    /// A reload is in flight: no page may start from the current cursor.
    reloading: bool,
    /// A page load is in flight (one at a time).
    loading_more: bool,
    branch_statuses: BranchStatusSnapshot,
    branch_authors: HashMap<String, String>,
    open_prs: Vec<OpenPrBase>,
    base_update_merges: HashSet<String>,
    /// Rows on screen: the uncommitted row (when shown) and every loaded
    /// commit.
    rows: Vec<GraphCommit>,
    layout: GraphLayout,
    geometry: Vec<RowGeometry>,
    /// The lineage trace of one row, until the next `rebuild()`.
    cached_trace: Option<(usize, Arc<LineageTrace>)>,
    trace_computations: usize,
    selected: Option<String>,
    detail: Option<Detail>,
    now_ms: i64,
}

impl GraphState {
    pub fn new(root: &str) -> Self {
        Self {
            root: root.to_string(),
            filter: GraphFilter::default(),
            snapshot: None,
            load_error: None,
            reloading: false,
            loading_more: false,
            branch_statuses: BranchStatusSnapshot::default(),
            branch_authors: HashMap::new(),
            open_prs: Vec::new(),
            base_update_merges: HashSet::new(),
            rows: Vec::new(),
            layout: assign_layout(&[], None),
            geometry: Vec::new(),
            cached_trace: None,
            trace_computations: 0,
            selected: None,
            detail: None,
            now_ms: 0,
        }
    }

    /// Hydrates synchronously from a cached [`Snapshot`] (#505), leaving
    /// `pending() == false` and preserving `next_cursor` for deeper paging.
    pub fn from_cached(root: &str, filter: GraphFilter, snapshot: Snapshot, now_ms: i64) -> Self {
        let mut g = Self::new(root);
        g.filter = filter;
        g.snapshot = Some(snapshot);
        g.now_ms = now_ms;
        g.rebuild();
        g
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    /// Current page-0 snapshot for caching (#505), when both history and
    /// working tree are loaded.
    pub fn cacheable_snapshot(&self) -> Option<Snapshot> {
        let s = self.snapshot.as_ref()?;
        s.working.as_ref()?;
        Some(s.clone())
    }

    /// Starts a full reload: no page starts until it lands. Returns its
    /// limit, which keeps every page already loaded, so a refresh never
    /// shrinks the scrolled history.
    pub fn begin_reload(&mut self) -> usize {
        self.loading_more = false;
        self.reloading = true;
        let loaded = self.snapshot.as_ref().map_or(0, |s| {
            s.page.commits.iter().filter(|c| c.stash.is_none()).count()
        });
        loaded.max(PAGE_SIZE)
    }

    pub fn apply_reload(&mut self, result: Result<Snapshot, String>, now_ms: i64) {
        self.reloading = false;
        match result {
            Ok(mut snapshot) => {
                // History without its status scan keeps the last scan's
                // row until the new one lands, so the row does not flicker.
                if snapshot.working.is_none() {
                    snapshot.working = self.snapshot.take().and_then(|s| s.working);
                }
                self.snapshot = Some(snapshot);
                self.load_error = None;
            }
            Err(e) => {
                self.snapshot = None;
                self.load_error = Some(e);
            }
        }
        self.now_ms = now_ms;
        self.rebuild();
        self.drop_lost_selection();
    }

    /// A selection that left the rows closes its details.
    fn drop_lost_selection(&mut self) {
        if self.selected_row().is_none() {
            self.deselect();
        }
    }

    /// The reload's status scan finished: the uncommitted row appears or
    /// updates, and an open "*" detail shows the new files.
    pub fn apply_working(&mut self, files: Vec<ChangedFile>) {
        let Some(snapshot) = &mut self.snapshot else {
            return;
        };
        snapshot.working = Some(files);
        self.rebuild();
        self.drop_lost_selection();
        if self.selected.as_deref() == Some(UNCOMMITTED_OID) {
            self.detail = None;
            self.select(UNCOMMITTED_OID);
        }
    }

    /// The next page's cursor, unless one is loading or there is no more
    /// history.
    pub fn request_more(&mut self) -> Option<String> {
        if self.loading_more || self.reloading {
            return None;
        }
        let page = &self.snapshot.as_ref()?.page;
        if !page.has_more {
            return None;
        }
        let cursor = page.next_cursor.clone()?;
        self.loading_more = true;
        Some(cursor)
    }

    pub fn apply_more(&mut self, result: Result<Page, MoreError>) -> MoreOutcome {
        self.loading_more = false;
        let Some(snapshot) = &mut self.snapshot else {
            return MoreOutcome::Failed;
        };
        match result {
            Ok(page) => {
                let known: std::collections::HashSet<String> = snapshot
                    .page
                    .commits
                    .iter()
                    .map(|c| c.oid.clone())
                    .collect();
                snapshot
                    .page
                    .commits
                    .extend(page.commits.into_iter().filter(|c| !known.contains(&c.oid)));
                snapshot.page.has_more = page.has_more;
                snapshot.page.next_cursor = page.next_cursor;
                snapshot.page.decorations = page.decorations;
                self.rebuild();
                MoreOutcome::Appended
            }
            Err(MoreError::StaleCursor) => MoreOutcome::ReloadNeeded,
            Err(MoreError::Other(e)) => {
                self.load_error = Some(e);
                snapshot.page.has_more = false;
                MoreOutcome::Failed
            }
        }
    }

    fn rebuild(&mut self) {
        self.cached_trace = None;
        let Some(s) = &self.snapshot else {
            self.rows.clear();
            self.layout = assign_layout(&[], None);
            self.geometry.clear();
            self.base_update_merges.clear();
            return;
        };
        self.rows = with_uncommitted_row(
            &s.page.commits,
            s.working.as_ref().map_or(0, Vec::len),
            s.refs.head.as_deref(),
            &self.filter.file_path,
            self.now_ms,
        );
        self.layout = assign_layout(&self.rows, s.refs.head.as_deref());
        let connector = uncommitted_connector(&self.layout, &self.rows, s.refs.head.as_deref());
        self.geometry = row_geometry(&self.layout, self.rows.len(), connector);
        self.base_update_merges =
            base_update_merge_oids(&s.page.commits, &s.page.decorations, &self.open_prs);
    }

    /// Computes or reuses the lineage trace of `target_oid` (none unless
    /// `enabled`), so rendering N visible rows never recomputes
    /// `trace_branch_lineage` per row or per frame.
    pub fn sync_trace(&mut self, target_oid: Option<&str>, enabled: bool) {
        let row = target_oid
            .filter(|_| enabled)
            .and_then(|oid| self.position_of(oid));
        if row == self.cached_trace.as_ref().map(|(row, _)| *row) {
            return;
        }
        self.cached_trace = row.map(|row| {
            self.trace_computations += 1;
            let trace = trace_branch_lineage(&self.rows, &self.layout, row);
            (row, Arc::new(trace))
        });
    }

    /// The trace [`GraphState::sync_trace`] left.
    pub fn cached_trace(&self) -> Option<Arc<LineageTrace>> {
        self.cached_trace.as_ref().map(|(_, trace)| trace.clone())
    }

    /// Number of times `trace_branch_lineage` has been computed (perf probe).
    pub fn trace_computations(&self) -> usize {
        self.trace_computations
    }

    pub fn apply_branch_statuses(&mut self, statuses: BranchStatusSnapshot) {
        self.branch_statuses = statuses;
    }

    pub fn status_badge(&self, branch_name: &str) -> Option<BranchStatusBadge> {
        let status = self.branch_statuses.statuses.get(branch_name).copied();
        branch_status_badge(status, self.branch_statuses.trunk.as_deref())
    }

    pub fn apply_branch_authors(&mut self, authors: HashMap<String, String>) {
        self.branch_authors = authors;
    }

    pub fn branch_authors(&self) -> &HashMap<String, String> {
        &self.branch_authors
    }

    /// Sets open PR metadata for base-update merge classification (#527).
    pub fn set_open_prs(&mut self, prs: Vec<OpenPrBase>) {
        self.open_prs = prs;
        if let Some(s) = &self.snapshot {
            self.base_update_merges =
                base_update_merge_oids(&s.page.commits, &s.page.decorations, &self.open_prs);
        }
    }

    pub fn base_update_merges(&self) -> &HashSet<String> {
        &self.base_update_merges
    }

    /// Nothing loaded yet and no error: the first load is running.
    pub fn pending(&self) -> bool {
        self.snapshot.is_none() && self.load_error.is_none()
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn rows(&self) -> &[GraphCommit] {
        &self.rows
    }

    pub fn layout(&self) -> &GraphLayout {
        &self.layout
    }

    pub fn geometry(&self, row: usize) -> Option<&RowGeometry> {
        self.geometry.get(row)
    }

    pub fn refs(&self) -> Option<&Refs> {
        self.snapshot.as_ref().map(|s| &s.refs)
    }

    pub fn decorations(&self, oid: &str) -> &[RefDecoration] {
        self.snapshot
            .as_ref()
            .and_then(|s| s.page.decorations.get(oid))
            .map_or(&[], Vec::as_slice)
    }

    pub fn head_branch(&self) -> Option<&str> {
        self.snapshot.as_ref()?.page.head_branch.as_deref()
    }

    pub fn detached(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| s.page.detached)
    }

    pub fn head_oid(&self) -> Option<&str> {
        self.snapshot.as_ref()?.refs.head.as_deref()
    }

    /// A next page is loading (`querySession.loadingMore`).
    pub fn loading_more(&self) -> bool {
        self.loading_more
    }

    pub fn has_more(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| s.page.has_more)
    }

    pub fn position_of(&self, oid: &str) -> Option<usize> {
        self.rows.iter().position(|r| r.oid == oid)
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn selected_row(&self) -> Option<usize> {
        self.position_of(self.selected.as_deref()?)
    }

    pub fn detail(&self) -> Option<&Detail> {
        self.detail.as_ref()
    }

    /// Selects `oid` and opens its details. Returns whether its files must
    /// be loaded (the working-tree row's are known already).
    pub fn select(&mut self, oid: &str) -> bool {
        if self.selected.as_deref() == Some(oid) && self.detail.is_some() {
            return false;
        }
        self.selected = Some(oid.to_string());
        let known = (oid == UNCOMMITTED_OID).then(|| {
            let working = self.snapshot.as_ref().and_then(|s| s.working.clone());
            Ok(working.unwrap_or_default())
        });
        let load = known.is_none();
        self.detail = Some(Detail {
            oid: oid.to_string(),
            files: known,
            open_diff: None,
        });
        load
    }

    pub fn deselect(&mut self) {
        self.selected = None;
        self.detail = None;
    }

    /// Opens an open detail afresh after a reload (the files of "*" change
    /// with the tree); a closed one stays closed. Returns the commit whose
    /// files must be loaded.
    pub fn reload_detail(&mut self) -> Option<String> {
        self.detail.take()?;
        let oid = self.selected.clone()?;
        self.select(&oid).then_some(oid)
    }

    /// The files of `oid` arrived: false when its details are not open.
    pub fn apply_detail(&mut self, oid: &str, files: Result<Vec<ChangedFile>, String>) -> bool {
        let open = self.detail.as_mut().filter(|d| d.oid == oid);
        open.map(|d| d.files = Some(files)).is_some()
    }

    /// Toggles the inline diff for `(path, staged)` inside the currently open
    /// detail panel (#221). Returns whether it opened and must be loaded.
    pub fn toggle_file_diff(&mut self, path: &str, staged: bool) -> bool {
        let Some(detail) = &mut self.detail else {
            return false;
        };
        let shown = |d: &FileDiffState| d.path == path && d.staged == staged;
        detail.open_diff = (!detail.open_diff.as_ref().is_some_and(shown)).then(|| FileDiffState {
            path: path.to_string(),
            staged,
            content: None,
        });
        detail.open_diff.is_some()
    }

    /// Collapses the inline diff, if any (it moved to the preview).
    pub fn close_file_diff(&mut self) {
        if let Some(detail) = &mut self.detail {
            detail.open_diff = None;
        }
    }

    /// The diff of `(path, staged)` arrived: nothing when it closed meanwhile.
    pub fn apply_file_diff(
        &mut self,
        path: &str,
        staged: bool,
        content: Result<ParsedDiff, String>,
    ) {
        let open = self.detail.as_mut().and_then(|d| d.open_diff.as_mut());
        if let Some(diff) = open.filter(|d| d.path == path && d.staged == staged) {
            diff.content = Some(content);
        }
    }

    pub fn close_detail(&mut self) {
        self.detail = None;
    }

    /// Moves the selection by `delta` rows (clamped); returns the new row
    /// and whether its files must be loaded.
    pub fn move_selection(&mut self, delta: isize) -> Option<(usize, bool)> {
        if self.rows.is_empty() {
            return None;
        }
        let from = self.selected_row();
        let to = match from {
            Some(r) => (r as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize,
            None => 0,
        };
        let oid = self.rows[to].oid.clone();
        Some((to, self.select(&oid)))
    }

    /// Ctrl+Down / Ctrl+Up (#530): jump along the selected commit's line.
    pub fn step_on_line(&mut self, direction: LineDirection) -> Option<(usize, bool)> {
        let from = self.selected_row()?;
        let to = step_on_branch_line(&self.rows, from, direction)?;
        let oid = self.rows[to].oid.clone();
        Some((to, self.select(&oid)))
    }

    /// The palette's live Git targets for this graph (#520).
    pub fn palette_targets(&self) -> Vec<PaletteTarget> {
        let Some(s) = &self.snapshot else {
            return Vec::new();
        };
        let local: Vec<String> = s
            .page
            .decorations
            .values()
            .flatten()
            .filter(|r| r.kind == RefKind::LocalBranch)
            .map(|r| r.name.clone())
            .collect();
        palette_targets(&local, &self.rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::fs;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn commit(root: &Path, file: &str, msg: &str) -> String {
        fs::write(root.join(file), msg).unwrap();
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "-m", msg]);
        git(root, &["rev-parse", "HEAD"])
    }

    /// main: base, m1, merge(side); side: s1 off base.
    fn repo() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::domain::wire::canonicalize(dir.path()).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        commit(&root, "a.txt", "base");
        git(&root, &["branch", "side"]);
        commit(&root, "a.txt", "m1");
        git(&root, &["switch", "-q", "side"]);
        commit(&root, "b.txt", "s1");
        git(&root, &["switch", "-q", "main"]);
        git(&root, &["merge", "-q", "--no-edit", "side"]);
        git(&root, &["tag", "v1"]);
        let wire = crate::domain::wire::to_wire(&root);
        (dir, wire)
    }

    fn no_cancel() -> AtomicBool {
        AtomicBool::new(false)
    }

    fn load_working(root: &str) -> Vec<ChangedFile> {
        working_files(&crate::model::git::status_summary(root).unwrap())
    }

    /// History and working tree together.
    fn load_snapshot(
        root: &str,
        filter: &GraphFilter,
        limit: usize,
        cancelled: &AtomicBool,
    ) -> Result<Snapshot, String> {
        let mut snapshot = load_history(root, filter, limit, cancelled)?;
        snapshot.working = Some(load_working(root));
        Ok(snapshot)
    }

    fn loaded(root: &str, filter: GraphFilter) -> GraphState {
        let mut g = GraphState::new(root);
        g.filter = filter;
        let limit = g.begin_reload();
        let snap = load_snapshot(root, &g.filter, limit, &no_cancel());
        g.apply_reload(snap, 0);
        g
    }

    fn summaries(g: &GraphState) -> Vec<&str> {
        g.rows().iter().map(|r| r.summary.as_str()).collect()
    }

    /// Row and oid of the commit titled `summary` (s1 and m1 share a
    /// timestamp, so their relative order is not fixed).
    fn row_of(g: &GraphState, summary: &str) -> (usize, String) {
        let row = g.rows().iter().position(|r| r.summary == summary).unwrap();
        (row, g.rows()[row].oid.clone())
    }

    /// History paints before the status scan (A:013): a history-only
    /// reload shows the commits at once, keeps the last scan's uncommitted
    /// row meanwhile.
    #[test]
    fn history_paints_before_the_working_tree_scan() {
        let (_d, root) = repo();
        fs::write(Path::new(&root).join("a.txt"), "dirty").unwrap();
        let history = load_history(&root, &GraphFilter::default(), PAGE_SIZE, &no_cancel());
        assert_eq!(
            history.as_ref().unwrap().working,
            None,
            "no status scan in the history load"
        );
        let mut g = GraphState::new(&root);
        g.begin_reload();
        g.apply_reload(history, 0);
        assert_eq!(g.rows().len(), 4, "commits paint without the scan");
        assert!(g.position_of(UNCOMMITTED_OID).is_none());
        g.apply_working(load_working(&root));
        assert_eq!(g.position_of(UNCOMMITTED_OID), Some(0));

        g.begin_reload();
        let again = load_history(&root, &GraphFilter::default(), PAGE_SIZE, &no_cancel());
        g.apply_reload(again, 0);
        assert_eq!(
            g.position_of(UNCOMMITTED_OID),
            Some(0),
            "the last scan's row stays until the new scan lands"
        );
        g.apply_working(Vec::new());
        assert!(g.position_of(UNCOMMITTED_OID).is_none(), "clean now");
    }

    #[test]
    fn a_reload_shows_topological_history_with_refs_and_lanes() {
        let (_d, root) = repo();
        let g = loaded(&root, GraphFilter::default());
        let rows = summaries(&g);
        assert_eq!(rows[0], "Merge branch 'side'");
        assert_eq!(rows[3], "base");
        assert!(rows.contains(&"s1") && rows.contains(&"m1"));
        let top = &g.rows()[0];
        assert_eq!(top.parents.len(), 2);
        let refs = g.decorations(&top.oid);
        assert!(refs.iter().any(|r| r.kind == RefKind::Head));
        assert!(refs.iter().any(|r| r.name == "main"));
        assert!(refs
            .iter()
            .any(|r| r.kind == RefKind::Tag && r.name == "v1"));
        assert_eq!(g.head_branch(), Some("main"));
        assert_eq!(g.layout().lane_count, 2);
        assert_eq!(g.layout().vertices[0].lane, 0, "HEAD line is lane 0");
    }

    #[test]
    fn a_dirty_tree_adds_the_uncommitted_row_with_its_files() {
        let (_d, root) = repo();
        fs::write(Path::new(&root).join("a.txt"), "dirty").unwrap();
        fs::write(Path::new(&root).join("new.txt"), "n").unwrap();
        let mut g = loaded(&root, GraphFilter::default());
        assert_eq!(g.rows()[0].summary, "Uncommitted Changes (2)");
        assert!(!g.select(UNCOMMITTED_OID), "files known already");
        let files = g.detail().unwrap().files.clone().unwrap().unwrap();
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["a.txt", "new.txt"]);
        // A file-path filter hides the row.
        let g = loaded(
            &root,
            GraphFilter {
                file_path: "b.txt".into(),
                ..Default::default()
            },
        );
        // The merge brought b.txt in relative to its first parent.
        assert_eq!(summaries(&g), ["Merge branch 'side'", "s1"]);
    }

    #[test]
    fn filters_narrow_the_walk() {
        let (_d, root) = repo();
        let p = Path::new(&root);
        git(p, &["branch", "-q", "lonely", "HEAD~1"]);
        let g = loaded(
            &root,
            GraphFilter {
                branches: Some(vec!["side".into()]),
                ..Default::default()
            },
        );
        assert_eq!(summaries(&g), ["s1", "base"]);
        // A remote-only branch (a remote ref with no local twin) is hidden.
        let tip = git(p, &["rev-parse", "HEAD"]);
        let s1 = git(p, &["rev-parse", "side"]);
        git(p, &["update-ref", "refs/remotes/origin/main", &tip]);
        git(p, &["switch", "-q", "--orphan", "lone"]);
        let remote_only = commit(p, "c.txt", "remote only");
        git(p, &["update-ref", "refs/remotes/origin/gone", &remote_only]);
        git(p, &["switch", "-q", "main"]);
        git(p, &["branch", "-q", "-D", "lone"]);
        let all = loaded(&root, GraphFilter::default());
        assert!(summaries(&all).contains(&"remote only"));
        let hidden = loaded(
            &root,
            GraphFilter {
                hide_remote_only: true,
                ..Default::default()
            },
        );
        assert!(!summaries(&hidden).contains(&"remote only"));
        let local = loaded(
            &root,
            GraphFilter {
                local_only: true,
                ..Default::default()
            },
        );
        assert!(!summaries(&local).contains(&"remote only"));
        assert!(local.position_of(&s1).is_some());
    }

    #[test]
    fn paging_appends_gap_free_and_a_stale_cursor_asks_for_a_reload() {
        let dir = tempfile::tempdir().unwrap();
        let p = crate::domain::wire::canonicalize(dir.path()).unwrap();
        git(&p, &["init", "-q", "-b", "main"]);
        // PAGE_SIZE + 5 commits, made cheaply with commit-tree.
        let tree = git(&p, &["write-tree"]);
        let mut parent: Option<String> = None;
        for i in 0..PAGE_SIZE + 5 {
            let msg = format!("c{i}");
            let mut args = vec!["commit-tree", tree.as_str(), "-m", msg.as_str()];
            let par;
            if let Some(pp) = &parent {
                par = pp.clone();
                args.push("-p");
                args.push(par.as_str());
            }
            parent = Some(git(&p, &args));
        }
        git(
            &p,
            &["update-ref", "refs/heads/main", parent.as_ref().unwrap()],
        );
        let root = crate::domain::wire::to_wire(&p);
        let mut g = loaded(&root, GraphFilter::default());
        assert_eq!(g.rows().len(), PAGE_SIZE);
        assert!(g.has_more());
        let cursor = g.request_more().unwrap();
        assert!(g.request_more().is_none(), "one page at a time");
        let refs = g.refs().unwrap().clone();
        let page = load_more(&root, &g.filter, &refs, &cursor, &no_cancel());
        assert_eq!(g.apply_more(page), MoreOutcome::Appended);
        assert_eq!(g.rows().len(), PAGE_SIZE + 5);
        assert_eq!(g.rows().last().unwrap().summary, "c0");
        assert!(!g.has_more());

        // While a reload is pending no page starts from the old cursor.
        let mut g = loaded(&root, GraphFilter::default());
        g.request_more().unwrap();
        let limit = g.begin_reload();
        assert!(g.request_more().is_none(), "no page while reloading");
        let snap = load_snapshot(&root, &GraphFilter::default(), limit, &no_cancel());
        g.apply_reload(snap, 0);
        assert_eq!(g.rows().len(), PAGE_SIZE);
        let cursor = g.request_more().expect("paging resumes");
        assert_eq!(cursor, g.rows().last().unwrap().oid, "the reload's cursor");

        // A cursor rewritten away (history rewrite) is stale.
        let err = load_more(
            &root,
            &GraphFilter::default(),
            &refs,
            "0123456789012345678901234567890123456789",
            &no_cancel(),
        );
        assert_eq!(err, Err(MoreError::StaleCursor));
        let mut g = loaded(&root, GraphFilter::default());
        g.request_more().unwrap();
        assert_eq!(
            g.apply_more(Err(MoreError::StaleCursor)),
            MoreOutcome::ReloadNeeded
        );
    }

    #[test]
    fn a_closed_detail_stays_closed_across_reloads() {
        let (_d, root) = repo();
        let mut g = loaded(&root, GraphFilter::default());
        let (_, s1) = row_of(&g, "s1");
        assert!(g.select(&s1));
        g.close_detail();
        let limit = g.begin_reload();
        let snap = load_snapshot(&root, &GraphFilter::default(), limit, &no_cancel());
        g.apply_reload(snap, 0);
        assert_eq!(g.reload_detail(), None);
        assert!(g.detail().is_none());
        assert_eq!(g.selected(), Some(s1.as_str()), "the selection stays");
        // An open one is re-requested.
        assert!(g.select(&s1));
        assert_eq!(g.reload_detail(), Some(s1));
    }

    #[test]
    fn details_follow_the_newest_selection_only() {
        let (_d, root) = repo();
        let mut g = loaded(&root, GraphFilter::default());
        let (_, s1) = row_of(&g, "s1");
        let (_, m1) = row_of(&g, "m1");
        assert!(g.select(&s1));
        assert!(g.select(&m1));
        let files = load_commit_files(&root, &s1);
        assert!(!g.apply_detail(&s1, files), "superseded selection");
        let files = load_commit_files(&root, &m1).unwrap();
        assert_eq!(
            files,
            [ChangedFile {
                path: "a.txt".into(),
                status: "M".into(),
                section: None,
            }]
        );
        assert!(g.apply_detail(&m1, Ok(files)));
        assert_eq!(g.detail().unwrap().oid, m1);
    }

    #[test]
    fn a_reload_drops_a_selection_that_left_the_history() {
        let (_d, root) = repo();
        let mut g = loaded(&root, GraphFilter::default());
        let (_, s1) = row_of(&g, "s1");
        g.select(&s1);
        g.filter.branches = Some(vec!["main".into()]);
        git(Path::new(&root), &["reset", "-q", "--hard", "HEAD~1"]);
        git(Path::new(&root), &["branch", "-q", "-D", "side"]);
        let limit = g.begin_reload();
        let snap = load_snapshot(&root, &g.filter, limit, &no_cancel());
        g.apply_reload(snap, 0);
        assert_eq!(g.selected(), None);
        assert!(g.detail().is_none());
    }

    #[test]
    fn stepping_and_moving_select_rows() {
        let (_d, root) = repo();
        let mut g = loaded(&root, GraphFilter::default());
        let (m1, _) = row_of(&g, "m1");
        assert_eq!(g.move_selection(1).map(|m| m.0), Some(0));
        // From the merge, Older follows the first parent (m1), skipping s1.
        assert_eq!(g.step_on_line(LineDirection::Older).map(|m| m.0), Some(m1));
        assert_eq!(g.step_on_line(LineDirection::Older).map(|m| m.0), Some(3));
        // Newer from base takes the nearest first-parent child above it.
        assert_eq!(g.step_on_line(LineDirection::Newer).map(|m| m.0), Some(2));
        assert_eq!(g.move_selection(10).map(|m| m.0), Some(3));
    }

    #[test]
    fn palette_targets_come_from_the_loaded_graph() {
        let (_d, root) = repo();
        let g = loaded(&root, GraphFilter::default());
        let labels: Vec<String> = g.palette_targets().into_iter().map(|t| t.label).collect();
        assert!(labels.contains(&"Git: Checkout Branch side".to_string()));
        assert!(labels.contains(&"Git: Merge Branch main".to_string()));
        assert!(labels
            .iter()
            .any(|l| l.starts_with("Git: Cherry-pick ") && l.ends_with("s1")));
        assert!(GraphState::new(&root).palette_targets().is_empty());
    }

    #[test]
    fn a_missing_repository_is_a_load_error_not_a_hang() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::domain::wire::to_wire(dir.path());
        let mut g = GraphState::new(&root);
        let limit = g.begin_reload();
        let snap = load_history(&root, &GraphFilter::default(), limit, &no_cancel());
        assert!(snap.is_err());
        g.apply_reload(snap, 0);
        assert!(!g.pending());
        assert!(g.load_error().is_some());
        assert!(g.rows().is_empty());
    }

    #[test]
    fn trunk_aware_branch_statuses_classify_merged_and_ignore_trunk_ancestors() {
        let (_d, root) = repo();
        let p = Path::new(&root);
        // `fresh` sits directly on main's first-parent chain (behind trunk, not merged).
        let base_oid = git(p, &["rev-parse", "HEAD~1"]);
        git(p, &["branch", "fresh", &base_oid]);
        let statuses = load_branch_statuses(&root);
        assert_eq!(statuses.trunk.as_deref(), Some("main"));
        assert_eq!(statuses.statuses.get("side"), Some(&BranchStatus::Merged));
        assert_eq!(
            statuses.statuses.get("fresh"),
            None,
            "trunk first-parent ancestor must not be classified merged (#1081)"
        );
    }

    #[test]
    fn merge_base_requires_exact_ref_identities() {
        let (_d, root) = repo();
        let p = Path::new(&root);
        let base = git(p, &["rev-parse", "main~1"]);
        git(p, &["branch", "topic", &base]);
        // Exact refs succeed; bare shorthands are rejected (R:gg-02).
        let found = find_merge_base(&root, "refs/heads/main", "refs/heads/side")
            .unwrap()
            .unwrap();
        assert_eq!(found, git(p, &["rev-parse", "side"]));
        assert!(find_merge_base(&root, "main", "side").is_err());
    }

    #[test]
    fn commit_file_diff_and_branch_authors_read_the_real_repo() {
        let (_d, root) = repo();
        let p = Path::new(&root);
        let s1 = git(p, &["rev-parse", "side"]);
        let diff = load_commit_file_diff(&root, &s1, "b.txt").unwrap();
        assert!(
            diff.lines
                .iter()
                .any(|l| l.kind == crate::domain::diff::LineKind::Add && l.text == "s1"),
            "{diff:?}"
        );
        let authors = load_branch_authors(&root);
        assert_eq!(authors.get("side").map(String::as_str), Some("t"));
    }

    #[test]
    fn snapshot_cache_bounds_entries_and_evicts_by_repository() {
        let (_d, root) = repo();
        let snap = load_snapshot(&root, &GraphFilter::default(), PAGE_SIZE, &no_cancel()).unwrap();
        let mut cache = GraphSnapshotCache::default();
        let default_filter = GraphFilter::default();
        let local_filter = GraphFilter {
            local_only: true,
            ..Default::default()
        };
        let read = cache.begin_read(&root);
        assert!(cache.put(&read, &default_filter, snap.clone()));
        assert!(cache.put(&read, &local_filter, snap.clone()));
        assert!(cache.get(&root, &default_filter).is_some());
        cache.evict_repo(&root);
        assert!(cache.get(&root, &default_filter).is_none());
        assert!(cache.get(&root, &local_filter).is_none());

        for i in 0..(GRAPH_CACHE_MAX + 4) {
            let read = cache.begin_read(&format!("/repo/{i}"));
            cache.put(&read, &default_filter, snap.clone());
        }
        assert_eq!(cache.roots().len(), GRAPH_CACHE_MAX);
        assert!(cache.get("/repo/0", &default_filter).is_none());
        assert!(cache.get("/repo/4", &default_filter).is_some());
    }

    /// A snapshot read before an invalidation is not kept: the change may
    /// postdate the read.
    #[test]
    fn a_snapshot_read_before_an_invalidation_is_not_kept() {
        let (_d, root) = repo();
        let snap = load_snapshot(&root, &GraphFilter::default(), PAGE_SIZE, &no_cancel()).unwrap();
        let mut cache = GraphSnapshotCache::default();
        let filter = GraphFilter::default();
        let read = cache.begin_read(&root);
        cache.evict_repo(&root); // a change lands during the read
        let after = cache.begin_read(&root);
        assert!(!cache.put(&read, &filter, snap.clone()));
        assert!(cache.get(&root, &filter).is_none());
        // Another repository's change during a read does not matter.
        cache.evict_repo("/elsewhere");
        assert!(cache.put(&after, &filter, snap));
        assert!(cache.get(&root, &filter).is_some());
    }

    #[test]
    fn lineage_trace_cache_recomputes_only_when_target_or_layout_changes() {
        let (_d, root) = repo();
        let mut g = loaded(&root, GraphFilter::default());
        let first = g.rows()[0].oid.clone();
        let second = g.rows()[1].oid.clone();

        assert_eq!(g.trace_computations(), 0);
        // Repeated syncs for the same row across many renders compute only once.
        for _ in 0..20 {
            g.sync_trace(Some(&first), true);
        }
        assert_eq!(g.trace_computations(), 1);
        assert!(g.cached_trace().is_some());

        // Switching target recomputes once.
        g.sync_trace(Some(&second), true);
        assert!(g.cached_trace().is_some());
        assert_eq!(g.trace_computations(), 2);

        // Disabling clears cache without recomputing.
        g.sync_trace(Some(&second), false);
        assert!(g.cached_trace().is_none());
        assert_eq!(g.trace_computations(), 2);

        // Re-enabling recomputes once, and a layout rebuild invalidates the cache.
        g.sync_trace(Some(&second), true);
        assert!(g.cached_trace().is_some());
        assert_eq!(g.trace_computations(), 3);
        let limit = g.begin_reload();
        let snap = load_snapshot(&root, &g.filter, limit, &no_cancel());
        g.apply_reload(snap, 0);
        assert!(g.cached_trace().is_none());
        g.sync_trace(Some(&second), true);
        assert!(g.cached_trace().is_some());
        assert_eq!(g.trace_computations(), 4);
    }
}

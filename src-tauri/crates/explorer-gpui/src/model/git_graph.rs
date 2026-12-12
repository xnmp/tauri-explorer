//! The commit graph behind a pane: history pages, refs, the working-tree
//! row, selection and the selected commit's changed files. GPUI-free.
//!
//! Loads run off the UI thread and land through [`Tickets`], so a slow result
//! for an earlier repository or filter never overwrites a newer one. A reload
//! (repository change, filter change, mutation) supersedes every page and
//! detail load in flight. There is no private refresh stack: the pane drives
//! reloads from the shared repository watch (`DirWatcher::watch_repo`), the
//! same seam the badges and the SCM panel use (#431/#432).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use explorer_platform::git_branch_status::{self, DEFAULT_LIMITS};
use explorer_platform::git_common::open_repo_at;
use explorer_platform::git_history::{
    self, CommitInfo, GitLogOptions, GitLogPage, GitRefs, STALE_CURSOR_CODE,
};
use explorer_platform::git_scm;

use crate::domain::diff::{parse_unified_diff, ParsedDiff};
use crate::domain::git::letter;
use crate::domain::git_graph::{
    assign_layout, base_update_merge_oids, branch_status_badge, branch_walk_query, palette_targets,
    row_geometry, step_on_branch_line, trace_branch_lineage, uncommitted_connector,
    with_uncommitted_row, BranchEntry, BranchStatus, BranchStatusBadge, DateLocale, GraphCommit,
    GraphLayout, LineDirection, LineageTrace, OpenPrBase, PaletteTarget, RefDecoration, RefKind,
    RowGeometry, UNCOMMITTED_OID,
};
use crate::model::git::Tickets;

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

/// Working-tree grouping for the Uncommitted Changes inline commit panel (#466).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkingSection {
    Staged,
    Changes,
    Untracked,
    Merge,
}

impl WorkingSection {
    pub fn label(self) -> &'static str {
        match self {
            WorkingSection::Staged => "Staged Changes",
            WorkingSection::Changes => "Changes",
            WorkingSection::Untracked => "Untracked",
            WorkingSection::Merge => "Merge Conflicts",
        }
    }

    pub fn is_staged(self) -> bool {
        self == WorkingSection::Staged
    }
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
    pub section: Option<WorkingSection>,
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

/// Bounded LRU snapshot cache across graph remounts (`git-graph-cache.ts`, #505).
/// Keyed by `(repo_root, normalized_filter)`. External watcher changes and
/// local mutations evict every variant of that repository.
#[derive(Debug, Default)]
pub struct GraphSnapshotCache {
    entries: Vec<(CacheKey, Snapshot)>,
    /// When each repository was last invalidated, on [`Self::clock`]. A
    /// load records [`Self::stamp`] before reading and publishes only if
    /// its repository was not invalidated since, so a change seen during
    /// the read never leaves a stale snapshot behind. Bounded by
    /// [`INVALIDATIONS_MAX`]: a dropped entry raises `floor`.
    invalidated: std::collections::HashMap<String, u64>,
    clock: u64,
    /// The latest dropped invalidation: a repository without an entry
    /// counts as invalidated then, so dropping never lets a load that
    /// started before it publish.
    floor: u64,
    /// Count of backend `load_history` invocations (test probe for #505).
    pub log_loads: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CacheKey {
    root: String,
    branches: Option<Vec<String>>,
    local_only: bool,
    hide_remote_only: bool,
    file_path: String,
}

impl CacheKey {
    fn new(root: &str, filter: &GraphFilter) -> Self {
        Self {
            root: root.to_string(),
            branches: filter.branches.clone(),
            local_only: filter.local_only,
            hide_remote_only: filter.hide_remote_only,
            file_path: filter.file_path.trim().to_string(),
        }
    }
}

impl GraphSnapshotCache {
    pub fn get(&mut self, root: &str, filter: &GraphFilter) -> Option<Snapshot> {
        let key = CacheKey::new(root, filter);
        let pos = self.entries.iter().position(|(k, _)| *k == key)?;
        let entry = self.entries.remove(pos);
        let snap = entry.1.clone();
        self.entries.push(entry);
        Some(snap)
    }

    /// The moment a load starts reading, to pass to [`Self::put`].
    pub fn stamp(&self) -> u64 {
        self.clock
    }

    fn invalidated_at(&self, root: &str) -> u64 {
        self.invalidated.get(root).copied().unwrap_or(self.floor)
    }

    /// Keeps `snapshot`, whose read started at [`Self::stamp`] `read_at`,
    /// unless `root` was invalidated since. Returns whether it was kept.
    pub fn put(
        &mut self,
        root: &str,
        filter: &GraphFilter,
        snapshot: Snapshot,
        read_at: u64,
    ) -> bool {
        if self.invalidated_at(root) > read_at {
            return false;
        }
        let key = CacheKey::new(root, filter);
        if let Some(pos) = self.entries.iter().position(|(k, _)| *k == key) {
            self.entries.remove(pos);
        }
        self.entries.push((key, snapshot));
        if self.entries.len() > GRAPH_CACHE_MAX {
            let excess = self.entries.len() - GRAPH_CACHE_MAX;
            self.entries.drain(..excess);
        }
        true
    }

    /// Drops every cached variant of `root` (all filters and local-only modes).
    pub fn evict_repo(&mut self, root: &str) {
        self.clock += 1;
        self.invalidated.insert(root.to_string(), self.clock);
        if self.invalidated.len() > INVALIDATIONS_MAX {
            let oldest = self
                .invalidated
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(r, at)| (r.clone(), *at));
            if let Some((r, at)) = oldest {
                self.invalidated.remove(&r);
                self.floor = self.floor.max(at);
            }
        }
        self.entries.retain(|(k, _)| k.root != root);
    }

    /// Whether a snapshot of `root` under `filter` is cached.
    pub fn holds(&self, root: &str, filter: &GraphFilter) -> bool {
        let key = CacheKey::new(root, filter);
        self.entries.iter().any(|(k, _)| *k == key)
    }

    /// Whether `root` was invalidated after `read_at` ([`Self::stamp`]):
    /// a snapshot read then may be stale.
    pub fn changed_since(&self, root: &str, read_at: u64) -> bool {
        self.invalidated_at(root) > read_at
    }

    /// How many repositories' invalidations are remembered.
    pub fn invalidations_held(&self) -> usize {
        self.invalidated.len()
    }

    /// The repositories with a cached snapshot.
    pub fn roots(&self) -> HashSet<String> {
        self.entries.iter().map(|(k, _)| k.root.clone()).collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Which repository roots a listening watch that evicts their cached
/// graphs covers now (a pane's repository watch, an open graph's watch).
/// A graph's lease that registered slowly asks it whether its root was
/// covered from the moment it began registering until it landed: if not,
/// a change in that gap went unheard, and the root's snapshots must go.
#[derive(Debug, Default)]
pub struct RepoCoverage {
    tokens: std::collections::HashMap<String, Vec<std::rc::Weak<()>>>,
}

/// The watches covering a root at one moment ([`RepoCoverage::mark`]).
#[derive(Debug, Clone, Default)]
pub struct CoverageMark(Vec<std::rc::Weak<()>>);

impl RepoCoverage {
    /// A listening watch on `root`: it covers the root while the returned
    /// token is held.
    pub fn cover(&mut self, root: &str) -> std::rc::Rc<()> {
        let token = std::rc::Rc::new(());
        let live = self.tokens.entry(root.to_string()).or_default();
        live.retain(|w| w.strong_count() > 0);
        live.push(std::rc::Rc::downgrade(&token));
        token
    }

    /// The watches covering `root` now.
    pub fn mark(&mut self, root: &str) -> CoverageMark {
        let Some(live) = self.tokens.get_mut(root) else {
            return CoverageMark::default();
        };
        live.retain(|w| w.strong_count() > 0);
        if live.is_empty() {
            self.tokens.remove(root);
            return CoverageMark::default();
        }
        CoverageMark(live.clone())
    }
}

impl CoverageMark {
    /// Whether one watch covering the root at the mark still does: then the
    /// root was covered throughout (a token never comes back).
    pub fn held(&self) -> bool {
        self.0.iter().any(|w| w.strong_count() > 0)
    }
}

/// Repositories whose last invalidation [`GraphSnapshotCache`] remembers.
pub const INVALIDATIONS_MAX: usize = 256;

/// Entries the commit-file cache keeps (`git-commit-files-cache.ts`, #431).
pub const COMMIT_FILES_MAX: usize = 50;

/// The changed files of commits already opened, by repository and OID
/// (#431, A:203): a commit's files never change, so reopening one needs no
/// second read. The Uncommitted Changes row is never cached here.
#[derive(Debug, Default)]
pub struct CommitFilesCache {
    entries: Vec<((String, String), Vec<ChangedFile>)>,
    /// Reads that went to git (test probe).
    pub loads: u64,
}

impl CommitFilesCache {
    pub fn get(&mut self, root: &str, oid: &str) -> Option<Vec<ChangedFile>> {
        let pos = self
            .entries
            .iter()
            .position(|((r, o), _)| r == root && o == oid)?;
        let entry = self.entries.remove(pos);
        let files = entry.1.clone();
        self.entries.push(entry);
        Some(files)
    }

    pub fn put(&mut self, root: &str, oid: &str, files: Vec<ChangedFile>) {
        if oid == UNCOMMITTED_OID {
            return;
        }
        self.entries.retain(|((r, o), _)| !(r == root && o == oid));
        self.entries
            .push(((root.to_string(), oid.to_string()), files));
        if self.entries.len() > COMMIT_FILES_MAX {
            let excess = self.entries.len() - COMMIT_FILES_MAX;
            self.entries.drain(..excess);
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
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

fn to_commit(c: CommitInfo) -> GraphCommit {
    GraphCommit {
        oid: c.oid,
        short_oid: c.short_oid,
        parents: c.parents,
        author_name: c.author_name,
        author_email: c.author_email,
        author_time: c.author_time,
        summary: c.summary,
        stash: c.stash,
    }
}

fn to_kind(kind: git_history::RefKind) -> RefKind {
    match kind {
        git_history::RefKind::LocalBranch => RefKind::LocalBranch,
        git_history::RefKind::RemoteBranch => RefKind::RemoteBranch,
        git_history::RefKind::Tag => RefKind::Tag,
        git_history::RefKind::Head => RefKind::Head,
    }
}

fn to_page(p: GitLogPage) -> Page {
    Page {
        commits: p.commits.into_iter().map(to_commit).collect(),
        decorations: p
            .refs
            .into_iter()
            .map(|(oid, refs)| {
                let refs = refs
                    .into_iter()
                    .map(|r| RefDecoration {
                        kind: to_kind(r.kind),
                        name: r.name,
                    })
                    .collect();
                (oid, refs)
            })
            .collect(),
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

/// Blocking: the working tree's changed files, a full status scan. It costs
/// seconds on a big repository where the revwalk costs milliseconds, so the
/// graph paints [`load_history`] first and adds these after (A:013).
pub fn load_working(root: &str) -> Vec<ChangedFile> {
    let Ok(repo) = open_repo_at(root) else {
        return Vec::new();
    };
    let Ok(summary) = git_scm::collect_status(&repo) else {
        return Vec::new();
    };
    working_files(&summary)
}

/// Blocking: [`load_working`] through the scan it shares with the Source
/// Control panel (A:203): a scan that started at or after `floor`.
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

/// The Uncommitted Changes row's files, from a status summary.
pub fn working_files(summary: &git_scm::GitStatusSummary) -> Vec<ChangedFile> {
    let mut out = Vec::new();
    for (section, list) in [
        (WorkingSection::Staged, &summary.staged),
        (WorkingSection::Changes, &summary.changes),
        (WorkingSection::Untracked, &summary.untracked),
        (WorkingSection::Merge, &summary.merge),
    ] {
        for e in list {
            out.push(ChangedFile {
                path: e.path.clone(),
                status: letter(e.status).to_string(),
                section: Some(section),
            });
        }
    }
    out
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
/// working tree (see [`load_working`]).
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

/// Blocking: [`load_history`] and [`load_working`] together.
pub fn load_snapshot(
    root: &str,
    filter: &GraphFilter,
    limit: usize,
    cancelled: &AtomicBool,
) -> Result<Snapshot, String> {
    let mut snapshot = load_history(root, filter, limit, cancelled)?;
    snapshot.working = Some(load_working(root));
    Ok(snapshot)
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

/// Fork-point lookup state (`state/git-graph-branches.svelte.ts`, #1083, #1281).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MergeBaseState {
    #[default]
    Idle,
    Busy {
        ticket: u64,
        first_label: String,
        second_label: String,
    },
    Found {
        first_label: String,
        second_label: String,
        oid: String,
    },
    Error(String),
}

/// What [`GraphState::apply_more`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreOutcome {
    Appended,
    /// Superseded by a reload; nothing changed.
    Ignored,
    /// The cursor went stale: the caller reloads from the top.
    ReloadNeeded,
    Failed,
}

/// Next step produced by [`GraphState::next_merge_base_reveal_step`] for the
/// view's thin async driver (#1083, #1281).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeBaseStep {
    /// Active history filters must be cleared and reloaded before revealing.
    ClearFilterAndReload { reload_ticket: u64, limit: usize },
    /// Ancestor is not in the loaded pages yet; load the next cursor page.
    LoadMore {
        more_ticket: u64,
        cursor: String,
        filter: GraphFilter,
        refs: Refs,
    },
    /// Ancestor is loaded and ready to select/reveal.
    Reveal(String),
    /// Lookup settled with an error state.
    Failed,
    /// Lookup ticket was superseded; stop silently.
    Stale,
}

#[derive(Debug, Clone)]
struct CachedTrace {
    row: usize,
    generation: u64,
    trace: Arc<LineageTrace>,
}

/// One pane's commit graph.
#[derive(Debug)]
pub struct GraphState {
    root: String,
    pub filter: GraphFilter,
    snapshot: Option<Snapshot>,
    load_error: Option<String>,
    reload_tickets: Tickets,
    /// A reload is in flight: no page may start from the current cursor.
    reloading: bool,
    more_tickets: Tickets,
    /// A page load is in flight (one at a time).
    loading_more: bool,
    detail_tickets: Tickets,
    diff_tickets: Tickets,
    merge_base_tickets: Tickets,
    merge_base: MergeBaseState,
    branch_statuses: BranchStatusSnapshot,
    branch_authors: HashMap<String, String>,
    open_prs: Vec<OpenPrBase>,
    base_update_merges: HashSet<String>,
    /// Rows on screen: the uncommitted row (when shown) and every loaded
    /// commit.
    rows: Vec<GraphCommit>,
    layout: GraphLayout,
    geometry: Vec<RowGeometry>,
    /// Bumped on every `rebuild()` so cached lineage traces stay coherent.
    layout_generation: u64,
    cached_trace: Option<CachedTrace>,
    trace_computations: usize,
    selected: Option<String>,
    detail: Option<Detail>,
    now_ms: i64,
    /// The reload whose history is on screen; its status scan may land.
    applied_reload: Option<u64>,
}

impl GraphState {
    pub fn new(root: &str) -> Self {
        Self {
            root: root.to_string(),
            filter: GraphFilter::default(),
            snapshot: None,
            load_error: None,
            reload_tickets: Tickets::default(),
            reloading: false,
            more_tickets: Tickets::default(),
            loading_more: false,
            detail_tickets: Tickets::default(),
            diff_tickets: Tickets::default(),
            merge_base_tickets: Tickets::default(),
            merge_base: MergeBaseState::Idle,
            branch_statuses: BranchStatusSnapshot::default(),
            branch_authors: HashMap::new(),
            open_prs: Vec::new(),
            base_update_merges: HashSet::new(),
            rows: Vec::new(),
            layout: assign_layout(&[], None),
            geometry: Vec::new(),
            layout_generation: 0,
            cached_trace: None,
            trace_computations: 0,
            selected: None,
            detail: None,
            now_ms: 0,
            applied_reload: None,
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

    /// Starts a full reload. Supersedes page and detail loads in flight. The
    /// limit keeps every page already loaded, so a refresh never shrinks the
    /// scrolled history. Any pending merge-base lookup is retired (#1083).
    pub fn request_reload(&mut self) -> (u64, usize) {
        self.cancel_merge_base();
        self.more_tickets.cancel();
        self.loading_more = false;
        self.reloading = true;
        let loaded = self.snapshot.as_ref().map_or(0, |s| {
            s.page.commits.iter().filter(|c| c.stash.is_none()).count()
        });
        (self.reload_tickets.issue(), loaded.max(PAGE_SIZE))
    }

    /// Starts a reload keeping an in-flight merge-base lookup alive (used when
    /// the merge-base reveal itself clears filters before paging).
    pub fn request_reload_for_reveal(&mut self) -> (u64, usize) {
        self.more_tickets.cancel();
        self.loading_more = false;
        self.reloading = true;
        (self.reload_tickets.issue(), PAGE_SIZE)
    }

    pub fn apply_reload(
        &mut self,
        ticket: u64,
        result: Result<Snapshot, String>,
        now_ms: i64,
    ) -> bool {
        if !self.reload_tickets.accept(ticket) {
            return false;
        }
        // A page requested from the old snapshot (between the reload's
        // request and now) must not land on the new rows.
        self.reloading = false;
        self.more_tickets.cancel();
        self.loading_more = false;
        match result {
            Ok(mut snapshot) => {
                // History without its status scan keeps the last scan's
                // row until the new one lands, so the row does not flicker.
                if snapshot.working.is_none() {
                    snapshot.working = self.snapshot.take().and_then(|s| s.working);
                }
                self.snapshot = Some(snapshot);
                self.load_error = None;
                self.applied_reload = Some(ticket);
            }
            Err(e) => {
                self.snapshot = None;
                self.load_error = Some(e);
            }
        }
        self.now_ms = now_ms;
        self.rebuild();
        // A selection that left the history closes its details; one that
        // stayed reloads them (the files of "*" change with the tree).
        if self
            .selected
            .as_ref()
            .is_some_and(|oid| !self.rows.iter().any(|r| &r.oid == oid))
        {
            self.selected = None;
            self.detail = None;
            self.detail_tickets.cancel();
        }
        true
    }

    /// The status scan of reload `ticket` finished: the uncommitted row
    /// appears or updates, and an open "*" detail shows the new files.
    /// False for a scan of a superseded reload.
    pub fn apply_working(&mut self, ticket: u64, files: Vec<ChangedFile>) -> bool {
        if self.applied_reload != Some(ticket) || self.reloading {
            return false;
        }
        let Some(snapshot) = &mut self.snapshot else {
            return false;
        };
        snapshot.working = Some(files);
        self.rebuild();
        if self.selected.as_deref() == Some(UNCOMMITTED_OID) {
            if self.position_of(UNCOMMITTED_OID).is_some() {
                self.detail = None;
                self.select(UNCOMMITTED_OID);
            } else {
                self.selected = None;
                self.detail = None;
            }
        }
        true
    }

    /// The next page's ticket and cursor, unless one is loading or there is
    /// no more history.
    pub fn request_more(&mut self) -> Option<(u64, String)> {
        if self.loading_more || self.reloading {
            return None;
        }
        let page = &self.snapshot.as_ref()?.page;
        if !page.has_more {
            return None;
        }
        let cursor = page.next_cursor.clone()?;
        self.loading_more = true;
        Some((self.more_tickets.issue(), cursor))
    }

    pub fn apply_more(&mut self, ticket: u64, result: Result<Page, MoreError>) -> MoreOutcome {
        if !self.more_tickets.accept(ticket) {
            return MoreOutcome::Ignored;
        }
        self.loading_more = false;
        let Some(snapshot) = &mut self.snapshot else {
            return MoreOutcome::Ignored;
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
        self.layout_generation = self.layout_generation.wrapping_add(1);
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

    /// Computes or reuses the cached lineage trace for `(target_oid, enabled)`,
    /// keyed by `(row, layout_generation)` so rendering N visible rows never
    /// recomputes `trace_branch_lineage` per row or per frame.
    pub fn sync_trace(&mut self, target_oid: Option<&str>, enabled: bool) -> Option<&LineageTrace> {
        if !enabled {
            self.cached_trace = None;
            return None;
        }
        let Some(row) = target_oid.and_then(|oid| self.position_of(oid)) else {
            self.cached_trace = None;
            return None;
        };
        let hit = self
            .cached_trace
            .as_ref()
            .is_some_and(|c| c.row == row && c.generation == self.layout_generation);
        if !hit {
            let trace = Arc::new(trace_branch_lineage(&self.rows, &self.layout, row));
            self.trace_computations += 1;
            self.cached_trace = Some(CachedTrace {
                row,
                generation: self.layout_generation,
                trace,
            });
        }
        self.cached_trace.as_ref().map(|c| c.trace.as_ref())
    }

    /// The currently cached lineage trace (populated by [`GraphState::sync_trace`]).
    pub fn cached_trace(&self) -> Option<Arc<LineageTrace>> {
        self.cached_trace
            .as_ref()
            .filter(|c| c.generation == self.layout_generation)
            .map(|c| Arc::clone(&c.trace))
    }

    /// Number of times `trace_branch_lineage` has been computed (perf probe).
    pub fn trace_computations(&self) -> usize {
        self.trace_computations
    }

    pub fn apply_branch_statuses(&mut self, statuses: BranchStatusSnapshot) {
        self.branch_statuses = statuses;
    }

    pub fn branch_statuses(&self) -> &BranchStatusSnapshot {
        &self.branch_statuses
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

    // ── Fork-point / merge-base lookup (#1083, #1281) ─────────────────────

    pub fn merge_base(&self) -> &MergeBaseState {
        &self.merge_base
    }

    pub fn merge_base_busy(&self) -> bool {
        matches!(self.merge_base, MergeBaseState::Busy { .. })
    }

    /// Accepts a merge-base lookup and returns its ticket, or `None` if one is
    /// already running.
    pub fn begin_merge_base(&mut self, first_label: String, second_label: String) -> Option<u64> {
        if self.merge_base_busy() {
            return None;
        }
        let ticket = self.merge_base_tickets.issue();
        self.merge_base = MergeBaseState::Busy {
            ticket,
            first_label,
            second_label,
        };
        Some(ticket)
    }

    pub fn is_merge_base_current(&self, ticket: u64) -> bool {
        matches!(self.merge_base, MergeBaseState::Busy { ticket: t, .. } if t == ticket)
    }

    pub fn cancel_merge_base(&mut self) {
        self.merge_base_tickets.cancel();
        self.merge_base = MergeBaseState::Idle;
    }

    pub fn settle_merge_base(&mut self, ticket: u64, result: Result<String, String>) -> bool {
        if !self.is_merge_base_current(ticket) || !self.merge_base_tickets.accept(ticket) {
            return false;
        }
        let (first_label, second_label) = match &self.merge_base {
            MergeBaseState::Busy {
                first_label,
                second_label,
                ..
            } => (first_label.clone(), second_label.clone()),
            _ => return false,
        };
        self.merge_base = match result {
            Ok(oid) => MergeBaseState::Found {
                first_label,
                second_label,
                oid,
            },
            Err(e) => MergeBaseState::Error(e),
        };
        true
    }

    /// Processes the backend `find_merge_base` reply for `ticket`. Returns
    /// `Some(oid)` when the ticket is still current and a common ancestor was
    /// found, or settles any error / missing-ancestor state and returns `None`.
    pub fn settle_merge_base_lookup(
        &mut self,
        ticket: u64,
        found: Result<Option<String>, String>,
    ) -> Option<String> {
        if !self.is_merge_base_current(ticket) {
            return None;
        }
        match found {
            Ok(Some(oid)) => Some(oid),
            Ok(None) => {
                self.settle_merge_base(
                    ticket,
                    Err("These branches have no common ancestor".into()),
                );
                None
            }
            Err(e) => {
                self.settle_merge_base(ticket, Err(e));
                None
            }
        }
    }

    /// Drives the post-lookup reveal loop for `ticket` and `oid`:
    /// 1. If any history filter is active, clears it and returns
    ///    `MergeBaseStep::ClearFilterAndReload`.
    /// 2. If `oid` is already loaded, returns `MergeBaseStep::Reveal(oid)`.
    /// 3. Otherwise requests the next cursor page (`MergeBaseStep::LoadMore`),
    ///    or settles an error (`MergeBaseStep::Failed`) if history ran out.
    pub fn next_merge_base_reveal_step(&mut self, ticket: u64, oid: &str) -> MergeBaseStep {
        if !self.is_merge_base_current(ticket) {
            return MergeBaseStep::Stale;
        }
        if self.filter != GraphFilter::default() {
            self.filter = GraphFilter::default();
            let (reload_ticket, limit) = self.request_reload_for_reveal();
            return MergeBaseStep::ClearFilterAndReload {
                reload_ticket,
                limit,
            };
        }
        if self.position_of(oid).is_some() {
            return MergeBaseStep::Reveal(oid.to_string());
        }
        match self.request_more() {
            Some((more_ticket, cursor)) => MergeBaseStep::LoadMore {
                more_ticket,
                cursor,
                filter: self.filter.clone(),
                refs: self.refs().cloned().unwrap_or_default(),
            },
            None => {
                self.fail_merge_base_reveal(ticket);
                MergeBaseStep::Failed
            }
        }
    }

    /// Settles `ticket` with the standard reveal failure error when paging or
    /// filter-clear reload could not expose the ancestor commit.
    pub fn fail_merge_base_reveal(&mut self, ticket: u64) {
        self.settle_merge_base(
            ticket,
            Err(
                "Could not reveal the merge-base; history changed or is incomplete. Try again."
                    .into(),
            ),
        );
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

    /// Selects `oid` and opens its details. Returns the detail ticket when
    /// the files must be loaded (the working-tree row's are known already).
    pub fn select(&mut self, oid: &str) -> Option<u64> {
        if self.selected.as_deref() == Some(oid) && self.detail.is_some() {
            return None;
        }
        self.selected = Some(oid.to_string());
        self.diff_tickets.cancel();
        if oid == UNCOMMITTED_OID {
            self.detail_tickets.cancel();
            self.detail = Some(Detail {
                oid: oid.to_string(),
                files: Some(Ok(self
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.working.clone())
                    .unwrap_or_default())),
                open_diff: None,
            });
            return None;
        }
        self.detail = Some(Detail {
            oid: oid.to_string(),
            files: None,
            open_diff: None,
        });
        Some(self.detail_tickets.issue())
    }

    /// Click semantics on a commit row: clicking the already-open row closes
    /// its inline detail panel; clicking another row opens it (#221).
    pub fn toggle_select(&mut self, oid: &str) -> (bool, Option<u64>) {
        if self.selected.as_deref() == Some(oid) && self.detail.is_some() {
            self.close_detail();
            self.selected = None;
            return (false, None);
        }
        (true, self.select(oid))
    }

    /// Re-requests the open commit's files (after a reload). A closed
    /// detail stays closed.
    pub fn reload_detail(&mut self) -> Option<(u64, String)> {
        self.detail.as_ref()?;
        let oid = self.selected.clone()?;
        self.diff_tickets.cancel();
        if oid == UNCOMMITTED_OID {
            self.detail = None;
            self.select(&oid);
            return None;
        }
        self.detail = Some(Detail {
            oid: oid.clone(),
            files: None,
            open_diff: None,
        });
        Some((self.detail_tickets.issue(), oid))
    }

    pub fn apply_detail(
        &mut self,
        ticket: u64,
        oid: &str,
        files: Result<Vec<ChangedFile>, String>,
    ) -> bool {
        if !self.detail_tickets.accept(ticket) {
            return false;
        }
        match &mut self.detail {
            Some(d) if d.oid == oid => {
                d.files = Some(files);
                true
            }
            _ => false,
        }
    }

    /// Toggles the inline diff for `(path, staged)` inside the currently open
    /// detail panel (#221). Returns `Some(ticket)` when a diff load must start,
    /// or `None` when collapsed.
    pub fn toggle_file_diff(&mut self, path: &str, staged: bool) -> Option<u64> {
        let detail = self.detail.as_mut()?;
        if detail
            .open_diff
            .as_ref()
            .is_some_and(|d| d.path == path && d.staged == staged)
        {
            detail.open_diff = None;
            self.diff_tickets.cancel();
            return None;
        }
        detail.open_diff = Some(FileDiffState {
            path: path.to_string(),
            staged,
            content: None,
        });
        Some(self.diff_tickets.issue())
    }

    /// Collapses the inline diff, if any (it moved to the preview).
    pub fn close_file_diff(&mut self) {
        if let Some(detail) = self.detail.as_mut() {
            if detail.open_diff.take().is_some() {
                self.diff_tickets.cancel();
            }
        }
    }

    pub fn apply_file_diff(
        &mut self,
        ticket: u64,
        oid: &str,
        path: &str,
        staged: bool,
        content: Result<ParsedDiff, String>,
    ) -> bool {
        if !self.diff_tickets.accept(ticket) {
            return false;
        }
        let Some(detail) = self.detail.as_mut().filter(|d| d.oid == oid) else {
            return false;
        };
        let Some(diff) = detail
            .open_diff
            .as_mut()
            .filter(|d| d.path == path && d.staged == staged)
        else {
            return false;
        };
        diff.content = Some(content);
        true
    }

    pub fn close_detail(&mut self) {
        self.detail = None;
        self.detail_tickets.cancel();
        self.diff_tickets.cancel();
    }

    /// Moves the selection by `delta` rows (clamped); returns the new row.
    pub fn move_selection(&mut self, delta: isize) -> Option<(usize, Option<u64>)> {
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
    pub fn step_on_line(&mut self, direction: LineDirection) -> Option<(usize, Option<u64>)> {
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

    /// A lease's mark holds only while a watch covering the root at the
    /// mark still listens: a watch that came and went, or one that began
    /// after the mark, does not vouch for the gap.
    #[test]
    fn coverage_holds_only_while_a_watch_from_the_mark_lives() {
        let mut cov = RepoCoverage::default();
        assert!(!cov.mark("/r").held(), "nothing covers an unwatched root");
        let pane = cov.cover("/r");
        let mark = cov.mark("/r");
        assert!(mark.held());
        let graph = cov.cover("/r");
        drop(pane);
        assert!(!mark.held(), "the covering watch went: a gap");
        assert!(cov.mark("/r").held(), "the later watch covers from now on");
        assert!(!cov.mark("/other").held(), "per root");
        drop(graph);
        assert!(!cov.mark("/r").held());
    }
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
        let root = fs::canonicalize(dir.path()).unwrap();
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

    fn loaded(root: &str, filter: GraphFilter) -> GraphState {
        let mut g = GraphState::new(root);
        g.filter = filter;
        let (t, limit) = g.request_reload();
        let snap = load_snapshot(root, &g.filter.clone(), limit, &no_cancel());
        assert!(g.apply_reload(t, snap, 0));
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
    /// row meanwhile, and the scan of a superseded reload is dropped.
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
        let (t1, _) = g.request_reload();
        assert!(g.apply_reload(t1, history, 0));
        assert_eq!(g.rows().len(), 4, "commits paint without the scan");
        assert!(g.position_of(UNCOMMITTED_OID).is_none());
        assert!(g.apply_working(t1, load_working(&root)));
        assert_eq!(g.position_of(UNCOMMITTED_OID), Some(0));

        let (t2, _) = g.request_reload();
        assert!(!g.apply_working(t1, Vec::new()), "superseded scan dropped");
        let again = load_history(&root, &GraphFilter::default(), PAGE_SIZE, &no_cancel());
        assert!(g.apply_reload(t2, again, 0));
        assert_eq!(
            g.position_of(UNCOMMITTED_OID),
            Some(0),
            "the last scan's row stays until the new scan lands"
        );
        assert!(g.apply_working(t2, Vec::new()));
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
        assert_eq!(g.select(UNCOMMITTED_OID), None, "files known already");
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
        let p = fs::canonicalize(dir.path()).unwrap();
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
        let (t, cursor) = g.request_more().unwrap();
        assert!(g.request_more().is_none(), "one page at a time");
        let refs = g.refs().unwrap().clone();
        let page = load_more(&root, &g.filter, &refs, &cursor, &no_cancel());
        assert_eq!(g.apply_more(t, page), MoreOutcome::Appended);
        assert_eq!(g.rows().len(), PAGE_SIZE + 5);
        assert_eq!(g.rows().last().unwrap().summary, "c0");
        assert!(!g.has_more());

        // A reload supersedes a page in flight.
        let mut g = loaded(&root, GraphFilter::default());
        let (t, _) = g.request_more().unwrap();
        let _ = g.request_reload();
        assert_eq!(g.apply_more(t, Ok(Page::default())), MoreOutcome::Ignored);

        // While a reload is pending no page starts from the old cursor, and
        // one requested before the reload cannot land on its rows.
        let mut g = loaded(&root, GraphFilter::default());
        let (stale, _) = g.request_more().unwrap();
        let (t, limit) = g.request_reload();
        assert!(g.request_more().is_none(), "no page while reloading");
        let snap = load_snapshot(&root, &GraphFilter::default(), limit, &no_cancel());
        assert!(g.apply_reload(t, snap, 0));
        let bogus = Page {
            commits: vec![g.rows()[0].clone()],
            has_more: true,
            next_cursor: Some("bogus".into()),
            ..Default::default()
        };
        assert_eq!(g.apply_more(stale, Ok(bogus)), MoreOutcome::Ignored);
        assert_eq!(g.rows().len(), PAGE_SIZE);
        let (_, cursor) = g.request_more().expect("paging resumes");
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
        let (t, _) = g.request_more().unwrap();
        assert_eq!(
            g.apply_more(t, Err(MoreError::StaleCursor)),
            MoreOutcome::ReloadNeeded
        );
    }

    #[test]
    fn a_closed_detail_stays_closed_across_reloads() {
        let (_d, root) = repo();
        let mut g = loaded(&root, GraphFilter::default());
        let (_, s1) = row_of(&g, "s1");
        g.select(&s1).unwrap();
        g.close_detail();
        let (t, limit) = g.request_reload();
        let snap = load_snapshot(&root, &GraphFilter::default(), limit, &no_cancel());
        assert!(g.apply_reload(t, snap, 0));
        assert_eq!(g.reload_detail(), None);
        assert!(g.detail().is_none());
        assert_eq!(g.selected(), Some(s1.as_str()), "the selection stays");
        // An open one is re-requested.
        g.select(&s1).unwrap();
        assert_eq!(g.reload_detail().map(|(_, oid)| oid), Some(s1));
    }

    #[test]
    fn details_follow_the_newest_selection_only() {
        let (_d, root) = repo();
        let mut g = loaded(&root, GraphFilter::default());
        let (_, s1) = row_of(&g, "s1");
        let (_, m1) = row_of(&g, "m1");
        let t1 = g.select(&s1).unwrap();
        let t2 = g.select(&m1).unwrap();
        let files = load_commit_files(&root, &s1);
        assert!(!g.apply_detail(t1, &s1, files), "superseded selection");
        let files = load_commit_files(&root, &m1).unwrap();
        assert_eq!(
            files,
            [ChangedFile {
                path: "a.txt".into(),
                status: "M".into(),
                section: None,
            }]
        );
        assert!(g.apply_detail(t2, &m1, Ok(files)));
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
        let (t, limit) = g.request_reload();
        let snap = load_snapshot(&root, &g.filter.clone(), limit, &no_cancel());
        g.apply_reload(t, snap, 0);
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
        let (t, limit) = g.request_reload();
        let snap = load_snapshot(&root, &GraphFilter::default(), limit, &no_cancel());
        assert!(snap.is_err());
        g.apply_reload(t, snap, 0);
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
    fn merge_base_requires_exact_ref_identities_and_reload_retires_pending() {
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

        let mut g = loaded(&root, GraphFilter::default());
        let ticket = g
            .begin_merge_base("main".into(), "side".into())
            .expect("accepted");
        assert!(g.merge_base_busy());
        // A reload retires the in-flight merge-base lookup (#1281).
        let _ = g.request_reload();
        assert!(!g.merge_base_busy());
        assert!(!g.settle_merge_base(ticket, Ok(found)));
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
        cache.put(&root, &default_filter, snap.clone(), 0);
        cache.put(&root, &local_filter, snap.clone(), 0);
        assert!(cache.get(&root, &default_filter).is_some());
        cache.evict_repo(&root);
        assert!(cache.get(&root, &default_filter).is_none());
        assert!(cache.get(&root, &local_filter).is_none());

        for i in 0..(GRAPH_CACHE_MAX + 4) {
            cache.put(&format!("/repo/{i}"), &default_filter, snap.clone(), 0);
        }
        assert_eq!(cache.len(), GRAPH_CACHE_MAX);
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
        let read_at = cache.stamp();
        cache.evict_repo(&root); // a change lands during the read
        assert!(!cache.put(&root, &filter, snap.clone(), read_at));
        assert!(cache.get(&root, &filter).is_none());
        // Another repository's change during a read does not matter.
        let read_at = cache.stamp();
        cache.evict_repo("/elsewhere");
        assert!(cache.put(&root, &filter, snap, read_at));
        assert!(cache.get(&root, &filter).is_some());
    }

    #[test]
    fn remembered_invalidations_are_bounded_and_forgetting_one_never_admits_a_stale_read() {
        let (_d, root) = repo();
        let snap = load_snapshot(&root, &GraphFilter::default(), PAGE_SIZE, &no_cancel()).unwrap();
        let filter = GraphFilter::default();
        let mut cache = GraphSnapshotCache::default();
        let read_at = cache.stamp();
        cache.evict_repo(&root); // during the read
        for i in 0..INVALIDATIONS_MAX * 4 {
            cache.evict_repo(&format!("/other/{i}"));
            assert!(cache.invalidations_held() <= INVALIDATIONS_MAX);
        }
        assert!(
            !cache.put(&root, &filter, snap.clone(), read_at),
            "its invalidation was forgotten, the read is still refused"
        );
        assert!(
            cache.put(&root, &filter, snap, cache.stamp()),
            "a fresh read is kept"
        );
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
            assert!(g.sync_trace(Some(&first), true).is_some());
        }
        assert_eq!(g.trace_computations(), 1);
        assert!(g.cached_trace().is_some());

        // Switching target recomputes once.
        assert!(g.sync_trace(Some(&second), true).is_some());
        assert_eq!(g.trace_computations(), 2);

        // Disabling clears cache without recomputing.
        assert!(g.sync_trace(Some(&second), false).is_none());
        assert!(g.cached_trace().is_none());
        assert_eq!(g.trace_computations(), 2);

        // Re-enabling recomputes once, and a layout rebuild invalidates the cache.
        assert!(g.sync_trace(Some(&second), true).is_some());
        assert_eq!(g.trace_computations(), 3);
        let (t, limit) = g.request_reload();
        let snap = load_snapshot(&root, &g.filter, limit, &no_cancel());
        assert!(g.apply_reload(t, snap, 0));
        assert!(g.cached_trace().is_none());
        assert!(g.sync_trace(Some(&second), true).is_some());
        assert_eq!(g.trace_computations(), 4);
    }

    #[test]
    fn merge_base_state_machine_clears_filter_pages_and_retires_stale_tickets() {
        let (_d, root) = repo();
        let p = Path::new(&root);
        let side_oid = git(p, &["rev-parse", "side"]);

        // Start with an active file_path filter that hides `side`.
        let mut g = loaded(
            &root,
            GraphFilter {
                file_path: "a.txt".into(),
                ..Default::default()
            },
        );
        let ticket = g
            .begin_merge_base("main".into(), "side".into())
            .expect("accepted");
        let oid = g
            .settle_merge_base_lookup(ticket, Ok(Some(side_oid.clone())))
            .expect("oid");
        // Step 1: active filter must be cleared and reloaded first.
        let (rt, limit) = match g.next_merge_base_reveal_step(ticket, &oid) {
            MergeBaseStep::ClearFilterAndReload {
                reload_ticket,
                limit,
            } => (reload_ticket, limit),
            other => panic!("expected ClearFilterAndReload, got {other:?}"),
        };
        assert_eq!(g.filter, GraphFilter::default());
        let snap = load_snapshot(&root, &g.filter, limit, &no_cancel());
        assert!(g.apply_reload(rt, snap, 0));

        // Step 2: `side_oid` is now loaded -> Reveal!
        assert_eq!(
            g.next_merge_base_reveal_step(ticket, &oid),
            MergeBaseStep::Reveal(side_oid.clone())
        );

        // Stale ticket returns Stale without mutating state.
        let _ = g.request_reload();
        assert_eq!(
            g.next_merge_base_reveal_step(ticket, &oid),
            MergeBaseStep::Stale
        );
    }
}

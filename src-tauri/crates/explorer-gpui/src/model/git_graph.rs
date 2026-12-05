//! The commit graph behind a pane: history pages, refs, the working-tree
//! row, selection and the selected commit's changed files. GPUI-free.
//!
//! Loads run off the UI thread and land through [`Tickets`], so a slow result
//! for an earlier repository or filter never overwrites a newer one. A reload
//! (repository change, filter change, mutation) supersedes every page and
//! detail load in flight. There is no private refresh stack: the pane drives
//! reloads from the shared repository watch (`DirWatcher::watch_repo`), the
//! same seam the badges and the SCM panel use (#431/#432).

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use explorer_platform::git_common::open_repo_at;
use explorer_platform::git_history::{
    self, CommitInfo, GitLogOptions, GitLogPage, GitRefs, STALE_CURSOR_CODE,
};
use explorer_platform::git_scm;

use crate::domain::git::letter;
use crate::domain::git_graph::{
    assign_layout, branch_walk_query, palette_targets, row_geometry, step_on_branch_line,
    with_uncommitted_row, BranchEntry, GraphCommit, GraphLayout, LineDirection, PaletteTarget,
    RefDecoration, RefKind, RowGeometry, UNCOMMITTED_OID,
};
use crate::model::git::Tickets;

/// Commits per page (`git-graph-cache.ts` `PAGE_SIZE`).
pub const PAGE_SIZE: usize = 300;

/// What history the graph walks (the branch filter popover's state).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
    summary
        .staged
        .iter()
        .chain(&summary.changes)
        .chain(&summary.untracked)
        .chain(&summary.merge)
        .map(|e| ChangedFile {
            path: e.path.clone(),
            status: letter(e.status).to_string(),
        })
        .collect()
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
                })
                .collect()
        })
        .map_err(|e| e.to_string())
}

/// The commit detail panel's content.
#[derive(Debug, Clone, PartialEq)]
pub struct Detail {
    pub oid: String,
    /// `None` while loading.
    pub files: Option<Result<Vec<ChangedFile>, String>>,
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
    /// Rows on screen: the uncommitted row (when shown) and every loaded
    /// commit.
    rows: Vec<GraphCommit>,
    layout: GraphLayout,
    geometry: Vec<RowGeometry>,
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
            rows: Vec::new(),
            layout: assign_layout(&[], None),
            geometry: Vec::new(),
            selected: None,
            detail: None,
            now_ms: 0,
            applied_reload: None,
        }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    /// Starts a full reload. Supersedes page and detail loads in flight. The
    /// limit keeps every page already loaded, so a refresh never shrinks the
    /// scrolled history.
    pub fn request_reload(&mut self) -> (u64, usize) {
        self.more_tickets.cancel();
        self.loading_more = false;
        self.reloading = true;
        let loaded = self.snapshot.as_ref().map_or(0, |s| {
            s.page.commits.iter().filter(|c| c.stash.is_none()).count()
        });
        (self.reload_tickets.issue(), loaded.max(PAGE_SIZE))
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
        let Some(s) = &self.snapshot else {
            self.rows.clear();
            self.layout = assign_layout(&[], None);
            self.geometry.clear();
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
        self.geometry = row_geometry(&self.layout, self.rows.len());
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
        if oid == UNCOMMITTED_OID {
            self.detail_tickets.cancel();
            self.detail = Some(Detail {
                oid: oid.to_string(),
                files: Some(Ok(self
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.working.clone())
                    .unwrap_or_default())),
            });
            return None;
        }
        self.detail = Some(Detail {
            oid: oid.to_string(),
            files: None,
        });
        Some(self.detail_tickets.issue())
    }

    /// Re-requests the open commit's files (after a reload). A closed
    /// detail stays closed.
    pub fn reload_detail(&mut self) -> Option<(u64, String)> {
        self.detail.as_ref()?;
        let oid = self.selected.clone()?;
        if oid == UNCOMMITTED_OID {
            self.detail = None;
            self.select(&oid);
            return None;
        }
        self.detail = Some(Detail {
            oid: oid.clone(),
            files: None,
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

    pub fn close_detail(&mut self) {
        self.detail = None;
        self.detail_tickets.cancel();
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
                status: "M".into()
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
}

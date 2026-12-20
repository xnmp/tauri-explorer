//! Git state behind a pane: the badge statuses of its folder and the Source
//! Control panel's summary, both loaded off the UI thread and applied through
//! tickets so a slow result for an earlier folder never overwrites the
//! current one. The blocking loaders and mutations wrap the shell-agnostic
//! `explorer_platform` git modules the Tauri shell also uses.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use explorer_platform::git_badge_status::get_git_status_sync;
use explorer_platform::git_common::open_repo_at;
use explorer_platform::git_scm;

use crate::domain::git::{
    from_badge, rows_in_dir, CommitRequest, GitFileEntry, GitStatusCode, GitStatusSummary, Section,
};

/// Latest-wins request numbering: only the most recently issued ticket is
/// accepted, once.
#[derive(Debug, Default)]
pub struct Tickets {
    next: u64,
    pending: Option<u64>,
}

impl Tickets {
    pub fn issue(&mut self) -> u64 {
        self.next += 1;
        self.pending = Some(self.next);
        self.next
    }

    pub fn accept(&mut self, ticket: u64) -> bool {
        if self.pending == Some(ticket) {
            self.pending = None;
            true
        } else {
            false
        }
    }

    pub fn cancel(&mut self) {
        self.pending = None;
    }
}

/// A folder's repository: its work tree root and the folder's location in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoScope {
    /// Wire spelling, without a trailing separator (`workdir_key`).
    pub root: String,
    /// POSIX, repo-relative; empty at the root.
    pub relative_dir: String,
}

/// The repository containing `dir` (wire). The relative directory is
/// resolved on the filesystem, so a symlinked path into a repo still scopes
/// correctly. This is the platform's `git_directory_scope`, so a
/// `\\wsl.localhost` folder is resolved by the distro's native git rather
/// than a libgit2 walk over 9P (A:002).
pub fn scope(dir: &str) -> Option<RepoScope> {
    let found = explorer_platform::git::directory_scope(dir)?;
    Some(RepoScope {
        root: found.repo_root,
        relative_dir: found.relative_directory,
    })
}

/// A folder's badge statuses, keyed by entry wire name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BadgeSnapshot {
    /// `Some` when the folder is inside a work tree.
    pub repo_root: Option<String>,
    pub statuses: HashMap<String, GitStatusCode>,
}

/// Blocking: `git status` for the badges of `dir`'s direct entries (folders
/// roll up their highest-precedence child). `Err` only when cancelled.
pub fn load_badges(dir: &str, cancelled: &AtomicBool) -> Result<BadgeSnapshot, String> {
    let response = get_git_status_sync(dir, cancelled).map_err(|e| e.to_string())?;
    if !response.is_git_repo {
        return Ok(BadgeSnapshot::default());
    }
    Ok(BadgeSnapshot {
        repo_root: scope(dir).map(|s| s.root),
        statuses: response
            .statuses
            .into_iter()
            .map(|(name, status)| (name, from_badge(status)))
            .collect(),
    })
}

/// Badge statuses of one pane's folder.
#[derive(Debug, Default)]
pub struct GitBadges {
    dir: String,
    snapshot: BadgeSnapshot,
    tickets: Tickets,
}

impl GitBadges {
    /// Starts a load for `dir`. Moving to another folder drops the old
    /// statuses at once, so they never show against the new listing.
    pub fn request(&mut self, dir: &str) -> u64 {
        if dir != self.dir {
            self.dir = dir.to_string();
            self.snapshot = BadgeSnapshot::default();
        }
        self.tickets.issue()
    }

    /// Applies a finished load; false for a superseded ticket.
    pub fn apply(&mut self, ticket: u64, snapshot: BadgeSnapshot) -> bool {
        if !self.tickets.accept(ticket) {
            return false;
        }
        self.snapshot = snapshot;
        true
    }

    /// Indicators off: forget everything, and refuse loads in flight.
    pub fn clear(&mut self) {
        self.tickets.cancel();
        self.snapshot = BadgeSnapshot::default();
    }

    /// The status of `name_wire` in the listing of `listing_dir`. Statuses
    /// belong to the folder they were loaded for: after a navigation the old
    /// listing stays on screen until its replacement lands, and must not
    /// borrow the new folder's statuses by name.
    pub fn status(&self, listing_dir: &str, name_wire: &str) -> Option<GitStatusCode> {
        if listing_dir != self.dir {
            return None;
        }
        self.snapshot.statuses.get(name_wire).copied()
    }

    pub fn repo_root(&self) -> Option<&str> {
        self.snapshot.repo_root.as_deref()
    }
}

/// Badge statuses of a pane's open peek folders, one load per folder
/// (`useEntryGitStatus`: a peek row's statuses come from its own parent
/// folder, resolved to whichever repository holds it). A repository
/// peeked from a folder outside it gets its chips and tints this way.
///
/// Loads follow `git-status.svelte.ts`: a folder has at most one scan in
/// flight; a request during it joins and asks for one more scan when it
/// settles, and a folder that closes cancels its scan (polish #39).
#[derive(Debug, Default)]
pub struct PeekBadges {
    dirs: HashMap<String, PeekDir>,
    /// Tickets are unique across folders and reopenings, so a load still
    /// in flight from before a folder closed can never pass for a newer
    /// one after it reopens.
    next: u64,
}

#[derive(Debug, Default)]
struct PeekDir {
    flight: Option<PeekLoad>,
    /// A request arrived while the flight ran: scan once more after it.
    again: bool,
    snapshot: Option<BadgeSnapshot>,
}

/// One status scan to run: pass `cancelled` to [`load_badges`] and the
/// ticket back to [`PeekBadges::settle`].
#[derive(Debug, Clone)]
pub struct PeekLoad {
    pub ticket: u64,
    pub cancelled: Arc<AtomicBool>,
}

/// What a settled scan did.
#[derive(Debug, Default)]
pub struct PeekSettled {
    /// Its statuses are now shown.
    pub applied: bool,
    /// The follow-up scan requested while it ran.
    pub again: Option<PeekLoad>,
}

impl PeekBadges {
    fn start(&mut self, dir: &str) -> PeekLoad {
        self.next += 1;
        let load = PeekLoad {
            ticket: self.next,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        let slot = self.dirs.entry(dir.to_string()).or_default();
        slot.flight = Some(load.clone());
        slot.again = false;
        load
    }

    /// Asks for the statuses of peek folder `dir`; its current statuses
    /// stay until the new ones land. `None`: a scan is in flight already,
    /// and one more follows it.
    pub fn request(&mut self, dir: &str) -> Option<PeekLoad> {
        if let Some(slot) = self.dirs.get_mut(dir) {
            if slot.flight.is_some() {
                slot.again = true;
                return None;
            }
        }
        Some(self.start(dir))
    }

    /// Settles scan `ticket` of `dir` with its statuses (`None`: it
    /// failed, so the old ones stay). A superseded ticket or a folder no
    /// longer tracked changes nothing.
    pub fn settle(
        &mut self,
        dir: &str,
        ticket: u64,
        snapshot: Option<BadgeSnapshot>,
    ) -> PeekSettled {
        let Some(slot) = self.dirs.get_mut(dir) else {
            return PeekSettled::default();
        };
        if slot.flight.as_ref().map(|f| f.ticket) != Some(ticket) {
            return PeekSettled::default();
        }
        slot.flight = None;
        let applied = snapshot.is_some();
        if let Some(snapshot) = snapshot {
            slot.snapshot = Some(snapshot);
        }
        let again = std::mem::take(&mut slot.again).then(|| self.start(dir));
        PeekSettled { applied, again }
    }

    /// The status of `name_wire` inside peek folder `dir`.
    pub fn status(&self, dir: &str, name_wire: &str) -> Option<GitStatusCode> {
        self.dirs
            .get(dir)?
            .snapshot
            .as_ref()?
            .statuses
            .get(name_wire)
            .copied()
    }

    /// The repositories the tracked folders' statuses came from.
    pub fn roots(&self) -> std::collections::HashSet<String> {
        self.dirs
            .values()
            .filter_map(|slot| slot.snapshot.as_ref()?.repo_root.clone())
            .collect()
    }

    /// Whether `dir` has statuses or a load in flight.
    pub fn tracks(&self, dir: &str) -> bool {
        self.dirs.contains_key(dir)
    }

    /// The folders tracked.
    pub fn dirs(&self) -> Vec<String> {
        self.dirs.keys().cloned().collect()
    }

    /// Forgets folders that are no longer open, cancelling their scans.
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.dirs.retain(|dir, slot| {
            let kept = keep(dir);
            if !kept {
                slot.cancel();
            }
            kept
        });
    }

    /// Indicators off: forget everything, cancelling every scan.
    pub fn clear(&mut self) {
        self.retain(|_| false);
    }
}

impl PeekDir {
    fn cancel(&mut self) {
        if let Some(flight) = self.flight.take() {
            flight.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

/// Blocking: the working-tree status of the repository at `root`, through
/// the platform's WSL-delegating entry (A:002), never libgit2 on a UNC mount.
pub fn status_summary(root: &str) -> Result<GitStatusSummary, explorer_platform::error::AppError> {
    explorer_platform::git::status_summary(root, &AtomicBool::new(false))
}

/// The SCM panel's data for one folder.
#[derive(Debug, Clone)]
pub struct ScmSnapshot {
    pub summary: GitStatusSummary,
    /// Where the browsed folder sits in the repo (rows are scoped to it).
    pub relative_dir: String,
}

/// Blocking: the repository status for the panel of a pane showing `dir`.
pub fn load_scm(dir: &str) -> Result<ScmSnapshot, String> {
    let Some(scope) = scope(dir) else {
        return Ok(ScmSnapshot {
            summary: git_scm::map_non_repo(),
            relative_dir: String::new(),
        });
    };
    let summary = status_summary(&scope.root).map_err(|e| e.to_string())?;
    Ok(ScmSnapshot {
        summary,
        relative_dir: scope.relative_dir,
    })
}

/// Blocking: [`load_scm`] through the scan it shares with the git graph's
/// Uncommitted Changes row (A:203): a scan that started at or after `floor`.
pub fn load_scm_shared(
    scans: &crate::model::status_scan::StatusScans,
    dir: &str,
    floor: std::time::Instant,
) -> Result<ScmSnapshot, String> {
    let Some(scope) = scope(dir) else {
        return Ok(ScmSnapshot {
            summary: git_scm::map_non_repo(),
            relative_dir: String::new(),
        });
    };
    let summary = scans.scan(&scope.root, floor).as_ref().clone()?;
    Ok(ScmSnapshot {
        summary,
        relative_dir: scope.relative_dir,
    })
}

/// The Source Control panel's state for one pane.
#[derive(Debug, Default)]
pub struct ScmState {
    dir: String,
    snapshot: Option<ScmSnapshot>,
    tickets: Tickets,
    collapsed: Vec<Section>,
    /// Tree view: collapsed folders, per repository root, so switching
    /// repositories never mixes them.
    collapsed_folders: std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// Commit mode: amend the previous commit.
    pub amend: bool,
    /// The last commit refusal or failure, shown under the message box.
    pub commit_error: Option<String>,
    /// The last load failure (not a "not a repository" answer).
    pub load_error: Option<String>,
    /// The filter query (#517): narrows the rows shown, never what a
    /// commit acts on.
    pub filter: String,
    /// The row the keyboard selection is on (`selectedPath`), with its
    /// section: Enter opens that row's diff.
    selected: Option<(Section, String)>,
    /// The diff the preview shows from this panel (`activeDiff`): path and
    /// side.
    active_diff: Option<(String, bool)>,
}

impl ScmState {
    pub fn request(&mut self, dir: &str) -> u64 {
        if dir != self.dir {
            // Another folder can be another repo: never show the old one's
            // rows meanwhile. Within a repo the scope changes on apply.
            let same_repo = self
                .snapshot
                .as_ref()
                .and_then(|s| s.summary.repo_root.as_deref())
                .is_some_and(|root| dir == root || dir.starts_with(&format!("{root}/")));
            if !same_repo {
                self.snapshot = None;
            }
            self.dir = dir.to_string();
            // `activatePath` drops both: they named rows of another folder.
            self.selected = None;
            self.active_diff = None;
        }
        self.tickets.issue()
    }

    /// The ticket the next [`Self::request`] issues is newer than this one.
    pub fn last_ticket(&self) -> u64 {
        self.tickets.next
    }

    pub fn apply(&mut self, ticket: u64, result: Result<ScmSnapshot, String>) -> bool {
        if !self.tickets.accept(ticket) {
            return false;
        }
        match result {
            Ok(snapshot) => {
                if snapshot.summary.repo_root != self.repo_root().map(str::to_string) {
                    self.commit_error = None;
                    self.amend = false;
                    self.selected = None;
                    self.active_diff = None;
                }
                self.snapshot = Some(snapshot);
                self.load_error = None;
            }
            Err(e) => self.load_error = Some(e),
        }
        true
    }

    pub fn dir(&self) -> &str {
        &self.dir
    }

    /// Nothing to show yet: the first summary for this folder is loading.
    pub fn pending(&self) -> bool {
        self.snapshot.is_none() && self.load_error.is_none()
    }

    pub fn summary(&self) -> Option<&GitStatusSummary> {
        self.snapshot.as_ref().map(|s| &s.summary)
    }

    pub fn repo_root(&self) -> Option<&str> {
        self.summary().and_then(|s| s.repo_root.as_deref())
    }

    /// A section's rows inside the browsed folder, narrowed by the filter.
    pub fn rows(&self, section: Section) -> Vec<&GitFileEntry> {
        crate::domain::git::filter_scm_entries(self.unfiltered_rows(section), &self.filter)
    }

    /// A section's rows inside the browsed folder, ignoring the filter.
    pub fn unfiltered_rows(&self, section: Section) -> Vec<&GitFileEntry> {
        self.snapshot
            .as_ref()
            .map(|s| rows_in_dir(section.rows(&s.summary), &s.relative_dir))
            .unwrap_or_default()
    }

    /// Pending rows in the browsed folder before the filter.
    pub fn pending_count(&self) -> usize {
        Section::ALL
            .iter()
            .map(|s| self.unfiltered_rows(*s).len())
            .sum()
    }

    pub fn expanded(&self, section: Section) -> bool {
        !self.collapsed.contains(&section)
    }

    pub fn toggle_section(&mut self, section: Section) {
        if let Some(i) = self.collapsed.iter().position(|s| *s == section) {
            self.collapsed.remove(i);
        } else {
            self.collapsed.push(section);
        }
    }

    /// The tree view's collapsed folders in this repository.
    pub fn collapsed_folders(&self) -> std::collections::HashSet<String> {
        self.collapsed_folders
            .get(self.repo_root().unwrap_or_default())
            .cloned()
            .unwrap_or_default()
    }

    /// Collapses or expands tree folder `dir` (repo-relative). While a
    /// filter is active every folder shows open, so a toggle would change
    /// nothing visible and is refused.
    pub fn toggle_folder(&mut self, dir: &str) -> bool {
        if crate::domain::git::scm_filter_active(&self.filter) {
            return false;
        }
        let root = self.repo_root().unwrap_or_default().to_string();
        let set = self.collapsed_folders.entry(root).or_default();
        if !set.remove(dir) {
            set.insert(dir.to_string());
        }
        true
    }

    /// The rows in the order the panel draws them (`visibleScmRowPaths`):
    /// filtered, skipping collapsed sections and, in the tree view,
    /// collapsed folders. Arrow keys walk this list.
    pub fn visible_rows(&self, tree: bool) -> Vec<(Section, String)> {
        let collapsed = self.collapsed_folders();
        let filtering = crate::domain::git::scm_filter_active(&self.filter);
        Section::ALL
            .iter()
            .filter(|s| self.expanded(**s))
            .flat_map(|&section| {
                let rows: Vec<GitFileEntry> = self.rows(section).into_iter().cloned().collect();
                let paths: Vec<String> = if tree {
                    crate::domain::git::scm_tree_rows(&rows, &collapsed, filtering)
                        .into_iter()
                        .filter_map(|r| match r {
                            crate::domain::git::ScmTreeRow::File { entry, .. } => Some(entry.path),
                            crate::domain::git::ScmTreeRow::Folder { .. } => None,
                        })
                        .collect()
                } else {
                    rows.into_iter().map(|r| r.path).collect()
                };
                paths.into_iter().map(move |p| (section, p))
            })
            .collect()
    }

    pub fn selected(&self) -> Option<&(Section, String)> {
        self.selected.as_ref()
    }

    /// Whether `path` is the selected row's (`.row.selected` is keyed by
    /// path, so a file in two sections shows selected in both).
    pub fn is_selected(&self, path: &str) -> bool {
        self.selected.as_ref().is_some_and(|(_, p)| p == path)
    }

    pub fn select(&mut self, row: Option<(Section, String)>) {
        self.selected = row;
    }

    /// Moves the selection one visible row down or up; returns whether it
    /// changed.
    pub fn step_selection(&mut self, tree: bool, down: bool) -> bool {
        let rows = self.visible_rows(tree);
        let next = crate::domain::git::next_scm_selection(&rows, self.selected.as_ref(), down);
        if next.is_none() || next == self.selected {
            return false;
        }
        self.selected = next;
        true
    }

    pub fn active_diff(&self) -> Option<&(String, bool)> {
        self.active_diff.as_ref()
    }

    /// `openDiff`: the diff shown is this row's, which is also selected.
    pub fn set_active_diff(&mut self, section: Section, path: &str, staged: bool) {
        self.active_diff = Some((path.to_string(), staged));
        self.selected = Some((section, path.to_string()));
    }

    pub fn clear_active_diff(&mut self) {
        self.active_diff = None;
    }
}

/// A diff the preview shows: repository, repo-relative path, and which
/// side of the working tree, or the commit a git-graph file belongs to
/// (`scm.openCommitDiff`, #366: read-only, no stage / discard actions).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiffTarget {
    pub root: String,
    pub path: String,
    pub staged: bool,
    pub commit: Option<String>,
}

/// The preview's working-tree diff (`state/preview-diff.svelte.ts`). One
/// generation owns the result, so a superseded answer never lands; a reload
/// of the target already in flight is dropped, so refreshes arriving faster
/// than a slow diff cannot starve it (#396), and one arriving meanwhile is
/// run once that diff lands, so an edit made during it is not missed;
/// re-checking the diff on screen never blanks it.
#[derive(Debug, Default)]
pub struct WorkingDiff {
    target: Option<DiffTarget>,
    pub parsed: Option<crate::domain::diff::ParsedDiff>,
    /// `highlightDiffLine`'s tokens for each of `parsed`'s lines, by index
    /// (empty for a line that has none: a header, or an unknown language).
    pub tokens: Vec<crate::domain::syntax::LineTokens>,
    pub error: Option<String>,
    pub loading: bool,
    generation: u64,
    in_flight: Option<DiffTarget>,
    /// A reload asked for while that target was in flight.
    rerun: bool,
    rendered: Option<DiffTarget>,
}

impl WorkingDiff {
    pub fn target(&self) -> Option<&DiffTarget> {
        self.target.as_ref()
    }

    /// No diff open: drop any request in flight and show nothing.
    pub fn clear(&mut self) {
        *self = Self {
            generation: self.generation + 1,
            ..Self::default()
        };
    }

    /// Requests `target`; returns the generation to load it under, or
    /// `None` when that target is already loading (the reload runs once it
    /// lands).
    pub fn request(&mut self, target: DiffTarget) -> Option<u64> {
        if self.in_flight.as_ref() == Some(&target) && self.target.as_ref() == Some(&target) {
            self.rerun = true;
            return None;
        }
        self.generation += 1;
        if self.rendered.as_ref() != Some(&target) {
            self.parsed = None;
            self.loading = true;
        }
        self.error = None;
        self.rerun = false;
        self.in_flight = Some(target.clone());
        self.target = Some(target);
        Some(self.generation)
    }

    /// The diff for `generation` arrived. Returns the target to load again
    /// when a reload was asked for while it ran.
    pub fn land(&mut self, generation: u64, result: Result<String, String>) -> Option<DiffTarget> {
        if generation != self.generation {
            return None;
        }
        let target = self.in_flight.take();
        self.loading = false;
        match result {
            Ok(text) => {
                let parsed = crate::domain::diff::parse_unified_diff(&text);
                let path = target.as_ref().map_or("", |t| t.path.as_str());
                self.tokens = crate::domain::diff::highlight_lines(&parsed, path);
                self.parsed = Some(parsed);
                self.rendered = target.clone();
                self.error = None;
            }
            Err(e) => {
                self.parsed = None;
                self.rendered = None;
                self.error = Some(e);
            }
        }
        if std::mem::take(&mut self.rerun) {
            target
        } else {
            None
        }
    }
}

/// Blocking: stage repo-relative `paths` (deleted files leave the index).
pub fn stage(root: &str, paths: &[String]) -> Result<(), String> {
    let repo = open_repo_at(root).map_err(|e| e.to_string())?;
    git_scm::stage_paths(&repo, paths).map_err(|e| e.to_string())
}

/// Blocking: reset repo-relative `paths` in the index to HEAD.
pub fn unstage(root: &str, paths: &[String]) -> Result<(), String> {
    use explorer_platform::git_index_reset::{head_tree, reset_index_paths};
    let repo = open_repo_at(root).map_err(|e| e.to_string())?;
    let tree = head_tree(&repo).map_err(|e| e.to_string())?;
    reset_index_paths(&repo, tree.as_ref(), paths).map_err(|e| e.to_string())
}

// ── Platform operations (`explorer_platform::git`, `git_actions`) ─────────
//
// Each runs on the platform runtime and resolves on any executor; the panel
// awaits it through `ui::mutations::tracked`.

fn platform<T: Send + 'static>(
    work: impl std::future::Future<Output = Result<T, explorer_platform::error::AppError>>
        + Send
        + 'static,
) -> impl std::future::Future<Output = Result<T, String>> + Send + 'static {
    let job = crate::model::platform::spawn(work);
    async move { job.await.map_err(|e| e.to_string()) }
}

/// `git_discard`: the shared safety rules (#1604-#1616) decide what may be
/// reverted or removed.
pub fn discard(
    root: String,
    paths: Vec<String>,
) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
    platform(explorer_platform::git::git_discard(root, paths, None))
}

/// `git_apply_patch`: one hunk to the index or the working tree.
pub fn apply_patch(
    root: String,
    patch: String,
    op: crate::domain::git::DiffOp,
) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
    use crate::domain::git::DiffOp;
    use explorer_platform::git::GitPatchAction;
    let action = match op {
        DiffOp::UnstageHunk | DiffOp::Unstage => GitPatchAction::Unstage,
        DiffOp::DiscardHunk | DiffOp::Discard => GitPatchAction::Discard,
        DiffOp::StageHunk | DiffOp::Stage => GitPatchAction::Stage,
    };
    platform(explorer_platform::git::git_apply_patch(root, patch, action))
}

/// `git_init` at `dir`; the new (or existing) repository root.
pub fn init(
    dir: String,
) -> impl std::future::Future<Output = Result<String, String>> + Send + 'static {
    platform(explorer_platform::git::git_init(dir))
}

/// `git_add_to_gitignore`: the anchored, escaped, idempotent entry (#1591);
/// the path as added, for the toast.
pub fn ignore(
    root: String,
    entry: String,
) -> impl std::future::Future<Output = Result<String, String>> + Send + 'static {
    platform(explorer_platform::git::git_add_to_gitignore(root, entry))
}

/// `git_archive_untracked`: into `.archive/<same path>`, which is ignored.
pub fn archive(
    root: String,
    paths: Vec<String>,
) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
    platform(explorer_platform::git::git_archive_untracked(root, paths))
}

/// `git_trash_untracked`: to the OS trash.
pub fn trash(
    root: String,
    paths: Vec<String>,
) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
    platform(explorer_platform::git::git_trash_untracked(root, paths))
}

/// The banner's Abort for the operation in progress.
pub fn abort(
    root: String,
    op: crate::domain::git::OpAbort,
) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
    use crate::domain::git::OpAbort;
    use explorer_platform::git_actions as a;
    let job: std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<(), explorer_platform::error::AppError>> + Send,
        >,
    > = match op {
        OpAbort::Merge => Box::pin(a::git_merge_abort(root)),
        OpAbort::Rebase => Box::pin(a::git_rebase_abort(root)),
        OpAbort::CherryPick => Box::pin(a::git_cherry_pick_abort(root)),
        OpAbort::Revert => Box::pin(a::git_revert_abort(root)),
    };
    platform(job)
}

/// The banner's Continue for a rebase whose conflicts are resolved.
pub fn rebase_continue(
    root: String,
) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
    platform(explorer_platform::git_actions::git_rebase_continue(root))
}

/// Blocking: commit (or amend) the index.
pub fn commit(root: &str, request: &CommitRequest) -> Result<git_scm::GitCommitResult, String> {
    let repo = open_repo_at(root).map_err(|e| e.to_string())?;
    git_scm::commit(&repo, &request.message, request.amend).map_err(|e| e.to_string())
}

#[cfg(test)]
mod peek_badge_tests {
    use super::*;

    fn snapshot(entries: &[(&str, GitStatusCode)]) -> BadgeSnapshot {
        BadgeSnapshot {
            repo_root: Some("/repo".into()),
            statuses: entries.iter().map(|(n, s)| (n.to_string(), *s)).collect(),
        }
    }

    fn cancelled(load: &PeekLoad) -> bool {
        load.cancelled.load(Ordering::Relaxed)
    }

    #[test]
    fn each_peek_folder_keeps_its_own_statuses() {
        let mut b = PeekBadges::default();
        let docs = b.request("/repo/docs").unwrap();
        let src = b.request("/repo/src").unwrap();
        let settled = b.settle(
            "/repo/src",
            src.ticket,
            Some(snapshot(&[("main.rs", GitStatusCode::Modified)])),
        );
        assert!(settled.applied && settled.again.is_none());
        assert_eq!(
            b.status("/repo/src", "main.rs"),
            Some(GitStatusCode::Modified)
        );
        assert_eq!(b.status("/repo/docs", "main.rs"), None, "per folder");
        assert!(
            b.settle("/repo/docs", docs.ticket, Some(snapshot(&[])))
                .applied
        );
        // A closed folder is forgotten, and a late load for it is refused.
        let late = b.request("/repo/src").unwrap();
        b.retain(|d| d != "/repo/src");
        assert!(!b.tracks("/repo/src"));
        assert!(
            !b.settle("/repo/src", late.ticket, Some(snapshot(&[])))
                .applied
        );
        assert_eq!(b.status("/repo/src", "main.rs"), None);
        assert_eq!(
            b.roots(),
            std::collections::HashSet::from(["/repo".to_string()])
        );
        b.clear();
        assert!(b.dirs().is_empty());
        assert!(b.roots().is_empty());
    }

    /// Polish #39: a request during a scan joins it and asks for exactly
    /// one more, run after it settles; the old statuses stay meanwhile.
    #[test]
    fn requests_during_a_scan_join_it_and_queue_one_more() {
        let mut b = PeekBadges::default();
        let first = b.request("/repo/docs").unwrap();
        assert!(b.request("/repo/docs").is_none());
        assert!(b.request("/repo/docs").is_none());
        assert!(!cancelled(&first), "a joined scan keeps running");
        let settled = b.settle(
            "/repo/docs",
            first.ticket,
            Some(snapshot(&[("a.md", GitStatusCode::Untracked)])),
        );
        assert!(settled.applied);
        let again = settled.again.expect("one follow-up scan");
        assert_eq!(
            b.status("/repo/docs", "a.md"),
            Some(GitStatusCode::Untracked)
        );
        // The follow-up is the only one, and the first ticket is spent.
        assert!(
            !b.settle("/repo/docs", first.ticket, Some(snapshot(&[])))
                .applied
        );
        let settled = b.settle(
            "/repo/docs",
            again.ticket,
            Some(snapshot(&[("a.md", GitStatusCode::Added)])),
        );
        assert!(settled.applied && settled.again.is_none());
        assert_eq!(b.status("/repo/docs", "a.md"), Some(GitStatusCode::Added));
    }

    /// A failed scan keeps the statuses shown and frees the folder for the
    /// next request (a stuck flight would swallow every later one).
    #[test]
    fn a_failed_scan_keeps_the_old_statuses_and_frees_the_folder() {
        let mut b = PeekBadges::default();
        let first = b.request("/r/d").unwrap();
        b.settle(
            "/r/d",
            first.ticket,
            Some(snapshot(&[("a", GitStatusCode::Added)])),
        );
        let failing = b.request("/r/d").unwrap();
        let settled = b.settle("/r/d", failing.ticket, None);
        assert!(!settled.applied && settled.again.is_none());
        assert_eq!(b.status("/r/d", "a"), Some(GitStatusCode::Added));
        assert!(b.request("/r/d").is_some());
    }

    /// Polish #39: closing a folder, or turning indicators off, cancels
    /// its scan rather than letting it run to the end.
    #[test]
    fn closing_a_folder_cancels_its_scan() {
        let mut b = PeekBadges::default();
        let open = b.request("/r/open").unwrap();
        let closed = b.request("/r/closed").unwrap();
        b.retain(|d| d == "/r/open");
        assert!(cancelled(&closed));
        assert!(!cancelled(&open));
        b.clear();
        assert!(cancelled(&open));
    }

    /// Review finding: closing a folder dropped its tickets, so after a
    /// reopen the new load reused ticket 1; the load still in flight from
    /// before the close was accepted and the fresh one refused.
    #[test]
    fn a_load_from_before_a_close_never_passes_for_the_reopened_folders() {
        let mut b = PeekBadges::default();
        let old = b.request("/r/d").unwrap();
        b.retain(|_| false);
        let new = b.request("/r/d").unwrap();
        assert_ne!(old.ticket, new.ticket);
        assert!(
            !b.settle(
                "/r/d",
                old.ticket,
                Some(snapshot(&[("a", GitStatusCode::Modified)]))
            )
            .applied
        );
        assert!(
            b.settle(
                "/r/d",
                new.ticket,
                Some(snapshot(&[("a", GitStatusCode::Added)]))
            )
            .applied
        );
        assert_eq!(b.status("/r/d", "a"), Some(GitStatusCode::Added));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::wire;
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
        String::from_utf8(out.stdout).unwrap()
    }

    /// repo/{tracked.txt, sub/inner.txt, clean.txt} committed.
    fn repo() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::domain::wire::canonicalize(dir.path()).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        fs::create_dir(root.join("sub")).unwrap();
        for (p, c) in [
            ("tracked.txt", "v1\n"),
            ("sub/inner.txt", "v1\n"),
            ("clean.txt", "c\n"),
        ] {
            fs::write(root.join(p), c).unwrap();
        }
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "init"]);
        (dir, root)
    }

    /// `p` as git spells a repository root: forward slashes on every OS.
    fn w(p: &Path) -> String {
        wire::to_wire(p).replace('\\', "/")
    }

    #[test]
    fn badges_report_statuses_and_roll_folders_up() {
        let (_d, root) = repo();
        fs::write(root.join("tracked.txt"), "v2\n").unwrap();
        fs::write(root.join("new.txt"), "n\n").unwrap();
        fs::write(root.join("sub/inner.txt"), "v2\n").unwrap();
        let snap = load_badges(&w(&root), &AtomicBool::new(false)).unwrap();
        assert_eq!(snap.repo_root.as_deref(), Some(w(&root).as_str()));
        assert_eq!(
            snap.statuses.get("tracked.txt"),
            Some(&GitStatusCode::Modified)
        );
        assert_eq!(
            snap.statuses.get("new.txt"),
            Some(&GitStatusCode::Untracked)
        );
        assert_eq!(
            snap.statuses.get("sub"),
            Some(&GitStatusCode::Modified),
            "roll-up"
        );
        assert_eq!(snap.statuses.get("clean.txt"), None);
    }

    /// A same-size edit made in the same second as the index write must stay
    /// "modified" for git's CLI after the app stages another file. libgit2
    /// judges racily clean entries to the nanosecond, while git (built
    /// without `USE_NSEC`, the default) compares whole seconds: an entry a few
    /// milliseconds older than the index it was read from is not smudged, and
    /// once the rewritten index is a second newer, `git status` trusts the
    /// stale stat data and reports the edited file clean. That is what made
    /// `ui_git::enter_commits_the_staged_changes_with_the_message` flaky
    /// (`docs/lessons/2022-gpui-libgit2-racy-index.md`). The timestamps are
    /// set explicitly, so the race is reproduced every run; ctime cannot be
    /// set, so the repository ignores it (`core.trustctime=false`), as the
    /// real race does by happening within one second.
    #[test]
    #[ignore = "needs the shared explorer-platform fix: git_index_lock must give libgit2 a whole-second index stamp"]
    fn staging_keeps_a_same_second_same_size_edit_modified_for_git() {
        use std::time::{Duration, SystemTime};
        let (_d, root) = repo();
        git(&root, &["config", "core.trustctime", "false"]);
        let at = |secs: u64, nanos: u32| SystemTime::UNIX_EPOCH + Duration::new(secs, nanos);
        let set_mtime = |path: &Path, t: SystemTime| {
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(t)
                .unwrap();
        };
        // `--no-optional-locks` throughout: a plain `git status` refreshes
        // and rewrites the index itself, smudging the entry the git way.
        // An hour ago, so the app's write lands in a later second.
        let base = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 3600;
        let inner = root.join("sub/inner.txt");
        set_mtime(&inner, at(base, 100));
        git(&root, &["add", "sub/inner.txt"]);
        // The index was written 100ns after the entry's mtime, and the file
        // was then rewritten (same size) within that same second.
        set_mtime(&root.join(".git/index"), at(base, 300));
        fs::write(&inner, "v2\n").unwrap();
        set_mtime(&inner, at(base, 200));
        assert_eq!(
            git(
                &root,
                &["--no-optional-locks", "status", "--porcelain", "sub"]
            ),
            " M sub/inner.txt\n",
            "git sees the racy entry before the app writes the index"
        );
        fs::write(root.join("tracked.txt"), "v2\n").unwrap();
        stage(&w(&root), &["tracked.txt".into()]).unwrap();
        assert_eq!(
            git(
                &root,
                &["--no-optional-locks", "status", "--porcelain", "sub"]
            ),
            " M sub/inner.txt\n",
            "staging another file must not hide the edit from git"
        );
        let snap = load_badges(&w(&root), &AtomicBool::new(false)).unwrap();
        assert_eq!(snap.statuses.get("sub"), Some(&GitStatusCode::Modified));
    }

    #[test]
    fn badges_outside_a_repo_are_empty() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "x").unwrap();
        let snap = load_badges(&w(dir.path()), &AtomicBool::new(false)).unwrap();
        assert_eq!(snap, BadgeSnapshot::default());
    }

    #[test]
    fn a_cancelled_badge_load_is_an_error_not_a_classification() {
        let (_d, root) = repo();
        assert!(load_badges(&w(&root), &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn stale_badge_loads_never_land() {
        let mut badges = GitBadges::default();
        let first = badges.request("/a");
        let second = badges.request("/b");
        let snap = |name: &str| BadgeSnapshot {
            repo_root: Some("/r".into()),
            statuses: [(name.to_string(), GitStatusCode::Modified)].into(),
        };
        assert!(!badges.apply(first, snap("from-a")), "superseded");
        assert_eq!(badges.status("/b", "from-a"), None);
        assert!(badges.apply(second, snap("from-b")));
        assert_eq!(badges.status("/b", "from-b"), Some(GitStatusCode::Modified));
        assert!(!badges.apply(second, snap("again")), "applied once");
        // A new folder drops the old statuses before its own load lands.
        badges.request("/c");
        assert_eq!(badges.status("/c", "from-b"), None);
        let t = badges.request("/c");
        badges.clear();
        assert!(
            !badges.apply(t, snap("late")),
            "clearing refuses loads in flight"
        );
    }

    /// `1d76df8bd`: a status load (a watcher refresh) still running for the
    /// folder left behind never overwrites the panel of the folder the
    /// pane moved to, in either order of arrival.
    #[test]
    fn a_stale_scm_load_never_overwrites_the_next_folders_panel() {
        let (_a, a) = repo();
        let (_b, b) = repo();
        let mut scm = ScmState::default();
        let from_a = scm.request(&w(&a));
        let from_b = scm.request(&w(&b));
        assert!(!scm.apply(from_a, load_scm(&w(&a))), "superseded");
        assert!(scm.summary().is_none(), "the old repo's rows never show");
        assert!(scm.apply(from_b, load_scm(&w(&b))));
        let root = |scm: &ScmState| scm.summary().and_then(|s| s.repo_root.clone());
        assert_eq!(root(&scm), Some(w(&b)));
        // A refresh of b in flight when the pane goes back to a.
        let refresh_b = scm.request(&w(&b));
        let back_to_a = scm.request(&w(&a));
        assert!(scm.apply(back_to_a, load_scm(&w(&a))));
        assert!(!scm.apply(refresh_b, load_scm(&w(&b))), "late refresh");
        assert_eq!(root(&scm), Some(w(&a)));
    }

    #[test]
    fn concurrent_index_writers_all_succeed() {
        // Two panes (or a panel reopened mid-operation) writing one index at
        // once: the platform queues in-process writers per repository
        // (`git_index_lock`), so neither loses to "index is locked".
        let (_d, root) = repo();
        let root = w(&root);
        let names: Vec<String> = (0..6).map(|i| format!("f{i}.txt")).collect();
        for n in &names {
            fs::write(wire::native(&root).join(n), n).unwrap();
        }
        let failures: Vec<String> = std::thread::scope(|s| {
            let handles: Vec<_> = names
                .iter()
                .map(|n| {
                    let root = &root;
                    s.spawn(move || {
                        let paths = [n.clone()];
                        (0..15)
                            .flat_map(|_| [stage(root, &paths), unstage(root, &paths)])
                            .filter_map(Result::err)
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().unwrap())
                .collect()
        });
        assert_eq!(failures, Vec::<String>::new());
    }

    #[test]
    fn badges_never_label_the_listing_of_another_folder() {
        // Navigating /a -> /b: b's git status can land before b's listing,
        // while a's rows are still the ones on screen.
        let mut badges = GitBadges::default();
        let t = badges.request("/b");
        let snap = BadgeSnapshot {
            repo_root: Some("/r".into()),
            statuses: [("src".to_string(), GitStatusCode::Modified)].into(),
        };
        assert!(badges.apply(t, snap));
        assert_eq!(badges.status("/a", "src"), None, "a's own `src`");
        assert_eq!(badges.status("/b", "src"), Some(GitStatusCode::Modified));
    }

    #[test]
    fn scm_rows_are_scoped_to_the_browsed_subfolder() {
        let (_d, root) = repo();
        fs::write(root.join("tracked.txt"), "v2\n").unwrap();
        fs::write(root.join("sub/inner.txt"), "v2\n").unwrap();
        fs::write(root.join("sub/fresh.txt"), "f\n").unwrap();
        let mut st = ScmState::default();
        let t = st.request(&w(&root.join("sub")));
        assert!(st.pending());
        assert!(st.apply(t, load_scm(&w(&root.join("sub")))));
        let paths =
            |s: Section| -> Vec<String> { st.rows(s).iter().map(|r| r.path.clone()).collect() };
        assert_eq!(paths(Section::Changes), ["sub/inner.txt"]);
        assert_eq!(paths(Section::Untracked), ["sub/fresh.txt"]);
        assert_eq!(
            st.summary().unwrap().changes.len(),
            2,
            "the summary stays repo-wide"
        );
        assert_eq!(st.repo_root(), Some(w(&root).as_str()));
    }

    #[test]
    fn scm_outside_a_repo_is_not_a_repo() {
        let dir = tempfile::tempdir().unwrap();
        let snap = load_scm(&w(dir.path())).unwrap();
        assert!(!snap.summary.is_repo);
    }

    #[test]
    fn stage_unstage_and_commit_change_the_real_repository() {
        let (_d, root) = repo();
        let r = w(&root);
        fs::write(root.join("tracked.txt"), "v2\n").unwrap();
        fs::write(root.join("new.txt"), "n\n").unwrap();
        stage(&r, &["tracked.txt".into(), "new.txt".into()]).unwrap();
        assert_eq!(
            git(&root, &["diff", "--cached", "--name-only"]),
            "new.txt\ntracked.txt\n"
        );
        unstage(&r, &["new.txt".into()]).unwrap();
        assert_eq!(
            git(&root, &["diff", "--cached", "--name-only"]),
            "tracked.txt\n"
        );
        let req = CommitRequest {
            message: "edit tracked".into(),
            amend: false,
        };
        let done = commit(&r, &req).unwrap();
        assert_eq!(done.summary, "edit tracked");
        assert_eq!(git(&root, &["log", "-1", "--format=%s"]), "edit tracked\n");
        assert_eq!(git(&root, &["status", "--porcelain"]), "?? new.txt\n");
        // A path outside the repository is refused, not resolved.
        assert!(stage(&r, &["../escape.txt".into()]).is_err());
    }

    #[test]
    fn scm_state_keeps_rows_within_a_repo_and_drops_them_across_repos() {
        let (_d, root) = repo();
        fs::write(root.join("tracked.txt"), "v2\n").unwrap();
        let mut st = ScmState::default();
        let t = st.request(&w(&root));
        st.apply(t, load_scm(&w(&root)));
        st.request(&w(&root.join("sub")));
        assert!(!st.pending(), "same repo: no loading flash");
        let other = tempfile::tempdir().unwrap();
        let t = st.request(&w(other.path()));
        assert!(
            st.pending(),
            "another folder outside the repo shows nothing stale"
        );
        let stale = st.request(&w(&root));
        assert!(!st.apply(t, load_scm(&w(other.path()))), "superseded");
        assert!(st.apply(stale, load_scm(&w(&root))));
        assert!(st.expanded(Section::Staged));
        st.toggle_section(Section::Staged);
        assert!(!st.expanded(Section::Staged));
    }

    #[test]
    fn a_reload_in_flight_is_coalesced_and_never_starved() {
        let t = DiffTarget {
            root: "/r".into(),
            path: "a.txt".into(),
            staged: false,
            commit: None,
        };
        let mut d = WorkingDiff::default();
        let first = d.request(t.clone()).unwrap();
        assert!(d.loading);
        // Refreshes rain on the slow diff: none supersedes it.
        assert_eq!(d.request(t.clone()), None);
        assert_eq!(d.request(t.clone()), None);
        let again = d.land(first, Ok("@@ -1 +1 @@\n-a\n+b\n".into()));
        assert_eq!(
            again,
            Some(t.clone()),
            "one rerun for what happened meanwhile"
        );
        assert!(d.parsed.is_some());
        // Re-checking what is shown keeps it on screen.
        let second = d.request(t.clone()).unwrap();
        assert!(!d.loading && d.parsed.is_some());
        // A different target blanks at once, and the old answer cannot land.
        let other = DiffTarget {
            staged: true,
            ..t.clone()
        };
        let third = d.request(other).unwrap();
        assert!(d.parsed.is_none() && d.loading);
        assert_eq!(d.land(second, Ok("@@ -1 +1 @@\n-x\n+y\n".into())), None);
        assert!(d.parsed.is_none(), "superseded");
        d.land(third, Err("boom".into()));
        assert_eq!(d.error.as_deref(), Some("boom"));
        d.clear();
        assert!(d.target().is_none() && d.error.is_none());
    }
}

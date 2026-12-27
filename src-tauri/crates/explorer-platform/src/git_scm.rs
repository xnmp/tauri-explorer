//! Repository status for the Source Control panel, plus the index and commit
//! mutations it offers (#53). Shell-agnostic (#2022): the Tauri commands in
//! `git.rs` run these under `spawn_blocking`, and the GPUI shell calls them
//! from its background executor.

use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

use git2::{DiffOptions, Repository, Signature, Status, StatusOptions};
use serde::Serialize;

use crate::error::AppError;
use crate::git_common::{to_app_err, workdir_key};

/// Single-letter status code matching git porcelain conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum GitStatusCode {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    Ignored,
    Conflicted,
    TypeChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitFileEntry {
    /// Repo-relative path (POSIX slashes).
    pub path: String,
    /// Original path for renames / copies.
    pub old_path: Option<String>,
    pub status: GitStatusCode,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitStatusSummary {
    pub is_repo: bool,
    pub repo_root: Option<String>,
    pub branch: Option<String>,
    pub detached: bool,
    pub staged: Vec<GitFileEntry>,
    pub changes: Vec<GitFileEntry>,
    pub untracked: Vec<GitFileEntry>,
    pub merge: Vec<GitFileEntry>,
    /// In-progress repo operation, from git2 `repo.state()`. One of
    /// `clean` | `merge` | `rebase` | `cherry_pick` | `revert`. Drives the
    /// SCM panel's in-progress banner (abort / continue). Operations we don't
    /// offer a workflow for (bisect, apply-mailbox, …) collapse to `clean`.
    pub op_state: String,
}

/// Repository identity and the caller's filesystem-resolved location within it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitDirectoryScope {
    pub repo_root: String,
    /// POSIX-separated repository-relative directory; empty at the root.
    pub relative_directory: String,
}

impl Default for GitStatusSummary {
    fn default() -> Self {
        GitStatusSummary {
            is_repo: false,
            repo_root: None,
            branch: None,
            detached: false,
            staged: Vec::new(),
            changes: Vec::new(),
            untracked: Vec::new(),
            merge: Vec::new(),
            op_state: "clean".to_string(),
        }
    }
}

/// Map git2's repository state to the SCM banner's operation vocabulary.
/// Only operations we expose abort/continue for get a distinct value;
/// everything else (clean, bisect, apply-mailbox) reports `clean`.
fn repo_op_state(repo: &Repository) -> &'static str {
    use git2::RepositoryState as S;
    match repo.state() {
        S::Merge => "merge",
        S::Revert | S::RevertSequence => "revert",
        S::CherryPick | S::CherryPickSequence => "cherry_pick",
        S::Rebase | S::RebaseInteractive | S::RebaseMerge => "rebase",
        _ => "clean",
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GitCommitResult {
    pub commit_id: String,
    pub summary: String,
}

fn status_code(flags: Status) -> Option<GitStatusCode> {
    use GitStatusCode as C;

    if flags.is_conflicted() {
        return Some(C::Conflicted);
    }
    if flags.contains(Status::INDEX_NEW) || flags.contains(Status::WT_NEW) {
        if flags.contains(Status::WT_NEW)
            && !flags.intersects(Status::INDEX_NEW | Status::INDEX_MODIFIED | Status::INDEX_DELETED)
        {
            return Some(C::Untracked);
        }
        return Some(C::Added);
    }
    if flags.intersects(Status::INDEX_DELETED | Status::WT_DELETED) {
        return Some(C::Deleted);
    }
    if flags.intersects(Status::INDEX_RENAMED | Status::WT_RENAMED) {
        return Some(C::Renamed);
    }
    if flags.intersects(Status::INDEX_TYPECHANGE | Status::WT_TYPECHANGE) {
        return Some(C::TypeChange);
    }
    if flags.intersects(Status::INDEX_MODIFIED | Status::WT_MODIFIED) {
        return Some(C::Modified);
    }
    if flags.contains(Status::IGNORED) {
        return Some(C::Ignored);
    }
    None
}

#[derive(Default)]
struct Classified {
    staged: Option<GitFileEntry>,
    worktree: Option<GitFileEntry>,
    untracked: Option<GitFileEntry>,
    merge: Option<GitFileEntry>,
}

/// Whether the index entry at `path` is an intent-to-add placeholder
/// (`git add -N`). libgit2's status has no notion of one and reports it as a
/// staged addition plus a worktree modification.
fn is_intent_to_add(index: &git2::Index, path: &str) -> bool {
    // `path` is a wire spelling; the index is keyed by native bytes (#1592).
    let Ok(native) = crate::wire_path::decode(path) else {
        return false;
    };
    index
        .get_path(&native, 0)
        .is_some_and(|e| e.flags_extended & git2::IndexEntryExtendedFlag::INTENT_TO_ADD.bits() != 0)
}

/// Whether `git status` pairs staged renames in this repository:
/// `status.renames`, falling back to `diff.renames`, default on. `copies`
/// enables rename detection too (libgit2's status cannot report copies).
fn status_detects_renames(repo: &Repository) -> bool {
    let Ok(config) = repo.config() else {
        return true;
    };
    for key in ["status.renames", "diff.renames"] {
        let Ok(entry) = config.get_entry(key) else {
            continue;
        };
        // A bare `renames` key (no `= value`) is boolean true in git.
        if !entry.has_value() {
            return true;
        }
        let value = String::from_utf8_lossy(entry.value_bytes())
            .trim()
            .to_ascii_lowercase();
        if value == "copies" || value == "copy" {
            return true;
        }
        return git2::Config::parse_bool(value).unwrap_or(true);
    }
    true
}

/// A libgit2 repo-relative path as a `/`-separated wire spelling (#1592).
fn repo_relative(path: &Path) -> String {
    slash_separators(&crate::wire_path::encode_path(path))
}

/// `\` separates components only on Windows; on Unix it is an ordinary name
/// character that must survive to match the listed path.
fn slash_separators(text: &str) -> String {
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.to_owned()
    }
}

/// Classify one libgit2 status entry into SCM rows the way `git status`
/// does, so the native path and the WSL porcelain-v2 path agree (#1619).
/// `index` must be supplied for entries flagged `INDEX_NEW`.
fn classify(entry: &git2::StatusEntry<'_>, index: Option<&git2::Index>) -> Classified {
    let flags = entry.status();
    let mut out = Classified::default();

    if flags.is_conflicted() {
        let path = entry
            .index_to_workdir()
            .and_then(|d| d.new_file().path())
            .or_else(|| entry.head_to_index().and_then(|d| d.new_file().path()))
            .map(repo_relative)
            .or_else(|| {
                Some(slash_separators(&crate::wire_path::encode_bytes(
                    entry.path_bytes(),
                )))
                .filter(|path| !path.is_empty())
            });
        if let Some(path) = path {
            out.merge = Some(GitFileEntry {
                path,
                old_path: None,
                status: GitStatusCode::Conflicted,
            });
        }
        return out;
    }

    let index_flags = Status::INDEX_NEW
        | Status::INDEX_MODIFIED
        | Status::INDEX_DELETED
        | Status::INDEX_RENAMED
        | Status::INDEX_TYPECHANGE;

    // Intent-to-add (`git add -N`): git lists it as an unstaged addition (or
    // an unstaged deletion once the file is gone) with nothing staged —
    // porcelain v2 `.A` / `.D`. Its index entry is a placeholder, not content.
    if flags.contains(Status::INDEX_NEW) {
        // `path()` fails for a non-UTF-8 name; the bytes always exist (#1592).
        let p = crate::wire_path::encode_bytes(entry.path_bytes());
        if let Some(index) = index {
            if is_intent_to_add(index, &p) {
                let status = if flags.contains(Status::WT_DELETED) {
                    GitStatusCode::Deleted
                } else {
                    GitStatusCode::Added
                };
                out.worktree = Some(GitFileEntry {
                    path: slash_separators(&p),
                    old_path: None,
                    status,
                });
                return out;
            }
        }
    }

    // Untracked: the working tree has a file the index does not. Usually the
    // index has nothing for the path at all; after `git rm --cached` it holds
    // a staged deletion as well, and git lists both rows (`D.` and `?`).
    if flags.contains(Status::WT_NEW) {
        let p = crate::wire_path::encode_bytes(entry.path_bytes());
        if !p.is_empty() {
            out.untracked = Some(GitFileEntry {
                path: slash_separators(&p),
                old_path: None,
                status: GitStatusCode::Untracked,
            });
        }
        if !flags.intersects(index_flags) {
            return out;
        }
    }

    // Staged side (HEAD → index)
    if flags.intersects(index_flags) {
        let code = status_code(flags & index_flags).unwrap_or(GitStatusCode::Modified);
        if let Some(delta) = entry.head_to_index() {
            let new_path = delta.new_file().path().map(repo_relative);
            let old_path = delta.old_file().path().map(repo_relative);
            if let Some(path) = new_path.clone().or(old_path.clone()) {
                let old_path = match (old_path, &new_path) {
                    (Some(op), Some(np)) if op == *np => None,
                    (Some(op), _) => Some(op),
                    _ => None,
                };
                out.staged = Some(GitFileEntry {
                    path,
                    old_path,
                    status: code,
                });
            }
        }
    }

    let wt_flags =
        Status::WT_MODIFIED | Status::WT_DELETED | Status::WT_RENAMED | Status::WT_TYPECHANGE;

    // Worktree side (index → workdir)
    if flags.intersects(wt_flags) {
        let code = status_code(flags & wt_flags).unwrap_or(GitStatusCode::Modified);
        if let Some(delta) = entry.index_to_workdir() {
            let new_path = delta.new_file().path().map(repo_relative);
            let old_path = delta.old_file().path().map(repo_relative);
            if let Some(path) = new_path.clone().or(old_path.clone()) {
                let old_path = match (old_path, &new_path) {
                    (Some(op), Some(np)) if op == *np => None,
                    (Some(op), _) => Some(op),
                    _ => None,
                };
                out.worktree = Some(GitFileEntry {
                    path,
                    old_path,
                    status: code,
                });
            }
        }
    }

    out
}

/// Whether to hide status entries that have nothing to show.
///
/// On Windows, libgit2's status and diff disagree about the same file, and the
/// panel ends up listing rows the user can click into an empty diff ("No
/// changes to display"). Two ways this happens, both confirmed against real
/// repos:
///
/// - **exec bit** (#392): Windows can't read it — least of all over a
///   `\\wsl.localhost` UNC path — so a repo created under Linux
///   (`core.filemode = true`) reports every `100755` file as modified.
/// - **line endings** (#395): a CRLF working tree against LF blobs is listed
///   as modified by status, while the diff applies the line-ending filter and
///   comes back empty. Windows `git` itself reports the repo clean.
///
/// In both cases the honest answer is that nothing changed. A row that opens
/// onto an empty diff is strictly worse than no row, so drop it. Off Windows
/// none of this applies (a chmod there IS a real change) and the check — which
/// costs two extra diffs — is skipped entirely.
pub fn hides_empty_diffs() -> bool {
    cfg!(windows)
}

/// Of `candidates` (repo-relative paths flagged modified/typechange), the ones
/// that still show up in an actual diff. Returns the surviving
/// `(staged, worktree)` paths; anything absent has an empty diff and is,
/// as far as the user can act on it, unchanged.
fn content_changed(
    repo: &Repository,
    candidates: &[String],
) -> Result<(HashSet<String>, HashSet<String>), AppError> {
    // A delta is NOT enough: libgit2 reports a delta for a CRLF-vs-LF file
    // whose patch, once the line-ending filter has run, has no hunks at all
    // (#395) — that delta is precisely the dead-end row we're trying to drop.
    // Keep a path only if it has something displayable: at least one hunk, or
    // a binary change (which the preview renders as "Binary file changed").
    let displayable_paths = |diff: git2::Diff<'_>| {
        let mut out = HashSet::new();
        for (i, delta) in diff.deltas().enumerate() {
            let Some(path) = delta
                .new_file()
                .path()
                .or_else(|| delta.old_file().path())
                .map(repo_relative)
            else {
                continue;
            };
            let has_hunks = matches!(
                git2::Patch::from_diff(&diff, i),
                Ok(Some(ref p)) if p.num_hunks() > 0
            );
            if has_hunks || delta.flags().is_binary() {
                out.insert(path);
            }
        }
        out
    };

    // Pathspec-limited so the extra diffs cost work proportional to the number
    // of changed files, not to the size of the tree.
    let mut opts = DiffOptions::new();
    opts.ignore_filemode(true);
    for c in candidates {
        opts.pathspec(crate::wire_path::decode_bytes(c)?.into_owned())
            .map_err(to_app_err)?;
    }
    opts.update_index(false);
    // Candidates are literal file names from the status list (#1589).
    opts.disable_pathspec_match(true);

    let head_tree = match repo.head() {
        Ok(h) => Some(h.peel_to_tree().map_err(to_app_err)?),
        Err(e) if e.code() == git2::ErrorCode::UnbornBranch => None,
        Err(e) => return Err(to_app_err(e)),
    };
    let staged = displayable_paths(
        repo.diff_tree_to_index(head_tree.as_ref(), None, Some(&mut opts))
            .map_err(to_app_err)?,
    );
    let worktree = displayable_paths(
        repo.diff_index_to_workdir(None, Some(&mut opts))
            .map_err(to_app_err)?,
    );
    Ok((staged, worktree))
}

/// A status entry that could turn out to have an empty diff. A delete, a
/// rename or an add always has something to show.
fn may_have_empty_diff(entry: &GitFileEntry) -> bool {
    matches!(
        entry.status,
        GitStatusCode::Modified | GitStatusCode::TypeChange
    )
}

// pub: exercised directly by the `git_status` criterion bench
// (src-tauri/benches/git_status.rs).
pub fn collect_status(repo: &Repository) -> Result<GitStatusSummary, AppError> {
    collect_status_inner(repo, hides_empty_diffs())
}

/// [`collect_status`] with the empty-diff policy chosen by the caller (tests
/// exercise the Windows policy on every platform).
pub fn collect_status_inner(
    repo: &Repository,
    hide_empty_diffs: bool,
) -> Result<GitStatusSummary, AppError> {
    repo.workdir()
        .ok_or_else(|| AppError::Other("git: bare repository has no working tree".into()))?;

    let mut opts = StatusOptions::new();
    opts.include_untracked(true)
        .recurse_untracked_dirs(true)
        // Staged rename pairing follows the repository config, as `git
        // status` (and so the WSL delegation) does (#1619).
        .renames_head_to_index(status_detects_renames(repo))
        // No worktree rename pairing (#1605): `git status` does not pair an
        // unstaged delete with an untracked file either, and a merged row has
        // no correct action. Discarding "new.txt (renamed from old.txt)" sent
        // only `new.txt`, which deleted the file and its edits while
        // `old.txt` stayed deleted. As separate rows, each action does what
        // its row says: Discard restores `old.txt`, Remove deletes `new.txt`.
        .renames_index_to_workdir(false)
        .include_ignored(false)
        // Looking writes nothing: libgit2 2.0 would save fresh file times in
        // the index, which the watcher takes for a change, and hold its lock
        // while the user's own git may want it.
        .update_index(false);

    let statuses_start = Instant::now();
    let statuses = repo.statuses(Some(&mut opts)).map_err(to_app_err)?;
    let statuses_ms = statuses_start.elapsed().as_millis();
    let root_desc = workdir_key(repo).unwrap_or_default();
    log::info!(
        "gitstat: libgit2 statuses for {root_desc}: {} entries in {statuses_ms}ms",
        statuses.len()
    );

    let mut summary = GitStatusSummary {
        is_repo: true,
        repo_root: workdir_key(repo),
        branch: None,
        detached: false,
        op_state: repo_op_state(repo).to_string(),
        ..Default::default()
    };

    match repo.head() {
        Ok(head) => {
            if head.is_branch() {
                summary.branch = head.shorthand().ok().map(str::to_string);
            } else {
                summary.detached = true;
                summary.branch = head.target().map(|oid| format!("{:.7}", oid));
            }
        }
        Err(e) if e.code() == git2::ErrorCode::UnbornBranch => {
            // Freshly init'd repo: no HEAD yet.
            summary.branch = Some("main".into());
        }
        Err(e) => return Err(to_app_err(e)),
    }

    // Intent-to-add detection reads the index, loaded only once some entry
    // is new to it; `statuses()` has just refreshed it from disk.
    let mut index: Option<git2::Index> = None;
    for entry in statuses.iter() {
        if index.is_none() && entry.status().contains(Status::INDEX_NEW) {
            index = Some(repo.index().map_err(to_app_err)?);
        }
        let c = classify(&entry, index.as_ref());
        if let Some(m) = c.merge {
            summary.merge.push(m);
            continue;
        }
        if let Some(u) = c.untracked {
            summary.untracked.push(u);
        }
        if let Some(s) = c.staged {
            summary.staged.push(s);
        }
        if let Some(w) = c.worktree {
            summary.changes.push(w);
        }
    }

    if hide_empty_diffs {
        let candidates: Vec<String> = summary
            .staged
            .iter()
            .chain(summary.changes.iter())
            .filter(|e| may_have_empty_diff(e))
            .map(|e| e.path.clone())
            .collect();
        if !candidates.is_empty() {
            let (staged_keep, worktree_keep) = content_changed(repo, &candidates)?;
            summary
                .staged
                .retain(|e| !may_have_empty_diff(e) || staged_keep.contains(&e.path));
            summary
                .changes
                .retain(|e| !may_have_empty_diff(e) || worktree_keep.contains(&e.path));
        }
    }

    Ok(summary)
}

/// The summary of a folder outside any repository.
pub fn map_non_repo() -> GitStatusSummary {
    GitStatusSummary {
        is_repo: false,
        repo_root: None,
        branch: None,
        detached: false,
        staged: Vec::new(),
        changes: Vec::new(),
        untracked: Vec::new(),
        merge: Vec::new(),
        op_state: "clean".to_string(),
    }
}

/// Stage `paths` (repo-relative wire spellings): add what exists in the work
/// tree, remove what does not, under one `index.lock`.
pub fn stage_paths(repo: &Repository, paths: &[String]) -> Result<(), AppError> {
    stage_paths_with(repo, paths, || {})
}

/// `before_write` runs after the index is updated in memory, before it is
/// written: tests run a concurrent `git add` there (#1617).
pub fn stage_paths_with(
    repo: &Repository,
    paths: &[String],
    before_write: impl FnOnce(),
) -> Result<(), AppError> {
    let workdir = repo
        .workdir()
        .ok_or_else(|| AppError::Other("git: bare repository has no working tree".into()))?;
    // Decode every path before any effect (#1592).
    let paths = paths
        .iter()
        .map(|p| crate::wire_path::decode(p))
        .collect::<Result<Vec<_>, _>>()?;
    // Read, update and write under one `index.lock` (#1617), with the
    // repository's own case handling as `Repository::index()` gives it.
    crate::git_index_lock::with_locked_index_hooked(
        repo,
        crate::git_index_lock::IndexCase::Repository,
        |index| {
            for p in &paths {
                let pp: &Path = p;
                // Deleted files: remove from index. Others: add.
                let abs = workdir.join(pp);
                // `symlink_metadata`: a dangling symlink is a real entry to stage.
                if abs.symlink_metadata().is_ok() {
                    index.add_path(pp).map_err(to_app_err)?;
                } else {
                    index.remove_path(pp).map_err(to_app_err)?;
                }
            }
            Ok(((), crate::git_index_lock::IndexUpdate::Write))
        },
        before_write,
    )
}

/// Commit the index to HEAD (or amend HEAD's commit). Refuses an unmerged
/// index and, unless amending, an index identical to HEAD's tree. An empty
/// `message` while amending keeps the amended commit's message.
pub fn commit(repo: &Repository, message: &str, amend: bool) -> Result<GitCommitResult, AppError> {
    let sig = match repo.signature() {
        Ok(s) => s,
        Err(_) => Signature::now("tauri-explorer", "noreply@example.com").map_err(to_app_err)?,
    };

    let mut index = repo.index().map_err(to_app_err)?;

    // Guard unresolved merge conflicts up front with a clear message,
    // rather than letting `write_tree` fail with a raw GIT_EUNMERGED. git
    // itself refuses to commit while any path is unmerged.
    if index.has_conflicts() {
        let n = index.conflicts().map(|c| c.count()).unwrap_or(0);
        return Err(AppError::Other(format!(
            "resolve {} conflicted file(s) before committing",
            n.max(1)
        )));
    }

    let tree_oid = index.write_tree().map_err(to_app_err)?;
    let tree = repo.find_tree(tree_oid).map_err(to_app_err)?;

    let head = match repo.head() {
        Ok(h) => Some(h),
        Err(e) if e.code() == git2::ErrorCode::UnbornBranch => None,
        Err(e) => return Err(to_app_err(e)),
    };

    let parent_commit = match head.as_ref() {
        Some(h) => Some(h.peel_to_commit().map_err(to_app_err)?),
        None => None,
    };

    // Nothing-staged guard (#466): committing an index identical to HEAD's
    // tree (or an empty tree on an unborn branch) would fabricate a
    // spurious empty commit. git itself refuses this without --allow-empty,
    // and the mock backend already throws "nothing to commit"; a real
    // commit must reject it too rather than silently advancing HEAD. Amend
    // is exempt — amending with nothing newly staged (message-only, or
    // --no-edit) is a legitimate operation.
    if !amend {
        let nothing_staged = match parent_commit.as_ref() {
            Some(parent) => tree_oid == parent.tree_id(),
            None => tree.is_empty(),
        };
        if nothing_staged {
            return Err(AppError::Other(
                "nothing to commit — stage some changes first".into(),
            ));
        }
    }

    let oid = if amend {
        let parent = parent_commit.ok_or_else(|| AppError::Other("nothing to amend".into()))?;
        let msg = if message.trim().is_empty() {
            parent.message().unwrap_or("").to_string()
        } else {
            message.to_string()
        };
        parent
            .amend(
                Some("HEAD"),
                // Keep the original author; only the committer changes.
                None,
                Some(&sig),
                None,
                Some(&msg),
                Some(&tree),
            )
            .map_err(to_app_err)?
    } else {
        let parents: Vec<&git2::Commit<'_>> =
            parent_commit.as_ref().map(|p| vec![p]).unwrap_or_default();
        repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents)
            .map_err(to_app_err)?
    };

    let commit = repo.find_commit(oid).map_err(to_app_err)?;
    Ok(GitCommitResult {
        commit_id: oid.to_string(),
        summary: commit.summary().ok().flatten().unwrap_or("").to_string(),
    })
}

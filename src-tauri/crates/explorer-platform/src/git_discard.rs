//! Working-tree discard for the SCM panel (`git_discard`).
//!
//! A tracked path is restored from HEAD; a path the index does not know is
//! removed from disk (the UI's "Remove" for untracked files). Every path is
//! validated and planned before anything is written, and the operation
//! refuses — naming the path — whenever it would destroy content the user was
//! not shown:
//!
//! - a staged change (unless `force`) or an unresolved conflict;
//! - a non-empty directory now standing where a tracked file was (#1606);
//! - a file or symlink standing where a tracked path's parent directory was:
//!   restoring would delete that file, or write through the link (git itself
//!   refuses paths "beyond a symbolic link");
//! - a tracked file inside a directory requested for removal;
//! - another repository: a `.git` directory or file (nested repository,
//!   linked worktree) at any depth of, or above, a path requested for
//!   removal (#1615);
//! - an ignored file inside a directory requested for removal: ignored files
//!   are never listed as untracked, so the user was not shown them (#1615).
//!
//! Index lookups are exact-case whatever `core.ignorecase` says, as git's
//! literal paths are. Paths are literal, never pathspecs (#1589), and must be
//! normalised repo-relative paths.
//!
//! Effects run removals first, then restores (#1618). Each effect re-checks
//! its path immediately before acting. On Unix every removal (an untracked
//! entry, or a symlink / empty directory in a tracked file's way) is made
//! through directory handles opened without following links from the
//! repository root (`files::contained_removal`), and re-admits every entry —
//! kind, `.git`, ignored — from the observation it acts on. What remains
//! path-based: libgit2's checkout of the restored files, after a path-based
//! re-check of their ancestors and of the path itself; and on Windows the
//! removals too, after the same re-check.
//!
//! libgit2 applies the built-in conversions (eol, `ident`) but not external
//! filter drivers, so a restored file that `git checkout` would smudge (Git
//! LFS, #1616) is written by the git CLI instead, with literal pathspecs,
//! after the same re-checks. Everything else runs under our `index.lock`
//! (#1617); the CLI, which takes that lock itself, runs after our index is
//! committed and the lock released, still within this process's turn.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use git2::{Index, Repository};

use crate::error::AppError;
use crate::git_common::{index_bytes, index_path, literal_repo_path, to_app_err, LiteralRepoPath};
use crate::git_index_lock::{with_locked_index_mapped, IndexCase, IndexUpdate};
use crate::git_index_reset::{head_tree, index_differs_from_tree};

const GITLINK_MODE: u32 = 0o160000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    File,
    Symlink,
    Directory,
}

fn kind_of(meta: &Metadata) -> Kind {
    if meta.file_type().is_symlink() {
        Kind::Symlink
    } else if meta.is_dir() {
        Kind::Directory
    } else {
        Kind::File
    }
}

/// What must leave a tracked path before checkout can write the file there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Obstacle {
    None,
    /// Unlinked, never followed (#1604).
    Symlink,
    /// Removed only when empty (#1606).
    EmptyDir,
}

/// What discarding one requested path will do, decided before any mutation.
enum Plan<'a> {
    /// Restore from HEAD after clearing `obstacle`.
    Restore {
        path: &'a str,
        obstacle: Obstacle,
        gitlink: bool,
    },
    /// Remove the untracked entry, which was a `kind` when planned.
    Remove { path: &'a str, kind: Kind },
}

fn lstat(path: &Path) -> Result<Option<Metadata>, AppError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(AppError::Io(e)),
    }
}

/// A repo-relative path as the user sees it: `/`-separated on every platform.
fn shown(rel: &Path) -> String {
    rel.components()
        .map(|c| crate::wire_path::encode(c.as_os_str()))
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether the index tracks anything below `dir/`.
fn tracks_anything_under(index: &Index, dir: &str) -> Result<bool, AppError> {
    match index.find_prefix(&*index_bytes(&format!("{dir}/"))) {
        Ok(_) => Ok(true),
        Err(e) if e.code() == git2::ErrorCode::NotFound => Ok(false),
        Err(e) => Err(to_app_err(e)),
    }
}

fn symlink_ancestor(rel: &str, ancestor: &str) -> AppError {
    AppError::Other(format!(
        "cannot discard '{rel}': '{ancestor}' is a symbolic link, and discarding \
         through it could change files outside the repository"
    ))
}

fn file_ancestor(rel: &str, ancestor: &str) -> AppError {
    AppError::Other(format!(
        "cannot discard '{rel}': the file '{ancestor}' is in the way and would be \
         deleted; move or delete it first"
    ))
}

fn changed_while_discarding(rel: &str) -> String {
    format!("cannot discard '{rel}': it changed while discarding; refresh and try again")
}

/// Every proper ancestor of `rel` inside the work tree must be a real
/// directory or absent: a symlink would redirect the write or delete outside
/// it, and a file would itself be deleted to make room.
fn check_ancestors(workdir: &Path, rel: &str) -> Result<(), AppError> {
    let mut ancestor = workdir.to_path_buf();
    let segments: Vec<&str> = rel.split('/').collect();
    for (i, segment) in segments[..segments.len() - 1].iter().enumerate() {
        ancestor.push(index_path(segment));
        let shown = segments[..=i].join("/");
        match lstat(&ancestor)? {
            None => return Ok(()),
            Some(meta) if meta.file_type().is_symlink() => {
                return Err(symlink_ancestor(rel, &shown))
            }
            Some(meta) if !meta.is_dir() => return Err(file_ancestor(rel, &shown)),
            Some(_) => {}
        }
    }
    Ok(())
}

fn foreign_repository(target: &str, git_dir: &str) -> String {
    format!(
        "cannot remove '{target}': '{git_dir}' belongs to another Git repository (a \
         nested repository or a linked worktree), and removing it would delete that \
         repository and any uncommitted work in it; delete it outside the app if \
         that is intended"
    )
}

/// An untracked path inside another repository's work tree belongs to that
/// repository; removing it is never this repository's "Remove".
fn check_not_inside_another_repository(workdir: &Path, rel: &str) -> Result<(), AppError> {
    let mut ancestor = workdir.to_path_buf();
    let segments: Vec<&str> = rel.split('/').collect();
    for i in 0..segments.len() - 1 {
        ancestor.push(index_path(segments[i]));
        if lstat(&ancestor.join(".git"))?.is_some() {
            let git_dir = format!("{}/.git", segments[..=i].join("/"));
            return Err(AppError::Other(foreign_repository(rel, &git_dir)));
        }
    }
    Ok(())
}

/// Why the entry at `rel` (a `depth`-deep part of the removal of `target`,
/// which is depth 1) must not be removed, if it must not.
fn untracked_entry_refusal(
    repo: &Repository,
    target: &str,
    rel: &Path,
    depth: usize,
) -> Result<Option<String>, AppError> {
    let name = rel.file_name().unwrap_or_default();
    if name.eq_ignore_ascii_case(OsStr::new(".git")) {
        return Ok(Some(foreign_repository(target, &shown(rel))));
    }
    // The target itself was named by the user; what is below it was listed
    // as untracked only if git does not ignore it.
    if depth > 1 && repo.status_should_ignore(rel).map_err(to_app_err)? {
        return Ok(Some(format!(
            "cannot remove '{target}': it contains '{}', which is ignored and so was \
             not listed as untracked; move or delete ignored files first",
            shown(rel)
        )));
    }
    Ok(None)
}

/// Refuse the removal of the untracked directory `target` if anything in it
/// must not be removed. Does not follow links.
fn scan_untracked_directory(
    repo: &Repository,
    workdir: &Path,
    target: &str,
) -> Result<(), AppError> {
    let mut stack: Vec<(PathBuf, usize)> = vec![(index_path(target).into_owned(), 1)];
    while let Some((dir, depth)) = stack.pop() {
        for entry in fs::read_dir(workdir.join(&dir))? {
            let entry = entry?;
            let rel = dir.join(entry.file_name());
            if let Some(refusal) = untracked_entry_refusal(repo, target, &rel, depth + 1)? {
                return Err(AppError::Other(refusal));
            }
            if entry.file_type()?.is_dir() {
                stack.push((rel, depth + 1));
            }
        }
    }
    Ok(())
}

fn plan_one<'a>(
    repo: &Repository,
    index: &Index,
    workdir: &Path,
    LiteralRepoPath {
        path: rel,
        dir_only,
    }: LiteralRepoPath<'a>,
) -> Result<Option<Plan<'a>>, AppError> {
    check_ancestors(workdir, rel)?;
    let abs = workdir.join(index_path(rel));
    let on_disk = lstat(&abs)?;
    if dir_only && on_disk.as_ref().is_some_and(|m| !m.is_dir()) {
        return Err(AppError::Other(format!(
            "cannot discard '{rel}/': it is no longer a directory"
        )));
    }
    let Some(entry) = index.get_path(&index_path(rel), 0) else {
        if tracks_anything_under(index, rel)? {
            return Err(AppError::Other(format!(
                "cannot remove '{rel}': it contains tracked files; discard them individually"
            )));
        }
        check_not_inside_another_repository(workdir, rel)?;
        let Some(meta) = on_disk else {
            return Ok(None);
        };
        let kind = kind_of(&meta);
        if kind == Kind::Directory {
            scan_untracked_directory(repo, workdir, rel)?;
        }
        return Ok(Some(Plan::Remove { path: rel, kind }));
    };
    let gitlink = entry.mode == GITLINK_MODE;
    let obstacle = match on_disk {
        Some(meta) if meta.file_type().is_symlink() => Obstacle::Symlink,
        // A submodule's checkout is a directory by design; checkout leaves it.
        Some(meta) if meta.is_dir() && !gitlink => {
            if fs::read_dir(&abs)?.next().is_some() {
                return Err(AppError::Other(format!(
                    "cannot discard '{rel}': a directory with contents now exists at that \
                     path, and restoring the file would delete them; move or delete the \
                     directory first"
                )));
            }
            Obstacle::EmptyDir
        }
        _ => Obstacle::None,
    };
    Ok(Some(Plan::Restore {
        path: rel,
        obstacle,
        gitlink,
    }))
}

/// Remove the entry at `rel`, which must still be a `kind`, admitting every
/// entry with `admit(relative_to_parent, depth, kind)` first.
#[cfg(unix)]
fn remove_entry(
    workdir: &Path,
    rel: &str,
    kind: Kind,
    mut admit: impl FnMut(&Path, usize) -> Result<(), String>,
) -> Result<(), AppError> {
    use crate::files::contained_removal::{remove_contained, ContainedRemovalError};

    let result = remove_contained(workdir, &index_path(rel), |entry| {
        if entry.depth == 1 {
            let observed = if entry.symlink {
                Kind::Symlink
            } else if entry.directory {
                Kind::Directory
            } else {
                Kind::File
            };
            if observed != kind {
                return Err(changed_while_discarding(rel));
            }
        }
        admit(entry.relative, entry.depth)
    });
    let Err(failure) = result else {
        return Ok(());
    };
    let ancestor = |n: usize| rel.split('/').take(n).collect::<Vec<_>>().join("/");
    Err(match failure.error {
        ContainedRemovalError::SymlinkAncestor(n) => symlink_ancestor(rel, &ancestor(n)),
        ContainedRemovalError::NonDirectoryAncestor(n) => AppError::Other(format!(
            "cannot discard '{rel}': '{}' is no longer a directory",
            ancestor(n)
        )),
        ContainedRemovalError::Refused(message) if failure.removed => AppError::Other(format!(
            "{message} (other entries in it had already been removed)"
        )),
        ContainedRemovalError::Refused(message) => AppError::Other(message),
        ContainedRemovalError::Io(e) => AppError::Io(e),
    })
}

#[cfg(unix)]
fn remove_untracked(
    repo: &Repository,
    workdir: &Path,
    rel: &str,
    kind: Kind,
) -> Result<(), AppError> {
    let native = index_path(rel);
    let parent = native.parent().unwrap_or(Path::new(""));
    remove_entry(
        workdir,
        rel,
        kind,
        |relative, depth| match untracked_entry_refusal(repo, rel, &parent.join(relative), depth) {
            Ok(None) => Ok(()),
            Ok(Some(refusal)) => Err(refusal),
            Err(e) => Err(e.to_string()),
        },
    )
}

/// Clear what stands at a tracked path: a symlink (never followed) or a
/// directory that must still be empty.
#[cfg(unix)]
fn clear_obstacle(workdir: &Path, rel: &str, obstacle: Obstacle) -> Result<(), AppError> {
    let kind = match obstacle {
        Obstacle::None => return Ok(()),
        Obstacle::Symlink => Kind::Symlink,
        Obstacle::EmptyDir => Kind::Directory,
    };
    remove_entry(workdir, rel, kind, |_, depth| {
        if depth > 1 {
            Err(changed_while_discarding(rel))
        } else {
            Ok(())
        }
    })
}

#[cfg(not(unix))]
fn remove_untracked(
    repo: &Repository,
    workdir: &Path,
    rel: &str,
    kind: Kind,
) -> Result<(), AppError> {
    check_ancestors(workdir, rel)?;
    let abs = workdir.join(index_path(rel));
    let Some(meta) = lstat(&abs)? else {
        return Ok(());
    };
    if kind_of(&meta) != kind {
        return Err(AppError::Other(changed_while_discarding(rel)));
    }
    let result = match kind {
        Kind::Symlink => remove_symlink(&abs),
        Kind::Directory => {
            scan_untracked_directory(repo, workdir, rel)?;
            // Does not follow links inside the directory.
            fs::remove_dir_all(&abs)
        }
        Kind::File => fs::remove_file(&abs),
    };
    result.map_err(AppError::Io)
}

#[cfg(not(unix))]
fn clear_obstacle(workdir: &Path, rel: &str, obstacle: Obstacle) -> Result<(), AppError> {
    let abs = workdir.join(index_path(rel));
    let expected = match obstacle {
        Obstacle::None => return Ok(()),
        Obstacle::Symlink => Kind::Symlink,
        Obstacle::EmptyDir => Kind::Directory,
    };
    check_ancestors(workdir, rel)?;
    match lstat(&abs)? {
        None => return Ok(()),
        Some(meta) if kind_of(&meta) != expected => {
            return Err(AppError::Other(changed_while_discarding(rel)))
        }
        Some(_) => {}
    }
    match obstacle {
        Obstacle::Symlink => remove_symlink(&abs),
        // `remove_dir` fails rather than delete anything created since.
        _ => fs::remove_dir(&abs),
    }
    .map_err(AppError::Io)
}

/// Unlink a symlink itself. Windows directory links are removed as
/// directories; neither call follows the link.
#[cfg(not(unix))]
fn remove_symlink(abs: &Path) -> std::io::Result<()> {
    match fs::remove_file(abs) {
        Err(e) => fs::remove_dir(abs).map_err(|_| e),
        other => other,
    }
}

/// Immediately before checkout: the restored path's ancestors are still real
/// directories, and nothing but a regular file (or a submodule checkout)
/// stands at it.
fn recheck_restore(workdir: &Path, rel: &str, gitlink: bool) -> Result<(), AppError> {
    check_ancestors(workdir, rel)?;
    match lstat(&workdir.join(index_path(rel)))?.as_ref().map(kind_of) {
        None | Some(Kind::File) => Ok(()),
        Some(Kind::Directory) if gitlink => Ok(()),
        Some(_) => Err(AppError::Other(changed_while_discarding(rel))),
    }
}

/// Whether entries can be created and removed in the directory `dir`.
#[cfg(unix)]
fn can_modify_directory(dir: &Path) -> bool {
    access(dir, libc::W_OK | libc::X_OK)
}

#[cfg(unix)]
fn can_write_file(file: &Path) -> bool {
    access(file, libc::W_OK)
}

#[cfg(unix)]
fn access(path: &Path, mode: libc::c_int) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    unsafe { libc::access(path.as_ptr(), mode) == 0 }
}

// Windows ACLs are not predicted; such failures surface from the effect
// itself, naming the path.
#[cfg(not(unix))]
fn can_modify_directory(_dir: &Path) -> bool {
    true
}

#[cfg(not(unix))]
fn can_write_file(_file: &Path) -> bool {
    true
}

fn not_writable(target: &str, dir: &Path, workdir: &Path) -> AppError {
    let shown_dir = dir
        .strip_prefix(workdir)
        .ok()
        .filter(|rel| !rel.as_os_str().is_empty())
        .map(shown)
        .unwrap_or_else(|| "the repository root".to_string());
    AppError::Other(format!(
        "cannot discard '{target}': '{shown_dir}' is not writable; nothing was changed"
    ))
}

/// Refuse the whole batch before any change when a planned effect is already
/// bound to fail: a directory it must modify is not writable, a restore path
/// no longer passes its checks. (Another git process holding the index is
/// refused earlier still: the whole batch runs under `index.lock`, #1617.)
fn preflight(workdir: &Path, plans: &[Plan<'_>]) -> Result<(), AppError> {
    let parent_of = |rel: &str| {
        index_path(rel)
            .parent()
            .map(|p| workdir.join(p))
            .unwrap_or_else(|| workdir.to_path_buf())
    };
    for plan in plans {
        match *plan {
            Plan::Remove { path, kind } => {
                let parent = parent_of(path);
                if !can_modify_directory(&parent) {
                    return Err(not_writable(path, &parent, workdir));
                }
                if kind == Kind::Directory {
                    let mut stack = vec![workdir.join(index_path(path))];
                    while let Some(dir) = stack.pop() {
                        if !can_modify_directory(&dir) {
                            return Err(not_writable(path, &dir, workdir));
                        }
                        for entry in fs::read_dir(&dir)? {
                            let entry = entry?;
                            if entry.file_type()?.is_dir() {
                                stack.push(entry.path());
                            }
                        }
                    }
                }
            }
            Plan::Restore {
                path,
                obstacle,
                gitlink,
            } => {
                check_ancestors(workdir, path)?;
                if gitlink {
                    continue;
                }
                let abs = workdir.join(index_path(path));
                let writable = match (obstacle, lstat(&abs)?) {
                    (Obstacle::None, Some(_)) => {
                        can_write_file(&abs) || can_modify_directory(&parent_of(path))
                    }
                    (Obstacle::None, None) => {
                        // Checkout creates the file and any missing parents in
                        // the nearest existing ancestor.
                        let mut dir = parent_of(path);
                        while lstat(&dir)?.is_none() {
                            match dir.parent() {
                                Some(up) if up.starts_with(workdir) => dir = up.to_path_buf(),
                                _ => break,
                            }
                        }
                        if !can_modify_directory(&dir) {
                            return Err(not_writable(path, &dir, workdir));
                        }
                        true
                    }
                    _ => can_modify_directory(&parent_of(path)),
                };
                if !writable {
                    return Err(not_writable(path, &parent_of(path), workdir));
                }
            }
        }
    }
    Ok(())
}

/// An effect's failure, naming `path` and, when earlier effects of the batch
/// already happened, how many.
fn effect_error(path: &str, removed: usize, error: AppError) -> AppError {
    let message = match error {
        AppError::Other(message) if message.contains(&format!("'{path}'")) => message,
        other => format!("cannot discard '{path}': {other}"),
    };
    AppError::Other(match removed {
        0 => message,
        1 => format!("{message} (1 other item in this batch had already been removed)"),
        n => format!("{message} ({n} other items in this batch had already been removed)"),
    })
}

pub fn discard_paths(repo: &Repository, paths: &[String], force: bool) -> Result<(), AppError> {
    discard_paths_with(repo, paths, force, || {}, || {})
}

/// `after_planning` runs once every path is validated, planned and
/// pre-flighted, before the first mutation: tests use it to change the work
/// tree in that window. `before_write` runs after the effects, before the
/// updated index is written.
pub fn discard_paths_with(
    repo: &Repository,
    paths: &[String],
    force: bool,
    after_planning: impl FnOnce(),
    before_write: impl FnOnce(),
) -> Result<(), AppError> {
    let requested = paths
        .iter()
        .map(|p| literal_repo_path(p))
        .collect::<Result<BTreeSet<LiteralRepoPath<'_>>, _>>()?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| AppError::Other("git: bare repository has no working tree".into()))?
        .to_path_buf();

    // The whole batch runs under `index.lock` (#1617): the index it plans
    // from is the one checkout rewrites, and a concurrent git command fails
    // rather than being overwritten. Checkout uses the repository's index,
    // which `with_locked_index_mapped` makes this exact-case one; otherwise under
    // `core.ignorecase` libgit2's checkout of `B` also rewrites (or deletes) a
    // tracked `b`. Only this `Repository` handle is affected.
    let update = |index: &mut git2::Index| {
        // Conflicted paths have no stage-0 entry, so they would otherwise look
        // untracked and be deleted. Discarding a conflict has no single correct
        // resolution: the user resolves it or aborts the operation.
        for &LiteralRepoPath { path: p, .. } in &requested {
            if (1..=3).any(|stage| index.get_path(&index_path(p), stage).is_some()) {
                return Err(AppError::Other(format!(
                    "cannot discard '{p}': it has an unresolved merge conflict. \
                     Resolve the conflict (stage the file) or abort the operation."
                )));
            }
        }
        if !force {
            let tree = head_tree(repo)?;
            for &target in &requested {
                if index_differs_from_tree(repo, tree.as_ref(), index, target)? {
                    return Err(AppError::Other(format!(
                        "refusing to discard '{}' with staged changes; pass force=true to override",
                        target.path
                    )));
                }
            }
        }

        let mut plans = Vec::new();
        for &target in &requested {
            plans.extend(plan_one(repo, index, &workdir, target)?);
        }
        preflight(&workdir, &plans)?;
        after_planning();

        let mut removed = 0;
        for plan in &plans {
            if let Plan::Remove { path, kind } = plan {
                remove_untracked(repo, &workdir, path, *kind)
                    .map_err(|e| effect_error(path, removed, e))?;
                removed += 1;
            }
        }
        let mut restore: Vec<&str> = Vec::new();
        for plan in &plans {
            if let Plan::Restore {
                path,
                obstacle,
                gitlink,
            } = plan
            {
                clear_obstacle(&workdir, path, *obstacle)
                    .map_err(|e| effect_error(path, removed, e))?;
                if *obstacle != Obstacle::None {
                    removed += 1;
                }
                recheck_restore(&workdir, path, *gitlink)
                    .map_err(|e| effect_error(path, removed, e))?;
                restore.push(path);
            }
        }
        let (filtered, restore): (Vec<&str>, Vec<&str>) = {
            let tree = head_tree(repo)?;
            let mut filtered = Vec::new();
            let mut plain = Vec::new();
            for p in restore {
                if runs_filter_driver(repo, tree.as_ref(), p)? {
                    filtered.push(p);
                } else {
                    plain.push(p);
                }
            }
            (filtered, plain)
        };
        if !restore.is_empty() {
            let mut co = git2::build::CheckoutBuilder::new();
            co.force();
            // User-selected names are literal files, never globs (#1589).
            co.disable_pathspec_match(true);
            for p in &restore {
                co.path(&*index_path(p)).map_err(to_app_err)?;
            }
            repo.checkout_head(Some(&mut co))
                .map_err(|e| effect_error(&restore.join("', '"), removed, to_app_err(e)))?;
        }
        let update = if restore.is_empty() {
            IndexUpdate::Unchanged
        } else {
            IndexUpdate::Write
        };
        let filtered: Vec<String> = filtered.into_iter().map(str::to_owned).collect();
        Ok(((restore.join("', '"), removed, filtered), update))
    };
    with_locked_index_mapped(
        repo,
        IndexCase::Exact,
        update,
        before_write,
        // Installing the index happens after the checkout: report it as a
        // partial discard, like any other failure after an effect.
        |(restored, removed, _), e| {
            effect_error(
                restored,
                *removed,
                AppError::Other(format!(
                    "the work tree was restored, but the index could not be updated: {e}"
                )),
            )
        },
        // Filtered paths are restored by `git checkout`, which takes
        // `index.lock` itself: it runs once our index is committed and the
        // lock released, never while we hold it, and its own index update
        // for these paths (which ours left alone) is never overwritten.
        |(_, removed, filtered)| {
            if filtered.is_empty() {
                return Ok(());
            }
            let filtered: Vec<&str> = filtered.iter().map(String::as_str).collect();
            checkout_with_git_cli(&workdir, &filtered)
                .map_err(|e| effect_error(&filtered.join("', '"), *removed, e))
        },
    )
    .map(|_| ())
}

/// Whether `git checkout` writes `rel` through an external filter driver
/// (`filter=<name>` with `filter.<name>.smudge` or `.process` configured, as
/// Git LFS is), which libgit2 does not run: it would write the stored blob,
/// for LFS the pointer text (#1616). Only a regular blob in HEAD qualifies:
/// symlinks and submodules are never filtered, and a path HEAD lacks is
/// removed, not written.
fn runs_filter_driver(
    repo: &Repository,
    head: Option<&git2::Tree<'_>>,
    rel: &str,
) -> Result<bool, AppError> {
    let Some(head) = head else {
        return Ok(false);
    };
    let blob = match head.get_path(&index_path(rel)) {
        Ok(entry) => entry.kind() == Some(git2::ObjectType::Blob) && entry.filemode() != 0o120000,
        Err(e) if e.code() == git2::ErrorCode::NotFound => false,
        Err(e) => return Err(to_app_err(e)),
    };
    if !blob {
        return Ok(false);
    }
    // Checkout reads attributes from the index first, as git does.
    let value = repo
        .get_attr(
            &index_path(rel),
            "filter",
            git2::AttrCheckFlags::INDEX_THEN_FILE,
        )
        .map_err(to_app_err)?;
    let git2::AttrValue::String(driver) = git2::AttrValue::from_string(value) else {
        return Ok(false);
    };
    let config = repo.config().map_err(to_app_err)?;
    for key in ["smudge", "process"] {
        match config.get_string(&format!("filter.{driver}.{key}")) {
            Ok(command) if !command.trim().is_empty() => return Ok(true),
            Ok(_) => {}
            Err(e) if e.code() == git2::ErrorCode::NotFound => {}
            Err(e) => return Err(to_app_err(e)),
        }
    }
    Ok(false)
}

/// Restore `paths` from HEAD with `git checkout`, which runs filter drivers.
/// Pathspecs are literal (#1589) and read NUL-separated from stdin, so no
/// name is parsed as an option or glob and no command line grows too long.
/// Git itself refuses to write beyond a symbolic link and replaces, rather
/// than follows, a link at the path; each path was re-checked just before.
fn checkout_with_git_cli(workdir: &Path, paths: &[&str]) -> Result<(), AppError> {
    use crate::process_ext::NoConsole;
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut child = Command::new("git")
        .no_console()
        .current_dir(workdir)
        .args([
            "--literal-pathspecs",
            "checkout",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
            "HEAD",
        ])
        // The repository is the one at `workdir`, whatever the app inherited.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_GLOB_PATHSPECS")
        .env_remove("GIT_NOGLOB_PATHSPECS")
        .env_remove("GIT_ICASE_PATHSPECS")
        // A filter (LFS downloading an object) must fail, not wait on a prompt.
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::Other(format!("could not run git to apply filters: {e}")))?;
    let mut input = Vec::new();
    for p in paths {
        input.extend_from_slice(&index_bytes(p));
        input.push(0);
    }
    let written = child
        .stdin
        .take()
        .ok_or_else(|| AppError::Other("could not open git's input".into()))
        .and_then(|mut stdin| stdin.write_all(&input).map_err(AppError::Io));
    let output = child.wait_with_output()?;
    if output.status.success() {
        return written;
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(AppError::Other(if stderr.is_empty() {
        format!("git checkout failed ({})", output.status)
    } else {
        stderr
    }))
}

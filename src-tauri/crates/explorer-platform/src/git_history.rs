//! Git *history* reads for the commit graph (#57), shared by the Tauri shell
//! (`git_log.rs` wraps these as commands) and the GPUI shell (#2022).
//!
//! Read-only: revwalk traversal, refs, topology, changed files and diffs. The
//! graph renderer computes lane assignment from each commit's `parents`; this
//! module never assigns lanes or colors.
//!
//! ## Pagination
//!
//! Traversal uses `SORT_TOPOLOGICAL | SORT_TIME` and applies `skip` / `limit`
//! by walking and counting. Tradeoff: skip is O(skip) — libgit2 has no random
//! access into a revwalk — but topological order is *stable* across pages for a
//! fixed tip set, so paging forward yields a consistent, gap-free stream. A
//! cursor (last-seen OID) is exposed via `next_cursor` / `has_more` so callers
//! can page without recomputing counts (#431, #432).

use std::sync::atomic::{AtomicBool, Ordering};

use git2::{Oid, Repository, Sort};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::git_common::{open_repo_at, to_app_err};

/// One entry in the commit log. `oid` is the full 40-char SHA; `short_oid` is
/// the abbreviated form for display. `parents` are full OIDs (0 = root,
/// 1 = normal, 2+ = merge) — the graph renderer uses these as edges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommitInfo {
    pub oid: String,
    pub short_oid: String,
    pub parents: Vec<String>,
    pub author_name: String,
    pub author_email: String,
    /// Author time, Unix seconds (UTC). Distinct from committer time.
    pub author_time: i64,
    /// First line of the commit message, with leading whitespace/newlines
    /// stripped (#464) — a producer (e.g. `weave_stashes`) may hand this a
    /// raw, un-prettified message, and the detail panel renders it with
    /// `white-space: pre-wrap`, which would otherwise preserve a leading
    /// blank line verbatim.
    pub summary: String,
    /// Stash selector (e.g. `stash@{0}`) when this row is a stash entry
    /// woven into the history (#179). Absent for ordinary commits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stash: Option<String>,
}

/// A decorating ref pointing at a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefInfo {
    /// Display name, e.g. `main`, `origin/main`, `v1.0`.
    pub name: String,
    pub kind: RefKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum RefKind {
    LocalBranch,
    RemoteBranch,
    Tag,
    Head,
}

/// Full ref listing for a repo (independent of the log page).
#[derive(Debug, Clone, Default, Serialize)]
pub struct GitRefs {
    pub local_branches: Vec<GitRef>,
    pub remote_branches: Vec<GitRef>,
    pub tags: Vec<GitRef>,
    /// Current HEAD target OID (None on an unborn branch / empty repo).
    pub head: Option<String>,
    /// Shorthand of the checked-out branch, or None when detached / unborn.
    pub head_branch: Option<String>,
    pub detached: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitRef {
    pub name: String,
    /// OID the ref resolves to (peeled for annotated tags).
    pub target: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct GitLogOptions {
    /// Number of commits to skip from the tip (page offset). Default 0.
    pub skip: usize,
    /// Max commits to return. Default 500; clamped to a sane ceiling.
    pub limit: Option<usize>,
    /// When set, walk history from only these branch tips (shorthand names,
    /// local like `main` or remote like `origin/main`) instead of HEAD plus
    /// every branch. Names that don't resolve are ignored; if none resolve
    /// the page is empty. `None` = no filter (#342).
    pub branches: Option<Vec<String>>,
    /// Branch shorthands to drop from the seed set, whichever way it was
    /// built (#515). Unlike `branches` this is subtractive, so "every branch
    /// except these" keeps HEAD seeded and keeps honouring `local_only` —
    /// spelling the same thing as an explicit `branches` list would silently
    /// lose both. `None` / empty = drop nothing.
    pub exclude_branches: Option<Vec<String>>,
    /// Seed the walk from HEAD + LOCAL branch tips only, hiding history that
    /// is reachable solely from remote-tracking branches (#381). Ignored when
    /// `branches` is set (an explicit selection wins).
    #[serde(default)]
    pub local_only: bool,
    /// Repository-relative path whose touching commits should be returned.
    /// `None` / blank = no path filter (#529).
    pub file_path: Option<String>,
    /// Resume hint (#431): OID of the last real commit of the previous page
    /// (the previous page's `next_cursor`). When set, the walk seeds from the
    /// same tips but discards every commit up to *and including* this OID, then
    /// collects the next `limit`. This is gap-free and immune to the synthetic
    /// stash rows that a numeric `skip` miscounts (#432): the cursor keys on a
    /// real commit OID, not a returned-row count. `skip` is ignored when a
    /// cursor is present. `None` = page by `skip` (used for filtered queries).
    pub cursor: Option<String>,
}

/// `AppError::Service` code for a paging cursor that cannot be resumed: either
/// not a valid OID, or no longer reachable in the walk (rebase, gc, branch
/// delete). The renderer reloads from the top instead of paging on (#1596).
pub const STALE_CURSOR_CODE: &str = "stale_cursor";

pub fn stale_cursor(why: &str) -> AppError {
    AppError::Service {
        code: STALE_CURSOR_CODE.into(),
        message: format!("git log cursor {why}"),
    }
}

/// `Ok(None)` when no cursor was requested; an error when one was but is not a
/// full OID.
pub fn cursor_oid_or_stale(cursor: Option<&str>) -> Result<Option<Oid>, AppError> {
    cursor
        .map(|c| Oid::from_str(c).map_err(|_| stale_cursor("is not a valid commit id")))
        .transpose()
}

const DEFAULT_LIMIT: usize = 500;
const MAX_LIMIT: usize = 5000;

/// A page of log results plus decoration and cursor metadata.
#[derive(Debug, Clone, Serialize)]
pub struct GitLogPage {
    pub commits: Vec<CommitInfo>,
    /// OID → refs decorating that commit. Only commits carrying a ref appear.
    pub refs: std::collections::HashMap<String, Vec<RefInfo>>,
    /// True if more commits exist past this page.
    pub has_more: bool,
    /// OID of the last commit in this page — pass as a resume hint / for
    /// display; the next page is fetched with `skip + commits.len()`.
    pub next_cursor: Option<String>,
    /// Shorthand of the checked-out branch (HEAD's symbolic target), or None
    /// when detached / unborn. Lets the graph highlight *only* the checked-out
    /// branch chip when several branches sit on the HEAD commit (#433).
    pub head_branch: Option<String>,
    /// True while HEAD points straight at a commit instead of a branch (#524).
    /// Reported separately from `head_branch` because that is also None on an
    /// unborn branch — the graph's standing detached badge must not fire there.
    pub detached: bool,
}

/// True while HEAD points at a commit rather than a branch. An unborn branch
/// (no commits yet) is attached, not detached.
pub fn head_detached_in(repo: &Repository) -> bool {
    repo.head_detached().unwrap_or(false)
}

/// Shorthand of the branch HEAD points at, or None when detached / unborn.
pub fn head_branch_of(repo: &Repository) -> Option<String> {
    if head_detached_in(repo) {
        return None;
    }
    repo.head()
        .ok()
        .and_then(|h| h.shorthand().ok().map(str::to_string))
}

pub fn short_oid(oid: Oid) -> String {
    // 7 hex chars matches git's default abbreviation.
    let s = oid.to_string();
    s.chars().take(7).collect()
}

/// Whether `commit` changed the exact repository-relative path compared with
/// its first parent. Root commits compare against an empty tree, matching the
/// changed-files detail seam used by the graph.
pub fn commit_touches_path(
    repo: &Repository,
    commit: &git2::Commit<'_>,
    file_path: &str,
) -> Result<bool, AppError> {
    let tree = commit.tree().map_err(to_app_err)?;
    let parent_tree = commit.parent(0).ok().and_then(|parent| parent.tree().ok());
    let mut options = git2::DiffOptions::new();
    options
        .pathspec(crate::wire_path::decode_bytes(file_path)?.into_owned())
        .map_err(to_app_err)?
        .disable_pathspec_match(true);
    let diff = repo
        .diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), Some(&mut options))
        .map_err(to_app_err)?;
    Ok(diff.deltas().next().is_some())
}

/// Build the OID → decorations map for the whole repo. Cheap relative to the
/// walk and keeps the UI from issuing a second call.
pub fn collect_decorations(
    repo: &Repository,
) -> Result<std::collections::HashMap<String, Vec<RefInfo>>, AppError> {
    use std::collections::HashMap;
    let mut map: HashMap<String, Vec<RefInfo>> = HashMap::new();

    let refs = repo.references().map_err(to_app_err)?;
    for r in refs {
        let r = match r {
            Ok(r) => r,
            Err(_) => continue,
        };
        let name = match r.shorthand() {
            Ok(n) => n.to_string(),
            Err(_) => continue,
        };
        // Resolve to the underlying commit OID (peel annotated tags).
        let target = match r.peel_to_commit() {
            Ok(c) => c.id(),
            Err(_) => match r.target() {
                Some(t) => t,
                None => continue,
            },
        };

        let kind = if r.is_tag() {
            RefKind::Tag
        } else if r.is_remote() {
            RefKind::RemoteBranch
        } else if r.is_branch() {
            RefKind::LocalBranch
        } else {
            continue;
        };
        // Skip the symbolic remote HEAD (e.g. origin/HEAD) — it duplicates a
        // branch and clutters decoration.
        if kind == RefKind::RemoteBranch && name.ends_with("/HEAD") {
            continue;
        }

        map.entry(target.to_string())
            .or_default()
            .push(RefInfo { name, kind });
    }

    // Mark HEAD.
    if let Ok(head) = repo.head() {
        if let Ok(commit) = head.peel_to_commit() {
            map.entry(commit.id().to_string())
                .or_default()
                .push(RefInfo {
                    name: "HEAD".to_string(),
                    kind: RefKind::Head,
                });
        }
    }

    Ok(map)
}

/// Insert stash entries into the page, each right before its base commit
/// (mirroring how the reference UI splices stashes into the history).
/// Stashes whose base isn't in this page are skipped — they attach on the
/// page that contains their base.
pub fn weave_stashes(
    commits: &mut Vec<CommitInfo>,
    stashes: Vec<(usize, String, git2::Oid)>,
    repo: &Repository,
) {
    for (idx, message, oid) in stashes {
        let Ok(commit) = repo.find_commit(oid) else {
            continue;
        };
        let Some(base) = commit.parent_id(0).ok().map(|b| b.to_string()) else {
            continue;
        };
        let Some(pos) = commits.iter().position(|c| c.oid == base) else {
            continue;
        };
        let author = commit.author();
        commits.insert(
            pos,
            CommitInfo {
                oid: oid.to_string(),
                short_oid: short_oid(oid),
                // Only the base parent: the stash's index/untracked internals
                // must not appear as graph edges.
                parents: vec![base],
                author_name: author.name().unwrap_or("").to_string(),
                author_email: author.email().unwrap_or("").to_string(),
                author_time: author.when().seconds(),
                summary: message.trim_start().to_string(),
                stash: Some(format!("stash@{{{idx}}}")),
            },
        );
    }
}

pub fn build_log(
    repo: &Repository,
    opts: &GitLogOptions,
    stashes: Vec<(usize, String, git2::Oid)>,
    cancelled: &AtomicBool,
) -> Result<GitLogPage, AppError> {
    let limit = opts.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);

    let mut walk = repo.revwalk().map_err(to_app_err)?;
    // Topological keeps parents-after-children; time breaks ties by commit date
    // so the ordering is stable and intuitive across pages.
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)
        .map_err(to_app_err)?;

    // Seed the walk. Default: every local + remote branch tip plus HEAD so
    // the graph shows all lanes, not just the current branch. With a branch
    // filter (#342): only the selected tips — commits reachable from none of
    // them (including HEAD's, if its branch is deselected) drop out. Falls
    // back gracefully on an empty / unborn repo (push_head errors → no
    // commits).
    let mut seeded = false;
    // Subtractive filter (#515): applies to both seeding paths, so hiding
    // remote-only branches never turns "everything" into an explicit list.
    let excluded: std::collections::HashSet<&str> = opts
        .exclude_branches
        .iter()
        .flatten()
        .map(String::as_str)
        .collect();
    if let Some(names) = &opts.branches {
        for name in names {
            if excluded.contains(name.as_str()) {
                continue;
            }
            let branch = repo
                .find_branch(name, git2::BranchType::Local)
                .or_else(|_| repo.find_branch(name, git2::BranchType::Remote));
            if let Ok(b) = branch {
                if let Some(oid) = b.get().target() {
                    if walk.push(oid).is_ok() {
                        seeded = true;
                    }
                }
            }
        }
    } else {
        if walk.push_head().is_ok() {
            seeded = true;
        }
        // Local-only (#381): hide history reachable solely from remotes.
        let branch_type = if opts.local_only {
            Some(git2::BranchType::Local)
        } else {
            None
        };
        if let Ok(branches) = repo.branches(branch_type) {
            for b in branches.flatten() {
                if matches!(b.0.name(), Ok(n) if excluded.contains(n)) {
                    continue;
                }
                if let Some(oid) = b.0.get().target() {
                    if walk.push(oid).is_ok() {
                        seeded = true;
                    }
                }
            }
        }
    }
    if !seeded {
        // Nothing to walk, so an explicit cursor cannot be found in it.
        if cursor_oid_or_stale(opts.cursor.as_deref())?.is_some() {
            return Err(stale_cursor("is not in the current history"));
        }
        return Ok(GitLogPage {
            commits: Vec::new(),
            refs: std::collections::HashMap::new(),
            has_more: false,
            next_cursor: None,
            head_branch: head_branch_of(repo),
            detached: head_detached_in(repo),
        });
    }

    let mut commits = Vec::with_capacity(limit.min(1024));
    let mut skipped = 0usize;
    let mut has_more = false;

    // Cursor resume (#431): discard every commit up to and including the cursor
    // OID, then collect. `passed_cursor` starts true when there is no cursor, so
    // the numeric-`skip` path below runs unchanged. A cursor that is malformed
    // or never turns up in the walk is an error (#1596): treating it as "no
    // cursor" would replay page one, and returning an empty page would look like
    // the end of history.
    let cursor_oid = cursor_oid_or_stale(opts.cursor.as_deref())?;
    let mut passed_cursor = cursor_oid.is_none();
    let file_path = opts
        .file_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty());

    for (i, step) in walk.enumerate() {
        // Cooperative cancellation — check periodically to avoid overhead.
        if i % 256 == 0 && cancelled.load(Ordering::Relaxed) {
            return Err(AppError::Other("git log cancelled".into()));
        }
        let oid = step.map_err(to_app_err)?;

        if let Some(cur) = cursor_oid {
            if !passed_cursor {
                // Still walking through the already-returned prefix.
                if oid == cur {
                    passed_cursor = true;
                }
                continue;
            }
        }

        let commit = repo.find_commit(oid).map_err(to_app_err)?;
        if let Some(path) = file_path {
            if !commit_touches_path(repo, &commit, path)? {
                continue;
            }
        }
        if cursor_oid.is_none() && skipped < opts.skip {
            skipped += 1;
            continue;
        }
        if commits.len() == limit {
            // One extra matching step proves there is a next page.
            has_more = true;
            break;
        }
        let author = commit.author();
        commits.push(CommitInfo {
            oid: oid.to_string(),
            short_oid: short_oid(oid),
            parents: commit.parent_ids().map(|p| p.to_string()).collect(),
            author_name: author.name().unwrap_or("").to_string(),
            author_email: author.email().unwrap_or("").to_string(),
            author_time: author.when().seconds(),
            summary: commit
                .summary()
                .ok()
                .flatten()
                .unwrap_or("")
                .trim_start()
                .to_string(),
            stash: None,
        });
    }

    if !passed_cursor {
        return Err(stale_cursor("is not in the current history"));
    }

    let next_cursor = commits.last().map(|c| c.oid.clone());
    let stashes = if let Some(path) = file_path {
        stashes
            .into_iter()
            .filter(|(_, _, oid)| {
                repo.find_commit(*oid)
                    .ok()
                    .and_then(|commit| commit_touches_path(repo, &commit, path).ok())
                    .unwrap_or(false)
            })
            .collect()
    } else {
        stashes
    };
    weave_stashes(&mut commits, stashes, repo);
    let refs = collect_decorations(repo)?;

    Ok(GitLogPage {
        commits,
        refs,
        has_more,
        next_cursor,
        head_branch: head_branch_of(repo),
        detached: head_detached_in(repo),
    })
}

/// A branch and the author who "created" it (#376): the author of the oldest
/// commit reachable from the branch tip but not from HEAD's history — i.e.
/// the first commit unique to the branch. Fully-merged branches (no unique
/// commits) fall back to the tip commit's author.
#[derive(Debug, Clone, serde::Serialize)]
pub struct BranchAuthor {
    pub name: String,
    pub author: String,
    pub remote: bool,
}

/// Total decode cap for the single author walk (#431). Was applied *per
/// branch* (`O(branches × 2000)` commit decodes on every popover open); it is
/// now a global cap across ONE walk over all tips, so the cost is
/// `O(unique-commits)` once, not per branch.
const AUTHOR_WALK_CAP: usize = 10_000;

/// (branch name, tip OID, is-remote) for every branch, skipping the symbolic
/// remote HEAD. The tip OIDs form the cache key (below): the author map is
/// valid as long as no branch tip moved.
pub fn gather_branches(repo: &Repository) -> Vec<(String, Oid, bool)> {
    let mut out = Vec::new();
    if let Ok(branches) = repo.branches(None) {
        for (branch, btype) in branches.flatten() {
            let Some(name) = branch.name().ok().map(str::to_string) else {
                continue;
            };
            if name.ends_with("/HEAD") {
                continue;
            }
            let Some(tip) = branch.get().target() else {
                continue;
            };
            out.push((name, tip, btype == git2::BranchType::Remote));
        }
    }
    out
}

/// Order-independent signature of every branch tip. Cache invalidates when any
/// tip OID changes (a branch moved, was created, or deleted).
pub fn tips_signature(branches: &[(String, Oid, bool)]) -> String {
    let mut parts: Vec<String> = branches
        .iter()
        .map(|(name, tip, _)| format!("{name}={tip}"))
        .collect();
    parts.sort();
    parts.join("\n")
}

/// Author of the *first* commit unique to a branch (its "creator"), found by an
/// in-memory walk over the pre-decoded `info` map (no libgit2 calls). The first
/// unique commit is the oldest ROOT of the branch-unique set reachable from the
/// tip — a unique commit whose parents all fall outside the set (i.e. in
/// trunk). Ties (equal author time) are broken by OID for determinism. `None`
/// when the branch has no unique commits (fully merged into trunk) — callers
/// then fall back to the tip author. Attribution is topological (root-based),
/// not min-time, so commits sharing a timestamp still resolve correctly.
pub fn oldest_unique_author(
    info: &std::collections::HashMap<Oid, (String, i64, Vec<Oid>)>,
    tip: Oid,
) -> Option<String> {
    // Commits unique to this branch, reachable from the tip.
    let mut stack = vec![tip];
    let mut reachable = std::collections::HashSet::new();
    while let Some(oid) = stack.pop() {
        if !info.contains_key(&oid) || !reachable.insert(oid) {
            continue;
        }
        for p in &info[&oid].2 {
            stack.push(*p);
        }
    }
    // The creator's commit is the oldest root of that set.
    reachable
        .iter()
        .filter(|oid| info[oid].2.iter().all(|p| !reachable.contains(p)))
        .min_by(|a, b| {
            let (ia, ib) = (&info[*a], &info[*b]);
            ia.1.cmp(&ib.1).then_with(|| a.cmp(b))
        })
        .map(|oid| info[oid].0.clone())
        .filter(|s| !s.is_empty())
}

/// Branch → creator, computed with a SINGLE revwalk (#431). Previously each
/// branch got its own revwalk of up to 2000 commits with a `find_commit` per
/// step. Now one walk seeded from all tips (hiding trunk) decodes every commit
/// unique to some branch exactly once into `info`; per-branch creator
/// attribution is then a cheap in-memory traversal of that map.
pub fn collect_branch_authors(
    repo: &Repository,
    branches: Vec<(String, Oid, bool)>,
) -> Result<Vec<BranchAuthor>, AppError> {
    let trunk = repo.head().ok().and_then(|h| h.target());

    // One walk over all tips, hiding trunk history so only branch-unique
    // commits are decoded. Topological keeps parents after children.
    let mut walk = repo.revwalk().map_err(to_app_err)?;
    walk.set_sorting(Sort::TOPOLOGICAL).map_err(to_app_err)?;
    for (_, tip, _) in &branches {
        let _ = walk.push(*tip);
    }
    if let Some(t) = trunk {
        let _ = walk.hide(t);
    }
    // oid -> (author name, author time seconds, parent oids)
    let mut info: std::collections::HashMap<Oid, (String, i64, Vec<Oid>)> =
        std::collections::HashMap::new();
    for (i, step) in walk.enumerate() {
        if i >= AUTHOR_WALK_CAP {
            break;
        }
        let Ok(oid) = step else { break };
        if let Ok(commit) = repo.find_commit(oid) {
            let author = commit.author();
            info.insert(
                oid,
                (
                    author.name().unwrap_or("").to_string(),
                    author.when().seconds(),
                    commit.parent_ids().collect(),
                ),
            );
        }
    }

    let mut out = Vec::with_capacity(branches.len());
    for (name, tip, remote) in branches {
        let author = oldest_unique_author(&info, tip)
            .or_else(|| {
                repo.find_commit(tip)
                    .ok()
                    .map(|c| c.author().name().unwrap_or("").to_string())
            })
            .unwrap_or_default();
        out.push(BranchAuthor {
            name,
            author,
            remote,
        });
    }
    Ok(out)
}

/// Per-repo author cache (#431): keyed by repo path, holding the tip signature
/// the entry was computed for. A popover reopen with unchanged tips is served
/// from memory instead of re-walking history.
pub type AuthorCache =
    std::sync::Mutex<std::collections::HashMap<String, (String, Vec<BranchAuthor>)>>;
pub fn author_cache() -> &'static AuthorCache {
    static CACHE: std::sync::OnceLock<AuthorCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub fn collect_refs(repo: &Repository) -> Result<GitRefs, AppError> {
    let mut out = GitRefs::default();

    if let Ok(branches) = repo.branches(Some(git2::BranchType::Local)) {
        for b in branches.flatten() {
            if let (Ok(name), Some(target)) = (b.0.name(), b.0.get().target()) {
                out.local_branches.push(GitRef {
                    name: name.to_string(),
                    target: target.to_string(),
                });
            }
        }
    }
    if let Ok(branches) = repo.branches(Some(git2::BranchType::Remote)) {
        for b in branches.flatten() {
            if let (Ok(name), Some(target)) = (b.0.name(), b.0.get().target()) {
                if name.ends_with("/HEAD") {
                    continue;
                }
                out.remote_branches.push(GitRef {
                    name: name.to_string(),
                    target: target.to_string(),
                });
            }
        }
    }
    if let Ok(names) = repo.tag_names(None) {
        for name in names.iter().filter_map(Result::ok) {
            if let Ok(obj) = repo.revparse_single(name) {
                // Peel annotated tags to their commit.
                let target = obj
                    .peel_to_commit()
                    .map(|c| c.id())
                    .unwrap_or_else(|_| obj.id());
                out.tags.push(GitRef {
                    name: name.to_string(),
                    target: target.to_string(),
                });
            }
        }
    }

    match repo.head() {
        Ok(head) => {
            out.detached = head_detached_in(repo);
            if head.is_branch() && !out.detached {
                out.head_branch = head.shorthand().ok().map(str::to_string);
            }
            out.head = head.peel_to_commit().ok().map(|c| c.id().to_string());
        }
        Err(_) => {
            // Unborn branch / empty repo — leave head as None.
        }
    }

    Ok(out)
}

/// One changed file in a commit (vs its first parent, or the empty tree for
/// a root commit).
#[derive(Debug, Clone, Serialize)]
pub struct CommitFile {
    pub path: String,
    /// Porcelain-style letter: A, M, D, R, C, T.
    pub status: String,
}

pub fn diff_files(diff: &git2::Diff<'_>) -> Vec<CommitFile> {
    diff.deltas()
        .map(|delta| {
            let status = match delta.status() {
                git2::Delta::Added => "A",
                git2::Delta::Deleted => "D",
                git2::Delta::Modified => "M",
                git2::Delta::Renamed => "R",
                git2::Delta::Copied => "C",
                git2::Delta::Typechange => "T",
                _ => "M",
            };
            let path = delta
                .new_file()
                .path()
                .or_else(|| delta.old_file().path())
                .map(|p| crate::wire_path::encode_path(p).into_owned())
                .unwrap_or_default();
            CommitFile {
                path,
                status: status.to_string(),
            }
        })
        .collect()
}

/// Unified diff of a single file in `oid` relative to its first parent (root
/// commits diff against the empty tree). Powers the commit-detail panel's
/// per-file diff (#221) — VSCode Git Graph behavioral parity.
pub fn commit_file_diff(repo: &Repository, oid: &str, file_path: &str) -> Result<String, AppError> {
    let commit = repo
        .find_commit(Oid::from_str(oid).map_err(|e| AppError::Other(e.to_string()))?)
        .map_err(|e| AppError::Other(format!("commit not found: {e}")))?;
    let tree = commit.tree().map_err(|e| AppError::Other(e.to_string()))?;
    let parent_tree = commit.parent(0).ok().and_then(|p| p.tree().ok());
    let mut opts = git2::DiffOptions::new();
    opts.pathspec(crate::wire_path::decode_bytes(file_path)?.into_owned())
        .map_err(to_app_err)?;
    // Rename detection needs the whole diff; a pathspec-limited diff shows a
    // rename as delete+add. Acceptable: the detail panel labels renames from
    // git_commit_files, this view just shows content changes.
    let diff = repo
        .diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), Some(&mut opts))
        .map_err(|e| AppError::Other(e.to_string()))?;

    let mut out = String::new();
    diff.print(git2::DiffFormat::Patch, |_delta, _hunk, line| {
        let prefix = match line.origin_value() {
            git2::DiffLineType::Addition => "+",
            git2::DiffLineType::Deletion => "-",
            git2::DiffLineType::Context => " ",
            _ => "",
        };
        out.push_str(prefix);
        out.push_str(&String::from_utf8_lossy(line.content()));
        true
    })
    .map_err(to_app_err)?;
    Ok(out)
}

/// Blocking `git_log` body: collects the stash list, then builds one page.
pub fn load_log(
    repo_path: &str,
    opts: &GitLogOptions,
    cancelled: &AtomicBool,
) -> Result<GitLogPage, AppError> {
    let mut repo = open_repo_at(repo_path)?;
    // stash_foreach needs &mut; collect first, weave during page build.
    let mut stashes: Vec<(usize, String, git2::Oid)> = Vec::new();
    let _ = repo.stash_foreach(|idx, message, oid| {
        stashes.push((idx, message.to_string(), *oid));
        true
    });
    build_log(&repo, opts, stashes, cancelled)
}

/// Blocking `git_refs` body: every branch (local + remote), tag and HEAD.
pub fn load_refs(repo_path: &str) -> Result<GitRefs, AppError> {
    let repo = open_repo_at(repo_path)?;
    collect_refs(&repo)
}

/// Branch → creator map for the branch filter's author filter (#376), cached
/// per repo and invalidated when any branch tip moves (#431).
pub fn branch_authors(repo_path: &str) -> Result<Vec<BranchAuthor>, AppError> {
    let repo = open_repo_at(repo_path)?;
    let branches = gather_branches(&repo);
    let sig = tips_signature(&branches);
    if let Ok(cache) = author_cache().lock() {
        if let Some((cached_sig, authors)) = cache.get(repo_path) {
            if *cached_sig == sig {
                return Ok(authors.clone());
            }
        }
    }
    let authors = collect_branch_authors(&repo, branches)?;
    if let Ok(mut cache) = author_cache().lock() {
        cache.insert(repo_path.to_string(), (sig, authors.clone()));
    }
    Ok(authors)
}

/// The common ancestor of two exact `refs/heads/` or `refs/remotes/` refs,
/// read from full repository history, never a loaded page (#1083).
pub fn merge_base(
    repo_path: &str,
    first_ref: &str,
    second_ref: &str,
) -> Result<Option<String>, AppError> {
    let repo = open_repo_at(repo_path)?;
    let resolve = |name: &str| -> Result<Oid, AppError> {
        if !name.starts_with("refs/heads/") && !name.starts_with("refs/remotes/") {
            return Err(AppError::Other("Select a local or remote branch".into()));
        }
        repo.find_reference(name)
            .and_then(|reference| reference.peel_to_commit())
            .map(|commit| commit.id())
            .map_err(to_app_err)
    };
    let first = resolve(first_ref)?;
    let second = resolve(second_ref)?;
    match repo.merge_base(first, second) {
        Ok(oid) => Ok(Some(oid.to_string())),
        Err(error) if error.code() == git2::ErrorCode::NotFound => Ok(None),
        Err(error) => Err(to_app_err(error)),
    }
}

/// Files changed by `oid` relative to its first parent (root commits diff
/// against the empty tree). Powers the graph's commit-detail panel (#58).
pub fn commit_files(repo_path: &str, oid: &str) -> Result<Vec<CommitFile>, AppError> {
    let repo = open_repo_at(repo_path)?;
    let commit = repo
        .find_commit(Oid::from_str(oid).map_err(|e| AppError::Other(e.to_string()))?)
        .map_err(|e| AppError::Other(format!("commit not found: {e}")))?;
    let tree = commit.tree().map_err(|e| AppError::Other(e.to_string()))?;
    let parent_tree = commit.parent(0).ok().and_then(|p| p.tree().ok());
    let diff = repo
        .diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), None)
        .map_err(|e| AppError::Other(e.to_string()))?;
    Ok(diff_files(&diff))
}

/// Blocking `git_commit_file_diff` body.
pub fn commit_file_diff_at(
    repo_path: &str,
    oid: &str,
    file_path: &str,
) -> Result<String, AppError> {
    let repo = open_repo_at(repo_path)?;
    commit_file_diff(&repo, oid, file_path)
}

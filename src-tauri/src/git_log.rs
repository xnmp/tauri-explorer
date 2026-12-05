//! Git *history* backend for the commit-graph tab (#57).
//!
//! Deliberately separate from `git.rs` (the working-tree / index SCM backend):
//! the concerns are different — this module only reads immutable history
//! (revwalk traversal, refs, topology) and never mutates the repo.
//!
//! ## What the frontend gets
//!
//! `git_log` returns commits in **topological + time order** with each
//! commit's `parents` (full OIDs). The graph renderer computes lane
//! assignment client-side from those parent edges — the backend intentionally
//! does *not* assign lanes or colors. Refs (branches, tags, HEAD) are returned
//! once as a `refs` map keyed by commit OID so the UI can decorate the graph
//! without an extra round-trip.
//!
//! ## Pagination
//!
//! Traversal uses `SORT_TOPOLOGICAL | SORT_TIME` and applies `skip` / `limit`
//! by walking and counting. Tradeoff: skip is O(skip) — libgit2 has no random
//! access into a revwalk — but topological order is *stable* across pages for a
//! fixed tip set, so paging forward (skip = page * limit) yields a consistent,
//! gap-free stream. For very deep repos the cost is dominated by the walk to
//! the current offset, not by decoding commits, and the first page (skip = 0)
//! is cheap. A cursor (last-seen OID) is exposed via `next_cursor` /
//! `has_more` so callers can page without recomputing counts.
//!
//! The blocking core lives in `explorer_platform::git_history` (shared with the
//! GPUI shell, #2022); these commands wrap it. Every command runs under
//! `spawn_blocking` and is cancellable through the shared `TaskRegistry`,
//! mirroring `git.rs`.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub use explorer_platform::git_history::*;

use crate::error::AppError;
use crate::task_registry::TaskRegistry;

static GIT_LOG_TASKS: TaskRegistry = TaskRegistry::new();

/// Branch → creator map for the branch-filter popover's author filter (#376),
/// cached per repo and invalidated when any branch tip moves (#431).
#[tauri::command]
pub async fn git_branch_authors(repo_path: String) -> Result<Vec<BranchAuthor>, AppError> {
    run_blocking(move |_cancelled| branch_authors(&repo_path)).await
}

async fn run_blocking<T, F>(f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(Arc<AtomicBool>) -> Result<T, AppError> + Send + 'static,
{
    let (id, cancelled) = GIT_LOG_TASKS.start();
    let handle = tokio::task::spawn_blocking(move || f(cancelled));
    let result = handle.await;
    GIT_LOG_TASKS.cleanup(id);
    result.map_err(|e| AppError::Other(format!("git log task join: {e}")))?
}

/// Return a page of commit history in topological order, with refs decoration.
#[tauri::command]
pub async fn git_log(
    repo_path: String,
    options: Option<GitLogOptions>,
) -> Result<GitLogPage, AppError> {
    let opts = options.unwrap_or_default();
    run_blocking(move |cancelled| {
        log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
            "git history requested: path={repo_path:?}");
        let page = load_log(&repo_path, &opts, &cancelled);
        log::debug!(target: "tauri_explorer_lib::native_watch_diagnostics",
            "git history completed: path={repo_path:?}, result={:?}",
            page.as_ref().map(|page| (page.commits.len(), page.commits.first().map(|commit| &commit.oid)))
                .map_err(|error| error.to_string()));
        page
    })
    .await
}

/// Return all branches (local + remote), tags, and HEAD for a repo.
#[tauri::command]
pub async fn git_refs(repo_path: String) -> Result<GitRefs, AppError> {
    run_blocking(move |_cancel| load_refs(&repo_path)).await
}

/// Read the common ancestor from full repository history, never a loaded page.
#[tauri::command]
pub async fn git_merge_base(
    repo_path: String,
    first_ref: String,
    second_ref: String,
) -> Result<Option<String>, AppError> {
    run_blocking(move |_cancel| merge_base(&repo_path, &first_ref, &second_ref)).await
}

/// Files changed by `oid` relative to its first parent (root commits diff
/// against the empty tree). Powers the graph's commit-detail panel (#58).
#[tauri::command]
pub async fn git_commit_files(repo_path: String, oid: String) -> Result<Vec<CommitFile>, AppError> {
    run_blocking(move |_cancel| commit_files(&repo_path, &oid)).await
}

/// Unified diff of a single file in `oid` relative to its first parent (#221).
#[tauri::command]
pub async fn git_commit_file_diff(
    repo_path: String,
    oid: String,
    file_path: String,
) -> Result<String, AppError> {
    run_blocking(move |_cancel| commit_file_diff_at(&repo_path, &oid, &file_path)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_common::open_repo;
    use git2::{Oid, Repository};
    use std::fs;
    use std::path::Path;
    use tempfile::TempDir;

    fn no_cancel() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    /// Manual timing probe for page-0 cost on a real repository (#367).
    /// Run with: GIT_LOG_BENCH_REPO=/path/to/big/repo \
    ///   cargo test --release git_log_page0_timing -- --ignored --nocapture
    #[test]
    #[ignore]
    fn git_log_page0_timing() {
        let Ok(path) = std::env::var("GIT_LOG_BENCH_REPO") else {
            eprintln!("set GIT_LOG_BENCH_REPO");
            return;
        };
        let repo = Repository::open(&path).unwrap();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let page =
                build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
            eprintln!(
                "build_log page0: {:?} ({} commits, {} decorated)",
                t.elapsed(),
                page.commits.len(),
                page.refs.len()
            );
        }
        let t = std::time::Instant::now();
        let _ = collect_decorations(&repo).unwrap();
        eprintln!("collect_decorations alone: {:?}", t.elapsed());
    }

    #[test]
    fn commit_file_diff_shows_changes_against_first_parent() {
        let (dir, repo) = init_repo();
        fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        let c1 = commit(&repo, "first", &[]);
        fs::write(dir.path().join("a.txt"), "two\n").unwrap();
        fs::write(dir.path().join("b.txt"), "other\n").unwrap();
        let c2 = commit(&repo, "second", &[c1]);

        let diff = commit_file_diff(&repo, &c2.to_string(), "a.txt").unwrap();
        assert!(diff.contains("-one"), "missing removal: {diff}");
        assert!(diff.contains("+two"), "missing addition: {diff}");
        // Pathspec-limited: the sibling file must not leak in.
        assert!(!diff.contains("b.txt"), "unrelated file leaked: {diff}");

        // Root commit diffs against the empty tree.
        let root_diff = commit_file_diff(&repo, &c1.to_string(), "a.txt").unwrap();
        assert!(root_diff.contains("+one"), "root diff wrong: {root_diff}");

        // Unknown oid errors, unknown path yields an empty diff.
        assert!(commit_file_diff(&repo, "0000", "a.txt").is_err());
        let none = commit_file_diff(&repo, &c2.to_string(), "missing.txt").unwrap();
        assert!(none.trim().is_empty());
    }

    #[test]
    fn stashes_weave_in_before_their_base_commit() {
        let (dir, mut repo) = init_repo();
        std::fs::write(dir.path().join("a.txt"), "one").unwrap();
        let c1 = commit(&repo, "first", &[]);
        std::fs::write(dir.path().join("a.txt"), "two").unwrap();
        let _c2 = commit(&repo, "second", &[c1]);

        // Dirty the tree and stash it (base = HEAD = second).
        std::fs::write(dir.path().join("a.txt"), "dirty").unwrap();
        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        repo.stash_save(&sig, "wip stuff", None).unwrap();

        let mut stashes: Vec<(usize, String, Oid)> = Vec::new();
        repo.stash_foreach(|idx, message, oid| {
            stashes.push((idx, message.to_string(), *oid));
            true
        })
        .unwrap();
        assert_eq!(stashes.len(), 1);

        let page = build_log(&repo, &GitLogOptions::default(), stashes, &no_cancel()).unwrap();
        // stash row sits immediately before its base (second), single parent.
        let stash_pos = page.commits.iter().position(|c| c.stash.is_some()).unwrap();
        let stash_row = &page.commits[stash_pos];
        assert_eq!(stash_row.stash.as_deref(), Some("stash@{0}"));
        assert_eq!(stash_row.parents.len(), 1);
        assert_eq!(page.commits[stash_pos + 1].summary, "second");
        assert_eq!(stash_row.parents[0], page.commits[stash_pos + 1].oid);
    }

    /// #464: a woven stash's `summary` must never carry a leading
    /// newline/whitespace, even though `stash_foreach`'s reflog-backed
    /// message can't produce one in practice (reflog entries are
    /// single-line) — `weave_stashes` is the general seam other producers
    /// (or a future non-reflog message source) could feed a raw string
    /// through, and the detail panel's `white-space: pre-wrap` would render
    /// a leading `\n` as a blank line above the text.
    #[test]
    fn woven_stash_summary_has_no_leading_blank_line() {
        let (dir, repo) = init_repo();
        write(dir.path(), "a.txt", "one");
        let c1 = commit(&repo, "first", &[]);

        // Build a stash commit by hand so its message can carry a leading
        // newline that real `git stash` (reflog-backed) never would.
        write(dir.path(), "a.txt", "two");
        let stash_commit = commit(&repo, "stash body", &[c1]);
        let stashes = vec![(0usize, "\n\nwip stuff".to_string(), stash_commit)];

        let mut commits = vec![CommitInfo {
            oid: c1.to_string(),
            short_oid: short_oid(c1),
            parents: vec![],
            author_name: "Test User".into(),
            author_email: "test@example.com".into(),
            author_time: 0,
            summary: "first".into(),
            stash: None,
        }];
        weave_stashes(&mut commits, stashes, &repo);

        let stash_row = commits.iter().find(|c| c.stash.is_some()).unwrap();
        assert_eq!(stash_row.summary, "wip stuff");
        assert!(
            !stash_row.summary.starts_with('\n'),
            "leading newline survived: {:?}",
            stash_row.summary
        );
    }

    #[test]
    fn branch_filter_walks_only_selected_tips() {
        let (dir, repo) = init_repo();
        let p = dir.path().to_path_buf();
        write(&p, "a.txt", "one");
        let c1 = commit(&repo, "base", &[]);
        // Side branch off base, with its own tip; main advances separately.
        repo.branch("side", &repo.find_commit(c1).unwrap(), false)
            .unwrap();
        write(&p, "a.txt", "two");
        let _main_tip = commit(&repo, "main tip", &[c1]);
        repo.set_head("refs/heads/side").unwrap();
        write(&p, "b.txt", "side");
        let _side_tip = commit(&repo, "side tip", &[c1]);

        // Unfiltered: both tips plus the shared base.
        let all = build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        assert_eq!(all.commits.len(), 3);

        // Filtered to main: the side tip drops out — even though HEAD is on
        // side (the filter replaces the HEAD seed, it does not add to it).
        let opts = GitLogOptions {
            branches: Some(vec!["main".into()]),
            ..Default::default()
        };
        let page = build_log(&repo, &opts, Vec::new(), &no_cancel()).unwrap();
        let sums: Vec<_> = page.commits.iter().map(|c| c.summary.as_str()).collect();
        assert!(sums.contains(&"main tip"), "missing main tip: {sums:?}");
        assert!(sums.contains(&"base"), "missing shared base: {sums:?}");
        assert!(
            !sums.contains(&"side tip"),
            "filtered branch leaked: {sums:?}"
        );

        // Unresolvable names are ignored; nothing resolvable → empty page.
        let opts = GitLogOptions {
            branches: Some(vec!["no-such-branch".into()]),
            ..Default::default()
        };
        let empty = build_log(&repo, &opts, Vec::new(), &no_cancel()).unwrap();
        assert!(empty.commits.is_empty());
    }

    #[test]
    fn git_log_file_path_filter_returns_only_commits_that_touch_the_path() {
        let (dir, repo) = init_repo();
        let p = dir.path().to_path_buf();
        write(&p, "tracked.txt", "one");
        let first = commit(&repo, "add tracked file", &[]);
        write(&p, "other.txt", "unrelated");
        let second = commit(&repo, "change another file", &[first]);
        write(&p, "tracked.txt", "two");
        let third = commit(&repo, "update tracked file", &[second]);

        let filtered = build_log(
            &repo,
            &GitLogOptions {
                file_path: Some("tracked.txt".into()),
                ..Default::default()
            },
            Vec::new(),
            &no_cancel(),
        )
        .unwrap();
        let summaries: Vec<_> = filtered
            .commits
            .iter()
            .map(|commit| commit.summary.as_str())
            .collect();
        assert_eq!(summaries, vec!["update tracked file", "add tracked file"]);

        // A stash attached to a matching base is not itself a match when its
        // own first-parent diff only changes another path.
        write(&p, "other.txt", "stashed change");
        let unrelated_stash = commit(&repo, "unrelated stash", &[third]);
        repo.find_reference("refs/heads/main")
            .unwrap()
            .set_target(third, "restore branch after synthetic stash")
            .unwrap();
        let filtered_with_stash = build_log(
            &repo,
            &GitLogOptions {
                file_path: Some("tracked.txt".into()),
                ..Default::default()
            },
            vec![(0, "unrelated stash".into(), unrelated_stash)],
            &no_cancel(),
        )
        .unwrap();
        assert!(
            filtered_with_stash
                .commits
                .iter()
                .all(|commit| commit.stash.is_none()),
            "a stash that did not touch the path leaked into filtered history"
        );

        let cleared = build_log(
            &repo,
            &GitLogOptions {
                file_path: Some("  ".into()),
                ..Default::default()
            },
            Vec::new(),
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(
            cleared.commits.len(),
            3,
            "blank path must restore all commits"
        );
    }

    #[test]
    fn branch_authors_report_the_branch_creator_not_the_tip_committer() {
        let (dir, repo) = init_repo();
        let p = dir.path().to_path_buf();
        write(&p, "a.txt", "one");
        let base = commit(&repo, "base", &[]);

        // Branch created by Creator; a later commit on it by Other. The
        // branch's author must be Creator (first unique commit), not Other.
        repo.branch("topic", &repo.find_commit(base).unwrap(), false)
            .unwrap();
        repo.set_head("refs/heads/topic").unwrap();
        let creator = git2::Signature::now("Creator", "c@x").unwrap();
        let other = git2::Signature::now("Other", "o@x").unwrap();
        let tree = repo.find_commit(base).unwrap().tree().unwrap();
        let first = repo
            .commit(
                Some("HEAD"),
                &creator,
                &creator,
                "start topic",
                &tree,
                &[&repo.find_commit(base).unwrap()],
            )
            .unwrap();
        let second = repo
            .commit(
                Some("HEAD"),
                &other,
                &other,
                "continue topic",
                &tree,
                &[&repo.find_commit(first).unwrap()],
            )
            .unwrap();
        let _ = second;
        // Trunk: switch HEAD back to main so topic's commits are "unique".
        repo.set_head("refs/heads/main").unwrap();

        let authors = collect_branch_authors(&repo, gather_branches(&repo)).unwrap();
        let topic = authors.iter().find(|b| b.name == "topic").unwrap();
        assert_eq!(topic.author, "Creator");
        // Fully-merged branch (points at trunk history): falls back to tip author.
        let main = authors.iter().find(|b| b.name == "main").unwrap();
        assert_eq!(main.author, "Test User");
    }

    #[test]
    fn branch_authors_cache_invalidates_when_a_tip_moves() {
        // The single-walk author computation is cached per repo, keyed by the
        // tip signature. A new commit on a branch moves its tip → the signature
        // changes → the cache must recompute (not serve the stale author).
        let (dir, repo) = init_repo();
        let p = dir.path().to_path_buf();
        write(&p, "a.txt", "one");
        let base = commit(&repo, "base", &[]);
        repo.branch("topic", &repo.find_commit(base).unwrap(), false)
            .unwrap();

        let branches = gather_branches(&repo);
        let sig1 = tips_signature(&branches);

        // Advance topic with a commit by a distinct author.
        repo.set_head("refs/heads/topic").unwrap();
        let alice = git2::Signature::now("Alice", "a@x").unwrap();
        let tree = repo.find_commit(base).unwrap().tree().unwrap();
        repo.commit(
            Some("HEAD"),
            &alice,
            &alice,
            "topic work",
            &tree,
            &[&repo.find_commit(base).unwrap()],
        )
        .unwrap();
        repo.set_head("refs/heads/main").unwrap();

        let sig2 = tips_signature(&gather_branches(&repo));
        assert_ne!(sig1, sig2, "moving a tip must change the signature");

        let authors = collect_branch_authors(&repo, gather_branches(&repo)).unwrap();
        let topic = authors.iter().find(|b| b.name == "topic").unwrap();
        assert_eq!(topic.author, "Alice", "single walk attributes the creator");
    }

    #[test]
    fn paging_by_cursor_is_gap_free_and_ignores_skip() {
        // Cursor resume walks from the tips, discards up to and including the
        // cursor OID, then collects — gap-free without any numeric skip.
        let (dir, repo) = init_repo();
        let p = dir.path().to_path_buf();
        let mut oids = Vec::new();
        for i in 0..8 {
            write(&p, "f.txt", &format!("v{i}"));
            let parents: Vec<Oid> = oids.last().copied().into_iter().collect();
            oids.push(commit(&repo, &format!("c{i}"), &parents));
        }

        let page1 = build_log(
            &repo,
            &GitLogOptions {
                limit: Some(3),
                ..Default::default()
            },
            Vec::new(),
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(
            page1
                .commits
                .iter()
                .map(|c| c.summary.as_str())
                .collect::<Vec<_>>(),
            vec!["c7", "c6", "c5"],
        );
        let cursor = page1.next_cursor.clone().unwrap();
        assert_eq!(cursor, page1.commits[2].oid);

        // Resume from the cursor; `skip` is deliberately a wrong value to prove
        // the cursor path ignores it.
        let page2 = build_log(
            &repo,
            &GitLogOptions {
                limit: Some(3),
                skip: 999,
                cursor: Some(cursor),
                ..Default::default()
            },
            Vec::new(),
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(
            page2
                .commits
                .iter()
                .map(|c| c.summary.as_str())
                .collect::<Vec<_>>(),
            vec!["c4", "c3", "c2"],
            "cursor resumes exactly after the cursor OID, gap-free",
        );
        assert!(page2.has_more);
    }

    #[test]
    fn paging_by_cursor_survives_a_woven_stash() {
        // The #432 numeric-skip off-by-N: a woven stash row inflates the row
        // count. The cursor keys on a REAL commit OID, so resume is immune —
        // no real commit is dropped at the stash page boundary.
        let (dir, mut repo) = init_repo();
        let p = dir.path().to_path_buf();
        let mut oids = Vec::new();
        for i in 0..6 {
            write(&p, "f.txt", &format!("v{i}"));
            let parents: Vec<Oid> = oids.last().copied().into_iter().collect();
            oids.push(commit(&repo, &format!("c{i}"), &parents));
        }
        write(&p, "f.txt", "dirty");
        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        repo.stash_save(&sig, "wip", None).unwrap();

        fn stashes(repo: &mut Repository) -> Vec<(usize, String, Oid)> {
            let mut s = Vec::new();
            repo.stash_foreach(|idx, msg, oid| {
                s.push((idx, msg.to_string(), *oid));
                true
            })
            .unwrap();
            s
        }
        let real = |page: &GitLogPage| -> Vec<String> {
            page.commits
                .iter()
                .filter(|c| c.stash.is_none())
                .map(|c| c.summary.clone())
                .collect()
        };

        let s = stashes(&mut repo);
        let page1 = build_log(
            &repo,
            &GitLogOptions {
                limit: Some(3),
                ..Default::default()
            },
            s,
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(real(&page1), vec!["c5", "c4", "c3"]);
        // next_cursor is the last REAL commit (c3), not the woven stash row.
        let cursor = page1.next_cursor.clone().unwrap();

        let s = stashes(&mut repo);
        let page2 = build_log(
            &repo,
            &GitLogOptions {
                limit: Some(3),
                cursor: Some(cursor),
                ..Default::default()
            },
            s,
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(
            real(&page2),
            vec!["c2", "c1", "c0"],
            "cursor resume drops no real commit at the stash boundary",
        );
    }

    #[test]
    fn exclude_branches_drops_a_tip_without_unseeding_head_or_local_only() {
        let (dir, repo) = init_repo();
        let p = dir.path().to_path_buf();
        write(&p, "a.txt", "one");
        let base = commit(&repo, "base", &[]);
        write(&p, "a.txt", "two");
        let _tip = commit(&repo, "main tip", &[base]);

        // origin/legacy: a remote-only branch with a commit of its own.
        // origin/main: a remote that local `main` tracks, ALSO ahead by one —
        // local_only is what hides that, and it must keep working.
        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        let base_commit = repo.find_commit(base).unwrap();
        let tree = base_commit.tree().unwrap();
        let legacy_tip = repo
            .commit(None, &sig, &sig, "remote only", &tree, &[&base_commit])
            .unwrap();
        repo.reference("refs/remotes/origin/legacy", legacy_tip, true, "sim")
            .unwrap();
        let ahead = repo
            .commit(
                None,
                &sig,
                &sig,
                "origin/main ahead",
                &tree,
                &[&base_commit],
            )
            .unwrap();
        repo.reference("refs/remotes/origin/main", ahead, true, "sim")
            .unwrap();

        let summaries = |o: &GitLogOptions| -> Vec<String> {
            build_log(&repo, o, Vec::new(), &no_cancel())
                .unwrap()
                .commits
                .into_iter()
                .map(|c| c.summary)
                .collect()
        };

        // Subtracting the remote-only tip hides its commit and nothing else:
        // HEAD's history and the tracked remote's are still walked.
        let excluded = GitLogOptions {
            exclude_branches: Some(vec!["origin/legacy".into()]),
            ..Default::default()
        };
        let sums = summaries(&excluded);
        assert!(!sums.contains(&"remote only".to_string()), "{sums:?}");
        assert!(sums.contains(&"main tip".to_string()), "{sums:?}");
        assert!(sums.contains(&"origin/main ahead".to_string()), "{sums:?}");

        // Composes with local_only instead of overriding it: an explicit
        // `branches` list would have made "origin/main ahead" reappear.
        let both = GitLogOptions {
            exclude_branches: Some(vec!["origin/legacy".into()]),
            local_only: true,
            ..Default::default()
        };
        let sums = summaries(&both);
        assert!(!sums.contains(&"remote only".to_string()), "{sums:?}");
        assert!(!sums.contains(&"origin/main ahead".to_string()), "{sums:?}");
        assert!(sums.contains(&"main tip".to_string()), "{sums:?}");

        // Subtracts from an explicit selection too (#342 + #515 composed):
        // selecting only the excluded branch walks nothing.
        let selected = GitLogOptions {
            branches: Some(vec!["origin/legacy".into()]),
            exclude_branches: Some(vec!["origin/legacy".into()]),
            ..Default::default()
        };
        assert!(summaries(&selected).is_empty());

        // Excluding an unknown name changes nothing.
        let noop = GitLogOptions {
            exclude_branches: Some(vec!["does/not/exist".into()]),
            ..Default::default()
        };
        assert_eq!(summaries(&noop), summaries(&GitLogOptions::default()));
    }

    #[test]
    fn local_only_hides_remote_only_history() {
        let (dir, repo) = init_repo();
        let p = dir.path().to_path_buf();
        write(&p, "a.txt", "one");
        let base = commit(&repo, "base", &[]);
        write(&p, "a.txt", "two");
        let _tip = commit(&repo, "main tip", &[base]);

        // A commit reachable ONLY from a remote-tracking ref: committed with
        // no ref update (HEAD untouched), then pointed to by refs/remotes/….
        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        let base_commit = repo.find_commit(base).unwrap();
        let tree = base_commit.tree().unwrap();
        let remote_tip = repo
            .commit(None, &sig, &sig, "remote only", &tree, &[&base_commit])
            .unwrap();
        repo.reference("refs/remotes/origin/legacy", remote_tip, true, "sim")
            .unwrap();

        let all = build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        let sums: Vec<_> = all.commits.iter().map(|c| c.summary.as_str()).collect();
        assert!(
            sums.contains(&"remote only"),
            "unfiltered must include remote history: {sums:?}"
        );

        let opts = GitLogOptions {
            local_only: true,
            ..Default::default()
        };
        let page = build_log(&repo, &opts, Vec::new(), &no_cancel()).unwrap();
        let sums: Vec<_> = page.commits.iter().map(|c| c.summary.as_str()).collect();
        assert!(
            !sums.contains(&"remote only"),
            "local_only leaked remote-only history: {sums:?}"
        );
        assert!(
            sums.contains(&"main tip"),
            "local history missing: {sums:?}"
        );
    }

    // APFS rejects invalid UTF-8 filenames before the operation can run.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_raw_named_commit_file_is_reported_and_diffed_at_its_wire_path() {
        use std::os::unix::ffi::OsStrExt;
        let (dir, repo) = init_repo();
        let raw = dir.path().join(std::ffi::OsStr::from_bytes(b"bad\xff.txt"));
        fs::write(&raw, "v1\n").unwrap();
        write(dir.path(), "bad\u{FFFD}.txt", "look-alike\n");
        let first = commit(&repo, "first", &[]);
        fs::write(&raw, "v2\n").unwrap();
        let second = commit(&repo, "second", &[first]);
        write(dir.path(), "bad\u{FFFD}.txt", "look-alike changed\n");
        commit(&repo, "look-alike only", &[second]);
        let root = crate::wire_path::encode_path(dir.path()).into_owned();
        let files =
            tauri::async_runtime::block_on(git_commit_files(root.clone(), second.to_string()))
                .unwrap();
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["bad\u{EFFF}.txt"]);
        let diff = tauri::async_runtime::block_on(git_commit_file_diff(
            root.clone(),
            second.to_string(),
            files[0].path.clone(),
        ))
        .unwrap();
        assert!(diff.contains("-v1") && diff.contains("+v2"), "{diff}");
        let history = tauri::async_runtime::block_on(git_log(
            root,
            Some(GitLogOptions {
                file_path: Some(files[0].path.clone()),
                ..Default::default()
            }),
        ))
        .unwrap();
        let summaries: Vec<&str> = history
            .commits
            .iter()
            .map(|commit| commit.summary.as_str())
            .collect();
        assert_eq!(summaries, ["second", "first"]);
    }

    fn init_repo() -> (TempDir, Repository) {
        let dir = TempDir::new().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        {
            let mut cfg = repo.config().unwrap();
            cfg.set_str("user.name", "Test User").unwrap();
            cfg.set_str("user.email", "test@example.com").unwrap();
            cfg.set_str("commit.gpgsign", "false").unwrap();
        }
        // Pin the default branch so tests don't depend on the host's
        // init.defaultBranch (master vs main).
        repo.set_head("refs/heads/main").unwrap();
        // Reopen to avoid holding a config borrow.
        let repo = Repository::open(dir.path()).unwrap();
        (dir, repo)
    }

    fn write(dir: &Path, rel: &str, contents: &str) {
        fs::write(dir.join(rel), contents).unwrap();
    }

    /// Commit the current worktree; returns the new commit OID. `parents` are
    /// explicit so we can build merges.
    fn commit(repo: &Repository, msg: &str, parents: &[Oid]) -> Oid {
        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        let mut index = repo.index().unwrap();
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        index.write().unwrap();
        let tree_oid = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_oid).unwrap();
        let parent_commits: Vec<git2::Commit> = parents
            .iter()
            .map(|p| repo.find_commit(*p).unwrap())
            .collect();
        let parent_refs: Vec<&git2::Commit> = parent_commits.iter().collect();
        repo.commit(Some("HEAD"), &sig, &sig, msg, &tree, &parent_refs)
            .unwrap()
    }

    /// Linear history: c1 -> c2 -> c3 on HEAD.
    fn linear_repo() -> (TempDir, Repository, Vec<Oid>) {
        let (dir, repo) = init_repo();
        let p = dir.path().to_path_buf();
        write(&p, "a.txt", "1");
        let c1 = commit(&repo, "first", &[]);
        write(&p, "a.txt", "2");
        let c2 = commit(&repo, "second", &[c1]);
        write(&p, "a.txt", "3");
        let c3 = commit(&repo, "third", &[c2]);
        (dir, repo, vec![c1, c2, c3])
    }

    #[test]
    fn linear_history_is_newest_first() {
        let (_dir, repo, oids) = linear_repo();
        let page = build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        assert_eq!(page.commits.len(), 3);
        // Topological + time: newest (c3) first.
        assert_eq!(page.commits[0].oid, oids[2].to_string());
        assert_eq!(page.commits[2].oid, oids[0].to_string());
        assert_eq!(page.commits[0].summary, "third");
        // Root commit has no parents.
        assert!(page.commits[2].parents.is_empty());
        // Each non-root has exactly one parent pointing at its predecessor.
        assert_eq!(page.commits[0].parents, vec![oids[1].to_string()]);
        assert!(!page.has_more);
    }

    #[test]
    fn short_oid_is_seven_chars_and_prefixes_full() {
        let (_dir, repo, _oids) = linear_repo();
        let page = build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        for c in &page.commits {
            assert_eq!(c.short_oid.len(), 7);
            assert!(c.oid.starts_with(&c.short_oid));
            assert_eq!(c.author_name, "Test User");
            assert_eq!(c.author_email, "test@example.com");
            assert!(c.author_time > 0);
        }
    }

    #[test]
    fn merge_commit_exposes_two_parents() {
        let (dir, repo) = init_repo();
        let p = dir.path().to_path_buf();
        write(&p, "base.txt", "base");
        let base = commit(&repo, "base", &[]);

        // feature branch
        repo.branch("feature", &repo.find_commit(base).unwrap(), false)
            .unwrap();
        repo.set_head("refs/heads/feature").unwrap();
        repo.checkout_head(Some(git2::build::CheckoutBuilder::new().force()))
            .unwrap();
        write(&p, "feature.txt", "f");
        let feat = commit(&repo, "feature work", &[base]);

        // back to main, diverge
        repo.set_head("refs/heads/main").unwrap();
        repo.checkout_head(Some(git2::build::CheckoutBuilder::new().force()))
            .unwrap();
        write(&p, "main.txt", "m");
        let main_c = commit(&repo, "main work", &[base]);

        // merge feature into main
        let merge = commit(&repo, "merge feature", &[main_c, feat]);

        let page = build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        let merge_info = page
            .commits
            .iter()
            .find(|c| c.oid == merge.to_string())
            .expect("merge commit present");
        assert_eq!(merge_info.parents.len(), 2, "merge has two parents");
        assert_eq!(merge_info.parents[0], main_c.to_string());
        assert_eq!(merge_info.parents[1], feat.to_string());
        // All four distinct commits are reachable.
        assert_eq!(page.commits.len(), 4);
    }

    #[test]
    fn refs_decoration_marks_head_branches_and_tags() {
        let (dir, repo, oids) = linear_repo();
        let tip = oids[2];
        // Annotated tag on the middle commit.
        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        let mid = repo.find_object(oids[1], None).unwrap();
        repo.tag("v1.0", &mid, &sig, "release 1.0", false).unwrap();
        let _ = dir;

        let page = build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();

        // HEAD + branch on the tip.
        let tip_refs = page.refs.get(&tip.to_string()).expect("tip decorated");
        assert!(tip_refs.iter().any(|r| r.kind == RefKind::Head));
        assert!(tip_refs
            .iter()
            .any(|r| r.kind == RefKind::LocalBranch && r.name == "main"));

        // The page reports the checked-out branch so the graph can highlight
        // only it when several branches share the HEAD commit (#433).
        assert_eq!(page.head_branch.as_deref(), Some("main"));

        // Tag on the middle commit.
        let mid_refs = page.refs.get(&oids[1].to_string()).expect("mid decorated");
        assert!(mid_refs
            .iter()
            .any(|r| r.kind == RefKind::Tag && r.name == "v1.0"));
    }

    #[test]
    fn pagination_boundaries_are_stable_and_gap_free() {
        let (dir, repo) = init_repo();
        let p = dir.path().to_path_buf();
        let mut oids = Vec::new();
        for i in 0..10 {
            write(&p, "f.txt", &format!("v{i}"));
            let parents: Vec<Oid> = oids.last().copied().into_iter().collect();
            oids.push(commit(&repo, &format!("c{i}"), &parents));
        }

        // Page 1: skip 0, limit 4.
        let page1 = build_log(
            &repo,
            &GitLogOptions {
                skip: 0,
                limit: Some(4),
                ..Default::default()
            },
            Vec::new(),
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(page1.commits.len(), 4);
        assert!(page1.has_more);
        assert_eq!(
            page1.next_cursor.as_deref(),
            Some(page1.commits[3].oid.as_str())
        );

        // Page 2: skip 4, limit 4.
        let page2 = build_log(
            &repo,
            &GitLogOptions {
                skip: 4,
                limit: Some(4),
                ..Default::default()
            },
            Vec::new(),
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(page2.commits.len(), 4);
        assert!(page2.has_more);

        // Page 3: skip 8, limit 4 → only 2 remain, no more pages.
        let page3 = build_log(
            &repo,
            &GitLogOptions {
                skip: 8,
                limit: Some(4),
                ..Default::default()
            },
            Vec::new(),
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(page3.commits.len(), 2);
        assert!(!page3.has_more);

        // No overlaps, no gaps: concatenation equals the full ordered walk.
        let full = build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        let paged: Vec<String> = page1
            .commits
            .iter()
            .chain(&page2.commits)
            .chain(&page3.commits)
            .map(|c| c.oid.clone())
            .collect();
        let expected: Vec<String> = full.commits.iter().map(|c| c.oid.clone()).collect();
        assert_eq!(paged, expected);
    }

    #[test]
    fn paging_by_real_commit_count_is_gap_free_with_woven_stash() {
        // A stash woven into a page adds a synthetic row, so the frontend must
        // page by the REAL commit count, not the returned row count. Paging by
        // the row count (the #432 off-by-N bug) silently skips a real commit at
        // every page boundary after a stash.
        let (dir, mut repo) = init_repo();
        let p = dir.path().to_path_buf();
        let mut oids = Vec::new();
        for i in 0..6 {
            write(&p, "f.txt", &format!("v{i}"));
            let parents: Vec<Oid> = oids.last().copied().into_iter().collect();
            oids.push(commit(&repo, &format!("c{i}"), &parents));
        }
        // Stash on top of HEAD (base = c5, the tip → woven into page 1).
        write(&p, "f.txt", "dirty");
        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        repo.stash_save(&sig, "wip", None).unwrap();

        fn stashes(repo: &mut Repository) -> Vec<(usize, String, Oid)> {
            let mut s = Vec::new();
            repo.stash_foreach(|idx, msg, oid| {
                s.push((idx, msg.to_string(), *oid));
                true
            })
            .unwrap();
            s
        }

        let real = |page: &GitLogPage| -> Vec<String> {
            page.commits
                .iter()
                .filter(|c| c.stash.is_none())
                .map(|c| c.summary.clone())
                .collect()
        };

        // Page 1: limit 3 → 3 real commits (c5,c4,c3) plus the woven stash row.
        let s = stashes(&mut repo);
        let page1 = build_log(
            &repo,
            &GitLogOptions {
                skip: 0,
                limit: Some(3),
                ..Default::default()
            },
            s,
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(real(&page1), vec!["c5", "c4", "c3"]);
        assert!(
            page1.commits.iter().any(|c| c.stash.is_some()),
            "stash woven into page 1"
        );
        // Row count exceeds the real-commit count by exactly the stash row.
        assert_eq!(page1.commits.len(), real(&page1).len() + 1);

        // Correct: skip by the REAL commit count (3) → continues at c2, no gap.
        let s = stashes(&mut repo);
        let page2 = build_log(
            &repo,
            &GitLogOptions {
                skip: real(&page1).len(),
                limit: Some(3),
                ..Default::default()
            },
            s,
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(
            real(&page2),
            vec!["c2", "c1", "c0"],
            "no commit skipped at the stash page boundary"
        );

        // The bug: skipping by the ROW count (4) drops c2.
        let s = stashes(&mut repo);
        let buggy = build_log(
            &repo,
            &GitLogOptions {
                skip: page1.commits.len(),
                limit: Some(3),
                ..Default::default()
            },
            s,
            &no_cancel(),
        )
        .unwrap();
        assert_eq!(
            real(&buggy),
            vec!["c1", "c0"],
            "row-count skip drops c2 (documents the off-by-N)"
        );
    }

    #[test]
    fn skip_past_end_returns_empty() {
        let (_dir, repo, _oids) = linear_repo();
        let page = build_log(
            &repo,
            &GitLogOptions {
                skip: 100,
                limit: Some(10),
                ..Default::default()
            },
            Vec::new(),
            &no_cancel(),
        )
        .unwrap();
        assert!(page.commits.is_empty());
        assert!(!page.has_more);
        assert!(page.next_cursor.is_none());
    }

    #[test]
    fn non_repo_path_errors() {
        let dir = TempDir::new().unwrap();
        let err = open_repo(dir.path());
        assert!(err.is_err(), "opening a non-repo dir must error");
    }

    #[test]
    fn empty_repo_yields_no_commits() {
        let (dir, repo) = init_repo();
        let _ = dir;
        let page = build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        assert!(page.commits.is_empty());
        assert!(!page.has_more);
    }

    #[test]
    fn git_refs_lists_branches_and_head() {
        let (_dir, repo, oids) = linear_repo();
        repo.branch("dev", &repo.find_commit(oids[1]).unwrap(), false)
            .unwrap();
        let refs = collect_refs(&repo).unwrap();
        assert!(refs.local_branches.iter().any(|b| b.name == "main"));
        assert!(refs.local_branches.iter().any(|b| b.name == "dev"));
        assert_eq!(refs.head_branch.as_deref(), Some("main"));
        assert_eq!(refs.head.as_deref(), Some(oids[2].to_string().as_str()));
        assert!(!refs.detached);
    }

    // =====================================================================
    // #431 perf-claim VERIFICATION (adversarial). Added by verify/431-perf.
    // These MEASURE the claims that the perf commit argued only by
    // complexity analysis: single-revwalk author scan, tip-keyed author
    // cache invalidation + no-rewalk, and gap-free cursor paging.
    // =====================================================================

    use std::process::Command;
    use std::time::Instant;

    /// Fast commit: constant empty tree, explicit author name + monotonic
    /// author time, explicit parents, optional ref update. Avoids the
    /// worktree add_all round-trip so we can build ~10k-commit repos quickly.
    fn fast_commit(
        repo: &Repository,
        author_name: &str,
        secs: i64,
        tree: &git2::Tree,
        parents: &[Oid],
        update_ref: Option<&str>,
    ) -> Oid {
        let when = git2::Time::new(secs, 0);
        let sig = git2::Signature::new(author_name, &format!("{author_name}@x"), &when).unwrap();
        let parent_commits: Vec<git2::Commit> = parents
            .iter()
            .map(|p| repo.find_commit(*p).unwrap())
            .collect();
        let parent_refs: Vec<&git2::Commit> = parent_commits.iter().collect();
        repo.commit(update_ref, &sig, &sig, "c", tree, &parent_refs)
            .unwrap()
    }

    /// Synthetic repo: a shared trunk of `trunk_n` commits (HEAD = main), then
    /// `branches` feature branches each with `per_branch` UNIQUE commits by a
    /// distinct author, forked off the trunk tip. `feat{i}`'s creator is
    /// `Author{i}` (author of its first unique commit).
    fn build_author_repo(
        trunk_n: usize,
        branches: usize,
        per_branch: usize,
    ) -> (TempDir, Repository) {
        let (dir, repo) = init_repo();
        let empty = {
            let mut idx = repo.index().unwrap();
            idx.clear().unwrap();
            repo.find_tree(idx.write_tree().unwrap()).unwrap()
        };
        let mut t = 1i64;
        // Trunk on main.
        let mut parent: Option<Oid> = None;
        for _ in 0..trunk_n {
            t += 1;
            let ps: Vec<Oid> = parent.into_iter().collect();
            parent = Some(fast_commit(
                &repo,
                "Trunk",
                t,
                &empty,
                &ps,
                Some("refs/heads/main"),
            ));
        }
        let trunk_tip = parent.expect("trunk has commits");
        repo.set_head("refs/heads/main").unwrap();
        // Feature branches, each with distinct unique commits.
        for b in 0..branches {
            let author = format!("Author{b}");
            let mut p = trunk_tip;
            for _ in 0..per_branch {
                t += 1;
                p = fast_commit(&repo, &author, t, &empty, &[p], None);
            }
            repo.reference(&format!("refs/heads/feat{b}"), p, true, "")
                .unwrap();
        }
        drop(empty); // release the borrow of `repo` before moving it out
        (dir, repo)
    }

    // ---- Ported PRE-FIX (39317a9) author scan: per-branch revwalk. ----
    // Kept byte-faithful to the old `branch_creator` / `collect_branch_authors`
    // so we time the OLD algorithm against the NEW one on the SAME repo (no API
    // drift: both use the same git2 surface).
    const OLD_AUTHOR_WALK_CAP: usize = 2000;
    fn old_branch_creator(repo: &Repository, tip: Oid, trunk: Option<Oid>) -> Option<String> {
        let mut walk = repo.revwalk().ok()?;
        walk.push(tip).ok()?;
        if let Some(t) = trunk {
            if t != tip {
                let _ = walk.hide(t);
            }
        }
        let mut last: Option<String> = None;
        for (i, step) in walk.enumerate() {
            if i >= OLD_AUTHOR_WALK_CAP {
                break;
            }
            let Ok(oid) = step else { break };
            if let Ok(commit) = repo.find_commit(oid) {
                last = Some(commit.author().name().unwrap_or("").to_string());
            }
        }
        last.filter(|s| !s.is_empty())
    }
    fn old_collect_branch_authors(repo: &Repository) -> Vec<BranchAuthor> {
        let trunk = repo.head().ok().and_then(|h| h.target());
        let mut out = Vec::new();
        for (branch, btype) in repo.branches(None).unwrap().flatten() {
            let Some(name) = branch.name().ok().flatten().map(str::to_string) else {
                continue;
            };
            if name.ends_with("/HEAD") {
                continue;
            }
            let Some(tip) = branch.get().target() else {
                continue;
            };
            let author = old_branch_creator(repo, tip, trunk).or_else(|| {
                repo.find_commit(tip)
                    .ok()
                    .map(|c| c.author().name().unwrap_or("").to_string())
            });
            out.push(BranchAuthor {
                name,
                author: author.unwrap_or_default(),
                remote: btype == git2::BranchType::Remote,
            });
        }
        out
    }

    /// CORRECTNESS: the ported-old and new author scans must AGREE on creators
    /// (so any timing difference is apples-to-apples, not a behavior change).
    #[test]
    fn old_and_new_author_scans_agree() {
        let (_dir, repo) = build_author_repo(40, 6, 12);
        let mut new = collect_branch_authors(&repo, gather_branches(&repo)).unwrap();
        let mut old = old_collect_branch_authors(&repo);
        new.sort_by(|a, b| a.name.cmp(&b.name));
        old.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(new.len(), old.len());
        for (n, o) in new.iter().zip(old.iter()) {
            assert_eq!(n.name, o.name);
            assert_eq!(n.author, o.author, "creator mismatch for {}", n.name);
        }
        // Spot-check a couple of known creators.
        assert_eq!(
            new.iter().find(|b| b.name == "feat0").unwrap().author,
            "Author0"
        );
        assert_eq!(
            new.iter().find(|b| b.name == "feat5").unwrap().author,
            "Author5"
        );
    }

    /// MEASUREMENT (Claim 1). Times the NEW single-walk scan vs the ported OLD
    /// per-branch scan on the prescribed topology (30 branches × 300 unique +
    /// 2000-commit trunk) AND a stacked topology where branches overlap. Run:
    ///   cargo test --release -p tauri-explorer author_scan_timing \
    ///     -- --ignored --nocapture
    #[test]
    #[ignore]
    fn author_scan_timing() {
        for (label, trunk, branches, per) in [(
            "independent 30x300 / trunk 2000",
            2000usize,
            30usize,
            300usize,
        )] {
            let (_dir, repo) = build_author_repo(trunk, branches, per);
            // Warm caches (object db) so both see the same starting state.
            let _ = collect_branch_authors(&repo, gather_branches(&repo)).unwrap();
            let _ = old_collect_branch_authors(&repo);

            let reps = 5;
            let t0 = Instant::now();
            for _ in 0..reps {
                let _ = old_collect_branch_authors(&repo);
            }
            let old = t0.elapsed() / reps;
            let t1 = Instant::now();
            for _ in 0..reps {
                let _ = collect_branch_authors(&repo, gather_branches(&repo)).unwrap();
            }
            let new = t1.elapsed() / reps;
            eprintln!(
                "[author_scan/{label}] OLD per-branch = {:?} | NEW single-walk = {:?} | speedup = {:.2}x",
                old,
                new,
                old.as_secs_f64() / new.as_secs_f64().max(1e-9)
            );
        }

        // Stacked topology: feat{i} builds on feat{i-1}, so the old per-branch
        // walk re-decodes lower layers O(n^2); the new single walk decodes each
        // once. This is where the complexity win actually bites.
        {
            let (_dir, repo) = init_repo();
            let empty = {
                let mut idx = repo.index().unwrap();
                idx.clear().unwrap();
                repo.find_tree(idx.write_tree().unwrap()).unwrap()
            };
            let mut t = 1i64;
            t += 1;
            let base = fast_commit(&repo, "Trunk", t, &empty, &[], Some("refs/heads/main"));
            repo.set_head("refs/heads/main").unwrap();
            let layers = 40usize;
            let per = 50usize;
            let mut p = base;
            for i in 0..layers {
                for _ in 0..per {
                    t += 1;
                    p = fast_commit(&repo, &format!("Author{i}"), t, &empty, &[p], None);
                }
                repo.reference(&format!("refs/heads/stack{i}"), p, true, "")
                    .unwrap();
            }
            let _ = collect_branch_authors(&repo, gather_branches(&repo)).unwrap();
            let _ = old_collect_branch_authors(&repo);
            let reps = 5;
            let t0 = Instant::now();
            for _ in 0..reps {
                let _ = old_collect_branch_authors(&repo);
            }
            let old = t0.elapsed() / reps;
            let t1 = Instant::now();
            for _ in 0..reps {
                let _ = collect_branch_authors(&repo, gather_branches(&repo)).unwrap();
            }
            let new = t1.elapsed() / reps;
            eprintln!(
                "[author_scan/stacked {layers}x{per}] OLD per-branch = {:?} | NEW single-walk = {:?} | speedup = {:.2}x",
                old,
                new,
                old.as_secs_f64() / new.as_secs_f64().max(1e-9)
            );
        }
    }

    fn current_thread_rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// CORRECTNESS (Claim 2, staleness attack) via the REAL `git_branch_authors`
    /// command + its process-global tip-keyed cache. First call computes; a
    /// second call with unchanged tips is served from cache (same result);
    /// moving a branch tip (new commit by a new author) must invalidate and
    /// yield the FRESH creator — no stale author served.
    #[test]
    fn author_cache_end_to_end_invalidates_on_tip_move() {
        let (dir, repo) = build_author_repo(5, 2, 3);
        let path = dir.path().to_string_lossy().to_string();
        let rt = current_thread_rt();

        let first = rt.block_on(git_branch_authors(path.clone())).unwrap();
        let second = rt.block_on(git_branch_authors(path.clone())).unwrap();
        assert_eq!(
            first
                .iter()
                .map(|b| (&b.name, &b.author))
                .collect::<Vec<_>>(),
            second
                .iter()
                .map(|b| (&b.name, &b.author))
                .collect::<Vec<_>>(),
            "unchanged tips → identical (cached) result",
        );
        let feat0_before = first
            .iter()
            .find(|b| b.name == "feat0")
            .unwrap()
            .author
            .clone();
        assert_eq!(feat0_before, "Author0");

        // Move feat0's tip forward — but the *creator* (first unique commit) is
        // unchanged, so instead assert on a NEWLY created branch whose tip did
        // not exist in the first signature: staleness would hide it entirely.
        let empty = {
            let mut idx = repo.index().unwrap();
            idx.clear().unwrap();
            repo.find_tree(idx.write_tree().unwrap()).unwrap()
        };
        let trunk_tip = repo.head().unwrap().target().unwrap();
        let newc = fast_commit(&repo, "Zoe", 10_000, &empty, &[trunk_tip], None);
        repo.reference("refs/heads/fresh", newc, true, "").unwrap();

        let third = rt.block_on(git_branch_authors(path.clone())).unwrap();
        let fresh = third
            .iter()
            .find(|b| b.name == "fresh")
            .expect("new branch must appear — cache was NOT invalidated (STALE) if this fails");
        assert_eq!(
            fresh.author, "Zoe",
            "fresh branch creator served, not stale"
        );
    }

    /// MEASUREMENT (Claim 2, no-rewalk): the second `git_branch_authors` call
    /// with unchanged tips must be dramatically cheaper than the first (cache
    /// hit skips the revwalk). Run with --ignored --nocapture (timing).
    #[test]
    #[ignore]
    fn author_cache_second_call_skips_revwalk_timing() {
        let (dir, _repo) = build_author_repo(2000, 30, 300);
        let path = dir.path().to_string_lossy().to_string();
        let rt = current_thread_rt();
        let t0 = Instant::now();
        let _ = rt.block_on(git_branch_authors(path.clone())).unwrap();
        let first = t0.elapsed();
        let t1 = Instant::now();
        for _ in 0..20 {
            let _ = rt.block_on(git_branch_authors(path.clone())).unwrap();
        }
        let second_avg = t1.elapsed() / 20;
        eprintln!(
            "[author_cache] first (cold, walks) = {:?} | second avg (warm, cache hit) = {:?} | ratio = {:.1}x",
            first,
            second_avg,
            first.as_secs_f64() / second_avg.as_secs_f64().max(1e-9)
        );
        assert!(
            second_avg * 5 < first,
            "cache hit ({second_avg:?}) not materially cheaper than cold walk ({first:?})"
        );
    }

    /// CORRECTNESS (Claim 5): exhaustive cursor paging over a repo with >1 page
    /// (320 commits) and stashes woven in. Walk EVERY page via next_cursor and
    /// assert the set of real (non-stash) commits equals `git rev-list HEAD`
    /// exactly — no gaps, no dupes — and ordering matches the full single walk.
    #[test]
    fn cursor_paging_covers_every_commit_vs_git_rev_list() {
        let (dir, mut repo) = init_repo();
        let p = dir.path().to_path_buf();
        let mut oids = Vec::new();
        for i in 0..320 {
            write(&p, "f.txt", &format!("v{i}"));
            let parents: Vec<Oid> = oids.last().copied().into_iter().collect();
            oids.push(commit(&repo, &format!("c{i}"), &parents));
        }
        // Weave in a couple of stashes at different depths.
        write(&p, "f.txt", "dirty-a");
        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        repo.stash_save(&sig, "wip a", None).unwrap();
        write(&p, "f.txt", "dirty-b");
        repo.stash_save(&sig, "wip b", None).unwrap();

        fn stashes(repo: &mut Repository) -> Vec<(usize, String, Oid)> {
            let mut s = Vec::new();
            repo.stash_foreach(|idx, msg, oid| {
                s.push((idx, msg.to_string(), *oid));
                true
            })
            .unwrap();
            s
        }

        // Ground truth: git rev-list HEAD (independent of our walk code).
        let out = Command::new("git")
            .arg("-C")
            .arg(&p)
            .args(["rev-list", "HEAD"])
            .output()
            .expect("git rev-list");
        assert!(out.status.success(), "git rev-list failed");
        let expected: std::collections::HashSet<String> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(expected.len(), 320);

        // Page through with the cursor. limit 100 → 4 pages.
        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<String> = None;
        let mut pages = 0;
        loop {
            pages += 1;
            assert!(pages < 50, "runaway paging");
            let s = stashes(&mut repo);
            let page = build_log(
                &repo,
                &GitLogOptions {
                    limit: Some(100),
                    cursor: cursor.clone(),
                    ..Default::default()
                },
                s,
                &no_cancel(),
            )
            .unwrap();
            for c in page.commits.iter().filter(|c| c.stash.is_none()) {
                seen.push(c.oid.clone());
            }
            if !page.has_more {
                break;
            }
            cursor = page.next_cursor.clone();
            assert!(cursor.is_some(), "has_more but no cursor");
        }

        // No dupes.
        let unique: std::collections::HashSet<&String> = seen.iter().collect();
        assert_eq!(
            unique.len(),
            seen.len(),
            "cursor paging produced duplicate commits"
        );
        // Exact set equality with git rev-list — no gaps.
        let seen_set: std::collections::HashSet<String> = seen.iter().cloned().collect();
        assert_eq!(seen_set, expected, "cursor paging set != git rev-list set");
        // Ordering matches the single full walk.
        let full = build_log(
            &repo,
            &GitLogOptions {
                limit: Some(5000),
                ..Default::default()
            },
            Vec::new(),
            &no_cancel(),
        )
        .unwrap();
        let full_order: Vec<String> = full
            .commits
            .iter()
            .filter(|c| c.stash.is_none())
            .map(|c| c.oid.clone())
            .collect();
        assert_eq!(seen, full_order, "cursor page order != full-walk order");
    }

    /// #524: the log page reports detached HEAD as its own fact. The standing
    /// indicator can't infer it from `head_branch == None`, which is also the
    /// answer on an unborn branch.
    #[test]
    fn log_page_reports_detached_head() {
        let (dir, repo) = init_repo();
        write(dir.path(), "a.txt", "one\n");
        let c1 = commit(&repo, "first", &[]);
        write(dir.path(), "a.txt", "two\n");
        let c2 = commit(&repo, "second", &[c1]);

        let attached =
            build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        assert!(!attached.detached, "on a branch, HEAD is not detached");
        assert_eq!(attached.head_branch.as_deref(), Some("main"));

        // Detach onto the older commit, exactly as `git checkout <oid>` does.
        repo.set_head_detached(c1).unwrap();
        let detached =
            build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        assert!(detached.detached, "checked out an oid → detached HEAD");
        assert_eq!(detached.head_branch, None);

        // Reattaching clears it again (the badge must not stick).
        repo.set_head("refs/heads/main").unwrap();
        let reattached =
            build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        assert!(!reattached.detached);
        assert_eq!(reattached.head_branch.as_deref(), Some("main"));
        assert!(reattached.commits.iter().any(|c| c.oid == c2.to_string()));
    }

    /// An unborn branch is NOT detached, even though it has no head commit.
    #[test]
    fn unborn_branch_is_not_detached() {
        let (_dir, repo) = init_repo();
        let page = build_log(&repo, &GitLogOptions::default(), Vec::new(), &no_cancel()).unwrap();
        assert!(page.commits.is_empty());
        assert!(!page.detached);
    }

    fn page_with_cursor(repo: &Repository, cursor: &str) -> Result<GitLogPage, AppError> {
        build_log(
            repo,
            &GitLogOptions {
                limit: Some(2),
                cursor: Some(cursor.into()),
                ..Default::default()
            },
            Vec::new(),
            &no_cancel(),
        )
    }

    /// A cursor must never look like "end of history" or "page one again" (#1596).
    #[test]
    fn cursor_absent_from_the_walk_is_a_distinct_error() {
        let (_dir, repo, _oids) = linear_repo();
        let err = page_with_cursor(&repo, "1111111111111111111111111111111111111111").unwrap_err();
        assert!(
            matches!(&err, AppError::Service { code, .. } if code == STALE_CURSOR_CODE),
            "{err:?}"
        );
    }

    #[test]
    fn malformed_cursor_is_a_distinct_error() {
        let (_dir, repo, _oids) = linear_repo();
        for bad in ["not-an-oid", "", "abc", "zz"] {
            let err = page_with_cursor(&repo, bad).unwrap_err();
            assert!(
                matches!(&err, AppError::Service { code, .. } if code == STALE_CURSOR_CODE),
                "{bad:?}: {err:?}"
            );
        }
    }

    #[test]
    fn cursor_on_the_last_commit_is_an_empty_final_page_not_an_error() {
        let (_dir, repo, oids) = linear_repo();
        let page = page_with_cursor(&repo, &oids[0].to_string()).unwrap();
        assert!(page.commits.is_empty() && !page.has_more);
    }

    #[test]
    fn stale_cursor_on_a_repo_without_refs_is_still_an_error() {
        let (_dir, repo) = init_repo();
        let err = page_with_cursor(&repo, "1111111111111111111111111111111111111111").unwrap_err();
        assert!(
            matches!(&err, AppError::Service { code, .. } if code == STALE_CURSOR_CODE),
            "{err:?}"
        );
    }
}

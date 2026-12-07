//! The commit graph's mutations (`state/git-graph-actions.svelte.ts`) over
//! the shared `explorer_platform::git_graph_ops`, and the session undo ledger
//! (`domain/git-graph-undo.ts`). GPUI-free; the view runs [`run`] off the UI
//! thread and reloads the graph whatever the outcome, because a conflicting
//! operation still mutates the repository.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use explorer_platform::git_graph_ops::{self as ops, ResetMode};
pub use explorer_platform::git_graph_ops::{GitUndoAction, HeadMoveOperation};

/// One graph mutation.
#[derive(Debug, Clone, PartialEq)]
pub enum GraphOp {
    /// A branch name (attached) or an OID (detached).
    Checkout(String),
    CheckoutTracking {
        remote: String,
        branch: String,
    },
    CreateBranch {
        name: String,
        oid: String,
    },
    CreateTag {
        name: String,
        oid: String,
    },
    CherryPick(String),
    Revert(String),
    Merge(String),
    Rebase(String),
    Reset {
        oid: String,
        mode: Reset,
    },
    StashApply(String),
    StashPop(String),
    DeleteBranch {
        name: String,
        force: bool,
    },
    DeleteTag(String),
    RenameBranch {
        old: String,
        new: String,
    },
    Undo(GitUndoAction),
    /// F5: fetch from every remote (#370).
    Fetch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reset {
    Soft,
    Mixed,
    Hard,
}

impl Reset {
    pub fn label(self) -> &'static str {
        match self {
            Reset::Soft => "soft",
            Reset::Mixed => "mixed",
            Reset::Hard => "hard",
        }
    }

    fn mode(self) -> ResetMode {
        match self {
            Reset::Soft => ResetMode::Soft,
            Reset::Mixed => ResetMode::Mixed,
            Reset::Hard => ResetMode::Hard,
        }
    }
}

impl GraphOp {
    /// The toast on success: `"{label} done"` (the WebView's `run(label)`).
    pub fn success_message(&self) -> String {
        match self {
            GraphOp::Checkout(_) => "Checkout done".into(),
            GraphOp::CheckoutTracking { remote, branch } => {
                format!("Checked out {branch} (tracking {remote}/{branch})")
            }
            GraphOp::CreateBranch { .. } => "Create branch done".into(),
            GraphOp::CreateTag { .. } => "Create tag done".into(),
            GraphOp::CherryPick(_) => "Cherry-pick done".into(),
            GraphOp::Revert(_) => "Revert done".into(),
            GraphOp::Merge(_) => "Merge done".into(),
            GraphOp::Rebase(_) => "Rebase done".into(),
            GraphOp::Reset { mode, .. } => format!("Reset ({}) done", mode.label()),
            GraphOp::StashApply(_) => "Apply stash done".into(),
            GraphOp::StashPop(_) => "Pop stash done".into(),
            GraphOp::DeleteBranch { name, .. } => format!("Delete branch '{name}' done"),
            GraphOp::DeleteTag(name) => format!("Delete tag '{name}' done"),
            GraphOp::RenameBranch { old, new } => {
                format!("Rename branch '{old}' to '{new}' done")
            }
            GraphOp::Undo(action) => format!("Undo: {}", undo_description(action)),
            GraphOp::Fetch => "Fetched from remotes".into(),
        }
    }
}

/// Blocking: runs `op` in the repository at `root`. Returns the undo receipt
/// of an undoable mutation.
pub fn run(
    root: &str,
    op: &GraphOp,
    cancelled: &AtomicBool,
) -> Result<Option<GitUndoAction>, String> {
    let r = match op {
        GraphOp::Checkout(target) => ops::checkout(root, target).map(|()| None),
        GraphOp::CheckoutTracking { remote, branch } => {
            ops::checkout_tracking(root, remote, branch).map(|()| None)
        }
        GraphOp::CreateBranch { name, oid } => {
            ops::create_branch(root, name, oid, false).map(|()| None)
        }
        GraphOp::CreateTag { name, oid } => ops::create_tag(root, name, oid).map(|()| None),
        GraphOp::CherryPick(oid) => ops::cherry_pick(root, oid).map(|()| None),
        GraphOp::Revert(oid) => ops::revert(root, oid).map(|()| None),
        GraphOp::Merge(target) => ops::merge(root, target),
        GraphOp::Rebase(oid) => ops::rebase(root, oid).map(|()| None),
        GraphOp::Reset { oid, mode } => ops::reset(root, oid, mode.mode()).map(|()| None),
        GraphOp::StashApply(s) => ops::stash_apply(root, s).map(|()| None),
        GraphOp::StashPop(s) => ops::stash_pop(root, s).map(|()| None),
        GraphOp::DeleteBranch { name, force } => ops::delete_branch(root, name, *force).map(Some),
        GraphOp::DeleteTag(name) => ops::delete_tag(root, name).map(Some),
        GraphOp::RenameBranch { old, new } => ops::rename_branch(root, old, new).map(Some),
        GraphOp::Undo(action) => ops::undo(root, action.clone()).map(|()| None),
        GraphOp::Fetch => ops::fetch_all_remotes(root, cancelled).map(|()| None),
    };
    r.map_err(|e| e.to_string())
}

/// Blocking: commits the upstream of local `branch` has that it lacks
/// (`None` without an upstream), for the post-checkout pull offer (#377).
pub fn behind_upstream(root: &str, branch: &str) -> Option<usize> {
    ops::branch_behind_upstream(root, branch).ok().flatten()
}

/// Outcome of F5 local-branch sync (`explorer_platform::git_actions::git_sync_local_branches`,
/// #432, #1590).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    pub fast_forwarded: Vec<String>,
    pub diverged: Vec<String>,
    pub skipped: Vec<String>,
}

/// Blocking: fast-forwards every local branch strictly behind its upstream
/// without moving any branch checked out, rebased, or bisected in any
/// worktree (#1590). Delegates directly to `explorer_platform::git_actions`.
pub fn sync_local_branches(root: &str) -> Result<SyncOutcome, String> {
    let res = futures::executor::block_on(crate::model::platform::spawn(
        explorer_platform::git_actions::git_sync_local_branches(root.to_string()),
    ))
    .map_err(|e| e.to_string())?;
    Ok(SyncOutcome {
        fast_forwarded: res.fast_forwarded,
        diverged: res.diverged,
        skipped: res.skipped,
    })
}

/// Blocking: stages repo-relative paths from the inline commit panel (#466).
pub fn stage_paths(root: &str, paths: &[String]) -> Result<(), String> {
    crate::model::git::stage(root, paths)
}

/// Blocking: unstages repo-relative paths from the inline commit panel (#466).
pub fn unstage_paths(root: &str, paths: &[String]) -> Result<(), String> {
    crate::model::git::unstage(root, paths)
}

/// Blocking: commits staged changes from the inline commit panel (#466).
pub fn commit_staged(root: &str, message: &str) -> Result<String, String> {
    let req = crate::domain::git::CommitRequest {
        message: message.trim().to_string(),
        amend: false,
    };
    crate::model::git::commit(root, &req).map(|res| res.commit_id)
}

fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

/// `gitUndoDescription`: shared by the confirmation and the outcome toast.
pub fn undo_description(action: &GitUndoAction) -> String {
    match action {
        GitUndoAction::BranchDelete { name, target } => {
            format!("delete branch '{name}' at {}", short(target))
        }
        GitUndoAction::TagDelete { name, target } => {
            format!("delete tag '{name}' at {}", short(target))
        }
        GitUndoAction::BranchRename {
            old_name, new_name, ..
        } => format!("rename branch '{old_name}' to '{new_name}'"),
        GitUndoAction::HeadMove {
            operation,
            branch,
            before_oid,
            ..
        } => {
            let op = match operation {
                HeadMoveOperation::Merge => "merge",
                HeadMoveOperation::Pull => "pull",
            };
            let into = branch
                .as_ref()
                .map(|b| format!(" into '{b}'"))
                .unwrap_or_default();
            format!("{op}{into} (restore {})", short(before_oid))
        }
    }
}

/// Bounded, per-repository LIFO of undo receipts for this session. No redo.
#[derive(Debug, Default)]
pub struct UndoLedger {
    by_repo: HashMap<String, Vec<GitUndoAction>>,
}

const UNDO_CAPACITY: usize = 50;

impl UndoLedger {
    pub fn record(&mut self, root: &str, action: GitUndoAction) {
        let entries = self.by_repo.entry(root.to_string()).or_default();
        entries.push(action);
        if entries.len() > UNDO_CAPACITY {
            let drop = entries.len() - UNDO_CAPACITY;
            entries.drain(..drop);
        }
    }

    pub fn peek(&self, root: &str) -> Option<&GitUndoAction> {
        self.by_repo.get(root)?.last()
    }

    /// Removes the newest receipt, but only if it is still `expected` (the
    /// one the confirmation showed).
    pub fn take_if(&mut self, root: &str, expected: &GitUndoAction) -> Option<GitUndoAction> {
        let entries = self.by_repo.get_mut(root)?;
        if entries.last()? != expected {
            return None;
        }
        let action = entries.pop();
        if entries.is_empty() {
            self.by_repo.remove(root);
        }
        action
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

    fn repo() -> (tempfile::TempDir, std::path::PathBuf, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        for msg in ["one", "two"] {
            fs::write(root.join("a.txt"), msg).unwrap();
            git(&root, &["add", "-A"]);
            git(&root, &["commit", "-q", "-m", msg]);
        }
        let wire = crate::domain::wire::to_wire(&root);
        (dir, root, wire)
    }

    fn go(root: &str, op: GraphOp) -> Result<Option<GitUndoAction>, String> {
        run(root, &op, &AtomicBool::new(false))
    }

    #[test]
    fn branch_tag_and_reset_change_the_real_repository() {
        let (_d, p, root) = repo();
        let first = git(&p, &["rev-parse", "HEAD~1"]);
        go(
            &root,
            GraphOp::CreateBranch {
                name: "topic".into(),
                oid: first.clone(),
            },
        )
        .unwrap();
        assert_eq!(git(&p, &["rev-parse", "topic"]), first);
        go(
            &root,
            GraphOp::CreateTag {
                name: "v0".into(),
                oid: first.clone(),
            },
        )
        .unwrap();
        assert_eq!(git(&p, &["rev-parse", "v0^{commit}"]), first);
        go(
            &root,
            GraphOp::Reset {
                oid: first.clone(),
                mode: Reset::Hard,
            },
        )
        .unwrap();
        assert_eq!(git(&p, &["rev-parse", "HEAD"]), first);
        assert_eq!(fs::read_to_string(p.join("a.txt")).unwrap(), "one");
        // A name that looks like an option is refused before git runs.
        assert!(go(
            &root,
            GraphOp::CreateBranch {
                name: "--force".into(),
                oid: first
            }
        )
        .is_err());
    }

    #[test]
    fn delete_branch_records_an_undo_that_restores_it() {
        let (_d, p, root) = repo();
        git(&p, &["branch", "topic", "HEAD~1"]);
        let target = git(&p, &["rev-parse", "topic"]);
        // Unmerged? topic is an ancestor of main, so a safe delete succeeds.
        let receipt = go(
            &root,
            GraphOp::DeleteBranch {
                name: "topic".into(),
                force: false,
            },
        )
        .unwrap()
        .unwrap();
        assert!(git(&p, &["branch", "--list", "topic"]).is_empty());
        let mut ledger = UndoLedger::default();
        ledger.record(&root, receipt.clone());
        assert_eq!(
            undo_description(ledger.peek(&root).unwrap()),
            format!("delete branch 'topic' at {}", &target[..7])
        );
        let action = ledger.take_if(&root, &receipt).unwrap();
        go(&root, GraphOp::Undo(action)).unwrap();
        assert_eq!(git(&p, &["rev-parse", "topic"]), target);
        assert!(ledger.peek(&root).is_none());
    }

    #[test]
    fn a_safe_delete_of_an_unmerged_branch_is_refused() {
        let (_d, p, root) = repo();
        git(&p, &["switch", "-q", "-c", "topic"]);
        fs::write(p.join("b.txt"), "b").unwrap();
        git(&p, &["add", "-A"]);
        git(&p, &["commit", "-q", "-m", "topic work"]);
        git(&p, &["switch", "-q", "main"]);
        let err = go(
            &root,
            GraphOp::DeleteBranch {
                name: "topic".into(),
                force: false,
            },
        )
        .unwrap_err();
        assert!(err.contains("not fully merged"), "{err}");
        assert!(!git(&p, &["branch", "--list", "topic"]).is_empty());
        go(
            &root,
            GraphOp::DeleteBranch {
                name: "topic".into(),
                force: true,
            },
        )
        .unwrap();
        assert!(git(&p, &["branch", "--list", "topic"]).is_empty());
    }

    #[test]
    fn the_ledger_refuses_a_changed_receipt_and_is_bounded() {
        let a = GitUndoAction::TagDelete {
            name: "a".into(),
            target: "1".into(),
        };
        let b = GitUndoAction::TagDelete {
            name: "b".into(),
            target: "2".into(),
        };
        let mut l = UndoLedger::default();
        l.record("/r", a.clone());
        l.record("/r", b.clone());
        assert_eq!(l.take_if("/r", &a), None, "newest is b");
        assert!(l.take_if("/other", &b).is_none());
        assert_eq!(l.take_if("/r", &b), Some(b));
        for i in 0..UNDO_CAPACITY + 5 {
            l.record(
                "/r",
                GitUndoAction::TagDelete {
                    name: format!("t{i}"),
                    target: "x".into(),
                },
            );
        }
        assert_eq!(l.by_repo["/r"].len(), UNDO_CAPACITY);
    }

    #[test]
    fn success_messages_match_the_webview() {
        assert_eq!(
            GraphOp::CherryPick("x".into()).success_message(),
            "Cherry-pick done"
        );
        assert_eq!(
            GraphOp::Reset {
                oid: "x".into(),
                mode: Reset::Soft
            }
            .success_message(),
            "Reset (soft) done"
        );
    }

    /// #1590: F5 local-branch sync fast-forwards free branches behind their
    /// upstream, reports diverged branches without touching them, and NEVER
    /// moves a branch checked out in a linked worktree.
    #[test]
    fn sync_local_branches_fast_forwards_reports_diverged_and_protects_linked_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let remote = base.join("origin.git");
        let work = base.join("work");
        let other = base.join("other");
        let linked = base.join("linked-wt");
        git(&base, &["init", "--bare", "-q", remote.to_str().unwrap()]);
        git(
            &base,
            &[
                "clone",
                "-q",
                remote.to_str().unwrap(),
                work.to_str().unwrap(),
            ],
        );
        git(&work, &["checkout", "-q", "-b", "main"]);
        fs::write(work.join("a.txt"), "v1\n").unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "init"]);
        git(&work, &["push", "-q", "-u", "origin", "main"]);

        // Create three tracking branches:
        // 1. `ff`: strictly behind upstream (free, not checked out anywhere)
        // 2. `div`: diverged from upstream
        // 3. `wt`: checked out in a linked worktree, behind upstream
        for name in ["ff", "div", "wt"] {
            git(&work, &["checkout", "-q", "-b", name, "main"]);
            git(&work, &["push", "-q", "-u", "origin", name]);
        }
        git(&work, &["checkout", "-q", "main"]);
        // Check out `wt` in a linked worktree.
        git(
            &work,
            &["worktree", "add", "-q", linked.to_str().unwrap(), "wt"],
        );
        let wt_before = git(&linked, &["rev-parse", "HEAD"]);

        // Local diverging commit on `div`.
        git(&work, &["checkout", "-q", "div"]);
        fs::write(work.join("local.txt"), "local\n").unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "local div"]);
        let div_before = git(&work, &["rev-parse", "div"]);
        git(&work, &["checkout", "-q", "main"]);

        // Push new upstream commits to all three branches from a second clone.
        git(
            &base,
            &[
                "clone",
                "-q",
                remote.to_str().unwrap(),
                other.to_str().unwrap(),
            ],
        );
        let mut upstream_ff = String::new();
        for name in ["ff", "div", "wt"] {
            git(
                &other,
                &["checkout", "-q", "-B", name, &format!("origin/{name}")],
            );
            fs::write(other.join(format!("{name}.txt")), "upstream\n").unwrap();
            git(&other, &["add", "-A"]);
            git(&other, &["commit", "-q", "-m", &format!("upstream {name}")]);
            git(&other, &["push", "-q", "origin", name]);
            if name == "ff" {
                upstream_ff = git(&other, &["rev-parse", "HEAD"]);
            }
        }

        // Fetch into `work`, then run `sync_local_branches`.
        git(&work, &["fetch", "-q", "origin"]);
        let wire_work = crate::domain::wire::to_wire(&work);
        let outcome = sync_local_branches(&wire_work).unwrap();

        assert!(
            outcome.fast_forwarded.contains(&"ff".to_string()),
            "free branch behind upstream fast-forwards: {outcome:?}"
        );
        assert_eq!(git(&work, &["rev-parse", "ff"]), upstream_ff);
        assert!(
            outcome.diverged.contains(&"div".to_string()),
            "diverged branch is reported: {outcome:?}"
        );
        assert_eq!(git(&work, &["rev-parse", "div"]), div_before);
        assert!(
            !outcome.fast_forwarded.contains(&"wt".to_string()),
            "linked worktree branch must NEVER be moved (#1590): {outcome:?}"
        );
        assert_eq!(git(&linked, &["rev-parse", "HEAD"]), wt_before);
        assert!(
            git(&linked, &["status", "--porcelain"]).is_empty(),
            "linked worktree must remain clean"
        );
    }
}

//! Local git graph mutations (checkout, branch/tag create/rename/delete,
//! cherry-pick, revert, merge, rebase, reset, stash apply/pop), their
//! session undo, and the remote fetch behind the graph's F5, shared by the
//! Tauri shell (`git_actions.rs` wraps them as commands) and the GPUI shell
//! (#2022).
//!
//! These shell out to the `git` CLI rather than libgit2: rebase and merge in
//! particular are disproportionately complex to drive correctly through
//! libgit2, and the CLI matches git's own conflict handling exactly. A failing
//! operation surfaces git's own stderr as the error; callers refresh the graph
//! and SCM afterwards whatever the outcome, because a conflicting operation
//! still mutates the repository.

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::AppError;
use crate::process_ext::{output_cancellable, NoConsole};

pub const NETWORK_CANCELLED: &str = "git network operation cancelled";
pub const REMOTE_DELETE_CANCELLED: &str =
    "git network operation cancelled; remote branch may already have been deleted";

/// A successful graph mutation's immutable inverse + expected post-state.
///
/// `git_undo` treats every captured field as a precondition. The frontend
/// stores these values only for the current session; it never manufactures
/// them from display state.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GitUndoAction {
    BranchDelete {
        name: String,
        target: String,
    },
    TagDelete {
        name: String,
        target: String,
    },
    BranchRename {
        old_name: String,
        new_name: String,
        target: String,
    },
    HeadMove {
        operation: HeadMoveOperation,
        branch: Option<String>,
        before_oid: String,
        after_oid: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadMoveOperation {
    Merge,
    Pull,
}

/// Reject a ref/name/oid that would be parsed by git as an option (leading
/// `-`) or is empty. Prevents an argument like `--force` from being smuggled in
/// as a "branch name". Not a shell-injection guard (we never invoke a shell),
/// purely git-argument hygiene.
pub fn validate_arg(kind: &str, value: &str) -> Result<(), AppError> {
    let v = value.trim();
    if v.is_empty() {
        return Err(AppError::Other(format!("{kind} must not be empty")));
    }
    if v.starts_with('-') {
        return Err(AppError::Other(format!("invalid {kind}: {v}")));
    }
    Ok(())
}

/// Run `git <args>` in `repo_path`, mapping a non-zero exit to the trimmed
/// stderr (so the frontend can toast git's own message).
pub fn run_git(repo_path: &str, args: &[&str]) -> Result<(), AppError> {
    run_git_with_env(repo_path, args, &[])
}

/// Like `run_git` but with extra environment variables. Used to set
/// `GIT_EDITOR=true` for `rebase --continue`, so git never blocks waiting on
/// an interactive editor in a headless/desktop context.
pub fn run_git_with_env(
    repo_path: &str,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Result<(), AppError> {
    let dir = crate::git_common::repo_dir(repo_path)?;
    if !dir.is_dir() {
        return Err(AppError::NotFound(repo_path.to_string()));
    }
    let mut cmd = Command::new("git");
    cmd.no_console().args(args).current_dir(dir);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let output = cmd.output().map_err(AppError::from)?;

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let msg = if stderr.is_empty() {
        format!("git {} failed", args.first().copied().unwrap_or_default())
    } else {
        stderr
    };
    Err(AppError::Other(msg))
}

pub fn run_git_network_sync(
    repo_path: &str,
    args: &[&str],
    cancelled: &AtomicBool,
    program: &str,
) -> Result<(), AppError> {
    run_git_network_sync_after_output(
        repo_path,
        args,
        cancelled,
        program,
        NETWORK_CANCELLED,
        || {},
    )
}

pub fn run_git_network_sync_after_output<F>(
    repo_path: &str,
    args: &[&str],
    cancelled: &AtomicBool,
    program: &str,
    cancel_message: &'static str,
    after_output: F,
) -> Result<(), AppError>
where
    F: FnOnce(),
{
    let dir = crate::git_common::repo_dir(repo_path)?;
    if !dir.is_dir() {
        return Err(AppError::NotFound(repo_path.to_string()));
    }
    let mut command = Command::new(program);
    command.no_console().args(args).current_dir(dir);
    let output = output_cancellable(&mut command, cancelled, cancel_message)?;
    after_output();
    if cancelled.load(Ordering::Relaxed) {
        return Err(AppError::Other(cancel_message.into()));
    }
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(AppError::Other(if stderr.is_empty() {
        format!("git {} failed", args.first().copied().unwrap_or_default())
    } else {
        stderr
    }))
}

/// Match `git fetch --all`'s configured-remote eligibility while allowing the
/// eligible remotes to be fetched in separate atomic transactions (ADR 0006).
pub fn fetch_all_eligible_remotes(repo_path: &str) -> Result<Vec<String>, AppError> {
    let repo = crate::git_common::open_repo_at(repo_path)?;
    let remotes = repo.remotes().map_err(crate::git_common::to_app_err)?;
    let config = repo.config().map_err(crate::git_common::to_app_err)?;
    let config_bool = |key: &str| match config.get_bool(key) {
        Ok(value) => Ok(value),
        Err(error) if error.code() == git2::ErrorCode::NotFound => Ok(false),
        Err(error) => Err(crate::git_common::to_app_err(error)),
    };

    let mut eligible = Vec::with_capacity(remotes.len());
    for name in remotes.iter() {
        let name = name
            .map_err(crate::git_common::to_app_err)?
            .ok_or_else(|| AppError::Other("git remote name is not valid UTF-8".into()))?;
        let skip_fetch_all = config_bool(&format!("remote.{name}.skipFetchAll"))?;
        let skip_default_update = config_bool(&format!("remote.{name}.skipDefaultUpdate"))?;
        if !skip_fetch_all && !skip_default_update {
            eligible.push(name.to_owned());
        }
    }
    Ok(eligible)
}

pub fn fetch_all_remotes_sync_with_hook<F>(
    repo_path: &str,
    cancelled: &AtomicBool,
    mut after_remote: F,
) -> Result<(), AppError>
where
    F: FnMut(&str, &AtomicBool),
{
    if cancelled.load(Ordering::Relaxed) {
        return Err(AppError::Other(NETWORK_CANCELLED.into()));
    }

    let mut failures = Vec::new();
    for remote in fetch_all_eligible_remotes(repo_path)? {
        let result = run_git_network_sync(
            repo_path,
            &["fetch", "--prune", "--atomic", &remote],
            cancelled,
            "git",
        );
        if cancelled.load(Ordering::Relaxed) {
            return Err(AppError::Other(NETWORK_CANCELLED.into()));
        }
        match result {
            Ok(()) => after_remote(&remote, cancelled),
            Err(error) => failures.push(format!("{remote}: {error}")),
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(AppError::Other(NETWORK_CANCELLED.into()));
        }
    }

    if !failures.is_empty() {
        return Err(AppError::Other(format!(
            "git fetch failed for one or more remotes:\n{}",
            failures.join("\n")
        )));
    }
    Ok(())
}

pub fn ref_target(repo_path: &str, ref_name: &str, label: &str) -> Result<String, AppError> {
    let repo = crate::git_common::open_repo_at(repo_path)?;
    let reference = repo
        .find_reference(ref_name)
        .map_err(|_| AppError::Other(format!("{label} does not exist")))?;
    let object = reference
        .peel(git2::ObjectType::Commit)
        .map_err(crate::git_common::to_app_err)?;
    Ok(object.id().to_string())
}

pub fn raw_ref_target(repo_path: &str, ref_name: &str, label: &str) -> Result<String, AppError> {
    let repo = crate::git_common::open_repo_at(repo_path)?;
    let reference = repo
        .find_reference(ref_name)
        .map_err(|_| AppError::Other(format!("{label} does not exist")))?;
    reference
        .target()
        .map(|oid| oid.to_string())
        .ok_or_else(|| AppError::Other(format!("{label} has no direct target")))
}

pub fn head_snapshot(repo_path: &str) -> Result<(String, Option<String>), AppError> {
    let repo = crate::git_common::open_repo_at(repo_path)?;
    let head = repo.head().map_err(crate::git_common::to_app_err)?;
    let oid = head
        .target()
        .ok_or_else(|| AppError::Other("HEAD has no target commit".into()))?;
    let branch = if head.is_branch() {
        head.shorthand().ok().map(str::to_owned)
    } else {
        None
    };
    Ok((oid.to_string(), branch))
}

pub fn working_tree_is_clean(repo_path: &str) -> Result<bool, AppError> {
    let status = Command::new("git")
        .no_console()
        .args(["status", "--porcelain", "--untracked-files=normal"])
        .current_dir(crate::git_common::repo_dir(repo_path)?)
        .output()
        .map_err(AppError::from)?;
    if !status.status.success() {
        return Err(AppError::Other("could not inspect working tree".into()));
    }
    Ok(status.stdout.is_empty())
}

pub fn working_tree_matches_commit(repo_path: &str, oid: &str) -> Result<bool, AppError> {
    let diff = Command::new("git")
        .no_console()
        .args(["diff", "--quiet", oid, "--"])
        .current_dir(crate::git_common::repo_dir(repo_path)?)
        .status()
        .map_err(AppError::from)?;
    if !matches!(diff.code(), Some(0 | 1)) {
        return Err(AppError::Other("could not compare working tree".into()));
    }
    let untracked = Command::new("git")
        .no_console()
        .args(["ls-files", "--others", "--exclude-standard"])
        .current_dir(crate::git_common::repo_dir(repo_path)?)
        .output()
        .map_err(AppError::from)?;
    if !untracked.status.success() {
        return Err(AppError::Other(
            "could not inspect untracked working-tree files".into(),
        ));
    }
    Ok(diff.success() && untracked.stdout.is_empty())
}

pub fn update_ref_cas(
    repo_path: &str,
    ref_name: &str,
    new_oid: &str,
    expected_old_oid: &str,
) -> Result<(), AppError> {
    run_git(
        repo_path,
        &["update-ref", ref_name, new_oid, expected_old_oid],
    )
}

pub fn undo_head_move(
    repo_path: &str,
    branch: Option<&str>,
    before_oid: &str,
    after_oid: &str,
    after_ref_move: impl FnOnce(),
) -> Result<(), AppError> {
    let (actual_oid, actual_branch) = head_snapshot(repo_path)?;
    if actual_oid != after_oid || actual_branch.as_deref() != branch {
        return Err(AppError::Other(
            "HEAD moved since the operation; undo is no longer safe".into(),
        ));
    }
    if !working_tree_is_clean(repo_path)? {
        return Err(AppError::Other(
            "working tree is not clean; undo was refused".into(),
        ));
    }

    // Move the checked-out ref with an expected-old compare-and-swap. A
    // concurrent commit between the snapshot and this point makes update-ref
    // fail instead of rewinding that commit.
    let head_ref = match branch {
        Some(name) => {
            validate_arg("branch name", name)?;
            format!("refs/heads/{name}")
        }
        None => "HEAD".to_string(),
    };
    update_ref_cas(repo_path, &head_ref, before_oid, after_oid).map_err(|_| {
        AppError::Other("HEAD moved since the safety check; undo was refused".into())
    })?;
    after_ref_move();

    // Catch worktree changes that landed while the ref CAS ran. HEAD now
    // names `before_oid`, so compare the index/worktree directly with the
    // captured post-operation tree instead of `git status`. Every exit after
    // the CAS first tries an expected-old rollback, including inspection
    // errors, so a failed undo cannot leave HEAD partially rewound.
    match working_tree_matches_commit(repo_path, after_oid) {
        Ok(true) => {}
        Ok(false) => {
            let _ = update_ref_cas(repo_path, &head_ref, after_oid, before_oid);
            return Err(AppError::Other(
                "working tree changed during undo; undo was refused".into(),
            ));
        }
        Err(error) => {
            let rollback = update_ref_cas(repo_path, &head_ref, after_oid, before_oid);
            return match rollback {
                Ok(()) => Err(AppError::Other(format!(
                    "could not verify the working tree; undo was rolled back: {error}"
                ))),
                Err(rollback_error) => Err(AppError::Other(format!(
                    "could not verify the working tree and the ref changed concurrently: {error}; {rollback_error}"
                ))),
            };
        }
    }

    // Two-tree read-tree is the worktree/index counterpart to the ref CAS: it
    // transitions only paths matching the old tree and refuses to overwrite
    // a racing local edit. It does not move HEAD.
    if let Err(error) = run_git(repo_path, &["read-tree", "-u", "-m", after_oid, before_oid]) {
        let rollback = update_ref_cas(repo_path, &head_ref, after_oid, before_oid);
        return match rollback {
            Ok(()) => Err(AppError::Other(format!(
                "working tree changed during undo; undo was rolled back: {error}"
            ))),
            Err(rollback_error) => Err(AppError::Other(format!(
                "undo could not update the worktree and the ref changed concurrently: {error}; {rollback_error}"
            ))),
        };
    }
    let (final_oid, final_branch) = head_snapshot(repo_path)?;
    if final_oid != before_oid || final_branch.as_deref() != branch {
        return Err(AppError::Other(
            "HEAD changed concurrently while finishing undo".into(),
        ));
    }
    Ok(())
}

/// Snapshot HEAD, run a HEAD-moving operation (merge, fast-forward pull), and
/// return its undo receipt when HEAD actually moved (#513).
pub fn head_move(
    repo_path: &str,
    operation: HeadMoveOperation,
    args: &[&str],
) -> Result<Option<GitUndoAction>, AppError> {
    let (before_oid, branch) = head_snapshot(repo_path)?;
    run_git(repo_path, args)?;
    let (after_oid, after_branch) = head_snapshot(repo_path)?;
    if branch != after_branch {
        return Err(AppError::Other(
            "git operation unexpectedly changed the checked-out branch".into(),
        ));
    }
    Ok(
        (before_oid != after_oid).then_some(GitUndoAction::HeadMove {
            operation,
            branch,
            before_oid,
            after_oid,
        }),
    )
}

/// Checkout a branch (attached HEAD) or a commit OID (detached HEAD).
pub fn checkout(repo_path: &str, target: &str) -> Result<(), AppError> {
    validate_arg("target", target)?;
    run_git(repo_path, &["checkout", target])
}

/// Create a branch `name` at `oid`. When `checkout` is true, switch to it.
pub fn create_branch(
    repo_path: &str,
    name: &str,
    oid: &str,
    checkout: bool,
) -> Result<(), AppError> {
    validate_arg("branch name", name)?;
    validate_arg("commit", oid)?;
    if checkout {
        run_git(repo_path, &["checkout", "-b", name, oid])
    } else {
        run_git(repo_path, &["branch", name, oid])
    }
}

/// Create a lightweight tag `name` at `oid`.
pub fn create_tag(repo_path: &str, name: &str, oid: &str) -> Result<(), AppError> {
    validate_arg("tag name", name)?;
    validate_arg("commit", oid)?;
    run_git(repo_path, &["tag", name, oid])
}

/// Cherry-pick `oid` onto the current branch.
pub fn cherry_pick(repo_path: &str, oid: &str) -> Result<(), AppError> {
    validate_arg("commit", oid)?;
    run_git(repo_path, &["cherry-pick", oid])
}

/// Revert `oid` on the current branch (no editor).
pub fn revert(repo_path: &str, oid: &str) -> Result<(), AppError> {
    validate_arg("commit", oid)?;
    run_git(repo_path, &["revert", "--no-edit", oid])
}

/// Merge `target` (branch or OID) into the current branch (no editor).
pub fn merge(repo_path: &str, target: &str) -> Result<Option<GitUndoAction>, AppError> {
    validate_arg("target", target)?;
    head_move(
        repo_path,
        HeadMoveOperation::Merge,
        &["merge", "--no-edit", target],
    )
}

/// Rebase the current branch onto `oid`.
pub fn rebase(repo_path: &str, oid: &str) -> Result<(), AppError> {
    validate_arg("commit", oid)?;
    run_git(repo_path, &["rebase", oid])
}

/// Apply a named stash without dropping it from the stash list.
pub fn stash_apply(repo_path: &str, stash: &str) -> Result<(), AppError> {
    validate_arg("stash", stash)?;
    run_git(repo_path, &["stash", "apply", stash])
}

/// Apply a named stash and remove it only after a successful apply.
pub fn stash_pop(repo_path: &str, stash: &str) -> Result<(), AppError> {
    validate_arg("stash", stash)?;
    run_git(repo_path, &["stash", "pop", stash])
}

/// `git reset` modes offered by the graph's reset dialog (#406).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

impl ResetMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Soft => "soft",
            Self::Mixed => "mixed",
            Self::Hard => "hard",
        }
    }

    /// Parses the IPC spelling (`soft` | `mixed` | `hard`).
    pub fn parse(mode: &str) -> Result<Self, AppError> {
        match mode {
            "soft" => Ok(Self::Soft),
            "mixed" => Ok(Self::Mixed),
            "hard" => Ok(Self::Hard),
            other => Err(AppError::Other(format!("invalid reset mode: {other}"))),
        }
    }

    fn flag(self) -> &'static str {
        match self {
            Self::Soft => "--soft",
            Self::Mixed => "--mixed",
            Self::Hard => "--hard",
        }
    }
}

/// Reset the current branch to `oid`.
pub fn reset(repo_path: &str, oid: &str, mode: ResetMode) -> Result<(), AppError> {
    validate_arg("commit", oid)?;
    run_git(repo_path, &["reset", mode.flag(), oid])
}

/// How many commits `name`'s upstream has that the local branch lacks
/// (#377): 0 = up to date or ahead; None = no upstream configured.
pub fn branch_behind_upstream(repo_path: &str, name: &str) -> Result<Option<usize>, AppError> {
    validate_arg("branch name", name)?;
    let repo = crate::git_common::open_repo_at(repo_path)?;
    let branch = repo
        .find_branch(name, git2::BranchType::Local)
        .map_err(crate::git_common::to_app_err)?;
    let Ok(upstream) = branch.upstream() else {
        return Ok(None);
    };
    let (Some(local), Some(remote)) = (branch.get().target(), upstream.get().target()) else {
        return Ok(None);
    };
    let (_ahead, behind) = repo
        .graph_ahead_behind(local, remote)
        .map_err(crate::git_common::to_app_err)?;
    Ok(Some(behind))
}

/// Delete a local branch (#371). `force` uses `-D` (drops unmerged commits);
/// otherwise `-d`, and git's "not fully merged" refusal is surfaced verbatim.
/// git itself refuses to delete the checked-out branch.
pub fn delete_branch(repo_path: &str, name: &str, force: bool) -> Result<GitUndoAction, AppError> {
    validate_arg("branch name", name)?;
    let flag = if force { "-D" } else { "-d" };
    let target = ref_target(
        repo_path,
        &format!("refs/heads/{name}"),
        &format!("branch '{name}'"),
    )?;
    run_git(repo_path, &["branch", flag, name])?;
    Ok(GitUndoAction::BranchDelete {
        name: name.to_string(),
        target,
    })
}

/// Delete a local tag and return the exact commit needed to recreate it.
pub fn delete_tag(repo_path: &str, name: &str) -> Result<GitUndoAction, AppError> {
    validate_arg("tag name", name)?;
    // Keep the raw tag-object OID rather than peeling to its commit so an
    // annotated tag is restored byte-for-byte, not downgraded to a
    // lightweight tag.
    let target = raw_ref_target(
        repo_path,
        &format!("refs/tags/{name}"),
        &format!("tag '{name}'"),
    )?;
    run_git(repo_path, &["tag", "-d", name])?;
    Ok(GitUndoAction::TagDelete {
        name: name.to_string(),
        target,
    })
}

/// Rename a local branch and capture the ref state required to rename it back.
pub fn rename_branch(
    repo_path: &str,
    old_name: &str,
    new_name: &str,
) -> Result<GitUndoAction, AppError> {
    validate_arg("old branch name", old_name)?;
    validate_arg("new branch name", new_name)?;
    let target = ref_target(
        repo_path,
        &format!("refs/heads/{old_name}"),
        &format!("branch '{old_name}'"),
    )?;
    run_git(repo_path, &["branch", "-m", old_name, new_name])?;
    Ok(GitUndoAction::BranchRename {
        old_name: old_name.to_string(),
        new_name: new_name.to_string(),
        target,
    })
}

/// Checkout a remote-tracking branch as a local one (#432). If a local branch
/// `name` already exists, plainly check it out; otherwise create a local branch
/// tracking `<remote>/<name>`.
pub fn checkout_tracking(repo_path: &str, remote: &str, name: &str) -> Result<(), AppError> {
    validate_arg("remote", remote)?;
    validate_arg("branch name", name)?;
    let local_exists = crate::git_common::open_repo_at(repo_path)
        .ok()
        .and_then(|repo| {
            repo.find_branch(name, git2::BranchType::Local)
                .ok()
                .map(|_| ())
        })
        .is_some();
    if local_exists {
        // A local branch with that name already exists — just switch to it.
        run_git(repo_path, &["checkout", name])
    } else {
        let tracking = format!("{remote}/{name}");
        run_git(repo_path, &["checkout", "-b", name, "--track", &tracking])
    }
}

/// Re-verify a recorded mutation and apply its inverse as one action.
///
/// The checks happen immediately before the inverse in the same blocking call,
/// closing the caller's check-to-command race. A stale action is refused
/// without changing the repository.
pub fn undo(repo_path: &str, action: GitUndoAction) -> Result<(), AppError> {
    match action {
        GitUndoAction::BranchDelete { name, target } => {
            validate_arg("branch name", &name)?;
            validate_arg("commit", &target)?;
            let repo = crate::git_common::open_repo_at(repo_path)?;
            if repo.find_reference(&format!("refs/heads/{name}")).is_ok() {
                return Err(AppError::Other(format!(
                    "branch '{name}' already exists; undo is no longer safe"
                )));
            }
            run_git(repo_path, &["branch", &name, &target])
        }
        GitUndoAction::TagDelete { name, target } => {
            validate_arg("tag name", &name)?;
            validate_arg("commit", &target)?;
            let repo = crate::git_common::open_repo_at(repo_path)?;
            if repo.find_reference(&format!("refs/tags/{name}")).is_ok() {
                return Err(AppError::Other(format!(
                    "tag '{name}' already exists; undo is no longer safe"
                )));
            }
            let ref_name = format!("refs/tags/{name}");
            run_git(
                repo_path,
                &[
                    "update-ref",
                    &ref_name,
                    &target,
                    "0000000000000000000000000000000000000000",
                ],
            )
        }
        GitUndoAction::BranchRename {
            old_name,
            new_name,
            target,
        } => {
            validate_arg("old branch name", &old_name)?;
            validate_arg("new branch name", &new_name)?;
            validate_arg("commit", &target)?;
            let repo = crate::git_common::open_repo_at(repo_path)?;
            if repo
                .find_reference(&format!("refs/heads/{old_name}"))
                .is_ok()
            {
                return Err(AppError::Other(format!(
                    "branch '{old_name}' already exists; undo is no longer safe"
                )));
            }
            let actual = ref_target(
                repo_path,
                &format!("refs/heads/{new_name}"),
                &format!("branch '{new_name}'"),
            )?;
            if actual != target {
                return Err(AppError::Other(format!(
                    "branch '{new_name}' moved; undo is no longer safe"
                )));
            }
            run_git(repo_path, &["branch", "-m", &new_name, &old_name])
        }
        GitUndoAction::HeadMove {
            operation: _,
            branch,
            before_oid,
            after_oid,
        } => {
            validate_arg("previous commit", &before_oid)?;
            validate_arg("current commit", &after_oid)?;
            undo_head_move(repo_path, branch.as_deref(), &before_oid, &after_oid, || {})
        }
    }
}

/// Fetch from every `fetch --all`-eligible remote, pruning deleted remote
/// branches (#370). Each remote is fetched atomically (ADR 0006); ordinary
/// remote failures are aggregated, cancellation stops between remotes.
pub fn fetch_all_remotes(repo_path: &str, cancelled: &AtomicBool) -> Result<(), AppError> {
    fetch_all_remotes_sync_with_hook(repo_path, cancelled, |_, _| {})
}

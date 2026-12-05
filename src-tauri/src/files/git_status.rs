//! Git status indicators for file entries: the Tauri commands.
//! Issue: feat/git-status-indicators
//!
//! The status logic is shell-agnostic and lives in
//! `explorer_platform::git_badge_status` (#2022); these wrappers own the
//! cancellable task ids the frontend uses.

use crate::error::AppError;
use crate::task_registry::TaskRegistry;
pub use explorer_platform::git_badge_status::{
    get_git_status_sync, GitFileStatus, GitStatusResponse,
};

static BADGE_STATUS_TASKS: TaskRegistry = TaskRegistry::new();

/// Get git status for all files in the given directory.
#[tauri::command]
pub async fn get_git_status(
    path: String,
    task_id: Option<u64>,
) -> Result<GitStatusResponse, AppError> {
    let (id, cancelled) = match task_id {
        Some(id) => (id, BADGE_STATUS_TASKS.start_with_id(id)?),
        None => BADGE_STATUS_TASKS.start(),
    };
    let result = tokio::task::spawn_blocking(move || get_git_status_sync(&path, &cancelled)).await;
    BADGE_STATUS_TASKS.cleanup(id);
    result.map_err(|e| AppError::Other(format!("git status task join: {e}")))?
}

#[tauri::command]
pub async fn cancel_get_git_status(task_id: u64) -> Result<(), AppError> {
    log::info!("gitstat: cancelling badge status task {task_id}: final pane released");
    BADGE_STATUS_TASKS.cancel(task_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    // The repository fixtures serve only the Linux-only raw-name test; the
    // portable badge-status tests moved to explorer-platform (#2025).
    #[cfg(target_os = "linux")]
    use std::{fs, path::Path, process::Command};
    #[cfg(target_os = "linux")]
    use tempfile::TempDir;

    #[cfg(target_os = "linux")]
    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {:?} failed", args);
    }

    #[cfg(target_os = "linux")]
    fn init_repo() -> TempDir {
        let dir = TempDir::new().unwrap();
        git(dir.path(), &["init"]);
        git(dir.path(), &["config", "commit.gpgsign", "false"]);
        dir
    }

    /// #1592: statuses inside a non-UTF-8 directory are keyed by the exact
    /// wire names the listing publishes, so a raw name and its lossy
    /// look-alike keep separate badges.
    // APFS rejects invalid UTF-8 filenames before the operation can run.
    #[cfg(target_os = "linux")]
    #[test]
    fn raw_names_are_keyed_by_their_listed_wire_names() {
        use std::os::unix::ffi::OsStrExt;
        let dir = init_repo();
        // A tracked file keeps git from collapsing the directory to one entry.
        let browsed = dir.path().join(std::ffi::OsStr::from_bytes(b"dir\xfe"));
        fs::create_dir(&browsed).unwrap();
        fs::write(browsed.join("keep.txt"), "v1\n").unwrap();
        git(dir.path(), &["add", "-A"]);
        git(dir.path(), &["commit", "-m", "init"]);
        fs::write(
            browsed.join(std::ffi::OsStr::from_bytes(b"bad\xff.txt")),
            "x\n",
        )
        .unwrap();
        fs::write(browsed.join("bad\u{FFFD}.txt"), "y\n").unwrap();
        let wire = crate::wire_path::encode_path(&browsed).into_owned();
        let mut listed: Vec<String> =
            tauri::async_runtime::block_on(crate::files::dir_listing::read_directory(wire.clone()))
                .unwrap()
                .entries
                .iter()
                .map(|entry| entry.name.clone())
                .filter(|name| name != "keep.txt")
                .collect();
        listed.sort();
        let resp = get_git_status_sync(&wire, &AtomicBool::new(false)).unwrap();
        assert!(resp.is_git_repo);
        let mut keys: Vec<String> = resp.statuses.keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, listed);
        assert_eq!(keys, vec!["bad\u{EFFF}.txt", "bad\u{FFFD}.txt"]);
        assert!(resp
            .statuses
            .values()
            .all(|status| matches!(status, GitFileStatus::Untracked)));
    }

    /// Manual diagnostic for #424: run the badge-status path directly against
    /// a live WSL UNC directory and print timings/`gitstat:` log lines.
    /// `cargo test wsl_diag_badge_status -- --ignored --nocapture` with
    /// `WSL_GIT_DIAG_PATH` set to e.g. `\\wsl.localhost\Ubuntu\home\me\repo`.
    #[test]
    #[ignore]
    fn wsl_diag_badge_status() {
        crate::init_test_logger();
        let Ok(path) = std::env::var("WSL_GIT_DIAG_PATH") else {
            println!("WSL_GIT_DIAG_PATH not set; skipping. Example:");
            println!(
                r"  WSL_GIT_DIAG_PATH=\\wsl.localhost\Ubuntu\home\me\repo cargo test wsl_diag_badge_status -- --ignored --nocapture"
            );
            return;
        };
        let start = std::time::Instant::now();
        let result = get_git_status_sync(&path, &AtomicBool::new(false));
        let elapsed = start.elapsed();
        match result {
            Ok(resp) => println!(
                "wsl_diag_badge_status: {path} -> is_git_repo={} entries={} in {:?}",
                resp.is_git_repo,
                resp.statuses.len(),
                elapsed
            ),
            Err(e) => println!("wsl_diag_badge_status: {path} -> ERROR {e:?} in {elapsed:?}"),
        }
    }
}

//! Source Control panel commands (#53).
//!
//! Status, diff, stage/unstage, discard, hunk apply, commit, `.gitignore`
//! entries, untracked archive/trash and repository-root resolution live in
//! the platform crate (`explorer_platform::git`, #2042), including the native
//! WSL `git` delegation for `\\wsl.localhost\…` repositories and the
//! cancellable status registry. These Tauri commands forward to the platform
//! functions of the same name.

use crate::error::AppError;
use explorer_platform::git as platform;
pub use platform::{
    collect_status, GitCommitOptions, GitCommitResult, GitDiffOptions, GitDirectoryScope,
    GitDiscardOptions, GitFileEntry, GitPatchAction, GitStatusCode, GitStatusSummary,
};

/// Initialize a new git repository at `path`. No-op if one already exists.
/// Returns the new (or existing) repo root.
#[tauri::command]
pub async fn git_init(path: String) -> Result<String, AppError> {
    platform::git_init(path).await
}

#[tauri::command]
pub async fn git_add_to_gitignore(repo_root: String, entry: String) -> Result<String, AppError> {
    platform::git_add_to_gitignore(repo_root, entry).await
}

/// Move selected untracked files into `.archive`, preserving their paths below
/// the repository root so same-named files from different folders do not clash.
#[tauri::command]
pub async fn git_archive_untracked(repo_path: String, paths: Vec<String>) -> Result<(), AppError> {
    platform::git_archive_untracked(repo_path, paths).await
}

/// Move selected untracked files to the operating system trash/recycle bin.
#[tauri::command]
pub async fn git_trash_untracked(repo_path: String, paths: Vec<String>) -> Result<(), AppError> {
    platform::git_trash_untracked(repo_path, paths).await
}

#[tauri::command]
pub async fn git_repo_root(path: String) -> Result<Option<String>, AppError> {
    platform::git_repo_root(path).await
}

/// Resolve both stable repository identity and the caller's physical directory
/// within it.
#[tauri::command]
pub async fn git_directory_scope(path: String) -> Result<Option<GitDirectoryScope>, AppError> {
    platform::git_directory_scope(path).await
}

#[tauri::command]
pub async fn git_status(
    repo_path: String,
    task_id: Option<u64>,
) -> Result<GitStatusSummary, AppError> {
    platform::git_status(repo_path, task_id).await
}

/// Cancel one caller-identified SCM status request.
#[tauri::command]
pub async fn cancel_git_status(task_id: u64) -> Result<(), AppError> {
    platform::cancel_git_status(task_id).await
}

#[tauri::command]
pub async fn git_stage(repo_path: String, paths: Vec<String>) -> Result<(), AppError> {
    platform::git_stage(repo_path, paths).await
}

#[tauri::command]
pub async fn git_unstage(repo_path: String, paths: Vec<String>) -> Result<(), AppError> {
    platform::git_unstage(repo_path, paths).await
}

/// Apply exactly one unified-diff hunk to the index or working tree.
#[tauri::command]
pub async fn git_apply_patch(
    repo_path: String,
    patch: String,
    action: GitPatchAction,
) -> Result<(), AppError> {
    platform::git_apply_patch(repo_path, patch, action).await
}

#[tauri::command]
pub async fn git_discard(
    repo_path: String,
    paths: Vec<String>,
    options: Option<GitDiscardOptions>,
) -> Result<(), AppError> {
    platform::git_discard(repo_path, paths, options).await
}

#[tauri::command]
pub async fn git_diff(
    repo_path: String,
    path: String,
    options: Option<GitDiffOptions>,
) -> Result<String, AppError> {
    platform::git_diff(repo_path, path, options).await
}

#[tauri::command]
pub async fn git_commit(
    repo_path: String,
    message: String,
    options: Option<GitCommitOptions>,
) -> Result<GitCommitResult, AppError> {
    platform::git_commit(repo_path, message, options).await
}

// The oracle here is the app's own directory listing, so this test stays with
// the commands; the platform's tests cover the status core itself.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use git2::Repository;
    use std::fs;
    use tempfile::TempDir;

    fn init_repo() -> TempDir {
        let dir = TempDir::new().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        {
            let mut cfg = repo.config().unwrap();
            cfg.set_str("user.name", "Test User").unwrap();
            cfg.set_str("user.email", "test@example.com").unwrap();
            cfg.set_str("commit.gpgsign", "false").unwrap();
            cfg.set_bool("core.autocrlf", false).unwrap();
        }
        dir
    }

    /// #1592: the SCM panel reports untracked and modified non-UTF-8 names at
    /// their repo-relative wire spelling: the listed path minus the repo root.
    // APFS rejects invalid UTF-8 filenames before the operation can run.
    #[cfg(target_os = "linux")]
    #[test]
    fn scm_status_reports_raw_names_at_their_listing_relative_wire_paths() {
        use std::os::unix::ffi::OsStrExt;
        let dir = init_repo();
        let tracked = dir.path().join(std::ffi::OsStr::from_bytes(b"old\xfe.txt"));
        fs::write(&tracked, "v1").unwrap();
        let repo = Repository::open(dir.path()).unwrap();
        let mut index = repo.index().unwrap();
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = repo.signature().unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();
        fs::write(&tracked, "v2").unwrap();
        let nested = dir.path().join(std::ffi::OsStr::from_bytes(b"dir\xfd"));
        fs::create_dir(&nested).unwrap();
        fs::write(
            nested.join(std::ffi::OsStr::from_bytes(b"bad\xff.txt")),
            "x",
        )
        .unwrap();
        fs::write(nested.join("bad\u{FFFD}.txt"), "y").unwrap();
        let root = crate::wire_path::encode_path(dir.path()).into_owned();
        let listed: Vec<String> = [
            crate::wire_path::encode_path(&nested).into_owned(),
            root.clone(),
        ]
        .into_iter()
        .flat_map(|directory| {
            tauri::async_runtime::block_on(crate::files::dir_listing::read_directory(directory))
                .unwrap()
                .entries
                .iter()
                .filter(|entry| !matches!(entry.kind, crate::files::FileKind::Directory))
                .map(|entry| entry.path[root.len() + 1..].to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
        let status = tauri::async_runtime::block_on(git_status(root.clone(), None)).unwrap();
        // The reported wire path diffs exactly that file.
        let diff =
            tauri::async_runtime::block_on(git_diff(root, status.changes[0].path.clone(), None))
                .unwrap();
        assert!(diff.contains("-v1") && diff.contains("+v2"), "{diff}");
        let mut untracked: Vec<String> = status.untracked.iter().map(|e| e.path.clone()).collect();
        untracked.sort();
        let changes: Vec<String> = status.changes.iter().map(|e| e.path.clone()).collect();
        assert_eq!(
            untracked,
            vec!["dir\u{EFFD}/bad\u{EFFF}.txt", "dir\u{EFFD}/bad\u{FFFD}.txt"]
        );
        assert_eq!(changes, vec!["old\u{EFFE}.txt"]);
        let mut reported = [untracked, changes].concat();
        reported.sort();
        let mut listed = listed;
        listed.sort();
        assert_eq!(reported, listed);
    }
}

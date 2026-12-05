//! File operations module for Tauri commands.
//! Issue: tauri-explorer-nv2y, tauri-explorer-hgt6, tauri-explorer-3b5s, tauri-explorer-9djf.6

// The Unix recovery, anchored-copy, file-identity and handle-relative directory
// modules compile and run their unit tests on macOS, but only Linux production
// paths call them until a macOS adapter is connected (#772). Their dead-code
// allowance is scoped to these modules so macOS still reports dead code
// everywhere else (#870).
pub(crate) mod admission;
#[cfg(unix)]
#[cfg_attr(target_os = "macos", allow(dead_code, unused_imports))]
mod anchored_copy;
pub(crate) mod archive_plan;
pub mod batch;
#[cfg(test)]
#[path = "../../test_support/case_only_rename.rs"]
mod case_only_rename_tests;
pub(crate) mod copy_session;
pub mod dir_listing;
// The SCM panel's untracked-file removal (#1618).
#[cfg(unix)]
pub(crate) mod contained_removal;
mod directory_cache;
mod directory_identity;
mod directory_watches;
mod directory_wire;
pub mod drives;
pub(crate) mod entry_execution;
pub(crate) mod entry_plan;
mod entry_version;
pub mod external_apps;
#[cfg(any(unix, windows, test))]
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code, unused_imports))]
mod file_identity;
pub mod file_ops;
#[cfg(target_os = "linux")]
mod freedesktop_trash;
pub mod fs_watcher;
pub mod git_status;
pub(crate) mod image_crop;
pub mod image_resolution;
#[cfg(target_os = "linux")]
pub mod linux_gvfs_watch;
#[cfg(target_os = "linux")]
pub mod linux_mount_watch;
#[cfg(target_os = "linux")]
pub mod linux_volume_monitor;
#[cfg(target_os = "linux")]
pub mod linux_volumes;
mod listing_reaper;
pub mod media_preview;
#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/mount_namespace.rs"]
pub(crate) mod mount_namespace;
pub(crate) mod move_execution;
pub(crate) mod move_plan;
pub(crate) mod move_session;
pub(crate) mod mutation;
#[cfg(any(unix, windows, test))]
// Recovery-only operations are currently exercised by tests on these platforms;
// native media also uses their handle-relative read/identity subset (#970).
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code, unused_imports))]
mod native_directory;
mod object_id;
pub mod video_info;

pub mod open_with;
pub mod pane_sessions;
pub mod pdf_preview;
mod permanent_delete;
// Selections are admitted on Linux; other Unix platforms prepare one native
// permanent deletion through the same observation and budget.
#[cfg(unix)]
mod prepared_selection;
pub(crate) mod publication;
#[cfg_attr(target_os = "macos", allow(dead_code, unused_imports))]
pub(crate) mod recovery;
mod replacement;
#[cfg(any(target_os = "windows", test))]
mod restore_outcome;
mod search_observation;
pub mod shortcuts;
pub mod trash;
pub(crate) mod trash_artifact;
pub mod trash_inventory;
#[cfg(target_os = "linux")]
mod trash_mounts;
// Records origins of items the app trashes; production use is macOS only.
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod trash_origins;
#[cfg(any(target_os = "windows", test))]
mod trash_outcome;
#[cfg(unix)]
mod tree_removal;
mod watch_observation;
#[cfg(windows)]
mod windows_io;
#[cfg(target_os = "windows")]
mod windows_paths;
#[cfg(target_os = "windows")]
mod windows_restore;
mod worker;
pub(crate) use worker::{run_blocking_context, Completion as WorkerCompletion};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

/// Native path prefixes distinguish remote shares from extended local paths.
/// On Unix, even a double leading slash has no Windows prefix.
pub(crate) fn is_network_share(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)))
}

/// The mount table, for finding the mount that holds a path by pathname
/// alone. Lookups never stat the path, so they stay responsive while that
/// mount is hung (slow-load diagnostics, #1022). Bind-mount and namespace
/// subtleties that trash placement resolves by mount ID do not matter for a
/// diagnostic.
#[cfg(target_os = "linux")]
pub(crate) struct MountTable(trash_mounts::MountSnapshot);

#[cfg(target_os = "linux")]
impl MountTable {
    pub(crate) fn read() -> Option<Self> {
        trash_mounts::MountSnapshot::read().ok().map(Self)
    }

    /// `(fs type, mount point)` of the mount whose pathname contains `path`.
    pub(crate) fn mount_for(&self, path: &Path) -> Option<(String, std::path::PathBuf)> {
        let mount = self.0.resolve_by_path(path)?;
        Some((
            crate::wire_path::lossy(&crate::wire_path::encode(&mount.filesystem)).into_owned(),
            mount.mount_point.clone(),
        ))
    }
}

/// Run a blocking closure on the async runtime's blocking thread pool so
/// heavy filesystem work doesn't stall the main async executor.
pub(crate) async fn run_blocking<T, F>(f: F) -> Result<T, crate::error::AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, crate::error::AppError> + Send + 'static,
{
    worker::run_blocking_owned((), f).await
}

/// File system entry representation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub kind: FileKind,
    pub size: u64,
    pub modified: String, // ISO 8601
    #[serde(default)]
    pub is_symlink: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symlink_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_empty: Option<bool>,
    /// True when this directory entry is a valid git repo root. Always
    /// `false` for non-directory entries. `#[serde(default)]` keeps older
    /// callers/fixtures that omit the field compatible.
    #[serde(default)]
    pub is_git_repo: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    File,
    Directory,
}

/// Directory listing response.
///
/// `entries` is an `Arc` so cache hits in `dir_listing` share the cached
/// allocation instead of deep-cloning thousands of `FileEntry`s per call.
/// Its IPC form is the compact column format in `directory_wire.rs`.
#[derive(Debug)]
pub struct DirectoryListing {
    pub path: String,
    pub entries: std::sync::Arc<Vec<FileEntry>>,
}

impl Drop for DirectoryListing {
    /// A large reply's entries are freed by `listing_reaper`, not on the
    /// thread that dropped it: Tauri drops a reply before delivering it.
    fn drop(&mut self) {
        listing_reaper::release(std::mem::take(&mut self.entries));
    }
}

/// Convert metadata to FileEntry, detecting symlinks.
///
/// Uses `symlink_metadata` (lstat) to check for symlinks, then follows with
/// `fs::metadata` (stat) only for actual symlinks to get the resolved target info.
/// This avoids redundant syscalls for the common case (non-symlink entries).
pub(crate) fn metadata_to_entry(path: &Path, sym_meta: &fs::Metadata) -> FileEntry {
    metadata_to_entry_with_git_repo_probe(path, sym_meta, true)
}

/// Convert metadata to a file entry, optionally skipping the per-directory
/// `.git` probe used only for folder-icon decoration.
pub(crate) fn metadata_to_entry_with_git_repo_probe(
    path: &Path,
    sym_meta: &fs::Metadata,
    probe_git_repo: bool,
) -> FileEntry {
    let name = path
        .file_name()
        .map(|n| crate::wire_path::encode(n).into_owned())
        .unwrap_or_default();

    let is_symlink = sym_meta.file_type().is_symlink();

    // For symlinks, follow to get resolved kind/size/modified.
    // For non-symlinks, sym_meta already has the correct values.
    let resolved = if is_symlink {
        fs::metadata(path).ok()
    } else {
        None
    };
    let effective = resolved.as_ref().unwrap_or(sym_meta);

    let kind = if effective.is_dir() {
        FileKind::Directory
    } else if is_symlink && fs::read_dir(path).is_ok() {
        // Windows can't follow WSL/Linux symlinks (LX_SYMLINK reparse tags) via
        // stat, so `fs::metadata` above reports the link itself, not its target.
        // Enumerating the path makes the provider resolve the link: if it lists,
        // the target is a directory. (Cheap — only for symlinks that didn't
        // already resolve to a dir; a non-dir read_dir fails fast.)
        FileKind::Directory
    } else {
        FileKind::File
    };

    // First check for a `.git` entry so plain folders avoid opening libgit2.
    // Git then validates that entry; a stray or malformed marker must not
    // decorate a normal folder as a repository. Listings on slow mounts skip
    // this optional decoration probe to avoid a network round-trip per child.
    let is_git_repo = probe_git_repo
        && matches!(kind, FileKind::Directory)
        && path.join(".git").exists()
        && git2::Repository::open(path).is_ok();

    let size = if effective.is_dir() {
        0
    } else {
        effective.len()
    };

    let modified = effective
        .modified()
        .ok()
        .map(|t| {
            DateTime::<Local>::from(t)
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default();

    let symlink_target = if is_symlink {
        fs::read_link(path)
            .ok()
            .map(|t| crate::wire_path::encode_path(&t).into_owned())
    } else {
        None
    };

    FileEntry {
        name,
        path: crate::wire_path::encode_path(path).into_owned(),
        kind,
        size,
        modified,
        is_symlink,
        symlink_target,
        is_empty: None,
        is_git_repo,
    }
}

/// Convert metadata to FileEntry including the `is_empty` probe. Used only by
/// single-entry call sites (create/rename/copy results) where the extra
/// `read_dir` is trivial and the caller wants the flag resolved immediately.
/// Directory *listings* deliberately skip this — they leave `is_empty` as `None`
/// and let the frontend resolve emptiness lazily via `is_directory_empty` (#129),
/// so a 10k-directory scan doesn't pay 10k `read_dir`s up front.
pub(crate) fn metadata_to_entry_probed(path: &Path, sym_meta: &fs::Metadata) -> FileEntry {
    let mut entry = metadata_to_entry(path, sym_meta);
    fill_is_empty(std::slice::from_mut(&mut entry));
    entry
}

/// Backfill `is_empty` for directory entries in parallel (one `read_dir` per
/// subdirectory). Only [`metadata_to_entry_probed`] uses this now; listings
/// resolve emptiness lazily on the frontend instead (#129).
pub(crate) fn fill_is_empty(entries: &mut [FileEntry]) {
    use rayon::prelude::*;
    entries
        .par_iter_mut()
        .filter(|e| matches!(e.kind, FileKind::Directory) && e.is_empty.is_none())
        .for_each(|e| {
            e.is_empty = Some(
                crate::wire_path::decode(&e.path)
                    .is_ok_and(|path| fs::read_dir(path).is_ok_and(|mut d| d.next().is_none())),
            );
        });
}

/// Estimate total file count and size for a list of paths.
/// Recursively walks directories. Used for progress estimation before copy/move.
#[derive(Debug, Serialize)]
pub struct SizeEstimate {
    #[serde(rename = "fileCount")]
    pub file_count: u64,
    #[serde(rename = "totalBytes")]
    pub total_bytes: u64,
}

/// Test accounting uses the native object identity so hard links count once.
#[cfg(test)]
pub(crate) fn model_file_identity(path: &std::path::Path) -> std::io::Result<String> {
    let file = std::fs::File::open(path)?;
    serde_json::to_string(&file_identity::of_file(&file)?).map_err(std::io::Error::other)
}

#[cfg(test)]
#[path = "../../test_support/wire_path_listing_test.rs"]
mod wire_path_listing_test;

#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/wire_path_fs_test.rs"]
mod wire_path_fs_test;

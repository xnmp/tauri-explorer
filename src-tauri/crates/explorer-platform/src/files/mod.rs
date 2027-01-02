//! Tauri-free filesystem services (#2024, ADR 0032): identity-checked native
//! directory access and permanent removal, and the recovery model that their
//! admission shares. The Tauri crate re-exports each module at its old
//! `crate::files::<name>` path; shells call these directly.

pub mod admission;
// Unix copy engine; only Linux production paths call it until a macOS adapter
// is connected (#772), so macOS keeps its dead-code allowance here (#870).
#[cfg(unix)]
#[cfg_attr(target_os = "macos", allow(dead_code, unused_imports))]
pub mod anchored_copy;
pub mod archive_plan;
pub mod batch;
// Case-only renames through the production rename and move paths (#798).
#[cfg(test)]
#[path = "../../test_support/case_only_rename.rs"]
mod case_only_rename_tests;
#[cfg(unix)]
pub mod contained_removal;
pub mod copy_session;
pub mod copy_state;
pub mod directory_identity;
pub mod drives;
pub mod emptiness;
pub mod entry_execution;
pub mod entry_plan;
pub mod entry_version;
pub mod external_apps;
pub mod file_ops;
pub mod folder_size;
pub mod image_resolution;
// The Unix file-identity and handle-relative directory modules compile and
// run their unit tests on macOS, but only Linux production paths call some of
// them until a macOS adapter is connected (#772). Their dead-code allowance is
// scoped to these modules so macOS still reports dead code elsewhere (#870).
#[cfg(any(unix, windows, test))]
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code, unused_imports))]
pub mod file_identity;
#[cfg(target_os = "linux")]
pub mod freedesktop_trash;
pub mod image_crop;
#[cfg(target_os = "linux")]
pub mod linux_gvfs_watch;
#[cfg(target_os = "linux")]
pub mod linux_mount_watch;
#[cfg(target_os = "linux")]
pub mod linux_volume_monitor;
#[cfg(target_os = "linux")]
pub mod linux_volumes;
#[cfg(all(any(test, feature = "test-support"), target_os = "linux"))]
#[path = "../../test_support/mount_namespace.rs"]
pub mod mount_namespace;
pub mod move_execution;
pub mod move_plan;
pub mod move_session;
pub mod mutation;
#[cfg(any(unix, windows, test))]
// Recovery-only operations are currently exercised by tests on these platforms;
// native media also uses their handle-relative read/identity subset (#970).
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code, unused_imports))]
pub mod native_directory;
pub mod object_id;
pub mod open_with;
pub mod parallel_io;
pub mod pdf_preview;
pub mod permanent_delete;
pub mod photo_info;
// Selections are admitted on Linux; other Unix platforms prepare one native
// permanent deletion through the same observation and budget.
#[cfg(unix)]
pub mod prepared_selection;
pub mod publication;
#[cfg_attr(target_os = "macos", allow(dead_code, unused_imports))]
pub mod recovery;
pub mod recycle_bin;
#[cfg(any(windows, test))]
pub mod recycle_record;
pub mod replacement;
#[cfg(any(target_os = "windows", test))]
pub mod restore_outcome;
pub mod search_observation;
pub mod search_watch;
pub mod trash;
pub mod trash_artifact;
pub mod trash_inventory;
#[cfg(target_os = "linux")]
pub mod trash_mounts;
// Records origins of items the app trashes; production use is macOS only.
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub mod trash_origins;
#[cfg(any(target_os = "windows", test))]
pub mod trash_outcome;
#[cfg(unix)]
pub mod tree_removal;
pub mod video_info;
pub mod watch_observation;
#[cfg(windows)]
pub mod windows_copy;
#[cfg(target_os = "windows")]
mod windows_drives;
#[cfg(windows)]
pub mod windows_io;
#[cfg(target_os = "windows")]
pub mod windows_paths;
#[cfg(windows)]
mod windows_purge;
#[cfg(windows)]
pub mod windows_recycle;
#[cfg(windows)]
pub mod windows_removal;
#[cfg(target_os = "windows")]
pub mod windows_restore;
pub mod worker;
pub use worker::{run_blocking_context, Completion as WorkerCompletion};

/// Native path prefixes distinguish remote shares from extended local paths.
/// On Unix, even a double leading slash has no Windows prefix.
pub fn is_network_share(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)))
}

/// Run a blocking closure on the async runtime's blocking thread pool so
/// heavy filesystem work doesn't stall the main async executor.
pub async fn run_blocking<T, F>(f: F) -> Result<T, crate::error::AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, crate::error::AppError> + Send + 'static,
{
    worker::run_blocking_owned((), f).await
}

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

/// File system entry representation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub kind: FileKind,
    pub size: u64,
    pub modified: String, // ISO 8601
    /// Nanoseconds past `modified`'s whole second, omitted when 0 (#2046).
    /// With `size` it versions the entry's content (thumbnail keys), so two
    /// writes within one second still differ.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub modified_nanos: u32,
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

fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    File,
    Directory,
}

/// Convert metadata to FileEntry, detecting symlinks.
///
/// Uses `symlink_metadata` (lstat) to check for symlinks, then follows with
/// `fs::metadata` (stat) only for actual symlinks to get the resolved target info.
/// This avoids redundant syscalls for the common case (non-symlink entries).
pub fn metadata_to_entry(path: &Path, sym_meta: &fs::Metadata) -> FileEntry {
    metadata_to_entry_with_git_repo_probe(path, sym_meta, true)
}

/// Convert metadata to a file entry, optionally skipping the per-directory
/// `.git` probe used only for folder-icon decoration.
pub fn metadata_to_entry_with_git_repo_probe(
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

    let modified_at = effective.modified().ok().map(DateTime::<Local>::from);
    let modified = modified_at
        .map(|t| t.format("%Y-%m-%dT%H:%M:%S").to_string())
        .unwrap_or_default();
    // Past the floored second, as `explorer_core`'s listings store it.
    let modified_nanos = modified_at.map_or(0, |t| t.timestamp_subsec_nanos().min(999_999_999));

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
        modified_nanos,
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
pub fn metadata_to_entry_probed(path: &Path, sym_meta: &fs::Metadata) -> FileEntry {
    let mut entry = metadata_to_entry(path, sym_meta);
    fill_is_empty(std::slice::from_mut(&mut entry));
    entry
}

/// Backfill `is_empty` for directory entries in parallel (one `read_dir` per
/// subdirectory). Only [`metadata_to_entry_probed`] uses this now; listings
/// resolve emptiness lazily on the frontend instead (#129).
pub fn fill_is_empty(entries: &mut [FileEntry]) {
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

/// Test accounting uses the native object identity so hard links count once.
#[cfg(test)]
pub(crate) fn model_file_identity(path: &std::path::Path) -> std::io::Result<String> {
    let file = std::fs::File::open(path)?;
    serde_json::to_string(&self::file_identity::of_file(&file)?).map_err(std::io::Error::other)
}

/// The mount table, for finding the mount that holds a path by pathname
/// alone. Lookups never stat the path, so they stay responsive while that
/// mount is hung (slow-load diagnostics, #1022). Bind-mount and namespace
/// subtleties that trash placement resolves by mount ID do not matter for a
/// diagnostic.
#[cfg(target_os = "linux")]
pub struct MountTable(trash_mounts::MountSnapshot);

#[cfg(target_os = "linux")]
impl MountTable {
    pub fn read() -> Option<Self> {
        trash_mounts::MountSnapshot::read().ok().map(Self)
    }

    /// `(fs type, mount point)` of the mount whose pathname contains `path`.
    pub fn mount_for(&self, path: &std::path::Path) -> Option<(String, std::path::PathBuf)> {
        let mount = self.0.resolve_by_path(path)?;
        Some((
            crate::wire_path::lossy(&crate::wire_path::encode(&mount.filesystem)).into_owned(),
            mount.mount_point.clone(),
        ))
    }
}

/// Whether `path` is on a FUSE mount of remote storage
/// (`Mount::is_remote_fuse`): the kernel reports no change made on the other
/// machine, and a read may be a network round trip. Blocks on a hung mount.
pub fn is_remote_mount(path: &Path) -> bool {
    #[cfg(target_os = "linux")]
    return fs::canonicalize(path).is_ok_and(|path| {
        trash_mounts::MountSnapshot::read().is_ok_and(|mounts| {
            mounts
                .resolve_by_path(&path)
                .is_some_and(|m| m.is_remote_fuse())
        })
    });
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

#[cfg(test)]
mod entry_tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    /// A single-entry result (create/rename/copy) versions a same-second
    /// rewrite like a listing row does (#2046), and serializes the sub-second
    /// part only when there is one.
    #[test]
    fn an_entry_carries_its_sub_second_modified_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.png");
        fs::write(&path, b"pixels").unwrap();
        let second = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let file = fs::File::options().write(true).open(&path).unwrap();

        file.set_modified(second + Duration::from_millis(600))
            .unwrap();
        let entry = metadata_to_entry(&path, &fs::symlink_metadata(&path).unwrap());
        assert_eq!(entry.modified_nanos, 600_000_000);
        assert_eq!(
            serde_json::to_value(&entry).unwrap()["modified_nanos"],
            600_000_000
        );

        file.set_modified(second).unwrap();
        let entry = metadata_to_entry(&path, &fs::symlink_metadata(&path).unwrap());
        assert_eq!(entry.modified_nanos, 0);
        assert!(serde_json::to_value(&entry)
            .unwrap()
            .get("modified_nanos")
            .is_none());
    }
}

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
pub use explorer_platform::files::batch;
#[cfg(test)]
#[path = "../../test_support/case_only_rename.rs"]
mod case_only_rename_tests;
pub(crate) mod copy_session;
pub mod dir_listing;
mod directory_cache;
mod directory_identity;
mod directory_watches;
mod directory_wire;
pub mod drives;
pub(crate) mod entry_execution;
pub(crate) mod entry_plan;
// Only the Unix copy engine names entry versions directly.
#[cfg_attr(windows, allow(unused_imports))]
use explorer_platform::files::entry_version;
pub mod external_apps;
#[cfg(any(unix, windows, test))]
#[cfg_attr(any(target_os = "macos", windows), allow(unused_imports))]
use explorer_platform::files::file_identity;
pub mod file_ops;
// The trash orchestration is the platform's (#2028); app tests reach it here.
#[cfg(all(test, target_os = "linux"))]
use explorer_platform::files::freedesktop_trash;
pub mod fs_watcher;
pub mod git_status;
pub(crate) mod image_crop;
pub mod image_resolution;
#[cfg(target_os = "linux")]
pub use explorer_platform::files::linux_gvfs_watch;
#[cfg(target_os = "linux")]
pub use explorer_platform::files::linux_mount_watch;
#[cfg(target_os = "linux")]
pub use explorer_platform::files::linux_volume_monitor;
#[cfg(target_os = "linux")]
pub mod linux_volumes;
mod listing_reaper;
pub mod media_preview;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use explorer_platform::files::mount_namespace;
pub(crate) mod move_execution;
pub(crate) mod move_plan;
pub(crate) mod move_session;
pub(crate) use explorer_platform::files::mutation;
#[cfg(any(unix, windows, test))]
// Recovery-only operations are currently exercised by tests on these platforms;
// native media also uses their handle-relative read/identity subset (#970).
#[cfg_attr(any(target_os = "macos", windows), allow(unused_imports))]
use explorer_platform::files::native_directory;
use explorer_platform::files::object_id;
pub mod video_info;

pub mod open_with;
pub mod pane_sessions;
pub mod pdf_preview;
// Permanent-delete batch and wire-path tests reach the platform module here.
#[cfg(test)]
#[cfg_attr(windows, allow(unused_imports))]
use explorer_platform::files::permanent_delete;
pub(crate) mod publication;
#[cfg_attr(target_os = "macos", allow(dead_code, unused_imports))]
pub(crate) mod recovery;
mod replacement;
mod search_observation;
pub mod shortcuts;
pub mod trash;
pub(crate) use explorer_platform::files::trash_artifact;
pub mod trash_inventory;
#[cfg(target_os = "linux")]
use explorer_platform::files::trash_mounts;
#[cfg(all(test, unix))]
use explorer_platform::files::trash_origins;
mod watch_observation;
// Only the recovery lock/storage adapters, compiled for tests on Windows.
#[cfg(all(windows, test))]
use explorer_platform::files::windows_io;
// The trash inventory's native Windows tests reach the Recycle Bin adapter here.
#[cfg(all(windows, test))]
use explorer_platform::files::windows_restore;
pub(crate) use explorer_platform::files::worker;
pub(crate) use explorer_platform::files::worker::{
    run_blocking_context, Completion as WorkerCompletion,
};
pub(crate) use explorer_platform::files::{is_network_share, run_blocking};

pub(crate) use explorer_platform::files::metadata_to_entry_with_git_repo_probe;
pub use explorer_platform::files::{FileEntry, FileKind};
use serde::Serialize;
#[cfg(target_os = "linux")]
use std::path::Path;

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

// Tests of platform modules that exercise app-crate seams (file commands, the
// batch worker, the recovery coordinator, the trash inventory).
#[cfg(test)]
#[path = "../../test_support/file_mutation_receipt.rs"]
mod file_mutation_receipt_tests;

#[cfg(all(test, unix))]
#[path = "../../test_support/permanent_delete_batch.rs"]
mod permanent_delete_batch_tests;

#[cfg(all(test, unix))]
#[path = "../../test_support/trash_origins.rs"]
mod trash_origins_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/trash_restoration_admission.rs"]
mod trash_restoration_admission_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/freedesktop_trash_selection_admission.rs"]
mod freedesktop_trash_selection_admission_tests;

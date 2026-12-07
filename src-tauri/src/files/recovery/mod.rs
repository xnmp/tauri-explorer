//! Durable recovery: the coordinator, runtime and recovery model are the
//! platform's (#2043). The app keeps the Tauri commands, the renderer-channel
//! receipts of the native acceptance probe, and the ports it hands the
//! runtime: `settings.json` and `files::fs_watcher` (see [`runtime`]).
pub(crate) mod commands;
pub(crate) use explorer_platform::files::recovery::model;
pub(crate) use model::{ReplacementDirection, ReplacementHistory, ReplacementOutcome};
#[cfg(all(target_os = "linux", feature = "e2e-renderer-recovery"))]
#[path = "../../../test_support/file_recovery_native.rs"]
pub(crate) mod native_probe;
#[cfg(target_os = "linux")]
pub(crate) use explorer_platform::files::recovery::Runtime;
// Admission tests in the app hold claims through the platform coordinator.
#[cfg(all(test, target_os = "linux"))]
pub(crate) use explorer_platform::files::recovery::{
    resources, Access, MutationAdmission, ResourceRequest, Scope,
};

/// Completed copies and moves refresh the listings they changed through the
/// app's watcher queue and directory caches.
#[cfg(target_os = "linux")]
struct WatcherChanges;

#[cfg(target_os = "linux")]
impl explorer_platform::files::recovery::DirectoryChanges for WatcherChanges {
    fn changed(&self, directories: &[String]) {
        crate::files::fs_watcher::publish_file_changes(directories);
    }
}

/// The app's recovery runtime over `storage`: budgets from `settings.json`,
/// listing refresh through `files::fs_watcher`.
#[cfg(target_os = "linux")]
pub(crate) fn runtime(storage: std::path::PathBuf) -> Runtime {
    Runtime::with_ports(
        storage,
        std::sync::Arc::new(explorer_platform::settings::SettingsFile),
        std::sync::Arc::new(WatcherChanges),
    )
}

// A copy through an alias must refresh the physical listing: the runtime's
// directory-change port wired to the app's watcher and listing cache.
#[cfg(all(test, target_os = "linux"))]
#[path = "../../../test_support/recovery_directory_changes.rs"]
mod directory_changes_tests;

//! Push Linux drive changes to every window. Discovery, the UDisks
//! subscription and the mount-table and GVfs watches are the platform crate's
//! (`explorer_platform::files::linux_volumes`, files/CLAUDE.md § Linux volumes).
use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};

/// Frontend event emitted whenever discovered volumes or liveness change.
pub const DRIVES_CHANGED_EVENT: &str = "drives-changed";

#[derive(Clone, Serialize)]
struct DrivesChanged {
    /// Set only by the UDisks monitor, the sole liveness reporter: true while
    /// its subscription pushes changes. Other sources omit it, so a push they
    /// race with a liveness transition can never report a stale value.
    #[serde(skip_serializing_if = "Option::is_none")]
    live: Option<bool>,
}

fn announce<R: Runtime>(app: &AppHandle<R>, live: Option<bool>) {
    if let Err(error) = app.emit(DRIVES_CHANGED_EVENT, DrivesChanged { live }) {
        log::warn!("Failed to announce drive changes: {error}");
    }
}

/// Register the process-wide change sources, which emit `drives-changed` to
/// every window: the UDisks monitor (connected on the first discovery
/// request), the mount-table watch for mounts UDisks never reports, and the
/// GVfs mount tracker for GVfs entries no mount table shows.
pub fn init_monitor<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    explorer_platform::files::linux_volumes::init_monitor(
        move |live| announce(&handle, live),
        |registration| {
            tauri::async_runtime::spawn(registration);
        },
    );
}

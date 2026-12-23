//! Whether this process is the Linux file-chooser portal backend (#1427).
//! The portal service is activated by other applications and must never own
//! the plugin profile; `crate::portal` serves it.

/// True when this process was started as the portal backend service.
#[cfg(target_os = "linux")]
pub fn is_portal_mode() -> bool {
    std::env::args_os().any(|a| a == "--file-chooser-portal")
}

/// Windows starts this process once for each Open dialog it shows (#2357),
/// beside the app's own in the same way.
#[cfg(target_os = "windows")]
pub fn is_portal_mode() -> bool {
    std::env::args_os().any(|a| a == "--file-dialog")
}

/// The portal backend exists only on Linux.
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn is_portal_mode() -> bool {
    false
}

//! Whether this process is the Linux file-chooser portal backend (#1427).
//! The portal service is activated by other applications and must never own
//! the plugin profile; the app's `portal` module serves it.

/// True when this process was started as the portal backend service.
#[cfg(target_os = "linux")]
pub fn is_portal_mode() -> bool {
    std::env::args_os().any(|a| a == "--file-chooser-portal")
}

/// The portal backend exists only on Linux.
#[cfg(not(target_os = "linux"))]
pub fn is_portal_mode() -> bool {
    false
}

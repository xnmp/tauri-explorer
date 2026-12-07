//! The settings port (#2043): how platform services read the user's
//! `settings.json` without knowing which shell owns it.
//!
//! Contract: `read` returns the settings document as opaque JSON, creating and
//! repairing nothing. An absent, oversized or malformed document is `None`,
//! and callers fall back to their own defaults rather than treating a broken
//! file as a request to disable a bound (ADR 0023). Each call is a fresh read:
//! a caller that needs one consistent value reads once and keeps it.

/// A source of the user's settings document.
pub trait Settings: Send + Sync {
    fn read(&self) -> Option<serde_json::Value>;
}

/// The settings file in the app's config directory
/// (`<config>/tauri-explorer/settings.json`), the source every shell has read
/// since recovery budgets became configurable.
#[derive(Clone, Copy, Debug, Default)]
pub struct SettingsFile;

impl Settings for SettingsFile {
    fn read(&self) -> Option<serde_json::Value> {
        read_settings_value()
    }
}

/// Read `settings.json` as opaque JSON (see the module contract). At most
/// 1 MiB is accepted.
#[allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)
pub fn read_settings_value() -> Option<serde_json::Value> {
    const SETTINGS_FILE: &str = "settings.json";
    const MAX_SETTINGS_BYTES: usize = 1024 * 1024;
    let path = crate::config_paths::config_root()?
        .join("tauri-explorer")
        .join(SETTINGS_FILE);
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > MAX_SETTINGS_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

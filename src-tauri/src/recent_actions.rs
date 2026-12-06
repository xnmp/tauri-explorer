//! Recent-actions trail commands (#1688). The identifier-only trail, its
//! bounds and the crash-file rendering live in the platform crate
//! (`explorer_platform::recent_actions`, #2070); these commands forward to it.

use explorer_platform::recent_actions as platform;
#[cfg(test)]
pub(crate) use platform::record;
pub(crate) use platform::render_for_crash;

#[tauri::command]
pub async fn record_action(kind: String) {
    platform::record(&kind);
}

/// The trail the report dialog previews. Empty when nothing was recorded.
#[tauri::command]
pub async fn recent_actions() -> String {
    platform::render()
}

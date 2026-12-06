//! The Tauri side of config autoreload (#599): the watcher, its symlink
//! handover and debounce live in `explorer_platform::config_watch` (#2044);
//! this module starts it and emits `config-file-changed` to every window.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};

pub use explorer_platform::config_watch::{
    watch_config_changes, watched_config_name, ConfigWatchHarness, ShutdownError,
};

/// The `config-file-changed` payload. The frontend listener reads
/// `payload.filename`; a bare-string payload made it throw on every launch
/// (#1056), so every emitter goes through [`emit_config_file_changed`].
#[derive(Clone, Serialize)]
pub(crate) struct ConfigChangedPayload {
    /// Config-dir-relative name, always forward-slashed: `settings.json` or
    /// `themes/<name>.css`.
    filename: String,
}

/// Emit `config-file-changed` for `filename`, logging (not dropping) failures.
pub(crate) fn emit_config_file_changed<R: Runtime>(app: &impl Emitter<R>, filename: &str) {
    log::debug!("config-file-changed: {filename}");
    let payload = ConfigChangedPayload {
        filename: filename.to_owned(),
    };
    if let Err(error) = app.emit("config-file-changed", payload) {
        log::warn!("Failed to emit config-file-changed for {filename}: {error}");
    }
}

/// Start watching the config directory. Call once during app setup.
///
/// Degrades to no autoreload (never panics) if the directory or the OS watch
/// is unavailable — the app is fully usable without it.
pub fn init_config_watcher(app: &AppHandle) {
    let app = app.clone();
    explorer_platform::config_watch::start_config_watcher(move |filename| {
        if filename == explorer_platform::config_watch::AI_CONNECTIONS_FILE {
            // File CAS coordinates separate host processes. Relay only a
            // readable committed revision; this never probes a provider/CLI.
            if let Ok(revision) = crate::ai::configuration_revision() {
                // Agent jobs pinned to an older revision stop (#1884).
                crate::ai::observe_configuration_revision(revision);
                let _ = app.emit(
                    "ai:text-configuration-changed",
                    serde_json::json!({"revision":revision}),
                );
            }
        }
        emit_config_file_changed(&app, filename);
    });
}

#[cfg(test)]
mod tests {
    use super::emit_config_file_changed;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn config_file_changed_event_carries_an_object_payload_the_listener_can_read() {
        // The listener reads `payload.filename`; a bare string payload made it
        // throw on every launch (#1056).
        use tauri::Listener;
        let app = tauri::test::mock_app();
        let (sender, received) = mpsc::channel();
        app.listen_any("config-file-changed", move |event| {
            let _ = sender.send(event.payload().to_owned());
        });

        emit_config_file_changed(app.handle(), "plugin.openai-image.json");

        let payload = received
            .recv_timeout(Duration::from_secs(5))
            .expect("config-file-changed was emitted");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&payload).unwrap(),
            serde_json::json!({"filename": "plugin.openai-image.json"})
        );
    }
}

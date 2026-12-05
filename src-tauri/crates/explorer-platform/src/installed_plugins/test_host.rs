//! The event sink the Linux native fixtures (`*_native_tests.rs`) initialize
//! the plugin host with, in place of the Tauri app handle they built before
//! the move into the platform crate (#2036). Production brokers, pipes,
//! workers and reconcilers are unchanged; only the shell's emit is recorded.
//! Listeners run synchronously on the emitting thread, so unlike Tauri
//! listeners no event is parked behind a later emit.
use super::PluginHost;
use serde_json::Value;
use std::sync::{Arc, Mutex};

type Listener = Arc<dyn Fn(Event) + Send + Sync>;

/// One emitted event, as a listener sees it.
pub(super) struct Event(String);

impl Event {
    /// The payload as serialized JSON, as Tauri delivers it.
    pub(super) fn payload(&self) -> &str {
        &self.0
    }
}

#[derive(Default)]
struct Listeners(Mutex<Vec<(String, Listener)>>);

impl PluginHost for Listeners {
    fn emit(&self, event: &str, payload: Value) -> Result<(), String> {
        let payload = serde_json::to_string(&payload).map_err(|cause| cause.to_string())?;
        let matching: Vec<Listener> = self
            .0
            .lock()
            .unwrap_or_else(|cause| cause.into_inner())
            .iter()
            .filter(|(name, _)| name == event)
            .map(|(_, listener)| listener.clone())
            .collect();
        for listener in matching {
            listener(Event(payload.clone()));
        }
        Ok(())
    }
    fn config_file_changed(&self, filename: &str) {
        let _ = self.emit(
            "config-file-changed",
            serde_json::json!({ "filename": filename }),
        );
    }
}

/// Stands in for the fixture's `tauri::App`.
pub(super) struct TestHost(Arc<Listeners>);

impl TestHost {
    pub(super) fn new() -> Self {
        Self(Arc::default())
    }
    /// The sink `initialize` installs.
    pub(super) fn handle(&self) -> Arc<dyn PluginHost> {
        self.0.clone()
    }
    pub(super) fn listen(&self, event: &str, listener: impl Fn(Event) + Send + Sync + 'static) {
        self.0
             .0
            .lock()
            .unwrap_or_else(|cause| cause.into_inner())
            .push((event.to_owned(), Arc::new(listener)));
    }
    /// Every listener here hears every window; kept for the fixtures' Tauri
    /// spelling.
    pub(super) fn listen_any(&self, event: &str, listener: impl Fn(Event) + Send + Sync + 'static) {
        self.listen(event, listener);
    }
}

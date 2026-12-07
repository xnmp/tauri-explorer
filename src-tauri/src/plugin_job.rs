//! Plugin background jobs (#278): the shared scaffolding and the traced image
//! commit live in `explorer_platform::plugin_job` (#2036, #2044, #2076), the
//! built-in image producers in `explorer_platform::nano_banana` and `upscale`.
//! The app supplies the Tauri event sink.

use explorer_platform::plugin_job::{PluginJobCompleteEvent, PluginJobErrorEvent, PluginJobEvents};
use tauri::{AppHandle, Emitter};

/// Emits a plugin job's terminal events to every window.
pub(crate) struct TauriJobEvents(pub AppHandle);

impl PluginJobEvents for TauriJobEvents {
    fn trace_changed(&self) {
        let _ = self.0.emit("trace:changed", ());
    }

    fn complete(&self, event: &str, payload: PluginJobCompleteEvent) {
        let _ = self.0.emit(event, payload);
    }

    fn error(&self, event: &str, payload: PluginJobErrorEvent) {
        let _ = self.0.emit(event, payload);
    }
}

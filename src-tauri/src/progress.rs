//! Byte-level progress + cancellation for streaming file work (zip, copy).
//! The tracker lives in `explorer_platform::progress` (#2044); the app's
//! sink emits its events to every window.

pub use explorer_platform::progress::{ByteProgress, ProgressSink, ProgressTracker};
use tauri::Emitter;

/// Emits a tracker's progress events through the Tauri app.
pub struct TauriProgress<'a>(pub &'a tauri::AppHandle);

impl TauriProgress<'_> {
    /// The tracker's view of an optional sink.
    pub fn sink(this: &Option<Self>) -> Option<&dyn ProgressSink> {
        this.as_ref().map(|sink| sink as &dyn ProgressSink)
    }
}

impl ProgressSink for TauriProgress<'_> {
    fn emit_progress(&self, event: &'static str, progress: ByteProgress) {
        let _ = self.0.emit(event, progress);
    }
}

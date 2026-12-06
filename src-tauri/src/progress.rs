//! Byte-level progress for streaming file work: the tracker is the platform's
//! (`explorer_platform::progress`, #2043); the app supplies the event sink
//! that emits its throttled events to every window.
pub use explorer_platform::progress::{ByteProgress, ProgressSink};
// The archive walk that drove a tracker here moved to the platform (#2068);
// the replacement-history tests still drive one directly.
#[cfg(test)]
pub use explorer_platform::progress::ProgressTracker;
use tauri::Emitter;

/// The Tauri event bus as a tracker's [`ProgressSink`].
pub struct AppEvents(pub tauri::AppHandle);

impl ProgressSink for AppEvents {
    fn emit(&self, event: &'static str, progress: ByteProgress) {
        let _ = self.0.emit(event, progress);
    }
}

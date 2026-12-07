//! Plugin background jobs (#278): the shared scaffolding and the traced image
//! commit live in `explorer_platform::plugin_job` (#2036, #2044, #2076), the
//! built-in image producers in `explorer_platform::nano_banana` and `upscale`.
//! The app supplies the Tauri event sink.

use explorer_platform::plugin_job::{PluginJobCompleteEvent, PluginJobErrorEvent, PluginJobEvents};
use tauri::{AppHandle, Emitter};

use crate::error::AppError;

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

/// Cancel an in-flight built-in image job (`start_nano_banana_job` /
/// `start_upscale_job`) by job ID. Returns `true` when an active job was
/// cancelled, or `false` if unknown or already finished.
#[tauri::command]
pub async fn cancel_image_job(job_id: u64) -> Result<bool, AppError> {
    Ok(explorer_platform::plugin_job::cancel_image_job(job_id))
}

#[cfg(test)]
mod tests {
    use super::cancel_image_job;
    use explorer_platform::plugin_job::{next_job_id, register_image_job, JobControl};

    #[tokio::test]
    async fn cancel_image_job_command_forwards_to_platform_registry() {
        assert!(!cancel_image_job(u64::MAX).await.unwrap());

        let id = next_job_id();
        let control = JobControl::new();
        let guard = register_image_job(id, control.clone());
        assert!(cancel_image_job(id).await.unwrap());
        assert!(control.check().is_err());
        assert!(!cancel_image_job(id).await.unwrap());
        drop(guard);
        assert!(!cancel_image_job(id).await.unwrap());
    }
}

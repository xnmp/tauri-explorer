//! Plugin background jobs (#278): the shared scaffolding lives in
//! `explorer_platform::plugin_job` (#2036, #2044). The app supplies the
//! Tauri event sink and the traced image commit, which records through
//! `image_operation`.

use crate::error::AppError;
pub use explorer_platform::plugin_job::{
    next_job_id, validate_output_target, JobControl, JobOutput, PluginJobCompleteEvent,
    PluginJobErrorEvent, PluginJobEvents, StagedOutput,
};
use tauri::{AppHandle, Emitter};

/// Emits a plugin job's terminal events to every window.
struct TauriJobEvents<'a>(&'a AppHandle);

impl PluginJobEvents for TauriJobEvents<'_> {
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

/// Await `job` under the plugin job timeout, then emit `{prefix}-complete`
/// with the output path or `{prefix}-error` with the failure message.
pub(crate) async fn run_and_emit_detailed(
    app: &AppHandle,
    event_prefix: &str,
    job_id: u64,
    control: JobControl,
    job: impl std::future::Future<Output = Result<JobOutput, AppError>>,
) {
    explorer_platform::plugin_job::run_and_emit_detailed(
        &TauriJobEvents(app),
        event_prefix,
        job_id,
        control,
        job,
    )
    .await;
}

/// Publish a staged image output through its provenance trace run.
pub(crate) trait CommitTraced {
    fn commit_traced(
        self,
        run: &crate::installed_plugins::provenance::TraceRunHandle,
        target: &std::path::Path,
        control: &JobControl,
    ) -> Result<JobOutput, AppError>;
}

impl CommitTraced for StagedOutput {
    fn commit_traced(
        mut self,
        run: &crate::installed_plugins::provenance::TraceRunHandle,
        target: &std::path::Path,
        control: &JobControl,
    ) -> Result<JobOutput, AppError> {
        use std::io::{Seek, SeekFrom};
        self.file_mut().sync_all()?;
        self.file_mut().seek(SeekFrom::Start(0))?;
        crate::image_operation::execute_recorded(run, target, control, || {
            let bytes = crate::image_operation::bounded_bytes(self.file_mut())?;
            Ok(crate::image_operation::GeneratedImage {
                bytes,
                details: serde_json::Value::Null,
            })
        })
    }
}

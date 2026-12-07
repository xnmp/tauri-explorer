//! Image upscaling via fal.ai SeedVR2 (#276), for every shell (#2076).
//!
//! Job scaffolding (id allocation, output validation, timeout, event
//! emission) comes from `plugin_job.rs` (#278); the shell's event bus is its
//! [`PluginJobEvents`] sink. The HTTP legwork (CDN upload, queue submit/poll,
//! download) lives in `fal.rs`; it's all blocking `ureq`, so it runs on the
//! platform executor's blocking pool.

use crate::error::AppError;
use crate::plugin_job::{self, CommitTraced, PluginJobEvents};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const POLL_SECS: u64 = 3;

/// A SeedVR2 upscale job's parameters, as the frontend sends them.
pub struct UpscaleRequest {
    pub source_path: String,
    pub output_dir: String,
    pub output_filename: String,
    /// The key configured in plugin settings; empty falls back to `FAL_KEY`.
    pub api_key: String,
    pub upscale_factor: f64,
}

/// Start a SeedVR2 upscale job for a local image.
/// Returns the job ID immediately; emits `upscale-complete` or `upscale-error`
/// through `events`.
pub async fn start_upscale_job<E>(events: E, request: UpscaleRequest) -> Result<u64, AppError>
where
    E: PluginJobEvents + Send + Sync + 'static,
{
    let UpscaleRequest {
        source_path,
        output_dir,
        output_filename,
        api_key,
        upscale_factor,
    } = request;
    let source_path = crate::wire_path::native_text(&source_path)?.into_owned();
    let source = PathBuf::from(&source_path);
    if !source.exists() {
        return Err(AppError::NotFound(source_path));
    }

    let final_output = plugin_job::validate_output_target(&output_dir, &output_filename)?;

    if !(1.0..=8.0).contains(&upscale_factor) {
        return Err(AppError::InvalidPath(format!(
            "Upscale factor out of range (1-8): {}",
            upscale_factor
        )));
    }

    let api_key = crate::fal::resolve_fal_key(&api_key)?;
    let (captured, run) = crate::executor::spawn_blocking(move || {
        let captured = crate::image_operation::CapturedImage::read(&source)?;
        let run = crate::installed_plugins::provenance::begin_operation(crate::installed_plugins::provenance::OperationStart {
            operation: "image.upscale".into(),
            parameters: serde_json::json!({ "provider": "fal", "model": "fal-ai/seedvr/upscale/image", "upscale_factor": upscale_factor }),
            inputs: vec![crate::installed_plugins::provenance::OperationInput { path: captured.input.path.clone(), digest: captured.input.digest.clone() }],
        })?;
        Ok::<_, AppError>((captured, run))
    }).await.map_err(|_| AppError::Other("Upscale input capture failed".into()))??;
    let events = Arc::new(events);
    events.trace_changed();
    let job_id = plugin_job::next_job_id();
    let control = plugin_job::JobControl::new();
    let registration = plugin_job::register_image_job(job_id, control.clone());
    let worker_control = control.clone();

    let attempt =
        crate::image_operation::Attempt::new(run, control.clone()).with_events(events.clone());
    crate::executor::spawn(async move {
        let job = async {
            crate::executor::spawn_blocking(move || {
                let result = run_seedvr_upscale(
                    captured.snapshot_path(),
                    &final_output,
                    &api_key,
                    upscale_factor,
                    &worker_control,
                    &attempt.run,
                );
                attempt.settle();
                result
            })
            .await
            .map_err(|e| AppError::Other(format!("Upscale task failed: {}", e)))?
        };
        plugin_job::run_registered_and_emit_detailed(
            &*events,
            "upscale",
            job_id,
            control,
            registration,
            job,
        )
        .await;
    });

    Ok(job_id)
}

/// Blocking: upload → queue → poll → download. Runs under spawn_blocking.
fn run_seedvr_upscale(
    source: &Path,
    final_output: &Path,
    api_key: &str,
    upscale_factor: f64,
    control: &plugin_job::JobControl,
    run: &crate::installed_plugins::provenance::TraceRunHandle,
) -> Result<plugin_job::JobOutput, AppError> {
    control.check()?;
    let image_url = crate::fal::upload_file(source, api_key, control)?;

    // Preserve the output extension the user picked; fal re-encodes.
    let output_format = match final_output
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => "jpg",
        Some("webp") => "webp",
        _ => "png",
    };

    let result = crate::fal::run_queue_job(
        "fal-ai/seedvr/upscale/image",
        serde_json::json!({
            "image_url": image_url,
            "upscale_mode": "factor",
            "upscale_factor": upscale_factor,
            "output_format": output_format,
        }),
        api_key,
        POLL_SECS,
        control,
    )?;

    let url = result["image"]["url"]
        .as_str()
        .ok_or_else(|| AppError::Other(format!("fal returned no image url: {}", result)))?;
    let mut staging = plugin_job::StagedOutput::new(final_output)?;
    crate::fal::download_to(url, staging.file_mut(), control)?;
    staging.commit_traced(run, final_output, control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_job::{PluginJobCompleteEvent, PluginJobErrorEvent};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorded(Mutex<Vec<String>>);

    impl PluginJobEvents for Arc<Recorded> {
        fn trace_changed(&self) {
            self.0.lock().unwrap().push("trace:changed".into());
        }
        fn complete(&self, event: &str, _: PluginJobCompleteEvent) {
            self.0.lock().unwrap().push(event.into());
        }
        fn error(&self, event: &str, _: PluginJobErrorEvent) {
            self.0.lock().unwrap().push(event.into());
        }
    }

    fn request(source: &Path, output_dir: &Path, upscale_factor: f64) -> UpscaleRequest {
        UpscaleRequest {
            source_path: source.to_str().unwrap().into(),
            output_dir: output_dir.to_str().unwrap().into(),
            output_filename: "out.png".into(),
            api_key: "test-key".into(),
            upscale_factor,
        }
    }

    /// Invalid requests are refused before any job, network call or event.
    #[test]
    fn invalid_requests_are_refused_without_a_job() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("in.png");
        std::fs::write(&source, b"png").unwrap();
        let events = Arc::new(Recorded::default());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        for factor in [0.5, 8.5, f64::NAN] {
            let error = runtime
                .block_on(start_upscale_job(
                    events.clone(),
                    request(&source, dir.path(), factor),
                ))
                .unwrap_err();
            assert!(error.to_string().contains("out of range"), "{error}");
        }
        let missing = dir.path().join("missing.png");
        let error = runtime
            .block_on(start_upscale_job(
                events.clone(),
                request(&missing, dir.path(), 2.0),
            ))
            .unwrap_err();
        assert!(matches!(error, AppError::NotFound(_)), "{error}");
        let error = runtime
            .block_on(start_upscale_job(
                events.clone(),
                request(&source, &dir.path().join("no-such-dir"), 2.0),
            ))
            .unwrap_err();
        assert!(matches!(error, AppError::InvalidPath(_)), "{error}");

        assert!(events.0.lock().unwrap().is_empty());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

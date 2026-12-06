//! Image upscaling via fal.ai SeedVR2 (#276).
//!
//! Job scaffolding (id allocation, output validation, timeout, event
//! emission) comes from `plugin_job.rs` (#278). The HTTP legwork (CDN
//! upload, queue submit/poll, download) lives in `fal.rs`; it's all
//! blocking `ureq`, so it runs under `spawn_blocking`.

use crate::error::AppError;
use crate::plugin_job::{self, CommitTraced};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter};

const POLL_SECS: u64 = 3;

/// Start a SeedVR2 upscale job for a local image.
/// Returns the job ID immediately; emits `upscale-complete` or `upscale-error`.
#[tauri::command]
pub async fn start_upscale_job(
    app: AppHandle,
    source_path: String,
    output_dir: String,
    output_filename: String,
    api_key: String,
    upscale_factor: f64,
) -> Result<u64, AppError> {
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
    let (captured, run) = tokio::task::spawn_blocking(move || {
        let captured = crate::image_operation::CapturedImage::read(&source)?;
        let run = crate::installed_plugins::provenance::begin_operation(crate::installed_plugins::provenance::OperationStart {
            operation: "image.upscale".into(),
            parameters: serde_json::json!({ "provider": "fal", "model": "fal-ai/seedvr/upscale/image", "upscale_factor": upscale_factor }),
            inputs: vec![crate::installed_plugins::provenance::OperationInput { path: captured.input.path.clone(), digest: captured.input.digest.clone() }],
        })?;
        Ok::<_, AppError>((captured, run))
    }).await.map_err(|_| AppError::Other("Upscale input capture failed".into()))??;
    let _ = app.emit("trace:changed", ());
    let job_id = plugin_job::next_job_id();
    let control = plugin_job::JobControl::new();
    let worker_control = control.clone();

    let attempt = crate::image_operation::Attempt::new(run, control.clone()).with_app(app.clone());
    tokio::spawn(async move {
        let job = async {
            tokio::task::spawn_blocking(move || {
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
        plugin_job::run_and_emit_detailed(&app, "upscale", job_id, control, job).await;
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

//! Tauri command for image upscaling via fal.ai SeedVR2 (#276); the job runs
//! in `explorer_platform::upscale` (#2076).
use crate::error::AppError;
use crate::plugin_job::TauriJobEvents;
use explorer_platform::upscale::UpscaleRequest;
use tauri::AppHandle;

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
    explorer_platform::upscale::start_upscale_job(
        TauriJobEvents(app),
        UpscaleRequest {
            source_path,
            output_dir,
            output_filename,
            api_key,
            upscale_factor,
        },
    )
    .await
}

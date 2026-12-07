//! Tauri command for Nano Banana image editing via the Gemini CLI; the job
//! runs in `explorer_platform::nano_banana` (#2076).
use crate::error::AppError;
use crate::plugin_job::TauriJobEvents;
use explorer_platform::nano_banana::NanoBananaRequest;
use tauri::AppHandle;

/// Start a Nano Banana image editing job.
/// Returns the job ID immediately; emits `nano-banana-complete` or `nano-banana-error` events.
#[tauri::command]
pub async fn start_nano_banana_job(
    app: AppHandle,
    source_path: String,
    prompt: String,
    output_dir: String,
    output_filename: String,
    api_key: String,
    model: String,
) -> Result<u64, AppError> {
    explorer_platform::nano_banana::start_nano_banana_job(
        TauriJobEvents(app),
        NanoBananaRequest {
            source_path,
            prompt,
            output_dir,
            output_filename,
            api_key,
            model,
        },
    )
    .await
}

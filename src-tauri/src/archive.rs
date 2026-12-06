//! ZIP compress/extract and preview-listing commands. The engine (output
//! selection, admission, cancellation, the zip walk) and the listing live in
//! the platform crate (`explorer_platform::archive`, #2068); the app supplies
//! the renderer owner, the window's recovery runtime, its forward file
//! history and the Tauri progress events.
#![allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)

use crate::error::AppError;
use crate::file_history::{self, MutationReply};
use crate::files::admission;
use crate::files::archive_plan::{CompressRequest, ExtractRequest};
use crate::renderer_owner::{self, Owner};
use explorer_platform::archive as platform;
pub use platform::ArchiveListing;
use platform::Job;

/// Compress files/directories into a ZIP archive.
///
/// Creates a ZIP file in the same directory as the first source path.
/// If a single directory is selected, names the ZIP after that directory.
/// If multiple items, names it "Archive.zip" (with dedup).
///
/// `job_id` (client-generated) keys `zip-progress` events and cancellation
/// via `cancel_compress`. The blocking work runs off the async runtime.
#[tauri::command]
pub(crate) async fn compress_to_zip(
    window: tauri::Window,
    session_id: String,
    paths: Vec<String>,
    job_id: Option<u64>,
) -> Result<MutationReply<String>, AppError> {
    // Validation is pure and precedes admission: an invalid selection must not
    // acquire native ownership or reserve a history position.
    let request = CompressRequest::new(paths)?;
    let directories = vec![request.parent().to_string_lossy().into_owned()];
    run_archive(
        &window,
        session_id,
        directories,
        job_id,
        Job::Compress(request),
    )
    .await
}

/// Cancel a running compression job. The job fails with "Compression
/// cancelled" and the partial archive is removed.
#[tauri::command]
pub async fn cancel_compress(job_id: u64) {
    platform::cancel_compress(job_id);
}

/// Extract a ZIP archive.
///
/// If `extract_here` is true, extracts directly into the archive's parent
/// directory, failing before writing anything if any archive entry would
/// overwrite an existing file. Otherwise extracts into a new uniquely-named
/// folder (named after the archive) in the archive's parent directory.
///
/// `job_id` (client-generated) keys `unzip-progress` events and cancellation
/// via `cancel_extract`. The blocking work runs off the async runtime.
#[tauri::command]
pub(crate) async fn extract_archive(
    window: tauri::Window,
    session_id: String,
    archive_path: String,
    extract_here: bool,
    job_id: Option<u64>,
) -> Result<MutationReply<String>, AppError> {
    let request = ExtractRequest::new(archive_path)?;
    let directories = vec![request.parent().to_string_lossy().into_owned()];
    run_archive(
        &window,
        session_id,
        directories,
        job_id,
        Job::Extract {
            request,
            here: extract_here,
        },
    )
    .await
}

/// Cancel a running extraction job. The job fails with "Extraction
/// cancelled" and the partial output is removed.
#[tauri::command]
pub async fn cancel_extract(job_id: u64) {
    platform::cancel_extract(job_id);
}

/// List the contents of a ZIP archive (one level deep) for the preview pane.
#[tauri::command]
pub async fn list_archive_contents(archive_path: String) -> Result<ArchiveListing, AppError> {
    platform::list_archive_contents(archive_path).await
}

/// Resolve the window's renderer owner, recovery runtime and event bus, then
/// run the job. The owner is acquired before any effect.
async fn run_archive(
    window: &tauri::Window,
    session_id: String,
    potential_directories: Vec<String>,
    job_id: Option<u64>,
    job: Job,
) -> Result<MutationReply<String>, AppError> {
    let owner = renderer_owner::acquire_owner(window, &session_id)?;
    let app = {
        use tauri::Manager;
        window.app_handle().clone()
    };
    let runtime = admission::runtime(window)?;
    run_admitted(
        owner,
        runtime,
        Some(Box::new(crate::progress::AppEvents(app))),
        potential_directories,
        job_id,
        job,
    )
    .await
}

/// The window-free body of [`run_archive`]: the platform job, settled as one
/// forward history entry. Tests enter here with a bare `Runtime`.
async fn run_admitted(
    owner: Owner,
    runtime: admission::Runtime,
    events: Option<platform::ProgressEvents>,
    potential_directories: Vec<String>,
    job_id: Option<u64>,
    job: Job,
) -> Result<MutationReply<String>, AppError> {
    let supervisor = owner.clone();
    file_history::run_forward(
        owner,
        false,
        potential_directories,
        platform::run(supervisor, runtime, events, job_id, job),
    )
    .await
}

#[cfg(test)]
#[path = "../test_support/archive_admission.rs"]
mod admission_tests;

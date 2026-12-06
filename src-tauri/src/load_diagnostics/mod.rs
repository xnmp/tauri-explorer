//! Slow directory-load diagnostics (#1022): the Tauri commands, the records
//! folder under the app log dir, and the traced IPC reply (`reply.rs`). The
//! traces, records, persistence and the native fallback live in
//! `explorer_platform::load_diagnostics` (#2044).
mod reply;

use crate::error::AppError;
use explorer_platform::load_diagnostics::{self as platform, trace::TraceScope};
pub(crate) use explorer_platform::load_diagnostics::{
    set_app_version, trace, FrontendRecord, Phase, StoredRecord, TraceHandle,
};
pub(crate) use reply::encoded_reply;
use std::path::PathBuf;

fn records_dir(app: &tauri::AppHandle) -> Result<PathBuf, AppError> {
    use tauri::Manager;
    app.path()
        .app_log_dir()
        .map(|dir| dir.join("slow-loads"))
        .map_err(|error| AppError::Other(format!("Failed to resolve log directory: {error}")))
}

/// Accept a frontend slow-load record merged with native state. Merging reads
/// only in-memory traces and the kernel mount table; the write and log line
/// happen on the persistence thread, never on the executor or the shared
/// blocking pool whose saturation may be the very delay being diagnosed.
#[tauri::command]
pub async fn record_slow_load(
    app: tauri::AppHandle,
    record: FrontendRecord,
) -> Result<(), AppError> {
    platform::record_slow_load(|| records_dir(&app), record)
}

/// Recent slow-load records, newest first, for the Report Issue dialog.
#[tauri::command]
pub async fn recent_slow_loads(
    app: tauri::AppHandle,
    limit: Option<usize>,
) -> Result<Vec<StoredRecord>, AppError> {
    let dir = records_dir(&app)?;
    Ok(platform::recent_slow_loads(dir, limit).await)
}

/// Begin a traced native listing. Only frontend-supplied, well-formed trace
/// IDs are traced; everything else runs untraced at no extra cost. A
/// `watched` listing (one a pane is waiting on, as opposed to a background
/// refresh) is also armed for the native fallback.
pub(crate) fn begin_listing(
    app: Option<&tauri::AppHandle>,
    trace_id: Option<String>,
    path: &str,
    watched: bool,
) -> TraceScope {
    let dir = app.and_then(|app| records_dir(app).ok());
    platform::begin_listing(dir, trace_id, path, watched)
}

//! Local crash capture (#184): the Tauri commands, the crash folder under the
//! app log dir, and the panic hook. The crash folder's publication, pruning
//! and report bodies live in `explorer_platform::crash_report` (#2044).

use crate::error::AppError;
pub(crate) use explorer_platform::crash_report::prune_consumed_reports;
pub use explorer_platform::crash_report::CrashReport;
use std::path::{Path, PathBuf};
use tauri::Manager;

/// Install a panic hook that persists a crash report before delegating to
/// the previous hook (which prints to stderr as usual).
pub fn install_panic_hook(crash_dir: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = write_crash_report(&crash_dir, info);
        previous(info);
    }));
}

fn write_crash_report(crash_dir: &Path, info: &std::panic::PanicHookInfo) -> std::io::Result<()> {
    let message = if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    };
    let location = info
        .location()
        .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
        .unwrap_or_else(|| "unknown".to_string());
    let backtrace = std::backtrace::Backtrace::force_capture();
    let epoch_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    // Identifiers only (#1688); try_lock, so a panic while recording cannot deadlock.
    let recent_actions = crate::recent_actions::render_for_crash();
    // Cache read only: probing inside a panic hook could re-enter the probe.
    let report = format!(
        "tauri-explorer {} crash report\n\
         {}\n\
         time: {} (unix)\n\
         panic: {}\n\
         location: {}\n\n\
         recent actions (newest last):\n{}\n\n\
         backtrace:\n{}\n",
        env!("CARGO_PKG_VERSION"),
        crate::environment::crash_header(),
        epoch_secs,
        message,
        location,
        recent_actions,
        backtrace
    );

    explorer_platform::crash_report::publish_report(crash_dir, epoch_secs, report.as_bytes())?;
    Ok(())
}

fn crash_dir(app: &tauri::AppHandle) -> Result<PathBuf, AppError> {
    app.path()
        .app_log_dir()
        .map(|d| d.join("crashes"))
        .map_err(|e| AppError::Other(format!("Failed to resolve log directory: {}", e)))
}

/// Return the newest unseen crash report and mark it (and any older ones)
/// seen, so a crash is offered for reporting exactly once.
#[tauri::command]
pub async fn take_crash_report(app: tauri::AppHandle) -> Result<Option<CrashReport>, AppError> {
    explorer_platform::crash_report::take_crash_report(crash_dir(&app)?).await
}

/// Log an error reported by the webview (window.onerror / unhandledrejection)
/// so it lands in the rotating log files alongside backend errors.
#[tauri::command]
pub async fn log_frontend_error(message: String) {
    // Truncate defensively: a pathological error message shouldn't bloat logs.
    let truncated: String = message.chars().take(4000).collect();
    log::error!("[frontend] {}", truncated);
}

/// Persist a crash report for an uncaught webview error (#302), in the same
/// file format the panic hook uses so `take_crash_report` and the next-launch
/// crash notice treat it identically. The frontend dedupes bursts, so this is
/// called at most once per distinct message per session. Local write only —
/// nothing is sent anywhere.
#[tauri::command]
pub async fn record_frontend_crash(
    app: tauri::AppHandle,
    message: String,
    stack: Option<String>,
) -> Result<(), AppError> {
    explorer_platform::crash_report::record_frontend_crash(
        crash_dir(&app)?,
        env!("CARGO_PKG_VERSION"),
        message,
        stack,
        crate::recent_actions::render_for_crash,
    )
    .await
}

/// Open a GitHub URL in the default browser (used for "Report on GitHub").
/// Host-pinned, not just scheme-checked: this command's only job is opening
/// the repo's issue page, so it must not be usable as a generic URL opener.
#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), AppError> {
    if !crate::update_check::is_github_url(&url) {
        return Err(AppError::Other(
            "Only https://github.com/ URLs may be opened".to_string(),
        ));
    }
    opener::open(&url).map_err(|e| AppError::Other(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_hook_writes_report_file() {
        let dir = tempfile::tempdir().unwrap();
        let crashes = dir.path().join("crashes");
        // The hook is process-global, so other tests that panic concurrently
        // (e.g. assertion failures elsewhere in the suite) may also write
        // files here. Assert only that OUR panic produced a report — never
        // an exact file count.
        install_panic_hook(crashes.clone());
        crate::recent_actions::record_for_test("crash.trail_marker");
        let _ = std::thread::spawn(|| panic!("test crash")).join();
        let ours = std::fs::read_dir(&crashes)
            .unwrap()
            .flatten()
            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
            .find(|c| c.contains("panic: test crash"));
        let contents = ours.expect("no crash report written for the test panic");
        assert!(contents.contains("location:"));
        // The recent-actions trail rides along (#1688).
        assert!(contents.contains("crash.trail_marker"));
    }
}

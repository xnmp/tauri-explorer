//! System-level commands: native launch context, window theme, log paths.
//! Extracted from lib.rs so the entry point is pure wiring.
#![allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)

use crate::error::AppError;

/// Monotonic clock starting at app run(), before builder and window creation.
/// Excludes OS process loading and main() argument parsing. `epoch_ms` pins the
/// same instant on the wall clock so the native readiness endpoint can be
/// correlated with webview time origins without assuming a shared clock.
pub struct StartupClock {
    pub started: std::time::Instant,
    pub epoch_ms: f64,
}

/// Open the operating system's recycle-bin UI rather than treating the bin as
/// an ordinary directory. The platform crate owns the per-OS launch (#2112).
#[tauri::command]
pub async fn open_recycle_bin() -> Result<(), AppError> {
    explorer_platform::files::recycle_bin::open_recycle_bin().await
}

/// True when the launch cwd is a launcher artifact rather than a place the
/// user meant: Start menu / Explorer on Windows launch the app with cwd set
/// to its own install directory (`C:\Program Files\tauri-explorer`, #408),
/// and Finder/DMG on macOS uses `/`. Both compare canonicalized so prefix
/// (`\\?\`) and case differences on Windows can't defeat the check.
///
/// An AppImage's AppRun changes into `$APPDIR/usr` before exec'ing the
/// binary, so any cwd inside an AppImage mount is an artifact too (#1691).
pub fn is_launcher_artifact_cwd(cwd: &std::path::Path, exe_dir: Option<&std::path::Path>) -> bool {
    if cwd == std::path::Path::new("/") {
        return true;
    }
    let appdir = std::env::var_os("APPDIR").map(std::path::PathBuf::from);
    if is_inside_appimage_mount(cwd, appdir.as_deref()) {
        return true;
    }
    let Some(exe_dir) = exe_dir else { return false };
    match (cwd.canonicalize(), exe_dir.canonicalize()) {
        (Ok(c), Ok(e)) => c == e,
        _ => cwd == exe_dir,
    }
}

/// True when `cwd` lies inside an AppImage's mounted filesystem: this
/// process's `$APPDIR`, or (for a second instance handing over its cwd
/// through single-instance) any `.mount_*` runtime mount whose root holds
/// the image's `AppRun` entry point (#1691).
fn is_inside_appimage_mount(cwd: &std::path::Path, appdir: Option<&std::path::Path>) -> bool {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    if let Some(appdir) = appdir.filter(|dir| dir.is_absolute()) {
        let appdir = appdir
            .canonicalize()
            .unwrap_or_else(|_| appdir.to_path_buf());
        if appdir != std::path::Path::new("/") && cwd.starts_with(&appdir) {
            return true;
        }
    }
    cwd.ancestors().any(|dir| {
        dir.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(".mount_"))
            && dir.join("AppRun").exists()
    })
}

/// Summaries accepted per process; every window logs one, so this is generous.
const STARTUP_SUMMARY_MAX_LINES: usize = 64;
/// Longest accepted summary, in characters.
const STARTUP_SUMMARY_MAX_CHARS: usize = 2048;

/// Bound what `log_startup_timing` writes (#1597): the command is callable by
/// any page, so a flood or an oversized summary must not grow the log.
/// `sequence` is the zero-based count of earlier calls.
fn bound_startup_summary(summary: &str, sequence: usize) -> Option<String> {
    (sequence < STARTUP_SUMMARY_MAX_LINES)
        .then(|| summary.chars().take(STARTUP_SUMMARY_MAX_CHARS).collect())
}

/// Record the frontend cold-start timing summary in the app log. Written next
/// to the Rust `Startup:` line so the backend (setup→build) and webview
/// (boot→first directory visible) halves of cold start can be read together
/// from the log file — durable in release builds without devtools.
#[tauri::command]
pub async fn log_startup_timing(
    window: tauri::Window,
    clock: tauri::State<'_, StartupClock>,
    summary: String,
) -> Result<(), AppError> {
    static LOGGED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let sequence = LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if let Some(line) = bound_startup_summary(&summary, sequence) {
        log::info!("{}", line);
    }
    // Child/warm windows share this process clock; only the initial main
    // window can interpret it as startup latency. IPC receipt adds a small
    // scheduling delay, so the receipt epoch is logged alongside it and the
    // gap stays attributable instead of being folded into app work.
    if window.label() == "main" {
        let receipt_epoch_ms = epoch_ms_now();
        log::info!(
            "Startup(native-ready): window=main app-run-to-ready={:.1}ms receipt-epoch-ms={:.3}",
            clock.started.elapsed().as_secs_f64() * 1000.0,
            receipt_epoch_ms,
        );
    }
    Ok(())
}

/// Wall-clock milliseconds since the Unix epoch, the unit every correlated
/// startup marker uses. NaN (never a panic) if the clock predates the epoch.
pub(crate) fn epoch_ms_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64() * 1000.0)
        .unwrap_or(f64::NAN)
}

/// Longest accepted progress mark name; marks are short fixed identifiers.
const STARTUP_PROGRESS_MARK_MAX: usize = 32;
/// A webview offset beyond a day is not a startup measurement.
const STARTUP_PROGRESS_WEBVIEW_MS_MAX: f64 = 86_400_000.0;

/// Format one `Startup(webview-progress)` diagnostic line (#936).
///
/// The webview mirrors each startup milestone here as it is recorded, so a
/// startup that never reaches `ui-ready` still shows the last milestone it
/// reached and, via heartbeats, whether its JavaScript kept running. The
/// native receipt time is on the same monotonic clock as `native-ready`.
/// These lines are diagnostics only: the attributed startup parser must never
/// read them, which the distinct `webview-progress` tag guarantees. The mark
/// is validated because it becomes part of a parsed log line.
pub(crate) fn startup_progress_line(
    window: &str,
    mark: &str,
    webview_ms: f64,
    app_run_ms: f64,
) -> Result<String, AppError> {
    let valid_mark = !mark.is_empty()
        && mark.len() <= STARTUP_PROGRESS_MARK_MAX
        && mark.starts_with(|c: char| c.is_ascii_lowercase())
        && mark
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid_mark {
        return Err(AppError::Other(format!(
            "invalid startup progress mark: {mark:?}"
        )));
    }
    if !webview_ms.is_finite() || !(0.0..=STARTUP_PROGRESS_WEBVIEW_MS_MAX).contains(&webview_ms) {
        return Err(AppError::Other(format!(
            "invalid startup progress offset: {webview_ms}"
        )));
    }
    Ok(format!(
        "Startup(webview-progress): window={window} mark={mark} webview-ms={webview_ms:.1} app-run-ms={app_run_ms:.1}"
    ))
}

/// Record one webview startup milestone as it happens (see
/// [`startup_progress_line`]). Fire-and-forget from the page's point of view.
#[tauri::command]
pub async fn log_startup_progress(
    window: tauri::Window,
    clock: tauri::State<'_, StartupClock>,
    mark: String,
    webview_ms: f64,
) -> Result<(), AppError> {
    let line = startup_progress_line(
        window.label(),
        &mark,
        webview_ms,
        clock.started.elapsed().as_secs_f64() * 1000.0,
    )?;
    log::info!("{line}");
    Ok(())
}

/// Set the window theme (light/dark) to sync NSAppearance with the app theme.
#[tauri::command]
pub async fn set_window_theme(window: tauri::Window, theme: String) {
    let t = match theme.as_str() {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    };
    let _ = window.set_theme(t);
}

#[derive(serde::Serialize)]
pub struct AppInfo {
    pub version: String,
    pub os: String,
    pub arch: String,
    /// Labelled environment facts (distro, webview, session, install; #1683).
    pub environment: Vec<crate::environment::EnvironmentField>,
}

/// Version/platform info for the bug-report template and about surfaces.
#[tauri::command]
pub async fn get_app_info() -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        environment: crate::environment::summary().to_vec(),
    }
}

/// Get the log directory path so the frontend can display it in settings.
#[tauri::command]
pub async fn get_log_dir(app: tauri::AppHandle) -> Result<String, AppError> {
    use tauri::Manager;
    let log_dir = app
        .path()
        .app_log_dir()
        .map_err(|e| AppError::Other(format!("Failed to resolve log directory: {}", e)))?;
    Ok(log_dir.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::{bound_startup_summary, STARTUP_SUMMARY_MAX_CHARS, STARTUP_SUMMARY_MAX_LINES};

    #[test]
    fn startup_summary_flood_and_oversize_are_bounded() {
        let accepted = (0..STARTUP_SUMMARY_MAX_LINES * 10)
            .filter_map(|n| bound_startup_summary("Startup: ok", n))
            .count();
        assert_eq!(accepted, STARTUP_SUMMARY_MAX_LINES);
        let huge = "é".repeat(STARTUP_SUMMARY_MAX_CHARS * 50);
        let line = bound_startup_summary(&huge, 0).unwrap();
        assert_eq!(line.chars().count(), STARTUP_SUMMARY_MAX_CHARS);
        assert_eq!(bound_startup_summary("", 0).as_deref(), Some(""));
    }

    use super::startup_progress_line;
    use super::{is_inside_appimage_mount, is_launcher_artifact_cwd};
    use std::path::Path;

    #[test]
    fn startup_progress_lines_carry_mark_and_both_clocks() {
        assert_eq!(
            startup_progress_line("main", "settings-ready", 1500.04, 3102.46).unwrap(),
            "Startup(webview-progress): window=main mark=settings-ready webview-ms=1500.0 app-run-ms=3102.5"
        );
        // The distinct tag keeps the attributed `Startup(webview):` parser blind to it.
        assert!(!startup_progress_line("main", "list-ready", 1.0, 2.0)
            .unwrap()
            .contains("Startup(webview):"));
    }

    #[test]
    fn startup_progress_rejects_marks_that_could_forge_log_fields() {
        for mark in [
            "",
            "List-ready",
            "1st",
            "list ready",
            "list-ready=1ms",
            "ready\nStartup(native-ready): window=main",
            &"a".repeat(33),
        ] {
            assert!(
                startup_progress_line("main", mark, 1.0, 1.0).is_err(),
                "{mark:?}"
            );
        }
        assert!(startup_progress_line("main", &"a".repeat(32), 1.0, 1.0).is_ok());
        for offset in [f64::NAN, f64::INFINITY, -1.0, 86_400_001.0] {
            assert!(startup_progress_line("main", "heartbeat", offset, 1.0).is_err());
        }
    }

    #[test]
    fn launcher_artifact_cwds_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let exe_dir = dir.path().join("Program Files").join("tauri-explorer");
        std::fs::create_dir_all(&exe_dir).unwrap();

        // cwd == install dir → artifact (#408).
        assert!(is_launcher_artifact_cwd(&exe_dir, Some(&exe_dir)));
        // macOS Finder root.
        assert!(is_launcher_artifact_cwd(Path::new("/"), Some(&exe_dir)));
        assert!(is_launcher_artifact_cwd(Path::new("/"), None));

        // A genuine launch directory passes through.
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        assert!(!is_launcher_artifact_cwd(&home, Some(&exe_dir)));
        // Unknown exe dir: only "/" is rejected.
        assert!(!is_launcher_artifact_cwd(&home, None));
    }

    #[test]
    fn appimage_mount_cwds_are_launcher_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        // AppRun cds into $APPDIR/usr before exec'ing usr/bin/app (#1691).
        let appdir = dir.path().join(".mount_tauri-AbCdEf");
        let usr = appdir.join("usr");
        let exe_dir = usr.join("bin");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::write(appdir.join("AppRun"), b"").unwrap();

        // Own $APPDIR, with or without the AppRun marker.
        assert!(is_inside_appimage_mount(&usr, Some(&appdir)));
        assert!(is_inside_appimage_mount(&appdir, Some(&appdir)));
        // A second instance's mount: no $APPDIR match, found by AppRun.
        let other = dir.path().join(".mount_tauri-ZyXwVu");
        std::fs::create_dir_all(other.join("usr")).unwrap();
        std::fs::write(other.join("AppRun"), b"").unwrap();
        assert!(is_inside_appimage_mount(&other.join("usr"), Some(&appdir)));
        assert!(is_inside_appimage_mount(&other.join("usr"), None));
        assert!(is_launcher_artifact_cwd(&other.join("usr"), Some(&exe_dir)));

        // Ordinary folders stay launch locations, including a `.mount_`
        // lookalike without AppRun and a sibling of $APPDIR.
        let home = dir.path().join("home");
        let lookalike = dir.path().join(".mount_notes");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&lookalike).unwrap();
        assert!(!is_inside_appimage_mount(&home, Some(&appdir)));
        assert!(!is_inside_appimage_mount(&lookalike, None));
        assert!(!is_launcher_artifact_cwd(&home, Some(&exe_dir)));
        // A relative or root $APPDIR never swallows every cwd.
        assert!(!is_inside_appimage_mount(&home, Some(Path::new("/"))));
        assert!(!is_inside_appimage_mount(&home, Some(Path::new("usr"))));
    }
}

//! Local crash capture for this shell (the WebView's #184, through
//! `explorer_platform::crash_report`): a panic hook publishes a report file,
//! and the next launch offers it once in the notice banner. Nothing is sent
//! anywhere. The shell keeps its own crash folder, so it never consumes (and
//! marks seen) a report the Tauri app wrote.

use std::path::{Path, PathBuf};

/// `<log dir>/crashes` (`model::app_log::default_dir`), where the app keeps
/// its own; `None` without a data dir.
pub fn default_dir() -> Option<PathBuf> {
    super::app_log::default_dir().map(|d| d.join("crashes"))
}

/// Unclean-exit detection (RD-NP1, the app's #1686): orderly exit on stop
/// signals first, since an armed marker must never meet one under the
/// default action, then this process's session marker in `<log dir>/sessions`
/// and the review that publishes an ended session's report into
/// `<log dir>/crashes`, where the notice offers it. The main process of a
/// release build only (`session_marker::enabled`), after the portal branch;
/// `AppState::app_quitting` disarms it.
pub fn start_session(log_dir: PathBuf, request_exit: impl Fn() + Send + 'static) {
    #[cfg(unix)]
    {
        // The platform registers the signals on its installed runtime.
        super::platform::install();
        if let Err(error) = explorer_platform::termination_signals::install(request_exit) {
            log::warn!("Termination signal handling is unavailable: {error}");
        }
    }
    #[cfg(not(unix))]
    drop(request_exit);
    explorer_platform::session_marker::start(log_dir, env!("EXPLORER_APP_VERSION"));
}

/// The report body, in the Tauri app's format (`src-tauri/src/crash_report.rs`)
/// minus its recent-actions log, which this shell does not keep.
pub fn panic_report(
    version: &str,
    environment: &str,
    epoch_secs: u64,
    message: &str,
    location: &str,
    backtrace: &str,
) -> String {
    format!(
        "tauri-explorer {version} crash report\n\
         {environment}\n\
         time: {epoch_secs} (unix)\n\
         panic: {message}\n\
         location: {location}\n\n\
         backtrace:\n{backtrace}\n"
    )
}

fn payload_message(info: &std::panic::PanicHookInfo) -> String {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

/// Persists a report for every panic but a [`contained`] one, then runs
/// the previous hook.
pub fn install_panic_hook(dir: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !in_contained() {
            let _ = write_report(&dir, info);
        }
        previous(info);
    }));
}

thread_local! {
    /// How many [`contained`] calls this thread is inside.
    static CONTAINED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn in_contained() -> bool {
    CONTAINED.try_with(|c| c.get() > 0).unwrap_or(false)
}

/// Runs `f`, a panic in it caught as `None` and written to no report: for
/// work whose failure is its own, such as a codec on an untrusted picture.
/// The hook runs before any `catch_unwind` returns, so it asks this
/// thread whether it is inside one. Other threads' panics still report.
pub fn contained<R>(f: impl FnOnce() -> R) -> Option<R> {
    struct Scope;
    impl Drop for Scope {
        fn drop(&mut self) {
            CONTAINED.with(|c| c.set(c.get() - 1));
        }
    }
    CONTAINED.with(|c| c.set(c.get() + 1));
    let _scope = Scope;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok()
}

fn write_report(dir: &Path, info: &std::panic::PanicHookInfo) -> std::io::Result<PathBuf> {
    let location = info
        .location()
        .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
        .unwrap_or_else(|| "unknown".to_string());
    let epoch_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let report = panic_report(
        env!("EXPLORER_APP_VERSION"),
        &explorer_platform::environment::crash_header(),
        epoch_secs,
        &payload_message(info),
        &location,
        &std::backtrace::Backtrace::force_capture().to_string(),
    );
    explorer_platform::crash_report::publish_report(dir, epoch_secs, report.as_bytes())
}

/// What the banner offers: the newest unseen report in `dir`, marked seen
/// so it is offered once (`take_crash_report`).
#[derive(Debug, Clone, PartialEq)]
pub struct Offered {
    pub file_name: String,
    /// The report's text: Report… hands it to Report Issue (#1684).
    pub contents: String,
    pub path: PathBuf,
    pub kind: crate::domain::toast::CrashKind,
}

pub async fn take(dir: PathBuf) -> Option<Offered> {
    use explorer_platform::crash_report::{prune_consumed_reports, take_crash_report, CrashKind};
    // Bound the folder (#1597), as the app does at startup. First: the
    // report about to be offered is still unseen, which pruning never
    // touches; once taken it is consumed, and an old one would go.
    let prune_dir = dir.clone();
    crate::model::platform::spawn_blocking(move || {
        prune_consumed_reports(&prune_dir, std::time::SystemTime::now())
    })
    .await;
    let report = crate::model::platform::spawn(take_crash_report(dir.clone()))
        .await
        .ok()??;
    Some(Offered {
        path: dir.join(format!("{}.seen", report.file_name)),
        kind: match report.kind {
            CrashKind::Crash => crate::domain::toast::CrashKind::Crash,
            CrashKind::UncleanExit => crate::domain::toast::CrashKind::UncleanExit,
        },
        file_name: report.file_name,
        contents: report.contents,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_carries_the_panic_and_where() {
        let r = panic_report("0.1.0", "os: linux", 7, "boom", "a.rs:1:2", "bt");
        assert!(r.starts_with("tauri-explorer 0.1.0 crash report\nos: linux\n"));
        assert!(r.contains("panic: boom\nlocation: a.rs:1:2\n"));
        assert!(r.ends_with("backtrace:\nbt\n"));
        assert_eq!(
            explorer_platform::crash_report::crash_kind(&r),
            explorer_platform::crash_report::CrashKind::Crash
        );
    }

    /// A report from a crash long ago is still offered, and stays readable:
    /// pruning runs before it is taken, while it is unseen.
    #[test]
    fn an_old_report_is_offered_and_survives_the_prune() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crash-1.txt");
        std::fs::write(&file, "boom").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(90 * 24 * 3600);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let offered = futures::executor::block_on(take(dir.path().to_path_buf())).expect("offered");
        assert!(
            offered.path.exists(),
            "{:?} survived the prune",
            offered.path
        );
        assert_eq!(offered.contents, "boom", "its text travels with it");
    }

    #[test]
    fn the_shell_has_its_own_folder() {
        if let Some(dir) = default_dir() {
            assert!(dir.starts_with(crate::model::app_log::default_dir().unwrap()));
        }
    }
}

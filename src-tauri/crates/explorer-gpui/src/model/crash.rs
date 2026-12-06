//! Local crash capture for this shell (the WebView's #184, through
//! `explorer_platform::crash_report`): a panic hook publishes a report file,
//! and the next launch offers it once in the notice banner. Nothing is sent
//! anywhere. The shell keeps its own crash folder, so it never consumes (and
//! marks seen) a report the Tauri app wrote.

use std::path::{Path, PathBuf};

/// `<data dir>/tauri-explorer-gpui/crashes`; `None` without a data dir.
pub fn default_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("tauri-explorer-gpui").join("crashes"))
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
        "tauri-explorer-gpui {version} crash report\n\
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

/// Persists a report for every panic, then runs the previous hook.
pub fn install_panic_hook(dir: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = write_report(&dir, info);
        previous(info);
    }));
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
        env!("CARGO_PKG_VERSION"),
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
    })
}

/// The prefix of the readable copy "Report…" opens. A consumed report is
/// `crash-N.txt.seen`, which no application is associated with; the copy
/// is a plain `.txt` that the next launch does not offer again (it does not
/// start with `crash-`). Only the latest copy is kept.
const READABLE_PREFIX: &str = "report-";

/// Writes the offered report's contents to `report-<name>` beside it and
/// returns that path, replacing any earlier copy.
pub fn readable_copy(offered: &Offered) -> std::io::Result<PathBuf> {
    let dir = offered
        .path
        .parent()
        .ok_or_else(|| std::io::Error::other("the report has no folder"))?;
    for entry in std::fs::read_dir(dir)?.flatten() {
        let name = entry.file_name();
        if name
            .to_str()
            .is_some_and(|n| n.starts_with(READABLE_PREFIX))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let copy = dir.join(format!("{READABLE_PREFIX}{}", offered.file_name));
    std::fs::copy(&offered.path, &copy)?;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_carries_the_panic_and_where() {
        let r = panic_report("0.1.0", "os: linux", 7, "boom", "a.rs:1:2", "bt");
        assert!(r.starts_with("tauri-explorer-gpui 0.1.0 crash report\nos: linux\n"));
        assert!(r.contains("panic: boom\nlocation: a.rs:1:2\n"));
        assert!(r.ends_with("backtrace:\nbt\n"));
        assert_eq!(
            explorer_platform::crash_report::crash_kind(&r),
            explorer_platform::crash_report::CrashKind::Crash
        );
    }

    #[test]
    fn report_opens_a_plain_txt_copy_that_is_not_offered_again() {
        let dir = tempfile::tempdir().unwrap();
        let seen = dir.path().join("crash-1.txt.seen");
        std::fs::write(&seen, "boom").unwrap();
        std::fs::write(dir.path().join("report-crash-0.txt"), "old").unwrap();
        let offered = Offered {
            file_name: "crash-1.txt".into(),
            path: seen,
            kind: crate::domain::toast::CrashKind::Crash,
        };
        let copy = readable_copy(&offered).unwrap();
        assert_eq!(copy, dir.path().join("report-crash-1.txt"));
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "boom");
        assert!(
            !dir.path().join("report-crash-0.txt").exists(),
            "one copy kept"
        );
        assert!(!copy
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("crash-"));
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
        assert_eq!(
            std::fs::read_to_string(readable_copy(&offered).unwrap()).unwrap(),
            "boom"
        );
    }

    #[test]
    fn the_shell_has_its_own_folder() {
        if let Some(dir) = default_dir() {
            assert!(dir.ends_with("tauri-explorer-gpui/crashes"));
        }
    }
}

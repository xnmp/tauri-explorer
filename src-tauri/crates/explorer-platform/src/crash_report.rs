//! Local crash capture (#184).
//!
//! A panic hook writes a crash report file (message, location, backtrace,
//! version, OS) under `<app log dir>/crashes/`. On the next launch the
//! frontend calls `take_crash_report` and offers to open a pre-filled GitHub
//! issue. Nothing is ever sent over the network by the app itself.
//!
//! The crash folder, its publication and the report bodies live here (#2044);
//! the shell resolves the folder and installs the panic hook
//! (`src-tauri/src/crash_report.rs`).
#![allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)

use crate::error::AppError;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const CRASH_PREFIX: &str = "crash-";
const CRASH_SUFFIX: &str = ".txt";

/// Publish a complete crash file under a fresh identity (also used for the
/// unclean-exit report, #1686).
pub fn publish_report(
    crash_dir: &Path,
    epoch_secs: u64,
    report: &[u8],
) -> std::io::Result<PathBuf> {
    persist_crash_report(crash_dir, epoch_secs, report)
}

fn persist_crash_report(
    crash_dir: &Path,
    epoch_secs: u64,
    report: &[u8],
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(crash_dir)?;
    let staged = stage_crash_report(crash_dir, report)?;
    publish_crash_report(crash_dir, epoch_secs, staged)
}

fn stage_crash_report(crash_dir: &Path, report: &[u8]) -> std::io::Result<tempfile::NamedTempFile> {
    let mut staged = tempfile::Builder::new()
        .prefix(".crash-writing-")
        .suffix(".tmp")
        .tempfile_in(crash_dir)?;
    staged.write_all(report)?;
    staged.flush()?;
    Ok(staged)
}

fn publish_crash_report(
    crash_dir: &Path,
    epoch_secs: u64,
    mut staged: tempfile::NamedTempFile,
) -> std::io::Result<PathBuf> {
    for collision in 0..=u32::MAX {
        let suffix = if collision == 0 {
            String::new()
        } else {
            format!("-{collision}")
        };
        let path = crash_dir.join(format!("{CRASH_PREFIX}{epoch_secs}{suffix}{CRASH_SUFFIX}"));
        let mut claim_path = path.as_os_str().to_owned();
        claim_path.push(".claim");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(PathBuf::from(claim_path)) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }

        // A retained claim makes this identity single-use across both its
        // unseen and consumed names. Existing legacy reports have no claim,
        // so account for either state before publishing under the identity.
        if path.try_exists()? || seen_path(&path).try_exists()? {
            continue;
        }
        match staged.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                staged = error.file;
            }
            Err(error) => return Err(error.error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "crash report name space exhausted",
    ))
}

/// Consumed reports (and their single-use `.claim` markers) older than this
/// are deleted at startup.
const RETAIN_CONSUMED_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// At most this many consumed report identities survive, newest first.
const RETAIN_CONSUMED_MAX: usize = 50;

/// Bound the crash folder (#1597): delete consumed (`.seen`) reports and
/// their `.claim` markers by age and count. An identity whose report is still
/// unseen (`crash-N.txt`) is never touched, so nothing the user has not been
/// shown is lost. Best effort: individual failures are ignored.
pub fn prune_consumed_reports(crash_dir: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(crash_dir) else {
        return;
    };
    // identity (file name minus .claim/.seen) -> (files, newest mtime, unseen?)
    let mut groups: BTreeMap<String, (Vec<PathBuf>, SystemTime, bool)> = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with(CRASH_PREFIX) {
            continue;
        }
        let unseen = is_unseen_report(&path);
        let identity = name
            .strip_suffix(".claim")
            .or_else(|| name.strip_suffix(".seen"))
            .unwrap_or(name)
            .to_string();
        if !(unseen || name.ends_with(".claim") || name.ends_with(".seen")) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let group = groups
            .entry(identity)
            .or_insert((Vec::new(), SystemTime::UNIX_EPOCH, false));
        group.0.push(path);
        group.1 = group.1.max(modified);
        group.2 |= unseen;
    }
    let mut prunable: Vec<(Vec<PathBuf>, SystemTime)> = groups
        .into_values()
        .filter(|(_, _, unseen)| !unseen)
        .map(|(files, newest, _)| (files, newest))
        .collect();
    prunable.sort_by_key(|(_, newest)| std::cmp::Reverse(*newest));
    for (index, (files, newest)) in prunable.into_iter().enumerate() {
        let expired = now
            .duration_since(newest)
            .is_ok_and(|age| age > RETAIN_CONSUMED_FOR);
        if expired || index >= RETAIN_CONSUMED_MAX {
            for file in files {
                let _ = std::fs::remove_file(file);
            }
        }
    }
}

fn is_unseen_report(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(CRASH_PREFIX) && name.ends_with(CRASH_SUFFIX))
}

fn report_order(path: &Path) -> (u64, u32) {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| {
            let stem = name
                .strip_prefix(CRASH_PREFIX)?
                .strip_suffix(CRASH_SUFFIX)?;
            let (timestamp, collision) = stem
                .split_once('-')
                .map_or((stem, "0"), |(timestamp, collision)| (timestamp, collision));
            Some((timestamp.parse().ok()?, collision.parse().ok()?))
        })
        .unwrap_or((0, 0))
}

/// Whether an unconsumed crash file was written at or after `since` (Unix
/// seconds): a session it falls in has its exit explained already (#1686).
/// Unclean-exit reports never count: one describes an earlier session's end,
/// published after this one started, and must not hide this session's own.
pub fn unseen_report_since(crash_dir: &Path, since: u64) -> bool {
    std::fs::read_dir(crash_dir).is_ok_and(|entries| {
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| is_unseen_report(path) && report_order(path).0 >= since)
            .any(|path| {
                std::fs::read_to_string(path)
                    .is_ok_and(|contents| crash_kind(&contents) == CrashKind::Crash)
            })
    })
}

/// The `source:` line that marks an unclean-exit report.
const UNCLEAN_EXIT_SOURCE: &str = "source: unclean exit (previous session)";

/// The crash file body for a session that ended without an orderly exit or a
/// recorded panic (#1686). Its log tail is not copied in: the report dialog
/// offers it as the opt-in "Recent errors" section (#1685).
pub fn unclean_exit_report(
    version: &str,
    environment: &str,
    epoch_secs: u64,
    session_started: u64,
) -> String {
    format!(
        "tauri-explorer {version} crash report\n\
         {environment}\n\
         time: {epoch_secs} (unix)\n\
         {UNCLEAN_EXIT_SOURCE}\n\
         panic: Tauri Explorer did not exit cleanly\n\
         location: unknown (no panic was recorded)\n\
         session started: {session_started} (unix)\n\n\
         The previous session ended without an orderly exit and without a recorded \
         panic: most likely a native crash (for example in the web view or a system \
         library), an out-of-memory kill, or a forced termination. Its last warnings \
         and errors can be added with \"Include recent errors\".\n"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CrashKind {
    /// A Rust panic or an uncaught webview error.
    Crash,
    /// The previous session ended without an orderly exit (#1686).
    UncleanExit,
}

pub fn crash_kind(contents: &str) -> CrashKind {
    if contents.lines().any(|line| line == UNCLEAN_EXIT_SOURCE) {
        CrashKind::UncleanExit
    } else {
        CrashKind::Crash
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CrashReport {
    #[serde(rename = "fileName")]
    pub file_name: String,
    pub contents: String,
    pub kind: CrashKind,
}

/// Return the newest unseen crash report in `dir` and mark it (and any older
/// ones) seen, so a crash is offered for reporting exactly once.
pub async fn take_crash_report(dir: PathBuf) -> Result<Option<CrashReport>, AppError> {
    crate::executor::spawn_blocking(move || {
        // An unclean exit is published by the startup review (#1686).
        crate::session_marker::await_review(std::time::Duration::from_secs(3));
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => return Ok(None), // no crashes dir → never crashed
        };
        let mut unseen: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|path| is_unseen_report(path))
            .collect();
        // Sort legacy names by timestamp and collision-safe names by their
        // sequence within that second.
        unseen.sort_by_key(|path| report_order(path));
        let newest = unseen.pop();
        // Everything older is stale — mark seen so it isn't offered later.
        for old in unseen {
            let _ = mark_seen(&old);
        }
        let Some(path) = newest else { return Ok(None) };
        let contents = std::fs::read_to_string(&path)
            .map_err(|e| AppError::Other(format!("Failed to read crash report: {}", e)))?;
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        mark_seen(&path)
            .map_err(|e| AppError::Other(format!("Failed to mark crash report seen: {}", e)))?;
        Ok(Some(CrashReport {
            file_name,
            kind: crash_kind(&contents),
            contents,
        }))
    })
    .await
    .map_err(|e| AppError::Other(format!("Task join error: {}", e)))?
}

fn mark_seen(path: &Path) -> std::io::Result<()> {
    std::fs::rename(path, seen_path(path))
}

fn seen_path(path: &Path) -> PathBuf {
    let mut seen = path.as_os_str().to_owned();
    seen.push(".seen");
    PathBuf::from(seen)
}

/// The crash file body for an uncaught webview error. Carries the recent
/// actions like the panic hook's file does (#1688).
pub fn frontend_crash_report(
    version: &str,
    message: &str,
    stack: &str,
    epoch_secs: u64,
    environment: &str,
    recent_actions: &str,
) -> String {
    let backtrace = if stack.is_empty() {
        "<no stack captured>"
    } else {
        stack
    };
    format!(
        "tauri-explorer {} crash report\n\
         {}\n\
         time: {} (unix)\n\
         source: frontend (webview)\n\
         panic: {}\n\
         location: webview\n\n\
         recent actions (newest last):\n{}\n\n\
         backtrace:\n{}\n",
        version, environment, epoch_secs, message, recent_actions, backtrace
    )
}

/// Persist a crash report for an uncaught webview error (#302), in the same
/// file format the panic hook uses so `take_crash_report` and the next-launch
/// crash notice treat it identically. The frontend dedupes bursts, so this is
/// called at most once per distinct message per session. Local write only —
/// nothing is sent anywhere.
/// `recent_actions` renders the shell's action trail (#1688) on the blocking
/// pool, just before the file is written.
pub async fn record_frontend_crash(
    dir: PathBuf,
    version: &'static str,
    message: String,
    stack: Option<String>,
    recent_actions: impl FnOnce() -> String + Send + 'static,
) -> Result<(), AppError> {
    // Defensive caps: a pathological message/stack shouldn't bloat the file.
    let message: String = message.chars().take(4000).collect();
    let stack: String = stack.unwrap_or_default().chars().take(8000).collect();
    crate::executor::spawn_blocking(move || {
        let epoch_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let report = frontend_crash_report(
            version,
            &message,
            &stack,
            epoch_secs,
            &crate::environment::render_crash_lines(crate::environment::summary()),
            &recent_actions(),
        );
        persist_crash_report(&dir, epoch_secs, report.as_bytes())
            .map_err(|e| AppError::Other(format!("Failed to write crash report: {}", e)))?;
        Ok(())
    })
    .await
    .map_err(|e| AppError::Other(format!("Task join error: {}", e)))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path, modified: SystemTime) {
        std::fs::write(path, "x").unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }

    #[test]
    fn prune_removes_old_consumed_reports_but_never_unseen_ones() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let ancient = now - RETAIN_CONSUMED_FOR - Duration::from_secs(3600);
        touch(&dir.path().join("crash-1.txt.seen"), ancient);
        touch(&dir.path().join("crash-1.txt.claim"), ancient);
        touch(&dir.path().join("crash-2.txt.claim"), ancient);
        // Unseen report with an ancient claim: must survive, claim included.
        touch(&dir.path().join("crash-3.txt"), ancient);
        touch(&dir.path().join("crash-3.txt.claim"), ancient);
        touch(&dir.path().join("crash-4.txt.seen"), now);
        touch(&dir.path().join("crash-4.txt.claim"), now);
        prune_consumed_reports(dir.path(), now);
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "crash-3.txt",
                "crash-3.txt.claim",
                "crash-4.txt.claim",
                "crash-4.txt.seen"
            ]
        );
    }

    #[test]
    fn prune_caps_the_number_of_recent_consumed_reports() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        for i in 0..(RETAIN_CONSUMED_MAX + 25) {
            let modified = now - Duration::from_secs(i as u64);
            touch(&dir.path().join(format!("crash-{i}.txt.seen")), modified);
            touch(&dir.path().join(format!("crash-{i}.txt.claim")), modified);
        }
        prune_consumed_reports(dir.path(), now);
        let count = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(count, RETAIN_CONSUMED_MAX * 2);
        assert!(dir.path().join("crash-0.txt.seen").exists());
    }

    #[test]
    fn prune_tolerates_a_missing_directory_and_foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        prune_consumed_reports(&dir.path().join("absent"), SystemTime::now());
        std::fs::write(dir.path().join("notes.txt"), "keep").unwrap();
        prune_consumed_reports(dir.path(), SystemTime::now() + Duration::from_secs(1 << 30));
        assert!(dir.path().join("notes.txt").exists());
    }

    #[test]
    fn write_and_mark_seen_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let crashes = dir.path().join("crashes");
        std::fs::create_dir_all(&crashes).unwrap();
        let file = crashes.join("crash-1000.txt");
        std::fs::write(&file, "boom").unwrap();
        mark_seen(&file).unwrap();
        assert!(!file.exists());
        assert!(crashes.join("crash-1000.txt.seen").exists());
    }

    #[test]
    fn frontend_crash_report_carries_the_recent_actions_before_the_stack() {
        let report = frontend_crash_report(
            "1.2.3",
            "boom",
            "at x",
            1,
            "os: linux",
            "1. view.list\n2. help.reportIssue",
        );
        let actions = report.find("2. help.reportIssue").expect("actions missing");
        assert!(actions < report.find("backtrace:").unwrap());
        assert!(report.contains("source: frontend (webview)"));
        let empty = frontend_crash_report("1.2.3", "boom", "", 1, "os: linux", "");
        assert!(empty.contains("<no stack captured>"));
    }

    #[test]
    fn reports_written_in_the_same_second_retain_distinct_contents() {
        let dir = tempfile::tempdir().unwrap();
        let crashes = dir.path().join("crashes");

        let first = persist_crash_report(&crashes, 1_000, b"first crash").unwrap();
        let second = persist_crash_report(&crashes, 1_000, b"second crash").unwrap();
        assert_ne!(
            first, second,
            "same-second crashes need distinct report paths"
        );

        let mut reports = std::fs::read_dir(&crashes)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| is_unseen_report(path))
            .collect::<Vec<_>>();
        reports.sort_by_key(|path| report_order(path));
        let contents = reports
            .iter()
            .map(std::fs::read_to_string)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(contents, ["first crash", "second crash"]);

        #[cfg(unix)]
        for path in [first, second] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn report_is_discoverable_only_after_its_full_contents_are_published() {
        let dir = tempfile::tempdir().unwrap();
        let crashes = dir.path().join("crashes");
        std::fs::create_dir_all(&crashes).unwrap();

        let staged = stage_crash_report(&crashes, b"complete crash report").unwrap();
        assert_eq!(
            std::fs::read_dir(&crashes)
                .unwrap()
                .flatten()
                .filter(|entry| is_unseen_report(&entry.path()))
                .count(),
            0
        );

        let published = publish_crash_report(&crashes, 2_000, staged).unwrap();
        assert_eq!(
            std::fs::read_to_string(published).unwrap(),
            "complete crash report"
        );
    }

    #[test]
    fn consumed_report_identity_is_not_reused_in_the_same_second() {
        let dir = tempfile::tempdir().unwrap();
        let crashes = dir.path().join("crashes");

        let first = persist_crash_report(&crashes, 3_000, b"first consumed crash").unwrap();
        mark_seen(&first).unwrap();
        let second = persist_crash_report(&crashes, 3_000, b"second consumed crash").unwrap();
        assert_ne!(first, second);
        mark_seen(&second).unwrap();

        let mut consumed = std::fs::read_dir(crashes)
            .unwrap()
            .flatten()
            .filter_map(|entry| {
                entry
                    .path()
                    .to_string_lossy()
                    .ends_with(".txt.seen")
                    .then(|| std::fs::read_to_string(entry.path()).unwrap())
            })
            .collect::<Vec<_>>();
        consumed.sort();
        assert_eq!(consumed, ["first consumed crash", "second consumed crash"]);
    }
}

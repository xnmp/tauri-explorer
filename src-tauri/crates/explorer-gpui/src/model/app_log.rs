//! The persistent app log (RD-R1): the WebView's `tauri_plugin_log` setup
//! (`src-tauri/src/lib.rs`) for this shell. One file, `tauri-explorer.log`,
//! in the shell's log folder (the one holding its `crashes`, so the shell
//! never rotates or reads the app's log), rotated at 10 MB with seven dated
//! files kept; lines in the plugin's format; this shell's and the platform's
//! records at `RUST_LOG` (default INFO), everyone else's at WARN; WARN and
//! ERROR also reach the Report Issue ring, as the app's Dispatch target does.
//! `main` installs it before anything logs, so the single-instance errors
//! reach the file too.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use explorer_platform::diagnostics_cli::LOG_FILE;
use log::LevelFilter;

/// `.max_file_size(10 * 1024 * 1024)`.
const MAX_SIZE: u64 = 10 * 1024 * 1024;
/// `RotationStrategy::KeepSome(7)`: seven dated files beside the live one.
const KEEP: usize = 7;
/// The targets the app logs at `app_log_level` (`level_for`).
const OWN_TARGETS: [&str; 2] = ["explorer_gpui", "explorer_platform"];

/// `<data dir>/tauri-explorer-gpui`, the shell's counterpart of the app's
/// `app_log_dir`: the log, `crashes/` and `sessions/` live here.
pub fn default_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("tauri-explorer-gpui"))
}

/// `RotatingFile` (tauri-plugin-log 2): appends to `<dir>/tauri-explorer.log`
/// and renames it to `tauri-explorer_<local time>.log` before a write would
/// take it past `max`, keeping `keep` dated files.
struct Rotating {
    dir: PathBuf,
    max: u64,
    keep: usize,
    file: Option<(File, u64)>,
}

impl Rotating {
    fn path(&self) -> PathBuf {
        self.dir.join(LOG_FILE)
    }

    fn stem() -> &'static str {
        LOG_FILE.trim_end_matches(".log")
    }

    fn open(&mut self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path())?;
        let size = file.metadata()?.len();
        self.file = Some((file, size));
        Ok(())
    }

    fn rotate(&mut self) -> std::io::Result<()> {
        self.file = None;
        self.prune(self.keep.saturating_sub(1))?;
        let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
        let to = self.dir.join(format!("{}_{stamp}.log", Self::stem()));
        if to.is_file() {
            let mut bak = to.clone().into_os_string();
            bak.push(".bak");
            std::fs::rename(&to, bak)?;
        }
        std::fs::rename(self.path(), &to)?;
        self.open()
    }

    /// Removes the oldest dated files until `keep` remain (a rotation
    /// prunes to one fewer first, making room for the file it dates).
    fn prune(&self, keep: usize) -> std::io::Result<()> {
        let prefix = format!("{}_", Self::stem());
        let mut dated: Vec<(PathBuf, String)> = std::fs::read_dir(&self.dir)?
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let date = name.strip_prefix(&prefix)?.strip_suffix(".log")?;
                Some((entry.path(), date.to_owned()))
            })
            .collect();
        dated.sort_by(|a, b| a.1.cmp(&b.1));
        let excess = dated.len().saturating_sub(keep);
        for (path, _) in dated.into_iter().take(excess) {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }

    fn write_line(&mut self, line: &str) -> std::io::Result<()> {
        // Opened on the first line, pruning old dated files; a log the
        // last session left at its cap rotates on this first write.
        if self.file.is_none() {
            self.open()?;
            self.prune(self.keep)?;
        }
        let len = line.len() as u64 + 1;
        if self
            .file
            .as_ref()
            .is_some_and(|(_, size)| *size != 0 && size + len > self.max)
        {
            self.rotate()?;
        }
        let Some((file, size)) = self.file.as_mut() else {
            return Ok(());
        };
        writeln!(file, "{line}")?;
        *size += len;
        Ok(())
    }
}

/// The logger: the file, the Report Issue ring, and stdout in debug builds
/// or with `TAURI_EXPLORER_LOG_STDOUT=1` (the app's `Stdout` target).
pub struct AppLog {
    file: Mutex<Rotating>,
    own_level: LevelFilter,
    stdout: bool,
}

impl AppLog {
    pub fn new(dir: PathBuf, own_level: LevelFilter, stdout: bool) -> Self {
        Self::with_limits(dir, own_level, stdout, MAX_SIZE, KEEP)
    }

    fn with_limits(
        dir: PathBuf,
        own_level: LevelFilter,
        stdout: bool,
        max: u64,
        keep: usize,
    ) -> Self {
        Self {
            file: Mutex::new(Rotating {
                dir,
                max,
                keep,
                file: None,
            }),
            own_level,
            stdout,
        }
    }

    fn level_for(&self, target: &str) -> LevelFilter {
        let own = OWN_TARGETS.iter().any(|name| {
            target
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
        });
        if own {
            self.own_level
        } else {
            LevelFilter::Warn
        }
    }

    /// The most verbose level any target logs at, for `log::set_max_level`.
    pub fn max_level(&self) -> LevelFilter {
        self.own_level.max(LevelFilter::Warn)
    }
}

/// The plugin's line (`TimezoneStrategy::UseLocal`):
/// `[2026-12-14][09:30:00][WARN][target] message`.
fn format_line(record: &log::Record) -> String {
    format!(
        "{}[{}][{}] {}",
        chrono::Local::now().format("[%Y-%m-%d][%H:%M:%S]"),
        record.level(),
        record.target(),
        record.args()
    )
}

impl log::Log for AppLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= self.level_for(metadata.target())
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format_line(record);
        // A failed write has nowhere to be reported: the line is dropped.
        let _ = self
            .file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .write_line(&line);
        if self.stdout {
            println!("{line}");
        }
        // The ring stores what it receives, as the app's formatted Dispatch.
        log::Log::log(
            &explorer_platform::recent_errors::RingLog,
            &log::Record::builder()
                .args(format_args!("{line}"))
                .level(record.level())
                .target(record.target())
                .build(),
        );
    }

    fn flush(&self) {
        if let Some((file, _)) = self
            .file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .file
            .as_mut()
        {
            let _ = file.flush();
        }
    }
}

/// Installs the process's logger, first thing in `main`. The previous
/// session's warnings are captured for Report Issue before this session
/// writes. Without a data folder only the ring logs.
pub fn install() {
    let own_level = std::env::var("RUST_LOG")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(LevelFilter::Info);
    let stdout =
        cfg!(debug_assertions) || std::env::var("TAURI_EXPLORER_LOG_STDOUT").as_deref() == Ok("1");
    let Some(dir) = default_dir() else {
        static RING: explorer_platform::recent_errors::RingLog =
            explorer_platform::recent_errors::RingLog;
        if log::set_logger(&RING).is_ok() {
            log::set_max_level(LevelFilter::Warn);
        }
        return;
    };
    explorer_platform::recent_errors::capture_previous_session(dir.clone());
    let logger: &'static AppLog = Box::leak(Box::new(AppLog::new(dir, own_level, stdout)));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(logger.max_level());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Log as _;
    use std::path::Path;

    /// Every log file in `dir`, for tests: the live one and the dated ones.
    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    }

    fn record<'a>(
        level: log::Level,
        target: &'a str,
        args: std::fmt::Arguments<'a>,
    ) -> log::Record<'a> {
        log::Record::builder()
            .level(level)
            .target(target)
            .args(args)
            .build()
    }

    fn read(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(LOG_FILE)).unwrap_or_default()
    }

    /// The app's levels: own targets at INFO, third parties at WARN, in the
    /// plugin's `[date][time][LEVEL][target] message` lines.
    #[test]
    fn own_info_and_everyone_s_warnings_reach_the_file_in_the_app_s_format() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("logs");
        let log = AppLog::new(dir.clone(), LevelFilter::Info, false);
        log.log(&record(
            log::Level::Info,
            "explorer_gpui::ui",
            format_args!("opened"),
        ));
        log.log(&record(
            log::Level::Info,
            "explorer_platform::files",
            format_args!("listed"),
        ));
        log.log(&record(log::Level::Info, "zbus", format_args!("chatter")));
        log.log(&record(
            log::Level::Info,
            "explorer_gpuix",
            format_args!("not ours"),
        ));
        log.log(&record(log::Level::Warn, "wgpu", format_args!("slow")));
        log.log(&record(
            log::Level::Debug,
            "explorer_gpui",
            format_args!("noisy"),
        ));
        let text = read(&dir);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(
            lines[0].ends_with("[INFO][explorer_gpui::ui] opened"),
            "{text}"
        );
        assert!(lines[1].ends_with("[INFO][explorer_platform::files] listed"));
        assert!(lines[2].ends_with("[WARN][wgpu] slow"));
        // `[YYYY-MM-DD][HH:MM:SS]` leads every line.
        let stamp = &lines[0][..22];
        assert_eq!(stamp.as_bytes()[0], b'[');
        assert_eq!(&stamp[11..13], "][");
        assert_eq!(stamp.as_bytes()[21], b']');
        assert!(explorer_platform::diagnostics_cli::is_warn_or_error(
            lines[2]
        ));
    }

    #[test]
    fn rust_log_raises_and_lowers_only_the_shell_s_own_level() {
        let tmp = tempfile::tempdir().unwrap();
        let log = AppLog::new(tmp.path().to_path_buf(), LevelFilter::Debug, false);
        assert!(log.enabled(
            &log::Metadata::builder()
                .level(log::Level::Debug)
                .target("explorer_gpui")
                .build()
        ));
        assert!(!log.enabled(
            &log::Metadata::builder()
                .level(log::Level::Info)
                .target("gpui")
                .build()
        ));
        assert_eq!(log.max_level(), LevelFilter::Debug);
        let quiet = AppLog::new(tmp.path().to_path_buf(), LevelFilter::Error, false);
        assert_eq!(quiet.max_level(), LevelFilter::Warn);
    }

    /// A write that would pass the cap moves the log to a dated file and
    /// starts a new one; only the newest dated files survive.
    #[test]
    fn the_log_rotates_at_its_cap_and_keeps_the_newest_dated_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        for stamp in [
            "2026-01-01_00-00-00",
            "2026-01-02_00-00-00",
            "2026-01-03_00-00-00",
        ] {
            std::fs::write(dir.join(format!("tauri-explorer_{stamp}.log")), "old").unwrap();
        }
        std::fs::write(dir.join("unrelated.txt"), "x").unwrap();
        // keep 2 dated files beside the live one.
        let log = AppLog::with_limits(dir.clone(), LevelFilter::Info, false, 250, 2);
        let line = "x".repeat(60);
        for _ in 0..3 {
            log.log(&record(
                log::Level::Warn,
                "explorer_gpui",
                format_args!("{line}"),
            ));
        }
        let names = files(&dir);
        // Opening pruned to two dated files; the third line rotated once,
        // making room by pruning to one before the rename.
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(names.contains(&"tauri-explorer.log".to_string()));
        assert!(names.contains(&"unrelated.txt".to_string()));
        assert!(names.contains(&"tauri-explorer_2026-01-03_00-00-00.log".to_string()));
        assert!(!names
            .iter()
            .any(|n| n.contains("2026-01-01") || n.contains("2026-01-02")));
        assert_eq!(
            read(&dir).lines().count(),
            1,
            "the new file holds the third line"
        );
        let rotated = names
            .iter()
            .find(|n| n.starts_with("tauri-explorer_") && !n.contains("2026-01-03"))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join(rotated))
                .unwrap()
                .lines()
                .count(),
            2
        );
    }

    /// The last session's full log is rotated before this one's first line.
    #[test]
    fn a_full_log_from_the_last_session_is_rotated_before_the_first_line() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        std::fs::write(dir.join(LOG_FILE), "y".repeat(300)).unwrap();
        let log = AppLog::with_limits(dir.clone(), LevelFilter::Info, false, 200, 7);
        log.log(&record(
            log::Level::Warn,
            "explorer_gpui",
            format_args!("fresh"),
        ));
        assert!(read(&dir).ends_with("fresh\n"));
        assert_eq!(read(&dir).lines().count(), 1);
        assert_eq!(files(&dir).len(), 2);
    }

    /// WARN and ERROR still feed Report Issue's ring, formatted as the
    /// app's ring receives them; INFO does not.
    #[test]
    fn warnings_reach_the_report_ring_as_formatted_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let log = AppLog::new(tmp.path().to_path_buf(), LevelFilter::Info, false);
        log.log(&record(
            log::Level::Error,
            "explorer_gpui",
            format_args!("ring-probe-7f3a"),
        ));
        log.log(&record(
            log::Level::Info,
            "explorer_gpui",
            format_args!("ring-probe-info-7f3a"),
        ));
        let lines = explorer_platform::recent_errors::current_lines();
        let line = lines
            .iter()
            .find(|l| l.contains("ring-probe-7f3a"))
            .unwrap();
        assert!(
            line.contains("[ERROR][explorer_gpui] ring-probe-7f3a"),
            "{line}"
        );
        assert!(!lines.iter().any(|l| l.contains("ring-probe-info-7f3a")));
    }
}

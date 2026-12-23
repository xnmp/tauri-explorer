//! RD-NP1: the unclean-exit marker (the app's #1686). A killed shell is
//! reported once at the next launch; a stop signal and a quit are orderly
//! exits and report nothing. Real processes (this test binary re-run in a
//! child mode) on a private `XDG_DATA_HOME` (a private `HOME` on macOS,
//! whose data directory ignores it); its own binary, since the marker is
//! process-wide.

use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use explorer_gpui::model::{app_log, crash};
use explorer_gpui::ui::app_state::AppState;
use gpui_kit::TestAppContext;

const MODE: &str = "GPUI_SESSION_TEST_MODE";

// Windows' data directory is a known folder no environment variable
// redirects, so a child there would plant its crash marker in the real
// profile: the three child-process helpers and the kill test are Unix-only.
/// Where the child's `app_log::default_dir()` lands under the private `data`.
#[cfg(unix)]
fn log_dir(data: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        data.join("Library/Logs/io.github.xnmp.tauri-explorer")
    } else {
        data.join("io.github.xnmp.tauri-explorer/logs")
    }
}

fn markers(log_dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(log_dir.join("sessions")).map_or(Vec::new(), |d| {
        d.flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("session-") && n.ends_with(".marker"))
            })
            .collect()
    })
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The child side: `arm` starts a session as `ui::run` does and waits to be
/// stopped (a stop signal's request exits with 0); `review` is the next
/// launch, writing what the crash notice offers to `<data>/offered`.
#[test]
fn child_process() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    let log_dir = app_log::default_dir().unwrap();
    match mode.as_str() {
        "arm" => {
            crash::start_session(log_dir, || std::process::exit(0));
            std::thread::sleep(Duration::from_secs(60));
        }
        "review" => {
            crash::start_session(log_dir.clone(), || {});
            let offered = futures::executor::block_on(crash::take(crash::default_dir().unwrap()));
            let text = offered.map_or("none".to_string(), |o| format!("{:?}", o.kind));
            std::fs::write(log_dir.join("offered"), text).unwrap();
            explorer_platform::session_marker::disarm();
        }
        other => panic!("unknown mode {other}"),
    }
}

#[cfg(unix)]
fn spawn(data: &Path, mode: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_process",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(MODE, mode)
        .env("XDG_DATA_HOME", data)
        .env("HOME", data)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

/// A child whose marker is armed, or killed if it never arms.
#[cfg(unix)]
fn armed(data: &Path) -> Child {
    let mut child = spawn(data, "arm");
    let log_dir = log_dir(data);
    let deadline = Instant::now() + Duration::from_secs(20);
    while markers(&log_dir).is_empty() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the child never armed its marker");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child
}

/// What the next launch's crash notice offers.
#[cfg(unix)]
fn next_launch(data: &Path) -> String {
    let status = spawn(data, "review").wait().unwrap();
    assert!(status.success());
    std::fs::read_to_string(log_dir(data).join("offered")).unwrap()
}

#[cfg(unix)]
#[test]
fn a_killed_shell_is_reported_once_at_the_next_launch() {
    let data = tempfile::tempdir().unwrap();
    let mut child = armed(data.path());
    child.kill().unwrap(); // SIGKILL: no handler runs, as in a crash.
    child.wait().unwrap();
    assert_eq!(next_launch(data.path()), "UncleanExit");
    assert_eq!(next_launch(data.path()), "none", "reported once");
    assert!(markers(&log_dir(data.path())).is_empty());
}

#[cfg(unix)]
#[test]
fn a_stop_signal_is_an_orderly_exit() {
    let data = tempfile::tempdir().unwrap();
    let mut child = armed(data.path());
    let pid = child.id() as libc::pid_t;
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(0), "the stop asked the app to quit");
    assert!(markers(&log_dir(data.path())).is_empty());
    assert_eq!(next_launch(data.path()), "none");
}

/// Quitting (`on_app_quit` → `AppState::app_quitting`) removes the marker.
#[gpui_kit::test]
fn quitting_disarms_the_marker(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let log_dir = dir.path().to_path_buf();
    explorer_platform::session_marker::start(log_dir.clone(), "test");
    wait_until("the marker", || !markers(&log_dir).is_empty());
    cx.update(AppState::app_quitting);
    assert!(markers(&log_dir).is_empty());
}

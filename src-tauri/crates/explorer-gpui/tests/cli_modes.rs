//! The modes the shipped executable serves before it starts GPUI. Each runs
//! the real binary with no display: one that fell through to the app would
//! fail to start it, not answer.
#![cfg(unix)]

use std::process::{Command, Stdio};
use std::time::Duration;

fn app(home: &std::path::Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_explorer-gpui"));
    command
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .stdin(Stdio::null());
    command
}

/// `--diagnostics` reads the folder the shell itself logs to.
#[cfg(target_os = "linux")]
#[test]
fn diagnostics_prints_the_report_and_this_shells_log() {
    let home = tempfile::tempdir().unwrap();
    let logs = home.path().join("data/io.github.xnmp.tauri-explorer/logs");
    std::fs::create_dir_all(&logs).unwrap();
    let line = "[2026-12-23][01:00:00][explorer_gpui][ERROR] the disk caught fire\n";
    std::fs::write(logs.join("tauri-explorer.log"), line).unwrap();

    let out = app(home.path()).arg("--diagnostics").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success(), "{text}");
    assert!(text.contains(explorer_gpui::ui::about::VERSION), "{text}");
    assert!(text.contains("the disk caught fire"), "{text}");
}

/// A plugin backend's process anchor is this binary: the platform runs a
/// supervised command through `current_exe`, so the marker must reach
/// `process_supervisor`, which refuses a forged start with 64.
#[test]
fn the_process_supervisor_mode_is_served() {
    let home = tempfile::tempdir().unwrap();
    let mut child = app(home.path())
        .args(["--te-owned-process-supervisor-v1", "0"])
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..200 {
        if let Some(status) = child.try_wait().unwrap() {
            assert_eq!(status.code(), Some(64));
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.kill().unwrap();
    panic!("the supervisor marker started the app");
}

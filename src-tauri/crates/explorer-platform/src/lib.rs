//! Tauri-free shared backend services (ADR 0032, #2022).
//!
//! Everything here is usable by any shell (the Tauri app, the GPUI shell)
//! without linking a webview toolkit; `scripts/check-core-purity.mjs` enforces
//! that. The Tauri crate re-exports each module at its old `crate::<name>`
//! path so call sites are unchanged.

// Test fixtures spell UTF-8 temp paths as strings; the lossy-path ban
// (clippy.toml, #1592) is enforced on production code by the non-test build.
#![cfg_attr(any(test, feature = "test-support"), allow(clippy::disallowed_methods))]

pub mod ai;
pub mod ai_organize;
pub mod ai_rename;
#[cfg(windows)]
pub mod app_shortcuts;
pub mod archive;
pub mod child_env;
pub mod clipboard;
pub mod config;
pub mod config_merge;
pub mod config_paths;
pub mod config_watch;
pub mod content_search;
pub mod crash_report;
pub mod diagnostics;
pub mod diagnostics_cli;
pub mod durable_dir;
pub mod environment;
pub mod error;
pub mod executor;
pub mod fal;
pub mod file_history;
pub mod file_mutation;
pub mod files;
pub mod gemini;
pub mod git;
pub mod git_actions;
pub mod git_avatar;
pub mod git_badge_status;
pub mod git_branch_status;
pub mod git_common;
pub mod git_discard;
pub mod git_graph_ops;
pub mod git_history;
pub mod git_index_lock;
pub mod git_index_reset;
pub mod git_log;
pub mod git_scm;
pub mod github;
pub mod github_remote;
pub mod http_timeouts;
#[cfg(all(test, target_os = "linux"))]
mod test_sandbox;
// Crop encoding and thumbnails link the native JPEG/AVIF codecs (C, built
// with CMake); `native-codecs` is a default feature so only a host without a
// C toolchain for the target (cross-checks) leaves them out.
#[cfg(feature = "native-codecs")]
pub mod image_crop;
pub mod image_operation;
pub mod installed_plugins;
pub mod launch_args;
pub mod lifetime;
pub mod load_diagnostics;
// Video length probes reuse the thumbnail module's video detection and
// ffmpeg resolution, so they share its feature gate.
#[cfg(feature = "native-codecs")]
pub mod media_duration;
pub mod media_magic;
/// Returns large listings' freed heap to the OS (#1416); glibc only.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub mod memory_release;
pub mod nano_banana;
pub mod native_deadline;
#[cfg(windows)]
pub mod open_dialog;
pub mod open_history;
pub mod os_recent;
// Palette extraction decodes through the thumbnail module's image limits, so
// it shares its feature gate.
#[cfg(feature = "native-codecs")]
pub mod palette;
pub mod platform;
pub mod plugin_job;
/// The xdg-desktop-portal FileChooser backend (#2155).
#[cfg(target_os = "linux")]
pub mod portal;
pub mod portal_mode;
pub mod process_ext;
#[cfg(unix)]
pub mod process_supervisor;
pub mod progress;
pub mod recent_actions;
pub mod recent_errors;
pub(crate) mod recovery_actor;
pub mod report_redaction;
pub mod search;
pub mod search_cache;
pub mod self_update;
pub mod service_endpoints;
pub mod service_state;
pub mod session_marker;
pub mod settings;
pub mod shared_history;
pub mod task_registry;
pub mod terminal;
#[cfg(unix)]
pub mod termination_signals;
#[cfg(feature = "native-codecs")]
pub mod thumbnails;
pub mod translucency;
pub mod update_check;
pub mod upscale;
pub mod user_report;
pub mod user_report_github;
pub mod wallpaper;
#[cfg(windows)]
pub mod windows_console;
pub mod wire_path;
pub mod wsl;

/// Minimal stdout logger for `#[ignore]`d diagnostic tests (`git.rs` and the
/// app's `files/git_status.rs`) run manually against a live WSL distro:
/// `cargo test` normally has no `log` sink installed, so `gitstat:` lines
/// would otherwise be silently dropped. The app reaches it through
/// `test-support`.
#[cfg(any(test, feature = "test-support"))]
pub fn init_test_logger() {
    struct StdoutLog;
    impl log::Log for StdoutLog {
        fn enabled(&self, _metadata: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            println!("[{}] {}", record.level(), record.args());
        }
        fn flush(&self) {}
    }
    // Multiple diagnostic tests may call this; a second install attempt is
    // expected to fail and is intentionally ignored.
    let _ = log::set_boxed_logger(Box::new(StdoutLog));
    log::set_max_level(log::LevelFilter::Debug);
}

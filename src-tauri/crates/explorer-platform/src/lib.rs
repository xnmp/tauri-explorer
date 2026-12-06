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
pub mod archive;
pub mod child_env;
pub mod clipboard;
pub mod config_paths;
pub mod content_search;
pub mod diagnostics;
pub mod durable_dir;
pub mod error;
pub mod executor;
pub mod file_history;
pub mod file_mutation;
pub mod files;
pub mod gemini;
pub mod git_badge_status;
pub mod git_common;
pub mod git_discard;
pub mod git_graph_ops;
pub mod git_history;
pub mod git_index_lock;
pub mod git_index_reset;
pub mod git_scm;
pub mod http_timeouts;
// Crop encoding and thumbnails link the native JPEG/AVIF codecs (C, built
// with CMake); `native-codecs` is a default feature so only a host without a
// C toolchain for the target (cross-checks) leaves them out.
#[cfg(feature = "native-codecs")]
pub mod image_crop;
pub mod installed_plugins;
pub mod lifetime;
// Video length probes reuse the thumbnail module's video detection and
// ffmpeg resolution, so they share its feature gate.
#[cfg(feature = "native-codecs")]
pub mod media_duration;
pub mod media_magic;
pub mod native_deadline;
pub mod open_history;
pub mod os_recent;
pub mod platform;
pub mod plugin_job;
pub mod portal_mode;
pub mod process_ext;
#[cfg(unix)]
pub mod process_supervisor;
pub mod progress;
pub(crate) mod recovery_actor;
pub mod search;
pub mod search_cache;
pub mod service_state;
pub mod settings;
pub mod shared_history;
pub mod task_registry;
pub mod terminal;
#[cfg(feature = "native-codecs")]
pub mod thumbnails;
pub mod update_check;
pub mod wallpaper;
#[cfg(windows)]
pub mod windows_console;
pub mod wire_path;
pub mod wsl;

//! Tauri-free shared backend services (ADR 0032, #2022).
//!
//! Everything here is usable by any shell (the Tauri app, the GPUI shell)
//! without linking a webview toolkit; `scripts/check-core-purity.mjs` enforces
//! that. The Tauri crate re-exports each module at its old `crate::<name>`
//! path so call sites are unchanged.

// Test fixtures spell UTF-8 temp paths as strings; the lossy-path ban
// (clippy.toml, #1592) is enforced on production code by the non-test build.
#![cfg_attr(any(test, feature = "test-support"), allow(clippy::disallowed_methods))]

pub mod child_env;
pub mod diagnostics;
pub mod durable_dir;
pub mod error;
pub mod executor;
pub mod files;
pub mod git_badge_status;
pub mod git_common;
pub mod git_discard;
pub mod git_graph_ops;
pub mod git_history;
pub mod git_index_lock;
pub mod git_index_reset;
pub mod git_scm;
pub mod native_deadline;
pub mod os_recent;
pub mod platform;
pub mod process_ext;
pub mod search_cache;
pub mod service_state;
pub mod task_registry;
pub mod wire_path;
pub mod wsl;

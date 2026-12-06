//! Durable file recovery (ADR 0020, ADR 0023): operation records, their
//! checkpoints and journal, resource claims, retention and the cleanup walk,
//! plus the coordinator and the lazy [`Runtime`] that execute it (#2043).
//! Linux simple-entry admission is connected; the shell supplies the
//! settings and directory-change ports and keeps the Tauri commands.
#[cfg(unix)]
pub mod artifact_layout;
#[cfg(unix)]
pub mod checkpoint;
#[cfg(unix)]
pub mod context;
#[cfg(unix)]
pub mod coordinator;
#[cfg(unix)]
pub mod durable_model;
#[cfg(any(unix, test))]
pub mod file_lock;
#[cfg(target_os = "linux")]
pub mod forward_copy;
#[cfg(target_os = "linux")]
pub mod forward_move;
#[cfg(target_os = "linux")]
pub mod history;
#[cfg(any(unix, test))]
pub mod journal;
#[cfg(unix)]
pub mod locks;
pub mod model;
#[cfg(unix)]
pub mod move_capability;
#[cfg(unix)]
pub mod move_capability_model;
#[cfg(unix)]
pub mod move_cleanup;
#[cfg(unix)]
pub mod move_execution;
#[cfg(unix)]
pub mod move_model;
#[cfg(any(unix, test))]
pub mod native_path;
#[cfg(all(target_os = "linux", feature = "e2e-renderer-recovery"))]
#[path = "../../../test_support/file_recovery_native_seed.rs"]
pub mod native_probe;
#[cfg(any(unix, test))]
pub mod private_storage;
#[cfg(unix)]
pub mod rename_outcome;
#[cfg(unix)]
pub mod replacement_artifact;
#[cfg(unix)]
pub mod replacement_execution;
#[cfg(unix)]
pub mod replacement_reapplication;
#[cfg(unix)]
pub mod replacement_restoration;
#[cfg(unix)]
pub mod resources;
#[cfg(unix)]
pub mod retention;
#[cfg(unix)]
pub mod retirement;
// Linux production admission is the first integration slice. Other platform
// namespace/case/durability adapters remain required before their enablement.
#[cfg(target_os = "linux")]
pub mod runtime;
#[cfg(unix)]
pub mod service;
#[cfg(unix)]
pub mod storage;
#[cfg(target_os = "linux")]
pub mod subscriptions;

#[cfg(target_os = "linux")]
pub use context::{MutationAdmission, MutationContext};
pub use model::{ReplacementDirection, ReplacementHistory, ReplacementOutcome};
// Plans name their claims in the app's historical spelling (`files::*_plan`).
#[cfg(target_os = "linux")]
pub use resources::{Access, Request as ResourceRequest, Scope};
#[cfg(target_os = "linux")]
pub use runtime::{DirectoryChanges, NoDirectoryChanges, Runtime};

// The retention policy, driven through the coordinator's fixture.
#[cfg(all(test, unix))]
#[path = "../../../test_support/recovery_retention.rs"]
mod retention_tests;

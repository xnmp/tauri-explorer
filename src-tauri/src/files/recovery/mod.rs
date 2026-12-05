//! Durable recovery infrastructure; Linux simple-entry admission is connected.
#[cfg(unix)]
use explorer_platform::files::recovery::artifact_layout;
#[cfg(unix)]
use explorer_platform::files::recovery::checkpoint;
pub(crate) mod commands;
#[cfg(unix)]
mod context;
#[cfg(unix)]
mod coordinator;
#[cfg(any(unix, test))]
mod file_lock;
#[cfg(target_os = "linux")]
mod forward_copy;
#[cfg(target_os = "linux")]
mod forward_move;
#[cfg(unix)]
use explorer_platform::files::recovery::journal;
#[cfg(unix)]
mod locks;
use explorer_platform::files::recovery::model;
#[cfg(unix)]
mod move_capability;
#[cfg(unix)]
use explorer_platform::files::recovery::move_capability_model;
#[cfg(unix)]
use explorer_platform::files::recovery::move_cleanup;
#[cfg(unix)]
mod move_execution;
#[cfg(unix)]
use explorer_platform::files::recovery::move_model;
pub(crate) use model::{ReplacementDirection, ReplacementHistory, ReplacementOutcome};
#[cfg(target_os = "linux")]
mod history;
#[cfg(unix)]
use explorer_platform::files::recovery::native_path;
#[cfg(all(target_os = "linux", feature = "e2e-renderer-recovery"))]
#[path = "../../../test_support/file_recovery_native.rs"]
pub(crate) mod native_probe;
#[cfg(unix)]
mod rename_outcome;
#[cfg(unix)]
mod replacement_artifact;
#[cfg(unix)]
mod replacement_execution;
#[cfg(unix)]
mod replacement_reapplication;
#[cfg(unix)]
mod replacement_restoration;
#[cfg(unix)]
pub(super) use explorer_platform::files::recovery::resources;
#[cfg(unix)]
use explorer_platform::files::recovery::retention;
#[cfg(unix)]
mod retirement;
#[cfg(unix)]
mod service;
#[cfg(unix)]
mod storage;
#[cfg(target_os = "linux")]
mod subscriptions;

#[cfg(any(unix, test))]
mod private_storage;

// Linux production admission is the first integration slice. Other platform
// namespace/case/durability adapters remain required before their enablement.
#[cfg(target_os = "linux")]
mod runtime;
#[cfg(target_os = "linux")]
pub(crate) use context::{MutationAdmission, MutationContext};
#[cfg(target_os = "linux")]
pub(crate) use resources::{Access, Request as ResourceRequest, Scope};
#[cfg(target_os = "linux")]
pub(crate) use runtime::Runtime;

// The platform retention policy, driven through the app coordinator's fixture.
#[cfg(all(test, unix))]
#[path = "../../../test_support/recovery_retention.rs"]
mod retention_tests;

//! The durable recovery model (ADR 0020, ADR 0023): operation records, their
//! checkpoints and journal, resource claims, retention, and the cleanup walk.
//! The coordinator and runtime that execute recovery stay in the Tauri crate
//! for now; they reach these modules through `crate::files::recovery`.
#[cfg(unix)]
pub mod artifact_layout;
#[cfg(unix)]
pub mod checkpoint;
#[cfg(unix)]
pub mod durable_model;
#[cfg(any(unix, test))]
pub mod journal;
pub mod model;
#[cfg(unix)]
pub mod move_capability_model;
#[cfg(unix)]
pub mod move_cleanup;
#[cfg(unix)]
pub mod move_model;
#[cfg(any(unix, test))]
pub mod native_path;
#[cfg(unix)]
pub mod resources;
#[cfg(unix)]
pub mod retention;
pub use model::{ReplacementDirection, ReplacementHistory, ReplacementOutcome};
// Plans name their claims in the app's historical spelling (`files::*_plan`).
#[cfg(target_os = "linux")]
pub use resources::{Access, Request as ResourceRequest, Scope};

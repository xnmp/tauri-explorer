//! Path reservation and admission coordinator (ADR 0020): keeps concurrent
//! file operations on overlapping paths apart through OS locks, resource
//! claims, and a bounded SQLite reservation journal.
//!
//! Durable copy/move recovery record creation and the checkpoint engine were
//! deleted in #2553; any leftover catalog/operation records from development
//! builds fence admission without executing or deleting them.
#[cfg(unix)]
pub mod context;
#[cfg(unix)]
pub mod coordinator;
#[cfg(any(unix, test))]
pub mod file_lock;
#[cfg(any(unix, test))]
pub mod journal;
#[cfg(unix)]
pub mod locks;
pub mod model;
#[cfg(unix)]
pub mod move_capability_model;
#[cfg(any(unix, test))]
pub mod native_path;
#[cfg(any(unix, test))]
pub mod private_storage;
#[cfg(unix)]
pub mod resources;
#[cfg(target_os = "linux")]
pub mod runtime;
#[cfg(unix)]
pub mod storage;

#[cfg(target_os = "linux")]
pub use context::{MutationAdmission, MutationContext};
// Plans name their claims in the app's historical spelling (`files::*_plan`).
#[cfg(target_os = "linux")]
pub use resources::{Access, Request as ResourceRequest, Scope};
#[cfg(target_os = "linux")]
pub use runtime::Runtime;

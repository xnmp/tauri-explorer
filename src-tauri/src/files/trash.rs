//! Trash operations publish confirmed outcomes per path, even on partial failure.
//!
//! Trash, permanent delete, exact-copy Undo and restore are the platform
//! crate's (`explorer_platform::files::trash`, #2028). The app passes its
//! recovery runtime (`admission::Runtime`), which admits Linux deletion, Redo,
//! exact-copy Undo and restore through the recovery coordinator.
#[cfg(all(test, target_os = "linux"))]
use super::batch::{self, BatchPlan};
#[cfg(all(test, target_os = "linux"))]
use explorer_platform::files::trash::run_prepared;
pub(crate) use explorer_platform::files::trash::{delete, restore, trash_publication};
pub use explorer_platform::files::trash::{move_multiple_to_trash, FileBatchOutcome, FileFailure};

#[cfg(test)]
#[path = "../../test_support/file_batch_outcomes.rs"]
mod file_batch_outcomes;

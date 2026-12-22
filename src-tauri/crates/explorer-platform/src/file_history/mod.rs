//! The Tauri-free file history core (#2043): the undo/redo model shared by
//! every window, its retained actions, their inverse plans and execution over
//! an [`execution::Operations`] host. The app owns the history service, its
//! window registrations and commands (`src-tauri/src/file_history/mod.rs`).
pub mod action;
pub mod execution;
pub mod model;
pub mod plan;
pub mod retention;
pub mod service;

pub use model::{Action, ForwardEffect};

/// What a forward filesystem effect settles into history: its result, the
/// history effect it had, a warning and the directories it changed.
pub struct MutationOutcome<T> {
    pub result: Result<T, crate::error::AppError>,
    pub effect: model::ForwardEffect,
    pub warning: Option<String>,
    pub affected: Vec<String>,
}

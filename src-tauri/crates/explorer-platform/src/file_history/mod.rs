//! The Tauri-free file history core (#2043): the undo/redo model shared by
//! every window, its retained actions, their inverse plans and execution over
//! an [`execution::Operations`] host. The app owns the history service, its
//! window registrations and commands (`src-tauri/src/file_history/mod.rs`).
pub mod action;
pub mod execution;
pub mod model;
pub mod plan;
pub mod retention;

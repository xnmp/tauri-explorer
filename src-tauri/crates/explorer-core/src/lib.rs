//! UI-agnostic, Tauri-free core directory, arena, and pane state engine (#2007).
//!
//! Enforced by `scripts/check-core-purity.mjs` to have zero dependencies on
//! `tauri`, `wry`, `gtk`, `webkit2gtk`, `webview2`, or `gpui`.

pub mod collation;
pub mod dir_arena;
pub mod error;
mod name_index;
pub mod pane_model;
pub mod vfs;
pub mod wire_path;

pub use collation::{cmp_native_names, cmp_wire_names, NameCollator, NameKeys, NameSortKeys};
pub use dir_arena::{
    compute_path_prefix, format_local_iso, is_hidden_name, DirArena, DirArenaBuilder,
    MtimeFormatter, RowRef, SortDirection, SortField, SortSpec, EMPTY_SHIFT, FLAG_DIRECTORY,
    FLAG_GIT_REPO, FLAG_STATED, FLAG_SYMLINK, MTIME_UNKNOWN,
};
pub use error::CoreError;
pub use pane_model::{
    ChangeSource, DeltaEntry, EntryKind, PaneDelta, PaneModel, ReconcileOutcome, RefreshPolicy,
    StatusTotals, MAX_CHANNEL_DELTA_BYTES,
};
pub use vfs::{
    GitRepoValidator, MemoryEntry, MemoryVfs, OsVfs, ScanDiagnostics, ScanMode, ScanOptions,
    ScanPhase, ScanPhaseObserver, Vfs,
};

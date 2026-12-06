//! Unclean-exit detection (#1686). The marker lives in
//! `explorer_platform::session_marker` (#2044); the app arms it in setup and
//! disarms it from `release_process_resources` on every orderly exit path.

pub(crate) use explorer_platform::session_marker::*;

// The real-process contract needs Unix signals; nothing else stays here.
#[cfg(all(test, unix))]
#[path = "../test_support/session_marker_test.rs"]
mod tests;

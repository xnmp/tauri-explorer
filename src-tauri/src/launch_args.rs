//! Command-line launch arguments shared by the first process (`main.rs`) and
//! the Linux single-instance handoff (`window_launch.rs`); implementation
//! lives in `explorer_platform::launch_args` (#1478, #2192).

pub use explorer_platform::launch_args::{parse, LaunchArgs, NEW_TAB_FLAG};

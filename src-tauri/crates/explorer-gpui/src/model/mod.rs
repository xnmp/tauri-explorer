//! Stateful, GPUI-free application model: panes, window topology and
//! filesystem mutations. Views hold these and render them.

pub mod content_search;
pub mod fs_ops;
pub mod git;
pub mod git_graph;
pub mod git_graph_ops;
pub mod launch;
/// The Tauri shell's own command-line parser (#1478), compiled here from its
/// source: it is pure `std`, and both shells must read `[--new-tab] [PATH]`
/// identically. Retire-when: it moves into `explorer-platform` (#2023).
#[path = "../../../../src/launch_args.rs"]
pub mod launch_args;
pub mod miller;
pub mod pane;
pub mod peek;
pub mod platform;
pub mod preview;
pub mod quick_open;
pub mod settings_file;
pub mod store;
pub mod transfer;
pub mod trash;
pub mod watch;
pub mod workspace;

//! Stateful, GPUI-free application model: panes, window topology and
//! filesystem mutations. Views hold these and render them.

pub mod fs_ops;
pub mod git;
pub mod git_graph;
pub mod git_graph_ops;
pub mod pane;
pub mod preview;
pub mod quick_open;
pub mod settings_file;
pub mod store;
pub mod transfer;
pub mod watch;
pub mod workspace;

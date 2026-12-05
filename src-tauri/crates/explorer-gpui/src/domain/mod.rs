//! GPUI-free product logic for the native shell. Everything here is unit
//! tested through its public API; views only translate input into these calls.

pub mod coalesce;
pub mod commands;
pub mod content_search;
pub mod details_columns;
pub mod file_icons;
pub mod file_types;
pub mod folder_peek;
pub mod format;
pub mod fuzzy;
pub mod git;
pub mod git_graph;
pub mod history;
pub mod keybindings;
pub mod list_flow;
pub mod marquee;
pub mod menu;
pub mod miller;
pub mod naming;
pub mod navigation;
pub mod paths;
pub mod preview;
pub mod quick_open;
pub mod refresh;
pub mod selection;
pub mod settings;
pub mod special_folders;
pub mod status;
pub mod tab_reorder;
pub mod tab_strip;
pub mod theme;
pub mod tile_outline;
pub mod tile_panels;
pub mod titlebar;
pub mod trash_label;
pub mod wire;

//! Key bindings generated from the command registry, so the keymap, the
//! palette and menu shortcut hints can never disagree.

use gpui_kit::{App, KeyBinding};

use crate::domain::commands::{is_git_graph_scoped, CommandId, ALT_SHORTCUTS, COMMANDS};

/// Runs a registry command. Dispatched by key bindings, menus and the palette.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct Run(pub CommandId);

/// Key context of the whole window.
pub const WORKSPACE: &str = "Workspace";
/// Key context of a focused file list (not inputs): Enter, Delete, F2,
/// clipboard and selection keys only act here.
pub const FILE_LIST: &str = "FileList";
/// Key context of a focused commit graph: its F5, Ctrl+Up/Down and Ctrl+Z
/// shadow the window's bindings there.
pub const GIT_GRAPH: &str = "GitGraph";

/// Commands whose keys belong to the focused file list rather than the window.
pub fn is_file_list_scoped(id: CommandId) -> bool {
    use CommandId::*;
    matches!(
        id,
        OpenSelected
            | Delete
            | PermanentDelete
            | Rename
            | Copy
            | Cut
            | Paste
            | SelectAll
            | ClearSelection
            | CopyToOtherPane
            | MoveToOtherPane
    )
}

/// Keys bound only while the file list has focus. Space toggles the preview
/// from the list (it types a space in inputs) but the command itself is
/// window-level: the pane lets it bubble unless a type-ahead is running.
fn file_list_key(id: CommandId) -> bool {
    is_file_list_scoped(id) || id == CommandId::TogglePreviewPane
}

pub fn bindings() -> Vec<KeyBinding> {
    let context = |id: CommandId| {
        Some(if file_list_key(id) {
            FILE_LIST
        } else if is_git_graph_scoped(id) {
            GIT_GRAPH
        } else {
            WORKSPACE
        })
    };
    let primary = COMMANDS
        .iter()
        .filter_map(|c| c.shortcut.map(|keys| (c.id, keys)));
    primary
        .chain(ALT_SHORTCUTS.iter().copied())
        .map(|(id, keys)| KeyBinding::new(keys, Run(id), context(id)))
        .collect()
}

pub fn bind(cx: &mut App) {
    cx.bind_keys(bindings());
}

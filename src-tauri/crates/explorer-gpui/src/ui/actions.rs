//! Key bindings generated from the command registry, so the keymap, the
//! palette and menu shortcut hints can never disagree.

use gpui_kit::{App, KeyBinding};

use crate::domain::commands::{CommandId, ALT_SHORTCUTS, COMMANDS};

/// Runs a registry command. Dispatched by key bindings, menus and the palette.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct Run(pub CommandId);

/// Key context of the whole window.
pub const WORKSPACE: &str = "Workspace";
/// Key context of a focused file list (not inputs): Enter, Delete, F2,
/// clipboard and selection keys only act here.
pub const FILE_LIST: &str = "FileList";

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

pub fn bindings() -> Vec<KeyBinding> {
    let context = |id: CommandId| {
        Some(if is_file_list_scoped(id) {
            FILE_LIST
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

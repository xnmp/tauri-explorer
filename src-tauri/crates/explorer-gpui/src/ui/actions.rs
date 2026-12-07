//! Key bindings generated from the command registry and the user's
//! overrides, so the keymap, the palette and menu shortcut hints can never
//! disagree.

use std::rc::Rc;

use gpui_kit::{App, KeyBinding, KeyBindingContextPredicate};

use crate::domain::commands::{is_git_graph_scoped, CommandId};
use crate::domain::keybindings::{self, Overrides};
use crate::ui::app_state::AppState;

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

/// The key context `id`'s binding lives in.
pub fn context(id: CommandId) -> &'static str {
    if file_list_key(id) {
        FILE_LIST
    } else if is_git_graph_scoped(id) {
        GIT_GRAPH
    } else {
        WORKSPACE
    }
}

/// The bindings for `overrides` (defaults where there is none).
pub fn bindings(overrides: &Overrides, cx: &App) -> Vec<KeyBinding> {
    keybindings::bindings(overrides)
        .into_iter()
        .filter_map(|(id, keys)| {
            // Text fields keep plain, Shift- and Alt-only keys (`Input` is
            // gpui-base's text field context); `!` checks the whole stack.
            let scope = if keybindings::types_in_fields(&keys) {
                format!("{} && !Input", context(id))
            } else {
                context(id).to_string()
            };
            let predicate = KeyBindingContextPredicate::parse(&scope).ok()?;
            KeyBinding::load(
                &keys,
                Box::new(Run(id)),
                Some(Rc::new(predicate)),
                false,
                None,
                cx,
            )
            .inspect_err(|e| eprintln!("explorer-gpui: ignoring binding {keys:?}: {e}"))
            .ok()
        })
        .collect()
}

/// Registers the command bindings for the current overrides.
pub fn bind(cx: &mut App) {
    let ours = bindings(&AppState::get(cx).store.keybindings, cx);
    cx.bind_keys(ours);
}

/// Replaces the command bindings after the overrides changed. Other
/// bindings (the component library's) are kept, in their order and ahead
/// of ours, as at startup.
pub fn rebind(cx: &mut App) {
    let keymap = cx.key_bindings();
    let others: Vec<KeyBinding> = keymap
        .borrow()
        .bindings()
        .filter(|b| !b.action().as_any().is::<Run>())
        .cloned()
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(others);
    bind(cx);
}

/// The chord `id` runs on now (GPUI spelling), for hints and the palette.
pub fn shortcut(cx: &App, id: CommandId) -> Option<String> {
    keybindings::effective(&AppState::get(cx).store.keybindings, id)
}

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
/// Key context of a focused file list (not inputs): its own keys (arrows,
/// type-ahead, Space for the preview) act here.
pub const FILE_LIST: &str = "FileList";
/// Key context of a whole pane (its section stop, bar, separators and
/// list): the `scope: "pane"` file commands (Enter, Delete, F2, clipboard
/// and selection keys) act on the active pane from anywhere in it, as the
/// WebView's window-level commands do (`file-commands.ts`).
pub const PANE: &str = "Pane";
/// Key context of a focused control that activates on Enter and Space
/// itself (a keyed button, `domain::button_keys`; the SCM panel's rows):
/// those keys are its own there (`isNativeControlActivation`, the
/// WebView's custom controls), never a pane command's.
pub const CONTROL: &str = "KeyedControl";
/// Key context of the inline rename box, an exclusive field
/// (`data-rename-field`): every key is its own, a chord's suffix included.
pub const RENAME_FIELD: &str = "RenameField";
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

/// The key context `id`'s binding lives in. Space toggles the preview from
/// anywhere in the pane but a field (where it types), a keyed control
/// (whose press it is) and the commit graph, as the WebView's window-level
/// command does; the list lets it bubble unless a type-ahead is running,
/// which it continues.
pub fn context(id: CommandId) -> &'static str {
    if is_file_list_scoped(id) || id == CommandId::TogglePreviewPane {
        PANE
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
            let scope = scope(id, &keys);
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

/// The context predicate `id`'s binding on `keys` needs. Text fields keep
/// plain, Shift- and Alt-only keys (`Input` is gpui-base's text field
/// context; `!` checks the whole stack). A pane command never acts from
/// the commit graph inside the pane, and a control keeps its activation
/// keys.
fn scope(id: CommandId, keys: &str) -> String {
    let context = context(id);
    let mut scope = context.to_string();
    if keybindings::types_in_fields(keys) {
        scope.push_str(" && !Input");
    }
    if context == PANE {
        scope.push_str(&format!(" && !{GIT_GRAPH}"));
        if matches!(keys.to_ascii_lowercase().as_str(), "enter" | "space") {
            scope.push_str(&format!(" && !{CONTROL}"));
        }
    }
    scope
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

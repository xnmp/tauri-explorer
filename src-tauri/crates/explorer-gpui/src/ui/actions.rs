//! Key bindings generated from the command registry and the user's
//! overrides, so the keymap, the palette and menu shortcut hints can never
//! disagree.

use std::rc::Rc;

use gpui_kit::{App, KeyBinding, KeyBindingContextPredicate};

use crate::domain::commands::{is_git_graph_scoped, spec, CommandId, Origin};
use crate::domain::keybindings::{self, Overrides};
use crate::ui::app_state::AppState;

/// Runs a registry command. Dispatched by key bindings (and the terminal's
/// key routing), menus and the palette; [`Origin`] says which.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = explorer, no_json)]
pub struct Run(pub CommandId, pub Origin);

impl Run {
    /// A key binding's run.
    pub const fn keys(id: CommandId) -> Self {
        Run(id, Origin::Keys)
    }

    /// The palette's run.
    pub const fn palette(id: CommandId) -> Self {
        Run(id, Origin::Palette)
    }

    /// A menu's run.
    pub const fn menu(id: CommandId) -> Self {
        Run(id, Origin::Menu)
    }

    /// A handler took the command and runs it now: a use for the palette's
    /// frecency if it came from one of `executeCommand`'s callers
    /// (`trackCommandUsage`, PQO-R1). Success is reaching the handler: a run
    /// refused on the way (unavailable, a window modal open, kept by an
    /// exclusive field, a Space the type-ahead continues) never reaches one,
    /// and the shell's handlers, unlike `await command.handler()`, cannot
    /// fail after it (they report their own errors). Recorded before the
    /// run, so a palette the command opens lists it already, as the
    /// WebView's reactive list does once `trackCommandUsage` lands.
    pub fn taken(&self, cx: &mut App) {
        if self.1.records_use() {
            record_use(spec(self.0).key, cx);
        }
    }
}

/// Records a use of the command (or plugin command) `key` now. Coalesced:
/// a use changes nothing the window shows until the palette opens again,
/// so it waits for the store's idle write ([`AppState::update_store_idle`]).
pub fn record_use(key: &str, cx: &mut App) {
    let now = AppState::now_ms();
    AppState::update_store_idle(cx, |s| s.track_command(key, now));
}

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

/// The bindings for `overrides` (defaults where there is none), each on
/// every spelling the WebView fires it on (`keybindings::variants`): the
/// twins first, so GPUI's later-wins order keeps a binding's own keys.
pub fn bindings(overrides: &Overrides, cx: &App) -> Vec<KeyBinding> {
    let primary = keybindings::bindings(overrides);
    let twins: Vec<(CommandId, String)> = primary
        .iter()
        .flat_map(|(id, keys)| {
            let mut all = keybindings::variants(keys);
            all.pop();
            all.into_iter().map(|k| (*id, k))
        })
        .collect();
    twins
        .into_iter()
        .chain(primary)
        .filter_map(|(id, keys)| {
            let scope = scope(id, &keys);
            let predicate = KeyBindingContextPredicate::parse(&scope).ok()?;
            KeyBinding::load(
                &keys,
                Box::new(Run::keys(id)),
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

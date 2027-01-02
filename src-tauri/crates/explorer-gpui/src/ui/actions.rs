//! Key bindings generated from the command registry and the user's
//! overrides, so the keymap, the palette and menu shortcut hints can never
//! disagree.

use std::rc::Rc;

use gpui_kit::{App, KeyBinding, KeyBindingContextPredicate};

use crate::domain::commands::{is_git_graph_scoped, spec, CommandId, Origin};
use crate::domain::keybindings::{self, Overrides};
use crate::ui::app_state::AppState;
use crate::ui::preview::PREVIEW_FULLSCREEN;
use crate::ui::tab_keys::MODAL;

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

/// Records a use of the command (or plugin command) `key` now, in the
/// shared command history (`AppState::record_command`).
pub fn record_use(key: &str, cx: &mut App) {
    AppState::record_command(cx, key);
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
    let previews = matches!(
        id,
        CommandId::TogglePreviewPane | CommandId::OpenLargePreview
    );
    if is_file_list_scoped(id) || previews {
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
/// the keys that type (`Input` is gpui-base's text field context; `!` checks
/// the whole stack), and a dialog's its Alt keys, some of which are its own
/// (Search in Files' Alt+C). A pane command never acts from
/// the commit graph or a dialog inside the pane, and a control keeps its
/// activation keys.
fn scope(id: CommandId, keys: &str) -> String {
    let context = context(id);
    let mut scope = context.to_string();
    // The window's F5 acts from a field too, but the rename box; a file's F2
    // stays the list's. Ctrl+Enter submits a field (the commit message amends).
    if context == WORKSPACE && keybindings::starts_with_function_key(keys) {
        scope.push_str(&format!(" && !{RENAME_FIELD}"));
    } else if keybindings::types_in_fields(keys, cfg!(target_os = "macos"))
        || id == CommandId::OpenLargePreview
    {
        scope.push_str(" && !Input");
    } else if keybindings::starts_with_alt(keys) {
        scope.push_str(&format!(" && (!Input || !{MODAL})"));
    }
    if context == PANE {
        scope.push_str(&format!(" && !{GIT_GRAPH} && !{MODAL}"));
        if matches!(keys.to_ascii_lowercase().as_str(), "enter" | "space") {
            scope.push_str(&format!(" && !{CONTROL}"));
        }
    }
    // The large preview shows the selected file (#2491).
    if matches!(id, CommandId::Delete | CommandId::PermanentDelete) {
        scope = format!("({scope}) || ({PREVIEW_FULLSCREEN} && !Input)");
    }
    scope
}

/// Key bindings contributed by enabled SDK v4 installed packages.
fn plugin_bindings(cx: &App) -> Vec<KeyBinding> {
    let mut out = Vec::new();
    let predicate = match KeyBindingContextPredicate::parse(&format!("{WORKSPACE} && !Input")) {
        Ok(p) => Rc::new(p),
        Err(_) => return out,
    };
    for pkg in &AppState::get(cx).plugins.installed_packages {
        if !pkg.enabled || !pkg.has_native_ui() {
            continue;
        }
        let Some(contributes) = &pkg.contributes else {
            continue;
        };
        for cmd in &contributes.commands {
            let Some(raw) = cmd.shortcut.as_deref() else {
                continue;
            };
            let Some(gpui_keys) = keybindings::from_webview(raw) else {
                continue;
            };
            for keys in keybindings::variants(&gpui_keys) {
                if let Ok(binding) = KeyBinding::load(
                    &keys,
                    Box::new(crate::ui::menus::RunPlugin(cmd.id.clone())),
                    Some(predicate.clone()),
                    false,
                    None,
                    cx,
                ) {
                    out.push(binding);
                }
            }
        }
    }
    out
}

/// Registers the command bindings for the current overrides (and enabled SDK v4
/// plugin command shortcuts; built-in bindings come last so they keep priority
/// on conflicts).
pub fn bind(cx: &mut App) {
    let plugins = plugin_bindings(cx);
    let ours = bindings(&AppState::get(cx).store.keybindings, cx);
    cx.bind_keys(plugins);
    cx.bind_keys(ours);
}

/// Replaces the command bindings after the overrides or installed plugins
/// changed. Other bindings (the component library's) are kept, in their order
/// and ahead of ours, as at startup.
pub fn rebind(cx: &mut App) {
    let keymap = cx.key_bindings();
    let others: Vec<KeyBinding> = keymap
        .borrow()
        .bindings()
        .filter(|b| {
            !b.action().as_any().is::<Run>()
                && !b.action().as_any().is::<crate::ui::menus::RunPlugin>()
        })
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

//! The native plugin host (ADR 0033): the built-in plugins, their
//! enablement, and running their contributions with failure isolation.
//!
//! Plugins contribute through [`Registry`] (`domain::contributions`).
//! Enabling one activates it (it registers its commands and menu actions);
//! disabling disposes everything it registered. Surfaces (palette, file
//! menu) read the registry as they draw, so a plugin enabled while the
//! palette is open shows there at once (#1270). A handler's failure is
//! reported as `<Plugin name>: <message>` and never touches another
//! plugin (#782, #890).

use std::collections::HashMap;
use std::rc::Rc;

use explorer_platform::installed_plugins::file_view::FileViewUpdate;
use explorer_platform::installed_plugins::ui_protocol::{
    CommandAction, DialogDecl, EntryKind, FileViewDecl, ImageEditorToolDecl, MenuGroupDecl,
    PreviewInfoDecl, SelectedEntry, SettingsSectionDecl, UiContext, UiPushUpdate,
};
use gpui_kit::{App, WeakEntity, Window};

use crate::domain::contributions::{
    self, Applies, BackendCells, Cells, Contribution, FileIcon, InfoSection, Kind, MenuGroup,
    Owner, PreviewFor, Registry,
};
use crate::domain::toast::ToastKind;
use crate::model::plugins::Package;
use crate::ui::app_state::AppState;
use crate::ui::pane::PaneView;
use crate::ui::plugin_surface::PluginSurfaceView;
use crate::ui::workspace::{ShowToast, WorkspaceView};

/// What a contribution runs against: the active pane's folder and
/// selection, in the window that ran it.
#[derive(Clone)]
pub struct Invocation {
    pub folder: String,
    /// `(wire path, is_dir)`, in selection order.
    pub selection: Vec<(String, bool)>,
    /// The files picked in every pane of the tab, in the order they were
    /// picked: the selection too.
    pub picks: Vec<(String, bool)>,
    pub workspace: WeakEntity<WorkspaceView>,
}

/// A contribution's action. `Err` is the plugin's failure, reported under
/// its name.
pub type Handler = Rc<dyn Fn(&Invocation, &mut Window, &mut App) -> Result<(), String>>;

/// A plugin compiled into the shell.
pub struct BuiltIn {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub enabled_by_default: bool,
    /// Registers the plugin's contributions under its owner id.
    pub activate: fn(&mut Registry<Handler>, &str),
    /// A plugin with live state beyond its registrations (AI Columns).
    pub runtime: Option<Runtime>,
}

/// What the host tells a built-in with live state, and asks of it.
#[derive(Clone, Copy)]
pub struct Runtime {
    /// After its activation registered its contributions.
    pub started: fn(&mut App),
    /// After its contributions were disposed.
    pub stopped: fn(&mut App),
}

/// The built-in plugins in the GPUI shell (`ai-rename`, `ai-organize`,
/// `ai-columns`). Their list position orders menus (#782).
pub fn built_ins() -> Vec<BuiltIn> {
    vec![
        BuiltIn {
            id: "ai-rename",
            name: "AI Rename",
            description: "AI-suggested filenames \u{2014} right-click a file and pick a better name, or press Tab in the rename box to accept the inline suggestion. Sends the filename (and, for text files, a short content preview) to the language model you set up in Settings → AI, only when you invoke the action.",
            enabled_by_default: true,
            activate: crate::ui::ai::activate_rename,
            runtime: None,
        },
        BuiltIn {
            id: "ai-organize",
            name: "AI Organize",
            description: "AI-suggested destinations \u{2014} right-click a file and pick where it belongs. Sends the filename, candidate folder paths (and, for text files, a short content preview) to the language model you set up in Settings → AI, only when you invoke the action.",
            enabled_by_default: true,
            activate: crate::ui::ai::activate_organize,
            runtime: None,
        },
        BuiltIn {
            id: "ai-columns",
            name: "AI Columns",
            description: "Details columns filled in by a folder agent: right-click a column header, choose Add AI column\u{2026} and describe what to show. A Claude Code or Codex connection reads only the files it needs, read-only, in the folder you are viewing.",
            enabled_by_default: true,
            activate: crate::ui::ai::columns::activate,
            runtime: Some(Runtime {
                started: crate::ui::ai::columns::started,
                stopped: crate::ui::ai::columns::stopped,
            }),
        },
    ]
}

/// The plugin host: the registry, installed SDK v4 packages, and live native
/// UI surface sessions.
#[derive(Default)]
pub struct Host {
    pub registry: Registry<Handler>,
    /// Installed packages from the latest listing (SDK v4 contributions).
    pub installed_packages: Vec<Package>,
    /// Owner ids in `registry` created by installed packages (kept disjoint
    /// from built-in plugins).
    installed_owners: Vec<String>,
    /// Live `PluginSurfaceView` sessions keyed by `session_id`, for routing
    /// `"plugin:ui-update"` pushes.
    active_surfaces: HashMap<String, WeakEntity<PluginSurfaceView>>,
    /// The panes showing plugin file views, by session.
    pub(super) file_views: HashMap<String, WeakEntity<PaneView>>,
}

impl Host {
    pub fn revision(&self) -> u64 {
        self.registry.revision()
    }

    pub fn register_surface(&mut self, session_id: String, view: WeakEntity<PluginSurfaceView>) {
        self.active_surfaces.insert(session_id, view);
    }

    pub fn unregister_surface(&mut self, session_id: &str) {
        self.active_surfaces.remove(session_id);
    }

    /// The palette's plugin commands: `(key, label)`.
    pub fn commands(&self) -> Vec<(String, String)> {
        self.registry
            .commands()
            .into_iter()
            .map(|c| (c.key.clone(), c.label.clone()))
            .collect()
    }

    /// The file menu's actions of `group` for `selection`: `(key, label)`.
    pub fn menu_actions(
        &self,
        group: MenuGroup,
        selection: &[(String, bool)],
    ) -> Vec<(String, String)> {
        self.registry
            .menu_actions(group, selection)
            .into_iter()
            .map(|c| (c.key.clone(), c.label.clone()))
            .collect()
    }
}

/// Fetches the current installed packages off the UI thread and syncs their
/// SDK v4 contributions into the host registry.
pub fn refresh_installed_packages(cx: &mut App) {
    let list = AppState::get(cx).packages.list();
    cx.spawn(async move |cx| {
        if let Ok(packages) = list.await {
            cx.update(|cx| sync_installed_packages(packages, cx));
        }
    })
    .detach();
}

/// Calls the startup method of every enabled package that declares one: once,
/// as the app starts.
pub fn run_startup_methods(cx: &mut App) {
    let packages = AppState::get(cx).packages.clone();
    cx.spawn(async move |_| {
        let mut calls = Vec::new();
        for pkg in packages.list().await.unwrap_or_default() {
            let declared = pkg.contributes.as_ref();
            let method = declared.and_then(|c| c.startup_method.clone());
            let Some(method) = method.filter(|_| pkg.enabled && pkg.has_native_ui()) else {
                continue;
            };
            let params = serde_json::json!({});
            let call = packages.invoke("startup".into(), pkg.id.clone(), method, params);
            calls.push(async move {
                if let Err(e) = call.await {
                    log::warn!("plugin {} did not run its startup method: {e}", pkg.id);
                }
            });
        }
        // Together: one that is slow delays no other.
        futures::future::join_all(calls).await;
    })
    .detach();
}

/// The UI protocol version an installed package declares.
pub fn ui_protocol_of(package_id: &str, cx: &App) -> Option<u32> {
    let packages = &AppState::get(cx).plugins.installed_packages;
    packages.iter().find(|p| p.id == package_id)?.ui_protocol
}

/// A package column's width where it names none.
const COLUMN_WIDTH: f32 = 120.;

/// Replaces all installed-package contributions in `AppState::plugins` from
/// `packages`. Built-in plugin registrations are untouched.
pub fn sync_installed_packages(packages: Vec<Package>, cx: &mut App) {
    let host = &mut cx.global_mut::<AppState>().plugins;
    for old_owner in host.installed_owners.drain(..) {
        host.registry.dispose(&old_owner);
    }
    for (idx, pkg) in packages.iter().enumerate() {
        if !pkg.enabled || !pkg.has_native_ui() {
            continue;
        }
        let Some(contributes) = &pkg.contributes else {
            continue;
        };
        let owner_id = format!("pkg:{}", pkg.id);
        host.registry.add_owner(Owner {
            id: owner_id.clone(),
            name: pkg.name.clone(),
            position: 1000 + idx as u32,
        });
        host.installed_owners.push(owner_id.clone());

        for cmd in &contributes.commands {
            if cmd.hidden {
                continue;
            }
            let handler = make_action_handler(pkg.id.clone(), cmd.action.clone(), cmd.when.clone());
            let _ = host.registry.register(Contribution {
                key: cmd.id.clone(),
                owner: owner_id.clone(),
                label: cmd.label.clone(),
                kind: Kind::Command {
                    category: cmd.category.clone(),
                    keywords: cmd.keywords.clone(),
                },
                handler,
            });
        }
        for item in &contributes.context_menu {
            let group = match item.group {
                MenuGroupDecl::Ai => MenuGroup::Ai,
                MenuGroupDecl::Plugin => MenuGroup::Plugin,
            };
            let handler = make_action_handler(pkg.id.clone(), item.action.clone(), None);
            let _ = host.registry.register(Contribution {
                key: menu_key(&pkg.id, &item.id),
                owner: owner_id.clone(),
                label: item.label.clone(),
                kind: Kind::MenuAction {
                    group,
                    applies: Applies::Predicate(item.when.clone()),
                },
                handler,
            });
        }
        for column in &contributes.detail_columns {
            let _ = host.registry.register(Contribution {
                key: format!("{}:{}", pkg.id, column.id),
                owner: owner_id.clone(),
                label: column.label.clone(),
                kind: Kind::Column {
                    width: column.width.unwrap_or(COLUMN_WIDTH),
                    cells: Cells::Backend(BackendCells {
                        package: pkg.id.clone(),
                        version: pkg.version.clone(),
                        id: column.id.clone(),
                        extensions: column.extensions.clone(),
                        method: column.method.clone(),
                        sortable: column.sortable,
                        supplies_length: column.supplies_length,
                    }),
                },
                handler: Rc::new(|_, _, _| Ok(())),
            });
        }
        for icon in &contributes.file_icons {
            let key = format!("{}:{}", pkg.id, icon.id);
            let extensions: Vec<&str> = icon.extensions.iter().map(String::as_str).collect();
            match FileIcon::new(&key, &extensions, &icon.svg, icon.type_name.as_deref()) {
                Ok(drawn) => {
                    let _ = host.registry.register(file_icon(&owner_id, &key, drawn));
                }
                Err(e) => log::warn!("{e}"),
            }
        }
    }
    host.installed_packages = packages;
    crate::ui::actions::rebind(cx);
    cx.refresh_windows();
}

fn make_action_handler(
    package_id: String,
    action: CommandAction,
    when: Option<explorer_platform::installed_plugins::ui_protocol::SelectionPredicate>,
) -> Handler {
    Rc::new(move |inv: &Invocation, window, cx| {
        if let Some(pred) = &when {
            if !pred.matches(&inv.selection) {
                window.dispatch_action(
                    Box::new(ShowToast(
                        ToastKind::Info,
                        "The current selection does not match this command.".into(),
                    )),
                    cx,
                );
                return Ok(());
            }
        }
        let workspace = inv
            .workspace
            .upgrade()
            .ok_or_else(|| "The window closed".to_string())?;
        let ctx = invocation_ui_context(inv);
        let pkg = package_id.clone();
        let act = action.clone();
        workspace.update(cx, |ws, cx| ws.run_plugin_action(pkg, act, ctx, window, cx));
        Ok(())
    })
}

pub fn invocation_ui_context(inv: &Invocation) -> UiContext {
    let entries = |entries: &[(String, bool)]| {
        entries
            .iter()
            .map(|(path, is_dir)| SelectedEntry {
                name: path.rsplit(['/', '\\']).next().unwrap_or(path).to_string(),
                path: path.clone(),
                kind: if *is_dir {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                },
            })
            .collect()
    };
    UiContext {
        directory: (!inv.folder.is_empty()).then(|| inv.folder.clone()),
        selection: entries(&inv.selection),
        picks: entries(&inv.picks),
        image_editor: None,
        params: serde_json::Value::Null,
    }
}

/// Resolves a declared SDK v4 dialog by its `dialog_id` across all enabled
/// installed packages (supports cross-plugin dialog delegation).
pub fn find_dialog(dialog_id: &str, cx: &App) -> Option<(String, String, DialogDecl)> {
    for pkg in &AppState::get(cx).plugins.installed_packages {
        if !pkg.enabled || !pkg.has_native_ui() {
            continue;
        }
        if let Some(contributes) = &pkg.contributes {
            if let Some(decl) = contributes.dialogs.iter().find(|d| d.id == dialog_id) {
                return Some((pkg.id.clone(), pkg.name.clone(), decl.clone()));
            }
        }
    }
    None
}

/// All settings sections contributed by enabled SDK v4 packages.
pub fn installed_settings_sections(cx: &App) -> Vec<(String, SettingsSectionDecl)> {
    let mut out = Vec::new();
    for pkg in &AppState::get(cx).plugins.installed_packages {
        if !pkg.enabled || !pkg.has_native_ui() {
            continue;
        }
        if let Some(contributes) = &pkg.contributes {
            for section in &contributes.settings_sections {
                out.push((pkg.id.clone(), section.clone()));
            }
        }
    }
    out
}

/// Preview-info providers contributed by enabled SDK v4 packages whose predicate
/// matches `(path, is_dir)`.
pub fn preview_info_providers(
    path: &str,
    is_dir: bool,
    cx: &App,
) -> Vec<(String, String, PreviewInfoDecl)> {
    let mut out = Vec::new();
    for pkg in &AppState::get(cx).plugins.installed_packages {
        if !pkg.enabled || !pkg.has_native_ui() {
            continue;
        }
        if let Some(contributes) = &pkg.contributes {
            for decl in &contributes.preview_info {
                if decl.when.matches(path, is_dir) {
                    out.push((pkg.id.clone(), pkg.name.clone(), decl.clone()));
                }
            }
        }
    }
    out
}

/// Image editor tools contributed by enabled SDK v4 packages matching `format`.
pub fn image_editor_tools(format: &str, cx: &App) -> Vec<(String, String, ImageEditorToolDecl)> {
    let mut out = Vec::new();
    for pkg in &AppState::get(cx).plugins.installed_packages {
        if !pkg.enabled || !pkg.has_native_ui() {
            continue;
        }
        if let Some(contributes) = &pkg.contributes {
            for decl in &contributes.image_editor_tools {
                if decl.matches_format(format) {
                    out.push((pkg.id.clone(), pkg.name.clone(), decl.clone()));
                }
            }
        }
    }
    out
}

/// Finds an image editor tool by globally unique `tool_id` across enabled SDK v4 packages.
pub fn find_image_editor_tool(
    tool_id: &str,
    cx: &App,
) -> Option<(String, String, ImageEditorToolDecl)> {
    for pkg in &AppState::get(cx).plugins.installed_packages {
        if !pkg.enabled || !pkg.has_native_ui() {
            continue;
        }
        if let Some(contributes) = &pkg.contributes {
            if let Some(decl) = contributes
                .image_editor_tools
                .iter()
                .find(|t| t.id == tool_id)
            {
                return Some((pkg.id.clone(), pkg.name.clone(), decl.clone()));
            }
        }
    }
    None
}

/// The shortcuts shown on installed packages' menu items, by the item's key.
pub fn menu_hints(cx: &App) -> HashMap<String, String> {
    let packages = AppState::get(cx).plugins.installed_packages.iter();
    let on = packages.filter(|pkg| pkg.enabled && pkg.has_native_ui());
    on.flat_map(|pkg| {
        let items = pkg.contributes.iter().flat_map(|c| &c.context_menu);
        items.filter_map(move |item| {
            let keys = command_shortcut(item.command.as_deref()?, cx)?;
            Some((menu_key(&pkg.id, &item.id), keys))
        })
    })
    .collect()
}

fn menu_key(package: &str, item: &str) -> String {
    format!("pkg:{package}:menu:{item}")
}

/// The shortcut that runs an installed package's command, as shown to the
/// user: none when a command of the app has those keys.
pub fn command_shortcut(command: &str, cx: &App) -> Option<String> {
    use crate::domain::keybindings;
    let state = AppState::get(cx);
    let packages = state.plugins.installed_packages.iter();
    let mut on = packages.filter(|pkg| pkg.enabled && pkg.has_native_ui());
    let keys = on.find_map(|pkg| {
        let commands = &pkg.contributes.as_ref()?.commands;
        let found = commands.iter().find(|c| c.id == command)?;
        keybindings::from_webview(found.shortcut.as_deref()?)
    })?;
    let ours = keybindings::bindings(&state.store.keybindings);
    (!ours.iter().any(|(_, k)| keybindings::overlaps(k, &keys)))
        .then(|| crate::domain::commands::shortcut_label(&keys))
}

/// The plugin file views on offer: `(id, title)`.
pub fn file_views(cx: &App) -> Vec<(String, String)> {
    declared_file_views(cx)
        .map(|(_, decl)| (decl.id.clone(), decl.title.clone()))
        .collect()
}

fn declared_file_views(cx: &App) -> impl Iterator<Item = (&Package, &FileViewDecl)> {
    AppState::get(cx)
        .plugins
        .installed_packages
        .iter()
        .filter(|pkg| pkg.enabled && pkg.has_native_ui())
        .flat_map(|pkg| {
            let views = pkg.contributes.iter().flat_map(|c| &c.file_views);
            views.map(move |decl| (pkg, decl))
        })
}

/// The package, its version and the declaration of file view `id`.
pub fn find_file_view(id: &str, cx: &App) -> Option<(String, String, FileViewDecl)> {
    declared_file_views(cx)
        .find(|(_, decl)| decl.id == id)
        .map(|(pkg, decl)| (pkg.id.clone(), pkg.version.clone(), decl.clone()))
}

/// Routes a `plugin:file-view-update` to the pane that shows the view.
pub fn deliver_file_view_update(update: FileViewUpdate, cx: &mut App) {
    let pane = AppState::get(cx)
        .plugins
        .file_views
        .get(&update.session_id)
        .and_then(WeakEntity::upgrade);
    if let Some(pane) = pane {
        pane.update(cx, |pane, cx| pane.apply_file_view_update(update, cx));
    }
}

/// Routes a `"plugin:ui-update"` push to its live `PluginSurfaceView` session.
pub fn deliver_ui_update(update: UiPushUpdate, cx: &mut App) {
    let weak = AppState::get(cx)
        .plugins
        .active_surfaces
        .get(&update.session_id)
        .cloned();
    let Some(weak) = weak else {
        return;
    };
    let Some(entity) = weak.upgrade() else {
        cx.global_mut::<AppState>()
            .plugins
            .active_surfaces
            .remove(&update.session_id);
        return;
    };
    let mut delivered = false;
    for handle in cx.windows() {
        let update_clone = update.clone();
        let entity = entity.clone();
        let _ = handle.update(cx, |_, window, cx| {
            if !delivered {
                delivered = true;
                entity.update(cx, |view, cx| view.apply_push(update_clone, window, cx));
            }
        });
        if delivered {
            break;
        }
    }
}

/// What finds the Plugins link in Settings beyond its own terms: every
/// built-in's name and description, and the Plugins dialog's settings
/// sections' titles, labels and help (`SettingsDialog.svelte`'s Plugins
/// `sectionVisible`).
pub fn settings_terms() -> &'static [&'static str] {
    static TERMS: std::sync::LazyLock<Vec<&'static str>> = std::sync::LazyLock::new(|| {
        use crate::ui::plugin_keys::{RENAME_COUNT, RENAME_INLINE};
        let mut terms: Vec<&'static str> = built_ins()
            .into_iter()
            .flat_map(|p| [p.name, p.description])
            .collect();
        for (_, title, label, help) in crate::ui::plugin_keys::KEY_ROWS {
            terms.extend([title, label, help]);
        }
        terms.extend([
            RENAME_COUNT.0,
            RENAME_COUNT.1,
            RENAME_INLINE.0,
            RENAME_INLINE.1,
        ]);
        terms
    });
    TERMS.as_slice()
}

/// Whether built-in `id` is on: the user's choice (`pluginsEnabled` in
/// `settings.json`, shared with the WebView), else its default.
pub fn is_enabled(plugin: &BuiltIn, cx: &App) -> bool {
    AppState::get(cx)
        .settings
        .plugins_enabled
        .get(plugin.id)
        .copied()
        .unwrap_or(plugin.enabled_by_default)
}

/// Activates every enabled built-in (startup), after moving the choices
/// this shell once kept in its own state file to `settings.json`.
pub fn start(cx: &mut App) {
    migrate_store_choices(cx);
    apply_enabled(cx);
}

/// Earlier builds kept the switches in `gpui-state.json` (`plugins`). They
/// move to `pluginsEnabled` once, a value already there winning; the old
/// copy is dropped only when `settings.json` took them.
fn migrate_store_choices(cx: &mut App) {
    let legacy = AppState::get(cx).store.plugins.clone();
    if legacy.is_empty() {
        return;
    }
    AppState::update_settings(cx, |s| {
        for (id, on) in &legacy {
            s.plugins_enabled.entry(id.clone()).or_insert(*on);
        }
    });
    if AppState::get(cx).settings_error.is_none() {
        AppState::update_store(cx, |s| s.plugins.clear());
    }
}

/// Activates the enabled built-ins that are not running and disposes the
/// disabled ones that are: at start, and when `settings.json` changes
/// (the WebView switched one, a hand edit, Reset All).
pub fn apply_enabled(cx: &mut App) {
    let mut changed = false;
    for (position, plugin) in built_ins().into_iter().enumerate() {
        let running = AppState::get(cx)
            .plugins
            .registry
            .owner(plugin.id)
            .is_some();
        match (is_enabled(&plugin, cx), running) {
            (true, false) => activate(&plugin, position, cx),
            (false, true) => deactivate(&plugin, cx),
            _ => continue,
        }
        changed = true;
    }
    if changed {
        cx.refresh_windows();
    }
}

fn activate(plugin: &BuiltIn, position: usize, cx: &mut App) {
    deactivate(plugin, cx);
    let registry = &mut cx.global_mut::<AppState>().plugins.registry;
    registry.add_owner(Owner {
        id: plugin.id.into(),
        name: plugin.name.into(),
        position: position as u32,
    });
    (plugin.activate)(registry, plugin.id);
    if plugin.id == "ai-organize" {
        seed_ai_organize_key(cx);
    }
    if let Some(runtime) = plugin.runtime {
        (runtime.started)(cx);
    }
}

/// Disposes everything `plugin` registered and stops its live state.
fn deactivate(plugin: &BuiltIn, cx: &mut App) {
    let registry = &mut cx.global_mut::<AppState>().plugins.registry;
    let running = registry.owner(plugin.id).is_some();
    registry.dispose(plugin.id);
    if let Some(runtime) = plugin.runtime.filter(|_| running) {
        (runtime.stopped)(cx);
    }
}

/// AI Organize's activation seeds its Gemini key from AI Rename's
/// (`seedApiKeyFromAiRename`), off the UI thread; a failure only logs.
fn seed_ai_organize_key(cx: &mut App) {
    let seed = AppState::get(cx).plugin_keys.seed_ai_organize_key();
    cx.background_executor()
        .spawn(async move {
            if let Err(e) = seed.await {
                log::warn!("AI Organize's key was not seeded from AI Rename's: {e}");
            }
        })
        .detach();
}

/// Switches built-in `id` on or off, persists the choice and applies it at
/// once in every window. Repeated calls converge on the last request.
pub fn set_enabled(id: &str, enabled: bool, cx: &mut App) {
    let Some((position, plugin)) = built_ins()
        .into_iter()
        .enumerate()
        .find(|(_, p)| p.id == id)
    else {
        return;
    };
    AppState::update_settings(cx, |s| {
        s.plugins_enabled.insert(id.into(), enabled);
    });
    if enabled {
        activate(&plugin, position, cx);
    } else {
        deactivate(&plugin, cx);
    }
    cx.refresh_windows();
}

/// Runs contribution `key`. A failure is reported as a toast naming its
/// plugin and logged; it changes nothing else. Returns whether it ran
/// without failing.
pub fn run(key: &str, invocation: &Invocation, window: &mut Window, cx: &mut App) -> bool {
    let Some((handler, owner)) = AppState::get(cx)
        .plugins
        .registry
        .get(key)
        .map(|c| (c.handler.clone(), c.owner.clone()))
    else {
        return false;
    };
    match handler(invocation, window, cx) {
        Ok(()) => true,
        Err(error) => {
            report_failure(&owner, &error, window, cx);
            false
        }
    }
}

/// Reports a failure of plugin `owner` (also for work its handler started
/// and that failed later).
pub fn report_failure(owner: &str, error: &str, window: &mut Window, cx: &mut App) {
    let name = AppState::get(cx)
        .plugins
        .registry
        .owner(owner)
        .map(|o| o.name.clone())
        .or_else(|| {
            built_ins()
                .into_iter()
                .find(|p| p.id == owner)
                .map(|p| p.name.to_string())
        })
        .unwrap_or_else(|| owner.to_string());
    let message = contributions::failure_message(&name, error);
    log::warn!("plugin {owner} failed: {error}");
    window.dispatch_action(Box::new(ShowToast(ToastKind::Error, message)), cx);
}

/// A palette command contribution.
pub fn command(owner: &str, key: &str, label: &str, handler: Handler) -> Contribution<Handler> {
    Contribution {
        key: key.into(),
        owner: owner.into(),
        label: label.into(),
        kind: Kind::Command {
            category: "Plugins".into(),
            keywords: Vec::new(),
        },
        handler,
    }
}

/// A file-menu action contribution.
pub fn menu_action(
    owner: &str,
    key: &str,
    label: &str,
    group: MenuGroup,
    applies: Applies,
    handler: Handler,
) -> Contribution<Handler> {
    Contribution {
        key: key.into(),
        owner: owner.into(),
        label: label.into(),
        kind: Kind::MenuAction { group, applies },
        handler,
    }
}

/// A Preview-info section contribution: data the host draws, labelled by
/// its heading. It runs nothing, so its handler is a no-op.
pub fn preview_info(
    owner: &str,
    key: &str,
    applies: PreviewFor,
    section: InfoSection,
) -> Contribution<Handler> {
    Contribution {
        key: key.into(),
        owner: owner.into(),
        label: section.heading.clone(),
        kind: Kind::PreviewInfo { applies, section },
        handler: Rc::new(|_, _, _| Ok(())),
    }
}

/// A file-icon contribution: artwork the host draws. It runs nothing, so
/// its handler is a no-op.
pub fn file_icon(owner: &str, key: &str, icon: FileIcon) -> Contribution<Handler> {
    Contribution {
        key: key.into(),
        owner: owner.into(),
        label: key.into(),
        kind: Kind::FileIcon(icon),
        handler: Rc::new(|_, _, _| Ok(())),
    }
}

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

use explorer_platform::installed_plugins::ui_protocol::{
    CommandAction, DialogDecl, EntryKind, ImageEditorToolDecl, MenuGroupDecl, PreviewInfoDecl,
    SelectedEntry, SettingsSectionDecl, UiContext, UiPushUpdate,
};
use gpui_kit::{App, WeakEntity, Window};

use crate::domain::contributions::{
    self, Applies, Contribution, FileIcon, InfoSection, Kind, MenuGroup, Owner, PreviewFor,
    Registry,
};
use crate::domain::toast::ToastKind;
use crate::model::plugins::Package;
use crate::ui::app_state::AppState;
use crate::ui::plugin_surface::PluginSurfaceView;
use crate::ui::workspace::{ShowToast, WorkspaceView};

/// What a contribution runs against: the active pane's folder and
/// selection, in the window that ran it.
#[derive(Clone)]
pub struct Invocation {
    pub folder: String,
    /// `(wire path, is_dir)`, in selection order.
    pub selection: Vec<(String, bool)>,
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

/// The demo plugin's `.demorec` file icon (`src/lib/plugins/demo/index.ts`).
const DEMO_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect x="3" y="5" width="26" height="22" rx="4" fill="#2b5fd9"/><path d="M13 11l9 5-9 5z" fill="#fff"/></svg>"##;

/// The built-in plugins, in the WebView's plugin-list order
/// (`plugins/registry.svelte.ts`).
/// Their list position orders menus (#782).
pub fn built_ins() -> Vec<BuiltIn> {
    vec![
        BuiltIn {
            id: "demo",
            name: "Demo Plugin",
            description: "Reference plugin exercising commands, context menu, settings, and a demo:// virtual folder.",
            enabled_by_default: false,
            activate: activate_demo,
            runtime: None,
        },
        BuiltIn {
            id: "nano-banana",
            name: "Nano Banana",
            description: "AI image editing with Gemini \u{2014} right-click an image to edit it with a text prompt.",
            enabled_by_default: true,
            activate: crate::ui::image_jobs::activate_nano_banana,
            runtime: None,
        },
        BuiltIn {
            id: "ai-rename",
            name: "AI Rename",
            description: "AI-suggested filenames \u{2014} right-click a file and pick a better name, or press Tab in the rename box to accept the inline suggestion. Sends the filename (and, for text files, a short content preview) to Gemini only when you invoke the action.",
            enabled_by_default: true,
            activate: crate::ui::ai::activate_rename,
            runtime: None,
        },
        BuiltIn {
            id: "ai-organize",
            name: "AI Organize",
            description: "AI-suggested destinations \u{2014} right-click a file and pick where it belongs. Sends the filename, candidate folder paths (and, for text files, a short content preview) to Gemini only when you invoke the action.",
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
        BuiltIn {
            id: "theme-from-image",
            name: "Theme from Image",
            description: "Generate an app theme from any image's dominant colors",
            enabled_by_default: true,
            activate: activate_theme_from_image,
            runtime: None,
        },
        BuiltIn {
            id: "upscale",
            name: "Upscale",
            description: "AI image upscaling with SeedVR2 on fal.ai \u{2014} right-click an image to increase its resolution.",
            enabled_by_default: true,
            activate: crate::ui::image_jobs::activate_upscale,
            runtime: None,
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
                key: format!("pkg:{}:menu:{}", pkg.id, item.id),
                owner: owner_id.clone(),
                label: item.label.clone(),
                kind: Kind::MenuAction {
                    group,
                    applies: Applies::Predicate(item.when.clone()),
                },
                handler,
            });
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
    UiContext {
        directory: (!inv.folder.is_empty()).then(|| inv.folder.clone()),
        selection: inv
            .selection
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
            .collect(),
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

fn toast(window: &mut Window, cx: &mut App, message: String) {
    window.dispatch_action(Box::new(ShowToast(ToastKind::Info, message)), cx);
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

/// The demo plugin (`src/lib/plugins/demo`): a command, a context-menu
/// item and a Preview-info section (`DemoPreviewInfo.svelte`, shaped like a
/// provenance section), the smallest proof that contributions come and go
/// with their plugin.
fn activate_demo(r: &mut Registry<Handler>, owner: &str) {
    let hello: Handler = Rc::new(|_, window, cx| {
        toast(window, cx, "Hello from the demo plugin".into());
        Ok(())
    });
    let greet: Handler = Rc::new(|inv, window, cx| {
        let names: Vec<String> = inv
            .selection
            .iter()
            .map(|(p, _)| crate::domain::wire::display(crate::domain::paths::basename(p)))
            .collect();
        if names.is_empty() {
            return Err("Select something to greet first".into());
        }
        toast(window, cx, format!("Demo greets: {}", names.join(", ")));
        Ok(())
    });
    let _ = r.register(command(owner, "plugin.demo.hello", "Demo: Hello", hello));
    // `ctx.workspace.navigate("demo://")`: the active pane lists the
    // plugin's fixed tree.
    let open: Handler = Rc::new(|inv, _, cx| {
        let ws = inv.workspace.upgrade().ok_or("The window is gone")?;
        ws.update(cx, |ws, cx| {
            ws.navigate_active(crate::domain::virtual_folder::DEMO_ROOT, cx)
        });
        Ok(())
    });
    let _ = r.register(command(
        owner,
        "plugin.demo.open",
        "Demo: Open Virtual Folder",
        open,
    ));
    let _ = r.register(command(
        owner,
        "plugin.demo.greet",
        "Demo: Greet Selection",
        greet.clone(),
    ));
    let _ = r.register(menu_action(
        owner,
        "plugin.demo.greet-menu",
        "Demo: Greet Selection",
        MenuGroup::Plugin,
        Applies::AnySelection,
        greet,
    ));
    // `when: subject.kind === "target" || subject.entry.kind === "file"`:
    // the shell has no Preview targets, so files.
    let _ = r.register(preview_info(
        owner,
        "demo.info",
        PreviewFor::Files,
        InfoSection {
            heading: "Demo".into(),
            paragraphs: vec![
                "Demo info: {name}".into(),
                "Replace the settings and the people with a calm lakeside scene at dusk, keeping the original framing.".into(),
            ],
            rows: [
                ("Operation", "Demo render"),
                ("Resolution", "2K"),
                ("Aspect ratio", "Keep the same"),
            ]
            .map(|(label, value)| (label.into(), value.into()))
            .into(),
        },
    ));
    // Its `.demorec` recordings' icon and Type text (#1523).
    if let Ok(icon) = FileIcon::new(
        "demo.recording",
        &["demorec"],
        DEMO_ICON,
        Some("Demo recording"),
    ) {
        let _ = r.register(file_icon(owner, "demo.recording", icon));
    }
    // Its recordings' Matchup and Map columns (`registerDetailColumns`).
    use crate::domain::virtual_folder::{recording, RECORDING_EXTENSION};
    let names = ["final-game.demorec", "practice.demorec"];
    for (key, label, width, pick) in [("matchup", "Matchup", 90.0, 0), ("map", "Map", 160.0, 1)] {
        let cells = names
            .iter()
            .filter_map(|n| {
                let (matchup, map, _) = recording(n)?;
                Some((n.to_string(), [matchup, map][pick].to_string()))
            })
            .collect();
        let lengths = names
            .iter()
            .filter_map(|n| Some((n.to_string(), recording(n)?.2)))
            .collect();
        let _ = r.register(Contribution {
            key: format!("demo.recording-header:{key}"),
            owner: owner.into(),
            label: label.into(),
            kind: Kind::Column {
                width,
                fixed: Some(contributions::FixedCells {
                    extension: RECORDING_EXTENSION.into(),
                    cells,
                    lengths,
                }),
            },
            handler: Rc::new(|_, _, _| Ok(())),
        });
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

/// Theme from Image plugin (`src/lib/plugins/theme-from-image/index.ts`, #203,
/// #791, #992): extracts dominant colors through
/// `explorer_platform::palette::extract_palette`, generates a WCAG AA theme
/// stylesheet via `domain::theme_from_palette`, writes it to `<config>/themes/`,
/// reloads the theme catalog, and applies it.
fn activate_theme_from_image(r: &mut Registry<Handler>, owner: &str) {
    let owner_id = owner.to_string();
    let create_owner = owner_id.clone();
    let create: Handler = Rc::new(move |inv, window, cx| {
        let Some((path, false)) = inv.selection.first() else {
            return Err("Select an image first".into());
        };
        if inv.selection.len() != 1 {
            return Err("Select a single image".into());
        }
        start_theme_from_image(path.clone(), create_owner.clone(), window, cx);
        Ok(())
    });

    let wall_owner = owner_id;
    let from_wallpaper: Handler = Rc::new(move |_, window, cx| {
        let wallpaper = AppState::get(cx).settings.background_image.clone();
        if wallpaper.trim().is_empty() {
            toast(
                window,
                cx,
                "No wallpaper set \u{2014} choose a background image in Settings first".into(),
            );
            return Ok(());
        }
        start_theme_from_image(wallpaper, wall_owner.clone(), window, cx);
        Ok(())
    });

    let _ = r.register(menu_action(
        owner,
        "theme-from-image.create",
        "Create Theme from Image",
        MenuGroup::Ai,
        Applies::OneImage,
        create,
    ));
    let _ = r.register(command(
        owner,
        "theme-from-image.fromWallpaper",
        "Create Theme from Wallpaper",
        from_wallpaper,
    ));
}

fn start_theme_from_image(image_path: String, owner: String, window: &mut Window, cx: &mut App) {
    let blocking = AppState::get(cx).blocking;
    let themes_dir = AppState::get(cx).themes_dir.clone();
    let name = crate::domain::wire::display(crate::domain::paths::basename(&image_path));
    let id = crate::domain::theme_from_palette::theme_id_from_name(&name);
    let display_name = match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_string(),
        _ => name.clone(),
    };
    let task = blocking.spawn(cx.background_executor(), move || {
        let colors = futures::executor::block_on(crate::model::platform::spawn(
            explorer_platform::palette::extract_palette(image_path, 6),
        ))
        .map_err(|e| e.to_string())?;
        let Some(theme) =
            crate::domain::theme_from_palette::build_theme(&colors, &id, &display_name)
        else {
            return Ok(None);
        };
        if let Some(dir) = themes_dir {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            // The platform's whole-file writer, as the WebView's
            // `write_theme_file`: a theme watcher never reads half a file.
            explorer_platform::config::write_atomic_at(
                &dir.join(format!("{}.css", theme.id)),
                theme.css.as_bytes(),
            )
            .map_err(|e| e.to_string())?;
        }
        Ok::<_, String>(Some(theme))
    });
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| match result {
                Err(error) => report_failure(&owner, &error, window, cx),
                Ok(None) => {
                    window.dispatch_action(
                        Box::new(ShowToast(
                            ToastKind::Error,
                            "Could not derive a palette from this image".into(),
                        )),
                        cx,
                    );
                }
                Ok(Some(theme)) => {
                    let id = theme.id.clone();
                    let label = theme.name.clone();
                    let state = cx.global_mut::<AppState>();
                    if state.themes_dir.is_some() {
                        state.load_user_themes_now();
                    } else {
                        state.themes = crate::domain::theme::ThemeCatalog::new(&[(
                            format!("{id}.css"),
                            theme.css,
                        )]);
                    }
                    state.themes_revision += 1;
                    AppState::update_settings(cx, |s| s.theme = id.clone());
                    let settings = AppState::get(cx).settings.clone();
                    crate::ui::theme::apply_settings(&settings, window, cx);
                    cx.refresh_windows();
                    toast(window, cx, format!("Theme \"{label}\" created and applied"));
                }
            });
        })
        .detach();
}

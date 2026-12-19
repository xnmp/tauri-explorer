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

use std::rc::Rc;

use gpui_kit::{App, WeakEntity, Window};

use crate::domain::contributions::{
    self, Applies, Contribution, FileIcon, InfoSection, Kind, MenuGroup, Owner, PreviewFor,
    Registry,
};
use crate::domain::toast::ToastKind;
use crate::ui::app_state::AppState;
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

/// Each built-in's manifest (`src/lib/plugins/<id>/index.ts`): the shell
/// shows the plugin's own `description`, read from it (`PX3-N1`).
pub mod manifest {
    pub const DEMO: &str = include_str!("../../../../../src/lib/plugins/demo/index.ts");
    pub const NANO_BANANA: &str =
        include_str!("../../../../../src/lib/plugins/nano-banana/index.ts");
    pub const AI_RENAME: &str = include_str!("../../../../../src/lib/plugins/ai-rename/index.ts");
    pub const AI_ORGANIZE: &str =
        include_str!("../../../../../src/lib/plugins/ai-organize/index.ts");
    pub const AI_COLUMNS: &str = include_str!("../../../../../src/lib/plugins/ai-columns/index.ts");
    pub const THEME_FROM_IMAGE: &str =
        include_str!("../../../../../src/lib/plugins/theme-from-image/index.ts");
    pub const UPSCALE: &str = include_str!("../../../../../src/lib/plugins/upscale/index.ts");
}

/// A manifest's top-level `description` (empty when it cannot be read as
/// one plain literal; `tests/ui_plugins_dialog.rs` holds each to the
/// WebView's words).
fn described(source: &'static str) -> &'static str {
    contributions::manifest_field(source, "", "description").unwrap_or_default()
}

/// The built-in plugins, in the WebView's plugin-list order
/// (`plugins/registry.svelte.ts`).
/// Their list position orders menus (#782).
pub fn built_ins() -> Vec<BuiltIn> {
    vec![
        BuiltIn {
            id: "demo",
            name: "Demo Plugin",
            description: described(manifest::DEMO),
            enabled_by_default: false,
            activate: activate_demo,
            runtime: None,
        },
        BuiltIn {
            id: "nano-banana",
            name: "Nano Banana",
            description: described(manifest::NANO_BANANA),
            enabled_by_default: true,
            activate: crate::ui::image_jobs::activate_nano_banana,
            runtime: None,
        },
        BuiltIn {
            id: "ai-rename",
            name: "AI Rename",
            description: described(manifest::AI_RENAME),
            enabled_by_default: true,
            activate: crate::ui::ai::activate_rename,
            runtime: None,
        },
        BuiltIn {
            id: "ai-organize",
            name: "AI Organize",
            description: described(manifest::AI_ORGANIZE),
            enabled_by_default: true,
            activate: crate::ui::ai::activate_organize,
            runtime: None,
        },
        BuiltIn {
            id: "ai-columns",
            name: "AI Columns",
            description: described(manifest::AI_COLUMNS),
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
            description: described(manifest::THEME_FROM_IMAGE),
            enabled_by_default: true,
            activate: activate_theme_from_image,
            runtime: None,
        },
        BuiltIn {
            id: "upscale",
            name: "Upscale",
            description: described(manifest::UPSCALE),
            enabled_by_default: true,
            activate: crate::ui::image_jobs::activate_upscale,
            runtime: None,
        },
    ]
}

/// The plugin host: the registry and which plugins are active.
#[derive(Default)]
pub struct Host {
    pub registry: Registry<Handler>,
}

impl Host {
    pub fn revision(&self) -> u64 {
        self.registry.revision()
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

/// What finds the Plugins link in Settings beyond its own terms: every
/// built-in's name and description, and the Plugins dialog's settings
/// sections' titles, labels and help (`SettingsDialog.svelte`'s Plugins
/// `sectionVisible`).
pub fn settings_terms() -> &'static [&'static str] {
    static TERMS: std::sync::LazyLock<Vec<&'static str>> = std::sync::LazyLock::new(|| {
        use crate::ui::plugin_keys::{rename_count, rename_inline};
        let mut terms: Vec<&'static str> = built_ins()
            .into_iter()
            .flat_map(|p| [p.name, p.description])
            .collect();
        for (_, title, label, help) in crate::ui::plugin_keys::KEY_ROWS {
            terms.extend([title, label, help]);
        }
        terms.extend([
            rename_count().0,
            rename_count().1,
            rename_inline().0,
            rename_inline().1,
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
    // Its `.demorec` recordings' icon and Type text (#1523), drawn from
    // the plugin's own `DEMO_ICON` markup.
    let at = "registerFileIcon";
    let icon = contributions::manifest_template(manifest::DEMO, "DEMO_ICON").and_then(|svg| {
        FileIcon::new(
            "demo.recording",
            &["demorec"],
            svg,
            contributions::manifest_field(manifest::DEMO, at, "typeName"),
        )
        .ok()
    });
    if let Some(icon) = icon {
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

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

use crate::domain::contributions::{self, Applies, Contribution, Kind, MenuGroup, Owner, Registry};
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
}

/// The built-in plugins, in the WebView's plugin-list order
/// (`plugins/registry.svelte.ts`) minus those not ported (AI Columns,
/// Theme from Image). Their list position orders menus (#782).
pub fn built_ins() -> Vec<BuiltIn> {
    vec![
        BuiltIn {
            id: "demo",
            name: "Demo Plugin",
            description: "Shows how plugins add commands and context-menu items.",
            enabled_by_default: false,
            activate: activate_demo,
        },
        BuiltIn {
            id: "nano-banana",
            name: "Nano Banana",
            description:
                "AI image editing with Gemini — right-click an image to edit it with a text prompt.",
            enabled_by_default: true,
            activate: crate::ui::image_jobs::activate_nano_banana,
        },
        BuiltIn {
            id: "ai-rename",
            name: "AI Rename",
            description: "Suggests file names with the default language model.",
            enabled_by_default: true,
            activate: crate::ui::ai::activate_rename,
        },
        BuiltIn {
            id: "ai-organize",
            name: "AI Organize",
            description:
                "Suggests a destination folder for a file with the default language model.",
            enabled_by_default: true,
            activate: crate::ui::ai::activate_organize,
        },
        BuiltIn {
            id: "upscale",
            name: "Upscale",
            description: "AI image upscaling with SeedVR2 on fal.ai — right-click an image to increase its resolution.",
            enabled_by_default: true,
            activate: crate::ui::image_jobs::activate_upscale,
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

/// Whether built-in `id` is on: the user's choice, else its default.
pub fn is_enabled(plugin: &BuiltIn, cx: &App) -> bool {
    AppState::get(cx)
        .store
        .plugins
        .get(plugin.id)
        .copied()
        .unwrap_or(plugin.enabled_by_default)
}

/// Activates every enabled built-in (startup).
pub fn start(cx: &mut App) {
    for (position, plugin) in built_ins().into_iter().enumerate() {
        if is_enabled(&plugin, cx) {
            activate(&plugin, position, cx);
        }
    }
}

fn activate(plugin: &BuiltIn, position: usize, cx: &mut App) {
    let registry = &mut cx.global_mut::<AppState>().plugins.registry;
    registry.dispose(plugin.id);
    registry.add_owner(Owner {
        id: plugin.id.into(),
        name: plugin.name.into(),
        position: position as u32,
    });
    (plugin.activate)(registry, plugin.id);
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
    AppState::update_store(cx, |s| {
        if enabled == plugin.enabled_by_default {
            s.plugins.remove(id);
        } else {
            s.plugins.insert(id.into(), enabled);
        }
    });
    if enabled {
        activate(&plugin, position, cx);
    } else {
        cx.global_mut::<AppState>().plugins.registry.dispose(id);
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

/// The demo plugin (`src/lib/plugins/demo`): a command and a context-menu
/// item, the smallest proof that contributions come and go with their
/// plugin.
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
}

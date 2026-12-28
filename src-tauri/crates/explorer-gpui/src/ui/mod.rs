//! GPUI views. Everything stateful worth testing lives in `model`; these
//! modules render it and translate input into model calls.

pub mod a11y_probe;
pub mod about;
pub mod actions;
pub mod ai;
pub mod app_icon;
pub mod app_state;
pub mod avatars;
pub mod backdrop;
pub mod bevel;
pub mod button;
pub mod cheatsheet;
pub mod clip;
pub mod clipboard;
pub mod content_search;
pub mod dialogs;
pub mod drives;
pub mod field;
pub mod file_actions;
pub mod frac_rows;
pub mod git_graph;
pub mod git_network;
pub mod git_pr;
pub mod icons;
pub mod image_editor;
pub mod jobs;
pub mod jobs_panel;
pub mod keybindings;
pub mod keyed;
pub mod layout;
pub mod markdown;
pub mod menus;
pub mod modal;
pub mod motion;
pub mod mutations;
pub mod open_with;
pub mod opened;
pub mod option_picker;
pub mod pane;
mod pane_grip;
mod pane_title;
pub mod picker;
pub mod plugin_columns;
pub mod plugin_keys;
pub mod plugin_surface;
pub mod plugins;
pub mod plugins_dialog;
#[cfg(target_os = "linux")]
pub mod portal;
pub mod preview;
pub mod recovery;
pub mod report;
pub mod resolutions;
pub mod scm;
pub mod scrollbar;
pub mod settings;
pub mod sidebar;
pub mod slider;
pub mod spinner;
pub mod tab_keys;
pub mod tab_search;
pub mod terminal;
pub mod theme;
pub mod theme_picker;
pub mod thumbnails;
pub mod tooltip;
pub mod translucency;
pub mod watch_slot;
pub mod window_chrome;
pub mod workspace;
pub mod workspaces_dialog;

use gpui_kit::*;

use crate::domain::titlebar::WindowOs;
use crate::domain::window_session::SavedFrame;
use crate::model::workspace::Leaving;
use crate::ui::app_state::AppState;
use crate::ui::workspace::WorkspaceView;

/// Registers globals, theme and key bindings. Call once per app before
/// opening a window (tests call it too).
pub fn init(store: AppState, cx: &mut App) {
    gpui_kit::init(cx);
    // The page's text fields never keep Tab: a `<textarea>` (the commit
    // box, the report body) lets Tab and Shift+Tab move focus on, as a
    // single-line field already does here. Unbinding the kit's indent keys
    // leaves Tab to the window's order (`Root`).
    cx.bind_keys([
        // GTK's `popup-menu` signal, which WebKitGTK turns into the
        // keyboard `contextmenu` event, is Shift+F10 (the kit's binding)
        // and the Menu key.
        KeyBinding::new("menu", gpui_kit::component::menu::ShowContextMenu, None),
        KeyBinding::new("tab", Unbind("input::IndentInline".into()), Some("Input")),
        KeyBinding::new(
            "shift-tab",
            Unbind("input::OutdentInline".into()),
            Some("Input"),
        ),
    ]);
    // `:focus-visible` modality (`domain::focus_ring`): every key press,
    // shortcuts included. An interceptor runs before any handler can
    // consume the key; `capture_key_down` never sees a key a binding took.
    cx.intercept_keystrokes(|_, window, cx| {
        let client = window.window_handle().window_id().as_u64();
        pane::FocusRing::apply(
            client,
            crate::domain::focus_ring::RowFocusRing::key_press,
            cx,
        )
    })
    .detach();
    // Keys the window resolves before any binding, in one interceptor so
    // one Escape does one thing (an interceptor, since GPUI runs bindings
    // before key listeners):
    // - Escape during a drag cancels it, whatever holds focus
    //   (`folder-peek-spring-load.spec.ts`: its springs close and the
    //   release moves nothing);
    // - otherwise the window's surface keys (`domain::window_keys`,
    //   `resolveWindowKey`), ahead of every command and its `when`.
    cx.intercept_keystrokes(|ev, window, cx| {
        if ev.keystroke.key == "escape" && mutations::cancel_drag(window, cx) {
            cx.stop_propagation();
            return;
        }
        let Some(ws) = workspace_of(window.window_handle(), cx) else {
            return;
        };
        if ws.update(cx, |ws, cx| ws.surface_key(&ev.keystroke, window, cx)) {
            cx.stop_propagation();
        }
    })
    .detach();
    theme::load_fonts(cx);
    // `-webkit-font-smoothing: antialiased`: greyscale glyphs everywhere,
    // not the platform's subpixel (ClearType-style) default.
    cx.set_text_rendering_mode(gpui_kit::TextRenderingMode::Grayscale);
    // `system` resolves against a window once one opens.
    let mut store = store;
    store.load_user_themes_now();
    store.load_user_layouts_now();
    let def = store.themes.resolve(&store.settings.theme, false).clone();
    let tokens = store
        .themes
        .tokens_for(&def.id, false, store.settings.premium_theme);
    let zoom = store.settings.zoom_level as f32;
    cx.set_global(store);
    cx.set_global(layout::ActiveLayout::default());
    theme::apply(tokens, &def.id, zoom, cx);
    // Ahead of the command bindings, where `actions::rebind` keeps it, so
    // a user's own binding on Tab still wins after a rebind as at startup.
    tab_keys::bind(cx);
    pane::bind(cx);
    actions::bind(cx);
    open_with::bind(cx);
    image_editor::bind(cx);
    watch_settings(cx);
    drain_runtime_changes(cx);
    recovery::start(cx);
    plugins::start(cx);
    plugins::refresh_installed_packages(cx);
    drain_plugin_events(cx);
    // Before GPUI releases the windows on quit: they are not being closed
    // by the user (`AppState::window_closed`).
    cx.on_app_quit(|cx| {
        AppState::app_quitting(cx);
        async {}
    })
    .detach();
}

/// The plugin host's events (`installed_plugins::PluginHost`): a package
/// change lists the packages again in every open Plugins dialog.
fn drain_plugin_events(cx: &mut App) {
    use explorer_platform::installed_plugins::file_view;
    use futures::StreamExt as _;
    let Some(mut events) = cx.global_mut::<AppState>().plugin_events.take() else {
        return;
    };
    cx.spawn(async move |cx| {
        while let Some((event, payload)) = events.next().await {
            if event == "plugins:changed" {
                cx.update(|cx| {
                    cx.global_mut::<AppState>().packages_revision += 1;
                    plugins::refresh_installed_packages(cx);
                });
            } else if event == "plugin-jobs:changed" {
                cx.update(|cx| jobs::package_event(&payload, cx));
            } else if event == "plugin:ui-update" {
                if let Ok(update) = serde_json::from_value::<
                    explorer_platform::installed_plugins::ui_protocol::UiPushUpdate,
                >(payload)
                {
                    cx.update(|cx| plugins::deliver_ui_update(update, cx));
                }
            } else if event == "trace:changed" {
                cx.update(|cx| cx.global_mut::<AppState>().provenance_revision += 1);
            } else if event == file_view::UPDATE {
                match serde_json::from_value(payload) {
                    Ok(update) => cx.update(|cx| plugins::deliver_file_view_update(update, cx)),
                    Err(e) => log::warn!("malformed plugin file view update: {e}"),
                }
            }
        }
    })
    .detach();
}

/// The recovery runtime's directory-change port (`model::mutations::runtime`)
/// reports, from its workers, the listings a completed effect changed; every
/// view showing one re-reads it.
fn drain_runtime_changes(cx: &mut App) {
    use futures::StreamExt as _;
    let Some(mut changes) = cx.global_mut::<AppState>().runtime_changes.take() else {
        return;
    };
    cx.spawn(async move |cx| {
        while let Some(dirs) = changes.next().await {
            cx.update(|cx| mutations::publish(dirs, cx));
        }
    })
    .detach();
}

/// Config autoreload (ADR 0004): `settings.json` edited by hand, by a
/// dotfile manager through a symlink, or by the WebView shell is adopted
/// live. The platform's config watcher (`model::config_watch`) owns the
/// watch, its symlink targets and their retargets; this loop only maps the
/// names it settles to reloads ([`config_watch::reload_for`]) and coalesces
/// a burst (write + rename) into one read.
fn watch_settings(cx: &mut App) {
    use crate::model::config_watch::{self, Reload};
    use futures::StreamExt as _;
    let Some(dir) = AppState::get(cx).settings_dir() else {
        return;
    };
    // Registered off the UI thread (PV-a2-W1): creating and watching a
    // config folder on a hung mount must not hold the first frame.
    let pending = AppState::get(cx).config_watcher.registration(&dir);
    let registration = AppState::spawn_registration(cx, pending);
    cx.spawn(async move |cx| {
        let Some((_guard, mut changes)) = registration.await else {
            return;
        };
        // Settings, themes, layouts, folder views, hidden entries and
        // keybindings were read for the first frame, before the watch: they
        // are read again, for an edit made while it registered.
        cx.update(|cx| {
            AppState::reload_settings(cx);
            AppState::reload_user_themes(cx);
            AppState::reload_user_layouts(cx);
            AppState::reload_folder_views(cx);
            AppState::reload_manual_hidden(cx);
            AppState::reload_keybindings(cx);
        });
        while let Some(name) = changes.next().await {
            let mut kinds = vec![config_watch::reload_for(&name)];
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            while let Ok(name) = changes.try_recv() {
                kinds.push(config_watch::reload_for(&name));
            }
            if kinds.contains(&Reload::Settings) {
                cx.update(AppState::reload_settings);
            }
            if kinds.contains(&Reload::Themes) {
                cx.update(AppState::reload_user_themes);
            }
            if kinds.contains(&Reload::Layouts) {
                cx.update(AppState::reload_user_layouts);
            }
            if kinds.contains(&Reload::FolderViews) {
                cx.update(AppState::reload_folder_views);
            }
            if kinds.contains(&Reload::ManualHidden) {
                cx.update(AppState::reload_manual_hidden);
            }
            if kinds.contains(&Reload::Keybindings) {
                cx.update(AppState::reload_keybindings);
            }
        }
    })
    .detach();
}

/// Redraws `window` once the frame being drawn ends (`PS-35d`). A
/// measurement taken in prepaint or paint that changes what render reads
/// asks for the next frame this way: `Window::refresh` is ignored while a
/// frame draws.
pub fn redraw_after_frame(window: &Window) {
    window.on_next_frame(|window, _| window.refresh());
}

/// The options every explorer window is built with. As in the WebView
/// (`src-tauri/src/lib.rs` creates its window with
/// `.decorations(cfg!(target_os = "macos"))`), Linux and Windows get no OS
/// title bar: the app draws its own title row with the tabs and window
/// controls (`WorkspaceView::render_title_bar`), and gpui-component's `Root`
/// draws the client-side frame (10px radius, 1px stroke, resize edges) when
/// the compositor grants client decorations. The title row draws minimise,
/// maximise and close whatever the decoration mode (`ui/window_chrome.rs`),
/// as the WebView always does off macOS: tiling compositors that grant
/// server-side decorations draw no title bar of their own. macOS keeps its
/// native title bar and traffic lights; with the integrated title bar it
/// hides the title and lays the lights over the app's title row
/// (`titleBarStyle: "overlay"`, `hiddenTitle`, the lights where macOS puts
/// them, as Tauri leaves them).
///
/// Whether a click came from the pointer (or a tap). GPUI also clicks a
/// focused element on an Enter or Space release; a button that takes its
/// keys through `domain::button_keys`, as a `<button>` does, ignores those,
/// or Enter would press it twice and Space before its release.
pub fn pointer_click(e: &ClickEvent) -> bool {
    !matches!(e, ClickEvent::Keyboard(_))
}

/// Each frame's focus for a keyed button set (`ButtonKeys::focus`), called
/// from its owner's render: an armed Space is dropped when its button lost
/// focus or the window went inactive (the release goes elsewhere; GPUI
/// redraws on either). `focused` says whether a button holds focus.
pub fn button_focus<T: PartialEq>(
    keys: crate::domain::button_keys::ButtonKeys<T>,
    window: &Window,
    focused: impl FnOnce(&T) -> bool,
) -> crate::domain::button_keys::ButtonKeys<T> {
    keys.activation(window.is_window_active()).focus(focused)
}

/// The window's material is fixed here, from the platform's material and
/// the setting now (#1757): a window keeps the material it was built with.
pub fn window_options(cx: &App) -> WindowOptions {
    let state = AppState::get(cx);
    let base = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1200.), px(800.)),
            cx,
        ))),
        window_min_size: Some(size(px(480.), px(320.))),
        app_id: Some("tauri-explorer".into()),
        window_background: translucency::background(
            state.platform_material,
            state.settings.translucency,
        ),
        ..Default::default()
    };
    if state.window_os.is_mac() {
        let integrated = crate::domain::titlebar::integrated_title_bar(
            state.window_os,
            state.settings.integrated_title_bar,
        );
        return WindowOptions {
            titlebar: Some(TitlebarOptions {
                // GPUI hides a transparent title bar's title text itself.
                title: Some("Tauri Explorer".into()),
                appears_transparent: integrated,
                traffic_light_position: None,
            }),
            // The integrated row draws itself and moves the window with
            // `start_window_move` (`window_chrome::title_row`), so AppKit
            // must not also drag or delay clicks there
            // (`TitleBar::window_options`). The native bar keeps AppKit's.
            app_owns_titlebar_drag: integrated,
            ..base
        };
    }
    let drawn = gpui_kit::component::TitleBar::window_options();
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Tauri Explorer".into()),
            ..gpui_kit::component::TitleBar::title_bar_options()
        }),
        app_owns_titlebar_drag: drawn.app_owns_titlebar_drag,
        window_decorations: Some(WindowDecorations::Client),
        ..base
    }
}

/// How a workspace window opens: its folder, and for a window opened from
/// another one (New Window), that window's view mode and bounds.
#[derive(Clone, Debug, Default)]
pub struct WindowRequest {
    pub path: String,
    /// The opener's view mode (`52d0022ae`); `None` takes the setting.
    pub view: Option<crate::domain::navigation::ViewMode>,
    /// The opener's bounds; the window opens at its size, 30 px down and
    /// right (`b4eaa1212`).
    pub parent: Option<Bounds<Pixels>>,
    /// Explicit origin (e.g. tab tear-off at cursor); overrides `parent` cascade.
    pub origin: Option<Point<Pixels>>,
    /// The bounds and display a restored window had; overrides both.
    pub restored: Option<(WindowBounds, Option<DisplayId>)>,
    /// Focus the address bar with the whole path selected, ready to type
    /// over (`f39b21d6f`, #820). Only windows the user opens ask for it.
    pub focus_address: bool,
    /// Restored multi-tab / multi-pane window layout (cold-start session
    /// restore or closed-window reopen). Child windows leave this `None`
    /// (`A:164`, `0e3484c02`).
    pub restore_window: Option<crate::domain::window_session::SavedWindow>,
    /// The tab or pane torn off into this window.
    pub tab_seed: Option<workspace::Transfer>,
}

/// The workspace of the window `handle`, while it is open.
pub fn workspace_of(handle: AnyWindowHandle, cx: &App) -> Option<Entity<WorkspaceView>> {
    AppState::get(cx)
        .workspace(handle.window_id().as_u64())
        .and_then(|w| w.upgrade())
}

/// Where a window opened from `parent` goes: the same size, offset 30 px
/// to the bottom right (the WebView's `cascadeOffset`).
pub fn cascaded(parent: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds {
        origin: point(parent.origin.x + px(30.), parent.origin.y + px(30.)),
        size: parent.size,
    }
}

/// Where `window` is, to reopen it there (#2296), given the `last` frame it
/// had. Maximized keeps the last ordinary frame as the one to restore to;
/// fullscreen and minimized windows reopen as they were before.
pub fn window_frame(window: &Window, last: Option<&SavedFrame>, cx: &App) -> Option<SavedFrame> {
    let os = AppState::get(cx).window_os;
    let bounds = window.bounds();
    let display = window.display(cx);
    let state = window.window_bounds();
    // Windows parks a minimized window far off every display, and reports a
    // jump to another display before GPUI knows the new one.
    let parked = os == WindowOs::Windows
        && display
            .as_ref()
            .is_some_and(|d| !d.bounds().contains(&bounds.center()));
    if parked || matches!(state, WindowBounds::Fullscreen(_)) {
        return last.cloned();
    }
    let display = display.and_then(|d| Some(d.uuid().ok()?.to_string()));
    let maximized = matches!(state, WindowBounds::Maximized(_));
    if let Some(last) = last.filter(|_| maximized) {
        return Some(SavedFrame {
            maximized,
            display,
            ..last.clone()
        });
    }
    // AppKit opens a window by its content's size, which a native title bar
    // is no part of; the bounds include it.
    let size = if os.is_mac() {
        window.viewport_size()
    } else {
        bounds.size
    };
    Some(SavedFrame {
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        width: size.width.into(),
        height: size.height.into(),
        maximized,
        display,
    })
}

/// How to reopen a window at `frame`: on its display, wholly in view. When
/// that display is gone, centred on the main one at its size. Wayland places
/// windows itself and takes only the size.
fn restored_bounds(frame: SavedFrame, cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let display = frame.display.as_ref().and_then(|saved| {
        cx.displays()
            .into_iter()
            .find(|d| d.uuid().is_ok_and(|id| id.to_string() == *saved))
    });
    let maximized = frame.maximized;
    let bounds = match &display {
        Some(display) => {
            let area = display.visible_bounds();
            let frame = frame.within([
                area.origin.x.into(),
                area.origin.y.into(),
                area.size.width.into(),
                area.size.height.into(),
            ]);
            Bounds {
                origin: point(px(frame.x), px(frame.y)),
                size: size(px(frame.width), px(frame.height)),
            }
        }
        None => Bounds::centered(None, size(px(frame.width), px(frame.height)), cx),
    };
    let bounds = if maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    (bounds, display.map(|d| d.id()))
}

/// Opens the persisted session's windows on cold start (`RM-30`), or a single
/// fresh window when no session is saved. `cli_path` is the launch folder
/// (`model::launch::launch_dir`): the primary window's active pane opens
/// it instead of its saved path, unless it is home or the root.
pub fn open_session_windows(
    cli_path: Option<String>,
    cx: &mut App,
) -> Vec<(AnyWindowHandle, Entity<WorkspaceView>)> {
    let saved = AppState::get(cx).store.session.clone();
    if saved.is_empty() {
        let start = cli_path.unwrap_or_else(|| AppState::get(cx).home.clone());
        return open_workspace_window(
            WindowRequest {
                path: start,
                ..Default::default()
            },
            cx,
        )
        .into_iter()
        .collect();
    }
    let mut opened = Vec::with_capacity(saved.len());
    let mut last_bounds: Option<Bounds<Pixels>> = None;
    for (i, mut win) in saved.into_iter().enumerate() {
        if i == 0 {
            // The launch folder replaces the active pane's saved one, unless
            // it is home or the root (`planWindowLaunch`, `0b18a53d8`).
            let home = AppState::get(cx).home.clone();
            if let Some(path) =
                crate::domain::launch_routing::session_override(cli_path.as_deref(), &home)
            {
                win = win.with_override_path(path);
            }
        }
        let path = win.active_path().to_string();
        let req = WindowRequest {
            path,
            parent: last_bounds,
            restored: win.frame.clone().map(|frame| restored_bounds(frame, cx)),
            restore_window: Some(win),
            ..Default::default()
        };
        if let Some((handle, ws)) = open_workspace_window(req, cx) {
            last_bounds = handle.update(cx, |_, w, _| w.bounds()).ok();
            opened.push((handle, ws));
        }
    }
    opened
}

/// Opens a shell window with `gpui_kit::open_window` and clears the kit
/// root's surface fill. gpui-component's root paints the theme background
/// under the whole window; the workspace paints its own body (rounded the
/// same way), so the root's opaque fill only hid the native material a
/// translucent window was built with (#1757).
pub fn open_window<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> anyhow::Result<(AnyWindowHandle, Entity<V>)> {
    let (handle, view) = gpui_kit::open_window(options, cx, build)?;
    handle.update(cx, |_, window, cx| {
        gpui_kit::base::Root::update(window, cx, |root, _, _| {
            root.style().background = Some(transparent_black().into());
        });
        app_icon::dress(window, cx);
    })?;
    Ok((handle, view))
}

/// Opens a workspace window for `request`.
pub fn open_workspace_window(
    request: WindowRequest,
    cx: &mut App,
) -> Option<(AnyWindowHandle, Entity<WorkspaceView>)> {
    let mut opts = window_options(cx);
    if let Some((bounds, display)) = request.restored {
        opts.window_bounds = Some(bounds);
        opts.display_id = display;
    } else if let Some(parent) = request.parent {
        let mut bounds = cascaded(parent);
        if let Some(origin) = request.origin {
            bounds.origin = origin;
        }
        opts.window_bounds = Some(WindowBounds::Windowed(bounds));
    } else if let Some(origin) = request.origin {
        opts.window_bounds = Some(WindowBounds::Windowed(Bounds {
            origin,
            size: size(px(1200.), px(800.)),
        }));
    }
    match open_window(opts, cx, move |window, cx| {
        cx.new(|cx| WorkspaceView::opened(request, window, cx))
    }) {
        Ok(handle) => Some(handle),
        Err(e) => {
            eprintln!("explorer-gpui: failed to open window: {e}");
            None
        }
    }
}

/// Opens a file picker window for `request` (`FilePicker.svelte`; the
/// WebView's `pick_file` and portal windows: 900x560, centred, over
/// `parent` when given) in its folder, else home. The receiver gets the
/// one answer: the chosen wire paths, or `None` when the picker is
/// cancelled or closed; the answer comes before the window is gone.
/// Refused while eight are open, or when the window cannot open.
pub fn open_file_picker(
    request: crate::domain::file_picker::PickerRequest,
    parent: Option<Bounds<Pixels>>,
    cx: &mut App,
) -> Result<
    (
        futures::channel::oneshot::Receiver<crate::ui::workspace::PickerAnswer>,
        AnyWindowHandle,
    ),
    String,
> {
    // `pick_file`'s `MAX_PENDING_PICKERS`.
    if AppState::get(cx).open_pickers >= 8 {
        return Err("Too many file pickers are open".into());
    }
    let (tx, rx) = futures::channel::oneshot::channel();
    let start = request
        .folder
        .clone()
        .unwrap_or_else(|| AppState::get(cx).home.clone());
    let picker_size = size(px(900.), px(560.));
    let mut opts = window_options(cx);
    opts.window_bounds = Some(WindowBounds::Windowed(match parent {
        Some(parent) => Bounds::centered_at(parent.center(), picker_size),
        None => Bounds::centered(None, picker_size, cx),
    }));
    let (window, _) = open_window(opts, cx, move |window, cx| {
        cx.new(|cx| WorkspaceView::file_picker_window(start, request, tx, window, cx))
    })
    .map_err(|e| format!("The file picker could not open: {e}"))?;
    Ok((rx, window))
}

/// Transfers a tab or pane (`what`) from `source` to the explorer window
/// `target_client` (#2007): the target adopts it as a tab, then the source
/// removes it. Returns `true` iff the target adopted it; otherwise `source`
/// keeps it untouched, a pane in its split. `at` is where it lands in the target's strip (a drop on
/// it), else after its last tab. Admission, adoption and removal run in this one synchronous
/// call on the UI thread, so nothing can interleave between them and the
/// WebView's claim/confirm registry (separate JS contexts) is not needed.
pub fn transfer_tab(
    source: Entity<WorkspaceView>,
    what: impl Into<Leaving>,
    target_client: u64,
    at: Option<usize>,
    source_window: &mut Window,
    cx: &mut App,
) -> bool {
    let to = workspace::Arrival::Tab(at);
    transfer(source, what.into(), target_client, to, source_window, cx)
}

/// [`transfer_tab`], to wherever in the target `to` says: also beside panes of
/// the tab it shows (#2591).
pub(crate) fn transfer(
    source: Entity<WorkspaceView>,
    what: Leaving,
    target_client: u64,
    to: workspace::Arrival,
    source_window: &mut Window,
    cx: &mut App,
) -> bool {
    let source_client = source.read(cx).client_id();
    if source_client == target_client {
        return false;
    }
    let Some(moving) = source.read(cx).capture_leaving(what, cx) else {
        return false;
    };
    let (target_handle, target_ws) = {
        let state = AppState::get(cx);
        let Some(entry) = state.window(target_client) else {
            return false;
        };
        if !entry.visible || !entry.accepts_transfers || entry.closing() {
            return false;
        }
        let Some(ws) = state.workspace(target_client).and_then(|w| w.upgrade()) else {
            return false;
        };
        (entry.handle, ws)
    };
    let adopted = target_handle
        .update(cx, |_, target_window, cx| {
            target_ws.update(cx, |ws, cx| ws.adopt(moving, to, target_window, cx))
        })
        .unwrap_or(false);
    if !adopted {
        return false;
    }
    source.update(cx, |ws, cx| {
        ws.remove_transferred(what, source_window, cx);
    });
    true
}

/// Tears off a tab or pane (`what`) from `source` into a brand-new explorer window
/// (preserving split layouts, view modes, and transient Folder Peek state)
/// and selects the moved path in the new window's address bar.
/// Source removes it ONLY after the new window opens.
pub fn tear_off_tab(
    source: Entity<WorkspaceView>,
    what: impl Into<Leaving>,
    origin: Option<Point<Pixels>>,
    source_window: &mut Window,
    cx: &mut App,
) -> Option<(AnyWindowHandle, Entity<WorkspaceView>)> {
    let what = what.into();
    // A window's only tab is in a window of its own already.
    if matches!(what, Leaving::Tab(_)) && source.read(cx).workspace().tabs().len() <= 1 {
        return None;
    }
    let moving = source.read(cx).capture_leaving(what, cx)?;
    let path = moving.tab.active_path().to_string();
    let parent = Some(source_window.bounds());
    let opened = open_workspace_window(
        WindowRequest {
            path,
            parent,
            origin,
            focus_address: true,
            tab_seed: Some(moving),
            ..Default::default()
        },
        cx,
    )?;
    source.update(cx, |ws, cx| {
        ws.remove_transferred(what, source_window, cx);
    });
    Some(opened)
}

/// Opens a launch another process handed over (`model::single_instance`,
/// `native-launch.ts`): with `new_tab`, a tab of the focused (else last
/// focused) window, which comes to the front; otherwise a new window over
/// that one with the path selected in its address bar, as New Window opens
/// one (`openNewWindow`). `false` when the launch was refused (invalid,
/// or the app is quitting, so a window opened now would be lost): the
/// handing-over process is not answered and tries again.
pub fn route_launch(request: crate::domain::launch_routing::LaunchRequest, cx: &mut App) -> bool {
    use crate::domain::launch_routing::{choose_target, Candidate};
    if !request.is_valid() || !accepts_launches(cx) {
        return false;
    }
    let active = cx.active_window().map(|w| w.window_id().as_u64());
    let (candidates, recent) = {
        // A file picker takes no launches.
        let mut windows: Vec<_> = AppState::get(cx)
            .windows
            .iter()
            .filter(|w| w.is_explorer())
            .collect();
        let candidates: Vec<Candidate> = windows
            .iter()
            .map(|w| Candidate {
                id: w.id,
                visible: w.visible && !w.closing(),
                focused: active == Some(w.handle.window_id().as_u64()),
            })
            .collect();
        windows.retain(|w| w.focused > 0);
        windows.sort_by_key(|w| w.focused);
        (candidates, windows.iter().map(|w| w.id).collect::<Vec<_>>())
    };
    let target = choose_target(&candidates, &recent).and_then(|id| {
        let handle = AppState::get(cx).window(id)?.handle;
        Some((handle, workspace_of(handle, cx)?))
    });
    match (request.new_tab, target) {
        (true, Some((handle, ws))) => {
            let _ = handle.update(cx, |_, window, cx| {
                ws.update(cx, |ws, cx| ws.new_tab_at(&request.path, window, cx));
                // `window_launch.rs` un-minimises the target first; GPUI's
                // activation does that itself (Windows `SW_RESTORE` when
                // iconic, macOS `makeKeyAndOrderFront`, X11
                // `_NET_ACTIVE_WINDOW`; on Wayland it is the compositor's
                // call on the activation token).
                window.activate_window();
            });
        }
        (_, target) => {
            let parent =
                target.and_then(|(handle, _)| handle.update(cx, |_, w, _| w.bounds()).ok());
            open_workspace_window(
                WindowRequest {
                    path: request.path,
                    parent,
                    focus_address: true,
                    ..Default::default()
                },
                cx,
            );
        }
    }
    true
}

/// Whether a handed-over launch can be opened now: not once the app is
/// quitting.
fn accepts_launches(cx: &App) -> bool {
    cx.try_global::<AppState>().is_some_and(|s| !s.quitting)
}

/// Serves launches handed over by later processes of this profile. A
/// launch is answered only once the main thread took it
/// (`single_instance::Delivery::accept`); on quit the socket stops
/// answering while the profile stays locked until the process exits, so
/// a relaunch meanwhile waits and takes over instead of being swallowed.
#[cfg(target_os = "linux")]
fn serve_launches(owner: crate::model::single_instance::Owner, cx: &mut App) {
    use futures::StreamExt as _;
    // Kept for the life of the process: dropping it would release the
    // profile while the quit path still writes `gpui-state.json`.
    static SERVING: std::sync::OnceLock<crate::model::single_instance::Serving> =
        std::sync::OnceLock::new();
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let serving = owner.serve(move |delivery| {
        let _ = tx.unbounded_send(delivery);
    });
    let _ = SERVING.set(serving);
    cx.on_app_quit(|_| {
        if let Some(serving) = SERVING.get() {
            serving.stop();
        }
        async {}
    })
    .detach();
    cx.spawn(async move |cx| {
        while let Some(delivery) = rx.next().await {
            cx.update(|cx| take_launch(delivery, cx));
        }
    })
    .detach();
}

/// Opens a handed-over launch if the app takes it, answering the process
/// that handed it over; a launch the app refuses, or one the listener
/// already gave up on, is left for that process to try again.
#[cfg(target_os = "linux")]
pub fn take_launch(delivery: crate::model::single_instance::Delivery, cx: &mut App) -> bool {
    let request = delivery.request.clone();
    if !request.is_valid() || !accepts_launches(cx) || !delivery.accept() {
        return false;
    }
    route_launch(request, cx)
}

/// The process's own launch: its folder, and on Linux the profile it owns
/// (`model::single_instance`), whose handed-over launches it serves.
pub struct Launch {
    pub start: Option<String>,
    #[cfg(target_os = "linux")]
    pub owner: Option<crate::model::single_instance::Owner>,
    /// The FileChooser portal's bus name (`--file-chooser-portal`): the
    /// process serves pickers and opens no windows of its own.
    #[cfg(target_os = "linux")]
    pub portal: Option<explorer_platform::portal::ClaimedName>,
}

/// Reopens the app when the Dock icon is clicked on macOS (`W-R2`,
/// `Application::on_reopen`): if a workspace window is already open, raises
/// the most recently focused one; if the last window was closed (GPUI's
/// `QuitMode::Default` keeps macOS alive with that window preserved in
/// `store.session`), reopens the session's window instead of leaving the
/// user with nothing.
pub fn reopen(cx: &mut App) -> Vec<(AnyWindowHandle, Entity<WorkspaceView>)> {
    if !accepts_launches(cx) {
        return Vec::new();
    }
    let existing = AppState::get(cx)
        .windows
        .iter()
        .filter(|w| w.is_explorer() || w.focused > 0)
        .max_by_key(|w| w.focused)
        .map(|w| w.handle);
    if let Some(handle) = existing {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
        cx.activate(true);
        return Vec::new();
    }
    let opened = open_session_windows(None, cx);
    cx.activate(true);
    opened
}

/// Logs the launch's times once `window` has shown a frame: the callbacks of
/// one frame run before it is presented, so the next frame's say it was.
fn log_first_frame(ready: std::time::Duration, window: AnyWindowHandle, cx: &mut App) {
    use crate::model::startup::{elapsed, report};
    let Some(opened) = elapsed() else { return };
    let _ = window.update(cx, |_, window, _| {
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |_, _| {
                if let Some(frame) = elapsed() {
                    log::info!("{}", report(ready, opened, frame));
                }
            });
        });
    });
}

/// Several file icons have letters in them. The first one drawn finds every
/// font of the system, many frames' work, so that is done by the time the
/// first folder is listed.
fn load_svg_fonts(cx: &App) {
    let renderer = cx.svg_renderer();
    cx.background_executor()
        .spawn(async move {
            let letter = br#"<svg xmlns="http://www.w3.org/2000/svg"><text>a</text></svg>"#;
            let _ = renderer.parse_svg(letter);
        })
        .detach();
}

/// Entry point for the binary.
pub fn run(launch: Launch) {
    let start = launch.start;
    #[cfg(target_os = "linux")]
    let owner = launch.owner;
    #[cfg(target_os = "linux")]
    let portal = launch.portal;
    #[cfg(not(target_os = "linux"))]
    let portal: Option<()> = None;
    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);
    if portal.is_none() {
        app.on_reopen(|cx| {
            reopen(cx);
        });
    }
    app.run(move |cx| {
        let ready = crate::model::startup::elapsed();
        if portal.is_none() {
            load_svg_fonts(cx);
        }
        let store = crate::model::store::Store::default_path();
        let mut state = match portal {
            Some(_) => AppState::reading(store),
            None => AppState::new(store),
        }
        .with_app_recovery();
        state.os_clipboard = std::rc::Rc::new(crate::model::clipboard::Platform);
        state.open_history_file = crate::model::open_history::Persistence::platform();
        // Recent files and folder frecency: the WebView's database.
        state.history = Some(crate::model::history::platform());
        // The palette's command history: the same database (PICK2-R1).
        state.command_history = Some(crate::model::history::platform_commands());
        state.crash_dir = crate::model::crash::default_dir();
        // Report Issue: the relay with this shell's version, the
        // GitHub fallback, this session's warnings and a draft that
        // outlives the process (beside gpui-state.json).
        state.report_sender = report::app_sender();
        state.ai = std::sync::Arc::new(crate::model::ai::Platform);
        state.github = std::sync::Arc::new(crate::model::github::Platform);
        state.avatars = std::sync::Arc::new(crate::model::avatars::Platform);
        state.packages = std::sync::Arc::new(crate::model::plugins::Platform);
        state.image_jobs = std::sync::Arc::new(crate::model::image_jobs::Platform);
        state.plugin_keys = std::sync::Arc::new(crate::model::image_jobs::PlatformKeys);
        state.package_jobs = std::sync::Arc::new(crate::model::image_jobs::PlatformPackageJobs);
        // The shared plugin host: profile ownership, package backends,
        // the install queue and durable jobs (ADR 0033). Its events
        // come back through this channel.
        let (events_tx, events_rx) = futures::channel::mpsc::unbounded();
        state.plugin_events = Some(events_rx);
        state.url_opener = report::app_opener();
        state.app_icon = std::rc::Rc::new(app_icon::Desktop);
        (state.update_checker, state.update_installer) = app_state::app_updates();
        state.drive_mounter = app_state::app_drive_mounter();
        state.pdf_links = crate::model::pdf::platform_links();
        state.entry_lineage =
            std::sync::Arc::new(crate::model::entry_lineage::PlatformEntryLineage);
        // Video previews: ffmpeg children and the default output device.
        state.video_decoder = Some(std::sync::Arc::new(
            crate::model::video::ffmpeg::Ffmpeg::platform(),
        ));
        state.audio_sink = Some(std::sync::Arc::new(crate::model::video::speaker::Speaker));
        state.recent_errors = report::app_errors();
        state.report_clipboard = report::app_clipboard();
        state.report_token = report::app_token();
        state.report_token_save = report::app_token_saver();
        state.report_token_clear = report::app_token_clearer();
        state.log_dir = crate::model::app_log::default_dir();
        state.wallpaper = file_actions::app_wallpaper();
        state.terminal = file_actions::app_terminal();
        state.recycle_bin = file_actions::app_recycle_bin();
        state.report_draft_file = crate::model::store::Store::default_path()
            .and_then(|p| p.parent().map(|d| d.join("gpui-report-draft.json")));
        state.report = crate::model::user_report::Drafts::load(state.report_draft_file.as_deref());
        explorer_platform::load_diagnostics::set_app_version(about::VERSION);
        if let Some(dir) = state.crash_dir.clone() {
            crate::model::crash::install_panic_hook(dir);
        }
        crate::model::platform::install();
        crate::model::plugins::start(crate::model::plugins::HostSink(events_tx));
        cx.on_app_quit(|_| async {
            explorer_platform::installed_plugins::shutdown();
        })
        .detach();
        init(state, cx);
        preview::video::follow_ffmpeg_setting(cx);
        app_icon::follow_setting(cx);
        drives::start(cx);
        #[cfg(target_os = "linux")]
        if let Some(claimed) = portal {
            // Pickers open on request; closing the last one does not
            // quit, only the service's idle exit does (#1427).
            cx.set_quit_mode(QuitMode::Explicit);
            let host = portal::serve(cx);
            explorer_platform::portal::start_portal_service(host, claimed);
            return;
        }
        plugins::run_startup_methods(cx);
        // Unclean-exit detection (#1686): main process only, so after
        // the portal branch; hand-offs exit before `run`.
        if explorer_platform::session_marker::enabled() {
            if let Some(dir) = crate::model::app_log::default_dir() {
                let (quit, mut quits) = futures::channel::mpsc::unbounded::<()>();
                crate::model::crash::start_session(dir, move || {
                    let _ = quit.unbounded_send(());
                });
                cx.spawn(async move |cx| {
                    use futures::StreamExt as _;
                    if quits.next().await.is_some() {
                        cx.update(|cx| cx.quit());
                    }
                })
                .detach();
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(owner) = owner {
            serve_launches(owner, cx);
        }
        let opened = open_session_windows(start, cx);
        if let (Some(ready), Some((window, _))) = (ready, opened.first()) {
            log_first_frame(ready, *window, cx);
        }
        cx.activate(true);
    });
}

//! GPUI views. Everything stateful worth testing lives in `model`; these
//! modules render it and translate input into model calls.

pub mod about;
pub mod actions;
pub mod app_state;
pub mod cheatsheet;
pub mod clipboard;
pub mod content_search;
pub mod dialogs;
pub mod drives;
pub mod git_graph;
pub mod icons;
pub mod jobs;
pub mod keybindings;
pub mod markdown;
pub mod menus;
pub mod mutations;
pub mod open_with;
pub mod opened;
pub mod pane;
pub mod picker;
pub mod preview;
pub mod recovery;
pub mod resolutions;
pub mod scm;
pub mod scrollbar;
pub mod settings;
pub mod sidebar;
pub mod tab_search;
pub mod terminal;
pub mod theme;
pub mod theme_picker;
pub mod thumbnails;
pub mod translucency;
pub mod window_chrome;
pub mod workspace;

use gpui_kit::*;

use crate::ui::app_state::AppState;
use crate::ui::workspace::WorkspaceView;

/// Registers globals, theme and key bindings. Call once per app before
/// opening a window (tests call it too).
pub fn init(store: AppState, cx: &mut App) {
    gpui_kit::init(cx);
    theme::load_fonts(cx);
    // `-webkit-font-smoothing: antialiased`: greyscale glyphs everywhere,
    // not the platform's subpixel (ClearType-style) default.
    cx.set_text_rendering_mode(gpui_kit::TextRenderingMode::Grayscale);
    // `system` resolves against a window once one opens.
    let mut store = store;
    store.load_user_themes_now();
    let def = store.themes.resolve(&store.settings.theme, false).clone();
    let tokens = store.themes.tokens(&def.id, false);
    let zoom = store.settings.zoom_level;
    cx.set_global(store);
    theme::apply(tokens, &def.id, zoom, cx);
    actions::bind(cx);
    open_with::bind(cx);
    watch_settings(cx);
    drain_runtime_changes(cx);
    recovery::start(cx);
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
    let _ = std::fs::create_dir_all(&dir);
    let Some((guard, mut changes)) = AppState::get(cx).config_watcher.watch(&dir) else {
        return;
    };
    cx.spawn(async move |cx| {
        let _guard = guard;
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
        }
    })
    .detach();
}

/// The main window. As in the WebView (`src-tauri/src/lib.rs`, created with
/// `.decorations(cfg!(target_os = "macos"))`), Linux and Windows get no OS
/// title bar: the app draws its own title row with the tabs and window
/// controls (`WorkspaceView::render_title_bar`), and gpui-component's `Root`
/// draws the client-side frame (10px radius, 1px stroke, resize edges) when
/// the compositor grants client decorations. The title row draws minimise,
/// maximise and close whatever the decoration mode (`ui/window_chrome.rs`),
/// as the WebView always does off macOS: tiling compositors that grant
/// server-side decorations draw no title bar of their own. macOS keeps its
/// native title bar and traffic lights.
pub fn window_options(cx: &App) -> WindowOptions {
    let base = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1200.), px(800.)),
            cx,
        ))),
        window_min_size: Some(size(px(480.), px(320.))),
        app_id: Some("tauri-explorer-gpui".into()),
        window_background: translucency::for_platform(AppState::get(cx).settings.translucency),
        ..Default::default()
    };
    if cfg!(target_os = "macos") {
        return WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Tauri Explorer".into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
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

pub fn open_main_window(start: String, cx: &mut App) {
    let opts = window_options(cx);
    if let Err(e) = gpui_kit::open_window(opts, cx, move |window, cx| {
        cx.new(|cx| WorkspaceView::new(start, window, cx))
    }) {
        eprintln!("explorer-gpui: failed to open window: {e}");
    }
}

/// Entry point for the binary.
pub fn run(start: Option<String>) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            let mut state =
                AppState::new(crate::model::store::Store::default_path()).with_app_recovery();
            state.os_clipboard = std::rc::Rc::new(crate::model::clipboard::Platform);
            state.open_history_file = crate::model::open_history::Persistence::platform();
            state.crash_dir = crate::model::crash::default_dir();
            if let Some(dir) = state.crash_dir.clone() {
                crate::model::crash::install_panic_hook(dir);
            }
            let start = start.unwrap_or_else(|| state.home.clone());
            crate::model::platform::install();
            init(state, cx);
            drives::start(cx);
            open_main_window(start, cx);
            cx.activate(true);
        });
}

//! GPUI views. Everything stateful worth testing lives in `model`; these
//! modules render it and translate input into model calls.

pub mod actions;
pub mod app_state;
pub mod cheatsheet;
pub mod dialogs;
pub mod git_graph;
pub mod icons;
pub mod keybindings;
pub mod menus;
pub mod pane;
pub mod picker;
pub mod preview;
pub mod scm;
pub mod settings;
pub mod sidebar;
pub mod theme;
pub mod workspace;

use gpui_kit::*;

use crate::ui::app_state::AppState;
use crate::ui::workspace::WorkspaceView;

/// Registers globals, theme and key bindings. Call once per app before
/// opening a window (tests call it too).
pub fn init(store: AppState, cx: &mut App) {
    gpui_kit::init(cx);
    // `system` resolves against a window once one opens.
    let dark = crate::domain::theme::theme_is_dark(&store.settings.theme, false);
    let zoom = store.settings.zoom_level;
    cx.set_global(store);
    theme::apply(dark, zoom, cx);
    actions::bind(cx);
    watch_settings(cx);
}

/// Config autoreload (ADR 0004, `config_watch.rs` in the WebView):
/// `settings.json` edited by hand or by the WebView shell is adopted live.
/// Watches its directory, so a symlinked file's target elsewhere is not
/// watched (the WebView's watcher follows links; this one does not).
fn watch_settings(cx: &mut App) {
    use futures::StreamExt as _;
    let Some(dir) = AppState::get(cx).settings_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let watcher = AppState::get(cx).watcher.clone();
    let Some((guard, mut rx)) = watcher.watch(&dir) else {
        return;
    };
    cx.spawn(async move |cx| {
        let _guard = guard;
        while rx.next().await.is_some() {
            // Coalesce a burst (write + rename) into one read.
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            while rx.try_recv().is_ok() {}
            cx.update(AppState::reload_settings);
        }
    })
    .detach();
}

pub fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1200.), px(800.)),
            cx,
        ))),
        window_min_size: Some(size(px(480.), px(320.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Tauri Explorer".into()),
            appears_transparent: false,
            traffic_light_position: None,
        }),
        app_id: Some("tauri-explorer-gpui".into()),
        ..Default::default()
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
            let state = AppState::new(crate::model::store::Store::default_path());
            let start = start.unwrap_or_else(|| state.home.clone());
            init(state, cx);
            open_main_window(start, cx);
            cx.activate(true);
        });
}
